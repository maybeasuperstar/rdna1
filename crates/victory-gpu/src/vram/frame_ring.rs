//! Persistent device-local rings a list takes scratch regions from, instead of
//! making a buffer for itself and releasing it later.
//!
//! Every buffer made is a `MakeResident` and a mapping that the system's
//! paging queue runs before the next submission may (`Host::uav_buffer`
//! waits for both; run #100's WPR counted ~227k waits for residency and
//! ~155k for mappings in the boat, 12.87 ms a frame, at some 130 new mesh
//! chunks a second). A ring is made once.
//!
//! One buffer is one resource state: `ResourceBarrier` moves the whole
//! resource, `UNORDERED_ACCESS` and `INDIRECT_ARGUMENT` do not decay to
//! `COMMON` when a submission ends, and lists are recorded in parallel. So
//! there is one ring for each class of state a list moves its memory through
//! ([`Class`]), a list that used one returns it to `COMMON` when it closes,
//! and no two classes share a buffer.
//!
//! A region is the list's until the list's last submission has finished
//! ([`release_done`], when it lands or is reset) or, for a list dropped while
//! submissions that may name it still run, until those have
//! ([`release_after`]). Regions are cut in order, so the ring frees from its
//! oldest region: `head` moves over every region freed in a row
//! ([`Allocator::reclaim`]). A ring that is full does not block: the caller
//! gets `None` and makes a buffer of its own as it did before, which is
//! counted ([`stats`]).
//!
//! `VICTORY_VRAM_RING=0` makes no ring, as before.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use super::ledger::{self, Class as Ledger};
use super::residency::{self, Priority};

/// The states a list moves ring memory through, one ring each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// What mesh fallback programs write and draws read: unordered access,
    /// then shader and index reads, then unordered access again.
    Data = 0,
    /// The commands an indirect mesh draw executes: unordered access, then
    /// indirect arguments, then unordered access again.
    Commands = 1,
    /// Bytes copied from one buffer to another at a place of a list: copy
    /// destination, then copy source.
    CopyBetween = 2,
    /// The clamped records of batched indirect executions: unordered access
    /// while a clamp writes them, then indirect arguments.
    Batch = 3,
}

const CLASSES: usize = 4;

impl Class {
    /// The ring's bytes: 128 MiB for data (`VICTORY_VRAM_RING_DATA_MB`), 16
    /// MiB for the commands and copies, 32 MiB for the batched clamps.
    fn capacity(self) -> u64 {
        match self {
            Self::Data => {
                static DATA: OnceLock<u64> = OnceLock::new();
                *DATA.get_or_init(|| {
                    std::env::var("VICTORY_VRAM_RING_DATA_MB")
                        .ok()
                        .and_then(|v| v.trim().parse::<u64>().ok())
                        .unwrap_or(128)
                        .clamp(16, 1024)
                        << 20
                })
            }
            Self::Commands | Self::CopyBetween => 16 << 20,
            // (Each unit is 256 KiB; 20% of the requests found it full in the
            // first run with 16 MiB.)
            Self::Batch => 32 << 20,
        }
    }

    /// The alignment of a region: 256 bytes for what shaders address, 512 for
    /// what a texture copy reads (`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`).
    pub(crate) const fn align(self) -> u64 {
        match self {
            Self::Data | Self::Commands | Self::Batch => 256,
            Self::CopyBetween => 512,
        }
    }

    /// The biggest share of the ring one region may take: a region of more
    /// would leave room for no other list, so it is made on its own.
    const fn largest_part(self) -> u64 {
        match self {
            Self::Data | Self::Commands | Self::Batch => 4,
            Self::CopyBetween => 2,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Data => "frame ring: data",
            Self::Commands => "frame ring: commands",
            Self::CopyBetween => "frame ring: copies between",
            Self::Batch => "frame ring: batched clamps",
        }
    }
}

/// What frees a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Release {
    /// A list holds it.
    Held,
    /// Free once submission `n` has finished (`crate::host::submissions`).
    After(u64),
    /// Free.
    Free,
}

struct Slot {
    id: u64,
    /// The region's bytes (the skipped ones before it not counted).
    len: u64,
    born: std::time::Instant,
    /// Where the region ends, in bytes counted from the first ever (not
    /// reduced by the ring's size).
    end: u64,
    release: Release,
}

/// Why a ring gave no region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// More than a part of the ring: the caller makes a buffer.
    TooBig = 0,
    /// The regions held leave no room: the ring is too small.
    Full = 1,
    /// Room enough is free, but not at the head: an older region holds it
    /// (or the end of the ring is skipped).
    Blocked = 2,
}

/// The books of one ring, without the buffer: which bytes are in use.
pub(crate) struct Allocator {
    size: u64,
    /// The oldest byte in use, and the end of the newest region, counted
    /// from the first ever. `tail - head <= size` always.
    head: u64,
    tail: u64,
    next_id: u64,
    slots: VecDeque<Slot>,
}

impl Allocator {
    pub(crate) fn new(size: u64) -> Self {
        Self { size, head: 0, tail: 0, next_id: 0, slots: VecDeque::new() }
    }

    /// A region of `len` bytes (at most the ring's size) at a multiple of
    /// `align` (which divides the ring's size): its id and its offset in
    /// the ring. A region never wraps past the end of the ring: the bytes
    /// left there are skipped.
    pub(crate) fn alloc(&mut self, len: u64, align: u64) -> Option<(u64, u64)> {
        if len == 0 || len > self.size {
            return None;
        }
        let mut at = self.tail.next_multiple_of(align);
        if at % self.size + len > self.size {
            at = (at / self.size + 1) * self.size;
        }
        // (The skipped bytes count as used until the regions before them go.)
        if at + len - self.head > self.size {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.slots.push_back(Slot { id, len, born: std::time::Instant::now(), end: at + len, release: Release::Held });
        self.tail = at + len;
        Some((id, at % self.size))
    }

    /// Marks region `id` free once submission `after` has finished (0: now).
    /// How long the region was held, in microseconds, if it was found.
    pub(crate) fn release(&mut self, id: u64, after: u64) -> Option<u64> {
        let first = self.slots.front().map(|s| s.id)?;
        let slot = id.checked_sub(first).and_then(|i| self.slots.get_mut(i as usize))?;
        debug_assert_eq!(slot.id, id);
        slot.release = if after == 0 { Release::Free } else { Release::After(after) };
        Some(slot.born.elapsed().as_micros() as u64)
    }

    /// Why a request of `len` bytes (already rounded) found no room: the
    /// regions not yet free leave less than `len` in the ring ([`Refusal::Full`],
    /// the ring is too small for what lists hold), or enough bytes are free
    /// but not at the head, or lie before the wrap ([`Refusal::Blocked`]: an
    /// older region holds the head).
    pub(crate) fn refusal(&self, len: u64) -> Refusal {
        let held: u64 = self.slots.iter().filter(|s| s.release != Release::Free).map(|s| s.len).sum();
        if held + len > self.size { Refusal::Full } else { Refusal::Blocked }
    }

    /// The age in microseconds of the oldest region at the head, if it is
    /// still held (what a head-of-line block waits for).
    pub(crate) fn head_age(&self) -> Option<u64> {
        let slot = self.slots.front()?;
        (slot.release != Release::Free).then(|| slot.born.elapsed().as_micros() as u64)
    }

    /// Moves `head` over every region at the front that is free, or whose
    /// submission is among the `finished`.
    pub(crate) fn reclaim(&mut self, finished: u64) {
        while let Some(slot) = self.slots.front() {
            let free = match slot.release {
                Release::Held => false,
                Release::Free => true,
                Release::After(n) => n <= finished,
            };
            if !free {
                break;
            }
            self.head = slot.end;
            self.slots.pop_front();
        }
        if self.slots.is_empty() {
            self.head = self.tail;
        }
    }

    /// Bytes between `head` and `tail`: in use, the skipped ones included.
    pub(crate) fn in_use(&self) -> u64 {
        self.tail - self.head
    }

    #[cfg(test)]
    pub(crate) fn regions(&self) -> usize {
        self.slots.len()
    }
}

struct Ring {
    buffer: ID3D12Resource,
    books: Mutex<Allocator>,
}

static RINGS: [OnceLock<Option<Ring>>; CLASSES] = [const { OnceLock::new() }; CLASSES];

fn ring(class: Class) -> Option<&'static Ring> {
    RINGS[class as usize].get_or_init(|| make(class)).as_ref()
}

fn make(class: Class) -> Option<Ring> {
    let host = crate::host::host()?;
    let size = class.capacity();
    // Made once, resident, and not zeroed: nothing reads a region before
    // its list writes it. (The first one waits for the system once: no list
    // records a name of it before it is made.)
    let buffer = host
        .committed_uav(size, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED)
        .or_else(|_| host.committed_uav(size, D3D12_HEAP_FLAG_NONE));
    match buffer {
        Ok(buffer) => {
            crate::host::name(&buffer, || format!("{} {size:#x}", class.name()));
            ledger::add(Ledger::Scratch, size);
            residency::set(&buffer, Priority::Normal);
            tracing::info!(ring = class.name(), mib = size >> 20, "frame ring made");
            Some(Ring { buffer, books: Mutex::new(Allocator::new(size)) })
        }
        Err(e) => {
            tracing::warn!(error = %e, ring = class.name(), size, "no frame ring; lists make their own buffers");
            None
        }
    }
}

/// Whether there are rings (`VICTORY_VRAM_RING=0`: none).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_VRAM_RING").is_none_or(|v| v != "0"))
}

/// A region of a ring: its buffer, where in it, and the lease to give back.
pub(crate) struct Slab {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) offset: u64,
    pub(crate) lease: RingLease,
}

/// The right to a region, given back with [`release_done`],
/// [`release_after`] or by dropping a [`Leases`].
#[derive(Debug)]
pub(crate) struct RingLease {
    class: Class,
    id: u64,
}

/// Since the start, by class: regions given, and requests the ring could not
/// take (too big for it, or full).
static ALLOCS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static OVERFLOWS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static HIGH_WATER: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];

/// A region of `len` bytes of ring `class`, or `None` (no ring, or it is
/// full, or `len` is more than a part of it: the caller makes a buffer of
/// its own). Does not wait and calls nothing of D3D12 but the ring's first
/// making.
pub(crate) fn alloc(class: Class, len: u64) -> Option<Slab> {
    if !on() {
        return None;
    }
    let len = len.max(1).next_multiple_of(class.align());
    if len > class.capacity() / class.largest_part() {
        overflowed(class, len, Refusal::TooBig, 0);
        return None;
    }
    let ring = ring(class)?;
    let (got, why) = {
        let mut books = ring.books.lock().unwrap_or_else(|e| e.into_inner());
        let mut got = books.alloc(len, class.align());
        if got.is_none() {
            books.reclaim(crate::host::submissions().1);
            got = books.alloc(len, class.align());
        }
        if got.is_some() {
            HIGH_WATER[class as usize].fetch_max(books.in_use(), Relaxed);
        }
        // (Why it was refused, and how long the region at the head has been
        // held: read here, under the lock, only when there is no room.)
        let why = got.is_none().then(|| (books.refusal(len), books.head_age().unwrap_or(0)));
        (got, why)
    };
    let Some((id, offset)) = got else {
        let (why, head_age) = why.unwrap_or((Refusal::Full, 0));
        overflowed(class, len, why, head_age);
        return None;
    };
    ALLOCS[class as usize].fetch_add(1, Relaxed);
    Some(Slab { buffer: ring.buffer.clone(), offset, lease: RingLease { class, id } })
}

/// The refusals since the start: by class, why, and how big the request was
/// ([`bucket`]).
static REFUSALS: [[[AtomicU64; BUCKETS]; 3]; CLASSES] =
    [const { [const { [const { AtomicU64::new(0) }; BUCKETS] }; 3] }; CLASSES];
/// The longest a region at the head had been held when a request was
/// refused for it ([`Refusal::Blocked`]), in microseconds, by class.
static HEAD_BLOCK_US: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
/// How long regions were held, by class: how many, microseconds in all and
/// the longest.
static HELD_US: [[AtomicU64; 3]; CLASSES] = [const { [const { AtomicU64::new(0) }; 3] }; CLASSES];

/// Sizes the histogram tells apart: up to 256 KiB, 1, 4, 16 and 32 MiB, and
/// more.
const BUCKETS: usize = 6;

/// The bucket of a request of `len` bytes.
const fn bucket(len: u64) -> usize {
    match len {
        0..=0x40000 => 0,
        0x40001..=0x100000 => 1,
        0x100001..=0x400000 => 2,
        0x400001..=0x1000000 => 3,
        0x1000001..=0x2000000 => 4,
        _ => 5,
    }
}

fn overflowed(class: Class, len: u64, why: Refusal, head_age_us: u64) {
    REFUSALS[class as usize][why as usize][bucket(len)].fetch_add(1, Relaxed);
    if why == Refusal::Blocked {
        HEAD_BLOCK_US[class as usize].fetch_max(head_age_us, Relaxed);
    }
    let n = OVERFLOWS[class as usize].fetch_add(1, Relaxed) + 1;
    if n == 1 || n.is_multiple_of(1024) {
        tracing::info!(
            ring = class.name(),
            len_kib = len >> 10,
            overflows = n,
            regions_given = ALLOCS[class as usize].load(Relaxed),
            "frame ring full or too small for the request: the list makes a buffer of its own"
        );
    }
}

/// The buffer of ring `class`, if it is made (a list that took a region of it
/// has it): for the barrier that returns it to COMMON.
pub(crate) fn buffer(class: Class) -> Option<ID3D12Resource> {
    RINGS[class as usize].get()?.as_ref().map(|ring| ring.buffer.clone())
}

/// Gives back a region of a list whose last submission has finished.
pub(crate) fn release_done(lease: RingLease) {
    release(lease, 0);
}

/// Gives back a region that submission `sub` ([`crate::host::submissions`]'s
/// numbers) may still read: it is free once that has finished.
pub(crate) fn release_after(lease: RingLease, sub: u64) {
    release(lease, sub.max(1));
}

fn release(lease: RingLease, after: u64) {
    let Some(ring) = ring(lease.class) else {
        return;
    };
    let mut books = ring.books.lock().unwrap_or_else(|e| e.into_inner());
    let held = books.release(lease.id, after);
    if after == 0 {
        books.reclaim(crate::host::submissions().1);
    }
    drop(books);
    if let Some(us) = held {
        let h = &HELD_US[lease.class as usize];
        h[0].fetch_add(1, Relaxed);
        h[1].fetch_add(us, Relaxed);
        h[2].fetch_max(us, Relaxed);
    }
}

/// Frees what the finished submissions held ([`crate::host::submissions`]'s
/// `finished`).
pub(crate) fn reclaim(finished: u64) {
    for class in [Class::Data, Class::Commands, Class::CopyBetween, Class::Batch] {
        // (Not made: nothing to reclaim, and none to make for it.)
        if let Some(Some(ring)) = RINGS[class as usize].get() {
            ring.books.lock().unwrap_or_else(|e| e.into_inner()).reclaim(finished);
        }
    }
}

/// Regions a list holds, given back when it lands or is reset
/// ([`Leases::release_done`]); dropped with a list that may still be in the
/// air, they go when what runs now has finished.
#[derive(Default)]
pub(crate) struct Leases(Vec<RingLease>);

impl Leases {
    pub(crate) fn push(&mut self, lease: RingLease) {
        self.0.push(lease);
    }

    /// The list's last submission has finished.
    pub(crate) fn release_done(&mut self) {
        for lease in self.0.drain(..) {
            release_done(lease);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

impl Drop for Leases {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        // As `host::retire` waits: for everything begun or queued now.
        let sub = crate::host::submissions().0 + crate::queue::queued();
        for lease in self.0.drain(..) {
            release_after(lease, sub);
        }
    }
}

/// For the memory line: `(regions given, requests refused, most bytes in
/// use at once)` since the start, by class.
pub(crate) fn stats() -> [(u64, u64, u64); CLASSES] {
    [0, 1, 2, 3].map(|i| (ALLOCS[i].load(Relaxed), OVERFLOWS[i].load(Relaxed), HIGH_WATER[i].load(Relaxed)))
}

/// What the refusals of one class were since the start: for each reason
/// (too big, full, blocked at the head) the requests by size ([`bucket`]:
/// up to 256 KiB, 1, 4, 16, 32 MiB, more); the longest a head region had
/// been held when it blocked one, in milliseconds; and the regions' hold
/// times: how many, the mean and the longest in milliseconds.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RefusalReport {
    pub(crate) by_reason: [[u64; BUCKETS]; 3],
    pub(crate) head_block_ms: u64,
    pub(crate) held: (u64, f64, f64),
}

/// [`RefusalReport`] of each class, in [`Class`] order.
pub(crate) fn refusals() -> [RefusalReport; CLASSES] {
    [0, 1, 2, 3].map(|i| {
        let mut r = RefusalReport::default();
        for (why, row) in REFUSALS[i].iter().enumerate() {
            for (b, n) in row.iter().enumerate() {
                r.by_reason[why][b] = n.load(Relaxed);
            }
        }
        r.head_block_ms = HEAD_BLOCK_US[i].load(Relaxed) / 1000;
        let n = HELD_US[i][0].load(Relaxed);
        r.held = (
            n,
            HELD_US[i][1].load(Relaxed) as f64 / 1000.0 / n.max(1) as f64,
            HELD_US[i][2].load(Relaxed) as f64 / 1000.0,
        );
        r
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn a_refusal_says_whether_the_ring_is_full_or_blocked_at_the_head() {
        let mut a = Allocator::new(4 * MIB);
        let (first, _) = a.alloc(MIB, 256).unwrap();
        let (second, _) = a.alloc(2 * MIB, 256).unwrap();
        a.alloc(MIB, 256).unwrap();
        // Everything is held: a request is refused for want of room.
        assert_eq!(a.refusal(MIB), Refusal::Full);
        // The second goes, but the first, ahead of it, holds the head:
        // 2 MiB are free in all, and not at the head.
        a.release(second, 0);
        assert_eq!(a.refusal(2 * MIB), Refusal::Blocked);
        assert!(a.head_age().is_some());
        a.release(first, 0);
        a.reclaim(0);
        assert!(a.alloc(2 * MIB, 256).is_some());
    }

    #[test]
    fn a_release_tells_how_long_the_region_was_held() {
        let mut a = Allocator::new(MIB);
        let (id, _) = a.alloc(256, 256).unwrap();
        assert!(a.release(id, 0).is_some());
        a.reclaim(0);
        assert_eq!(a.release(id, 0), None);
    }

    #[test]
    fn sizes_fall_in_buckets() {
        assert_eq!([bucket(1), bucket(256 << 10), bucket(300 << 10), bucket(4 * MIB)], [0, 0, 1, 2]);
        assert_eq!([bucket(16 * MIB), bucket(17 * MIB), bucket(32 * MIB), bucket(33 * MIB)], [3, 4, 4, 5]);
    }

    #[test]
    fn regions_follow_each_other_aligned() {
        let mut a = Allocator::new(16 * MIB);
        assert_eq!(a.alloc(1000, 256), Some((0, 0)));
        assert_eq!(a.alloc(300, 256), Some((1, 1024)));
        // The first ended at 1000: the next starts at the next multiple.
        let mut b = Allocator::new(16 * MIB);
        let (_, first) = b.alloc(1000, 256).unwrap();
        let (_, second) = b.alloc(1, 256).unwrap();
        assert_eq!((first, second), (0, 1024));
    }

    #[test]
    fn a_region_never_wraps_past_the_end() {
        let mut a = Allocator::new(8 * MIB);
        let (id, _) = a.alloc(6 * MIB, 256).unwrap();
        a.release(id, 0);
        a.reclaim(0);
        // 2 MiB are left at the end; 3 MiB start again at 0.
        assert_eq!(a.alloc(3 * MIB, 256).map(|(_, at)| at), Some(0));
    }

    #[test]
    fn a_full_ring_refuses_until_the_oldest_region_is_free() {
        let mut a = Allocator::new(4 * MIB);
        let (first, _) = a.alloc(MIB, 256).unwrap();
        let (second, _) = a.alloc(2 * MIB, 256).unwrap();
        let (third, _) = a.alloc(MIB, 256).unwrap();
        assert_eq!(a.in_use(), 4 * MIB);
        assert_eq!(a.alloc(256, 256), None);
        // The second is free but the first, ahead of it, is not.
        a.release(second, 0);
        a.reclaim(0);
        assert_eq!(a.alloc(256, 256), None);
        // The first goes, and with it the second (a row of free regions).
        a.release(first, 0);
        a.reclaim(0);
        assert_eq!(a.regions(), 1);
        assert_eq!(a.in_use(), MIB);
        assert!(a.alloc(2 * MIB, 256).is_some());
        a.release(third, 0);
    }

    #[test]
    fn a_region_freed_after_a_submission_waits_for_it() {
        let mut a = Allocator::new(4 * MIB);
        let (id, _) = a.alloc(MIB, 256).unwrap();
        a.release(id, 7);
        a.reclaim(6);
        assert_eq!(a.regions(), 1);
        a.reclaim(7);
        assert_eq!((a.regions(), a.in_use()), (0, 0));
    }

    #[test]
    fn what_is_skipped_at_the_end_counts_as_used() {
        let mut a = Allocator::new(8 * MIB);
        a.alloc(5 * MIB, 256).unwrap();
        // 3 MiB are left at the end, 4 MiB do not fit there: skipped, and
        // the region starts at 0 only if the first 4 MiB are free.
        assert_eq!(a.alloc(4 * MIB, 256), None);
        a.release(0, 0);
        a.reclaim(0);
        assert_eq!(a.alloc(4 * MIB, 256), Some((1, 0)));
        // The 3 MiB skipped at the end and the 4 MiB given.
        assert_eq!(a.in_use(), 7 * MIB);
    }

    #[test]
    fn nothing_over_the_ring_or_nothing_is_given() {
        let mut a = Allocator::new(MIB);
        assert_eq!(a.alloc(0, 256), None);
        assert_eq!(a.alloc(MIB + 1, 256), None);
        assert!(a.alloc(MIB, 256).is_some());
    }

    #[test]
    fn ids_of_released_regions_that_went_are_ignored() {
        let mut a = Allocator::new(MIB);
        let (id, _) = a.alloc(256, 256).unwrap();
        a.release(id, 0);
        a.reclaim(0);
        // A second release of the same id finds no region: no panic.
        a.release(id, 0);
        a.release(99, 0);
        assert_eq!(a.regions(), 0);
    }

    #[test]
    fn a_ring_on_the_card_gives_regions_and_takes_them_back() {
        let Some(_) = crate::host::host() else {
            return; // no host GPU here
        };
        if !on() {
            return;
        }
        let Some(a) = alloc(Class::CopyBetween, 1000) else {
            return; // no ring (made nowhere)
        };
        assert_eq!(a.offset % 512, 0);
        let b = alloc(Class::CopyBetween, 1000).unwrap();
        assert_ne!(a.offset, b.offset);
        let mut leases = Leases::default();
        leases.push(a.lease);
        leases.push(b.lease);
        assert_eq!(leases.len(), 2);
        leases.release_done();
        assert_eq!(leases.len(), 0);
        // Too big a part of the ring: its caller makes one.
        assert!(alloc(Class::CopyBetween, 12 * MIB).is_none());
    }
}
