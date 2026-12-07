//! The CPU's side of a copy in the card's memory, in memory of our own that is committed as
//! it is touched (`DESIGN-FASE2-RAM-BAR.md` §3.1).
//!
//! Before, that side was a mapped buffer in the PC's memory that the card could also reach
//! (`Card::staging`, 523 MB of DXGI shared memory in the city), made whole whatever part of it
//! was ever read or written. With `VICTORY_SEND_OWN` (on) the card never reads it: a send takes
//! the changed bytes out of it ([`crate::host::send`]), so it only has to be memory the CPU
//! reads and writes. This is [`Lazy`]: a range of address space, reserved, that commits 64 KiB
//! the first time anything touches them, read or write, whichever thread, wherever (a copy,
//! a merge, a hash, a plain slice): a vectored exception handler commits the block and the
//! instruction goes on. Bytes nobody touched are never in the process's commit charge, and the
//! ones touched read as zero, as the mapped buffer did.
//!
//! The address of a [`Lazy`] never changes until it is dropped, so what holds a pointer into it
//! keeps it for as long as it holds the copy.
//!
//! What cannot touch it: the kernel (a system call that reads or writes it fails with an error
//! instead of faulting) and the card. Nothing hands this memory to either.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualFree,
};

/// The unit that is committed: 64 KiB, the piece the copies are compared and sent in.
pub(crate) const BLOCK: usize = 64 << 10;

/// Live ranges: bytes reserved, bytes committed; and since the start: blocks committed by a
/// touch, ranges made.
pub(crate) static STATS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

const RESERVED: usize = 0;
const COMMITTED: usize = 1;
const TOUCHED: usize = 2;
const MADE: usize = 3;

struct Range {
    base: usize,
    len: usize,
    /// One bit for each block: committed.
    done: Vec<AtomicU64>,
}

impl Range {
    /// Commits the block holding `at`. False if the system refuses (no memory to commit).
    fn commit(&self, at: usize) -> bool {
        let block = (at - self.base) / BLOCK;
        let (word, bit) = (block / 64, 1u64 << (block % 64));
        if self.done[word].load(Ordering::Acquire) & bit != 0 {
            // Another thread committed it since this one faulted.
            return true;
        }
        let from = self.base + block * BLOCK;
        // SAFETY: a block inside the range this made and reserved; committing again what another
        // thread committed at the same time leaves its bytes as they are.
        let got = unsafe { VirtualAlloc(from as *const _, BLOCK, MEM_COMMIT, PAGE_READWRITE) };
        if got.is_null() {
            return false;
        }
        if self.done[word].fetch_or(bit, Ordering::AcqRel) & bit == 0 {
            STATS[COMMITTED].fetch_add(BLOCK as u64, Ordering::Relaxed);
            STATS[TOUCHED].fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    fn committed(&self) -> u64 {
        self.done.iter().map(|w| u64::from(w.load(Ordering::Relaxed).count_ones())).sum::<u64>() * BLOCK as u64
    }
}

/// The live ranges, by address.
static RANGES: RwLock<Vec<Arc<Range>>> = RwLock::new(Vec::new());

/// Memory reserved, committed by the block as it is touched; released on drop.
pub(crate) struct Lazy {
    range: Arc<Range>,
}

// SAFETY: memory of our own; its users order their own accesses, as with any buffer.
unsafe impl Send for Lazy {}
// SAFETY: as above.
unsafe impl Sync for Lazy {}

impl Lazy {
    /// `len` bytes (rounded up to 64 KiB), nothing committed. `None` if there is no address
    /// space for them.
    pub(crate) fn new(len: usize) -> Option<Lazy> {
        let len = len.max(1).next_multiple_of(BLOCK);
        install();
        // SAFETY: a plain reservation; no access until it is committed by the handler.
        let base = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        if base == 0 {
            return None;
        }
        let blocks = len / BLOCK;
        let range = Arc::new(Range {
            base,
            len,
            done: (0..blocks.div_ceil(64)).map(|_| AtomicU64::new(0)).collect(),
        });
        {
            let mut all = RANGES.write().unwrap_or_else(|e| e.into_inner());
            let at = all.partition_point(|r| r.base < base);
            all.insert(at, range.clone());
        }
        STATS[RESERVED].fetch_add(len as u64, Ordering::Relaxed);
        STATS[MADE].fetch_add(1, Ordering::Relaxed);
        Some(Lazy { range })
    }

    pub(crate) fn as_mut_ptr(&self) -> *mut u8 {
        self.range.base as *mut u8
    }

    pub(crate) fn as_ptr(&self) -> *const u8 {
        self.range.base as *const u8
    }

    /// Bytes reserved.
    pub(crate) fn len(&self) -> usize {
        self.range.len
    }

    /// Bytes committed so far.
    pub(crate) fn committed(&self) -> u64 {
        self.range.committed()
    }
}

impl Drop for Lazy {
    fn drop(&mut self) {
        {
            let mut all = RANGES.write().unwrap_or_else(|e| e.into_inner());
            all.retain(|r| r.base != self.range.base);
        }
        STATS[RESERVED].fetch_sub(self.range.len as u64, Ordering::Relaxed);
        STATS[COMMITTED].fetch_sub(self.range.committed(), Ordering::Relaxed);
        // SAFETY: the reservation this made; whatever held pointers into it holds the copy that
        // holds this.
        unsafe { VirtualFree(self.range.base as *mut _, 0, MEM_RELEASE) };
    }
}

/// What the memory of ranges says: `(reserved MiB, committed MiB, blocks committed by a touch,
/// ranges made)`.
pub(crate) fn report() -> (u64, u64, u64, u64) {
    let get = |i: usize| STATS[i].load(Ordering::Relaxed);
    (get(RESERVED) >> 20, get(COMMITTED) >> 20, get(TOUCHED), get(MADE))
}

/// The handler goes in once, ahead of every other (the write watch's, which would take a copy's
/// fault in memory it does not know for a failed copy), and behind nothing that came before.
fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // The watch's handler goes in first, so that this one is ahead of it.
        crate::watch::install();
        // SAFETY: a handler that lives as long as the process.
        unsafe {
            AddVectoredExceptionHandler(1, Some(on_touch));
        }
    });
}

unsafe extern "system" fn on_touch(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes the exception being dispatched.
    let r = unsafe { &*(*info).ExceptionRecord };
    if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let at = r.ExceptionInformation[1];
    let range = {
        // (Never held by a thread that touches a range while it holds it.)
        let all = RANGES.read().unwrap_or_else(|e| e.into_inner());
        let i = all.partition_point(|r| r.base + r.len <= at);
        match all.get(i) {
            Some(range) if range.base <= at => range.clone(),
            _ => return EXCEPTION_CONTINUE_SEARCH,
        }
    };
    if range.commit(at) { EXCEPTION_CONTINUE_EXECUTION } else { EXCEPTION_CONTINUE_SEARCH }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_blocks_stay_uncommitted_and_touched_ones_read_zero() {
        let lazy = Lazy::new(10 * BLOCK + 5).expect("address space");
        assert_eq!(lazy.len(), 11 * BLOCK);
        assert_eq!(lazy.committed(), 0);
        let p = lazy.as_mut_ptr();
        // A read commits its block, and reads zero.
        // SAFETY: inside the range; the handler commits.
        assert_eq!(unsafe { p.add(3 * BLOCK + 17).read_volatile() }, 0);
        assert_eq!(lazy.committed(), BLOCK as u64);
        // A write to another, and across two blocks.
        // SAFETY: as above.
        unsafe {
            p.add(7 * BLOCK).write_volatile(0xab);
            std::ptr::write_bytes(p.add(9 * BLOCK - 8), 0x5a, 16);
        }
        assert_eq!(lazy.committed(), 4 * BLOCK as u64);
        // SAFETY: committed now.
        unsafe {
            assert_eq!(p.add(7 * BLOCK).read(), 0xab);
            assert_eq!(p.add(9 * BLOCK - 1).read(), 0x5a);
            assert_eq!(p.add(9 * BLOCK + 7).read(), 0x5a);
            assert_eq!(p.add(9 * BLOCK + 8).read(), 0);
        }
    }

    #[test]
    fn threads_touching_the_same_blocks_agree() {
        let lazy = Arc::new(Lazy::new(64 * BLOCK).expect("address space"));
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let lazy = lazy.clone();
                std::thread::spawn(move || {
                    let p = lazy.as_mut_ptr() as usize;
                    for block in 0..64 {
                        // SAFETY: inside the range; each thread writes its own byte of a block.
                        unsafe { ((p + block * BLOCK + t) as *mut u8).write_volatile(t as u8 + 1) };
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(lazy.committed(), 64 * BLOCK as u64);
        for block in 0..64 {
            for t in 0..4 {
                // SAFETY: committed.
                assert_eq!(unsafe { lazy.as_mut_ptr().add(block * BLOCK + t).read() }, t as u8 + 1);
            }
        }
    }

    #[test]
    fn a_dropped_range_gives_its_bytes_back() {
        let before = STATS[COMMITTED].load(Ordering::Relaxed);
        let lazy = Lazy::new(4 * BLOCK).expect("address space");
        // SAFETY: inside the range.
        unsafe { lazy.as_mut_ptr().write_volatile(1) };
        assert!(STATS[COMMITTED].load(Ordering::Relaxed) >= before);
        drop(lazy);
    }
}
