//! `VICTORY_GUARD_BATCH=1` (off by default; `VICTORY_AB=<s>,VICTORY_GUARD_BATCH`
//! turns it on and off while the title runs): the refreshes of a submission
//! that copy view memory have it guarded in one pass, by the thread that
//! asks ahead, instead of each refresh guarding its own range under the
//! guards' lock on whichever thread refreshes it (`DESIGN-FASE3-0B-HOOKS`
//! 0B.1a; the idea is the `guard_ahead` of the bogdy fork, written here again
//! on our guards).
//!
//! What it changes. [`super::ask_ahead_held`] asked the kernel about the
//! write-watched ranges and left view memory (which the kernel refuses) to
//! `writes`: each refresh then found nothing published for its range and ran
//! [`super::guard`] itself, 156 a frame in the bogdy's run, 220 here
//! (`port_guard`'s notes), every one of them on a refresh thread and under the
//! one lock. With the switch the ranges of view memory known as such come
//! here: [`guard_views`] runs `guard` for each (the ranges that overlap are
//! one), notes what it found written under the asking's own number, as
//! `writes` does, and the blocks it made clean are published
//! ([`super::publish`]) after they are noted. The refreshes that follow find
//! their range held by the asking ahead (`Ahead::holds`), or published
//! (`nothing_new`), and read the journal.
//!
//! What stays as it was: a block's claim (renderer port #6, [`super::Claims`])
//! is taken inside `guard` as before, so a block a fault holds is told written
//! and looked at again at the next asking; nothing here holds a claim. Only
//! ranges whose first block is already known view memory are guarded (a range
//! of memory not known to be a view goes the way it always went), and only
//! the ranges that refreshes ask for, never a span between them: guarding
//! more would make the title fault on blocks nothing reads.
//!
//! Counted at the frame line (`title memory by kind`'s companion): ranges
//! taken, blocks found written, microseconds, ranges that were no view after
//! all, and at the end of the submission how many of the blocks guarded here
//! were opened again by a write of the title's meanwhile.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Whether the switch is on now.
pub(crate) fn on() -> bool {
    static BIT: OnceLock<Result<bool, u32>> = OnceLock::new();
    #[cfg(test)]
    if IN_TEST.get() {
        return true;
    }
    let asked = BIT.get_or_init(|| {
        #[cfg(any(feature = "diagnostics", feature = "ab"))]
        if let Some(bit) = crate::ab::bit("VICTORY_GUARD_BATCH") {
            return Err(bit);
        }
        Ok(std::env::var_os("VICTORY_GUARD_BATCH").is_some_and(|v| v == "1"))
    });
    match *asked {
        Ok(on) => on,
        #[cfg(any(feature = "diagnostics", feature = "ab"))]
        Err(bit) => crate::ab::on(bit),
        #[cfg(not(any(feature = "diagnostics", feature = "ab")))]
        Err(_) => false,
    }
}

#[cfg(test)]
thread_local! {
    /// [`on`], for what this thread does.
    pub(crate) static IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Since the last line: ranges guarded, blocks found written, nanoseconds,
/// ranges that were no view, blocks guarded and checked at the end of the
/// submission, of those the ones opened by the title meanwhile.
static COUNT: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// The ranges guarded in the asking under way, for the count at its end.
static MADE: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// What [`guard_views`] found: the ranges (in pages) the asking now holds,
/// the pages found written (each whole), and the blocks to publish once
/// those are noted.
#[derive(Default)]
pub(super) struct Guarded {
    pub(super) asked: Vec<(usize, usize)>,
    pub(super) written: Vec<(usize, u16)>,
    pub(super) clean: Vec<usize>,
}

/// Whether `[first, last)` (pages) is a range of view memory known as such,
/// the guards' to look at: some block of it is guarded or known a view.
pub(super) fn is_known_view(first: usize, last: usize) -> bool {
    super::light() && (super::PROTECTED.any(first, last) || super::VIEWS.any(first, last))
}

/// Guards each of `ranges` (in pages, sorted; ranges that overlap are made
/// one) and says what it found. The caller holds them all
/// ([`super::Asking::hold_all`]) and notes `written` before it publishes
/// `clean`.
pub(super) fn guard_views(ranges: &[(usize, usize)]) -> Guarded {
    let began = std::time::Instant::now();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for &(first, last) in ranges {
        match merged.last_mut() {
            Some(m) if first < m.1 => m.1 = m.1.max(last),
            _ => merged.push((first, last)),
        }
    }
    let mut out = Guarded::default();
    let (mut none, mut taken) = (0, 0);
    for &(first, last) in &merged {
        // (The same as `writes`: the answer's blocks are pages of 64 KiB, each
        // written whole.)
        match super::guard(first * super::PAGE, last * super::PAGE) {
            Some(blocks) => {
                taken += 1;
                // (Ranges that touch hold the one range of both: `Ahead`
                // answers for a range inside one of its own.)
                match out.asked.last_mut() {
                    Some(a) if a.1 == first => a.1 = last,
                    _ => out.asked.push((first, last)),
                }
                out.clean.extend_from_slice(&blocks);
                out.written.extend(blocks.into_iter().map(|b| (b, super::WHOLE)));
            }
            None => none += 1,
        }
    }
    COUNT[0].fetch_add(taken, Relaxed);
    COUNT[1].fetch_add(out.written.len() as u64, Relaxed);
    COUNT[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    COUNT[3].fetch_add(none, Relaxed);
    *MADE.lock().unwrap_or_else(|e| e.into_inner()) = out.asked.clone();
    out
}

/// The asking's refreshes are done (or its standing ends): of the blocks
/// guarded for it, how many the title wrote since (they lost their bit).
pub(super) fn finish() {
    let made = std::mem::take(&mut *MADE.lock().unwrap_or_else(|e| e.into_inner()));
    if made.is_empty() {
        return;
    }
    let (mut blocks, mut opened) = (0u64, 0u64);
    for (first, last) in made {
        for block in first..last {
            blocks += 1;
            if !super::PUBLISHED.all(block, block + 1) {
                opened += 1;
            }
        }
    }
    COUNT[4].fetch_add(blocks, Relaxed);
    COUNT[5].fetch_add(opened, Relaxed);
}

/// For the frame lines: per frame; nothing while the switch has never run.
pub(crate) fn line(frames: f64) {
    let n: Vec<f64> = COUNT.iter().map(|c| c.swap(0, Relaxed) as f64 / frames.max(1e-9)).collect();
    if n.iter().all(|&v| v == 0.0) {
        return;
    }
    tracing::info!(
        "guards in a batch (VICTORY_GUARD_BATCH) per frame: {:.1} ranges of view memory guarded ahead, {:.1} blocks of them found written, {:.2} ms on the asking thread; \
         {:.1} ranges that were no view; at the end of the submission {:.0} of the blocks guarded ahead were checked and {:.1} had been opened again by the title",
        n[0],
        n[1],
        n[2] / 1e6,
        n[3],
        n[4],
        n[5],
    );
}

#[cfg(test)]
mod tests {
    use super::super::{PAGE, PORT_GUARD_IN_TEST, ask_ahead, ask_ahead_done, asked, published, title_memory_remapped, writes};
    use super::{COUNT, IN_TEST};
    use std::sync::atomic::Ordering::Relaxed;
    use windows_sys::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE};

    /// One view of a new section of `pages` blocks, known to the guards as
    /// the runtime would tell them.
    fn view(pages: usize) -> usize {
        // SAFETY: a view of a section of our own.
        unsafe {
            let section = CreateFileMappingW(-1isize as _, std::ptr::null(), PAGE_READWRITE, 0, (pages * PAGE) as u32, std::ptr::null());
            crate::title_memory_section(section as usize, (pages * PAGE) as u64, true);
            let at = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, pages * PAGE).Value as usize;
            assert!(at != 0 && at.is_multiple_of(PAGE));
            title_memory_remapped(at, pages * PAGE);
            crate::title_memory_view(at, pages * PAGE, section as usize, 0);
            at
        }
    }

    fn written_at(at: usize, block: usize) {
        // SAFETY: the view's own memory; the guard's fault opens it.
        unsafe { ((at + block * PAGE + 8) as *mut u64).write_volatile(block as u64 + 1) };
    }

    /// The refreshes' ranges of view memory are guarded in one pass of the
    /// asking ahead: what the title wrote before is told written under the
    /// asking's number, the blocks are known by their bits after it, a write
    /// after it is told with a higher number, and the ranges that overlap
    /// are guarded once.
    fn guarded_ahead(port: bool) {
        IN_TEST.set(true);
        PORT_GUARD_IN_TEST.set(port);
        let at = view(6);
        let first = at / PAGE;
        // Guarded once, as a first refresh does.
        writes(at, at + 4 * PAGE, true).expect("a view");
        assert!(published(at, at + 4 * PAGE));
        // The title writes block 1: opened by a fault.
        written_at(at, 1);
        assert!(!published(at + PAGE, at + 2 * PAGE));
        let guards_before = COUNT[0].load(Relaxed);
        // Three refreshes' ranges, two of them overlapping.
        ask_ahead(&[(at, at + 2 * PAGE), (at + PAGE, at + 3 * PAGE), (at + 3 * PAGE, at + 4 * PAGE)]);
        // (The third, of a block known by its bits, is left out; the other two overlap.)
        assert_eq!(COUNT[0].load(Relaxed) - guards_before, 1, "ranges that overlap are guarded once");
        assert!(published(at, at + 4 * PAGE), "all made clean and known by their bits");
        let (ahead, notes) = asked(at, at + 3 * PAGE).expect("held by the asking ahead");
        let note = |block: usize| notes.iter().find(|n| n.0 == first + block).map(|n| n.1);
        assert_eq!(note(1), Some(ahead), "written before, told under the asking's number");
        assert!(note(2).is_none_or(|n| n < ahead), "block 2 was not written");
        // A write after the asking is told by the next one, as with the
        // kernel's askings ahead: this one answers from the journal.
        written_at(at, 2);
        let (same, notes) = writes(at + 2 * PAGE, at + 3 * PAGE, true).expect("a view");
        assert_eq!(same, ahead, "answered by the asking ahead");
        assert!(notes.iter().all(|n| n.1 <= ahead));
        assert!(!published(at + 2 * PAGE, at + 3 * PAGE));
        let (done, opened) = (COUNT[4].load(Relaxed), COUNT[5].load(Relaxed));
        ask_ahead_done();
        assert_eq!(COUNT[4].load(Relaxed) - done, 3);
        assert_eq!(COUNT[5].load(Relaxed) - opened, 1, "block 2 was opened since the batch");
        assert!(asked(at, at + 4 * PAGE).is_none(), "the asking stands no longer");
        let (next, notes) = writes(at + 2 * PAGE, at + 3 * PAGE, true).expect("a view");
        let after = notes.iter().find(|n| n.0 == first + 2).map(|n| n.1).expect("block 2 written");
        assert!(next > ahead && after > ahead, "told by the next asking: {after} after {ahead}");
        IN_TEST.set(false);
        PORT_GUARD_IN_TEST.set(false);
    }

    #[test]
    fn view_ranges_are_guarded_in_one_pass() {
        guarded_ahead(false);
    }

    #[test]
    fn view_ranges_are_guarded_in_one_pass_with_renderer_port_6() {
        guarded_ahead(true);
    }

    #[test]
    fn nothing_is_guarded_ahead_with_the_switch_off() {
        IN_TEST.set(false);
        let at = view(4);
        writes(at, at + 2 * PAGE, true).expect("a view");
        written_at(at, 0);
        let before = COUNT[0].load(Relaxed);
        ask_ahead(&[(at, at + PAGE), (at + PAGE, at + 2 * PAGE)]);
        assert_eq!(COUNT[0].load(Relaxed), before);
        assert!(asked(at, at + 2 * PAGE).is_none(), "left to writes, as before");
        ask_ahead_done();
    }
}
