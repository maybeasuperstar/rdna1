//! Package 0B.0 of `DESIGN-FASE3-0B-HOOKS`: instruments for the write watch
//! and the guards, in the release build, with no switch and no hook. They
//! answer what the Phase 3 design left open: how much of the askings, the
//! guards and the waits for [`super::GUARDS`] belongs to each kind of title
//! memory, and who holds the guards' lock while it is held alone.
//!
//! The kind of a range is told where it is met, not where its memory was
//! made: a copy of view memory (a section's 64 KiB views, which the guards
//! watch) is `Pool`; write-watched memory the kernel answers for is
//! `Private`, or `Wc` if the title asked for it write-combined; a copy whose
//! memory the card reads in place (renderer port #1) is `InPlace`, nothing
//! of it is tracked; memory neither watched nor guarded is `Whole`, copied
//! whole at every refresh. Counters are relaxed atomics, taken at the frame
//! line ([`line`]). Nothing here changes what the code does.

use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Pool = 0,
    Private = 1,
    Wc = 2,
    InPlace = 3,
    Whole = 4,
}

const NAMES: [&str; 5] = ["pool (guards)", "private watched", "write-combined", "in place", "whole copies"];

/// Counters of a class, by name below.
const REFRESHES: usize = 0;
const CHECKED: usize = 1;
const COPIED: usize = 2;
const REFRESH_NS: usize = 3;
const KNOWN: usize = 4;
const KNOWN_BYTES: usize = 5;
const MUST_ASK: usize = 6;
const ASKS: usize = 7;
const ASK_NS: usize = 8;
const ASK_PAGES: usize = 9;
const GUARDS: usize = 10;
const GUARD_NS: usize = 11;
const GUARD_BLOCKS: usize = 12;
const PUBLISHED: usize = 13;
const FAULTS: usize = 14;
const FAULT_WAIT_NS: usize = 15;
const FIELDS: usize = 16;

static COUNT: [[AtomicU64; FIELDS]; 5] = [const { [const { AtomicU64::new(0) }; FIELDS] }; 5];

fn add(class: Class, field: usize, n: u64) {
    COUNT[class as usize][field].fetch_add(n, Relaxed);
}

/// The kind of write-watched memory at `[at, at + len)`: write-combined if
/// the title asked for it so, else private.
pub(crate) fn watched_class(at: usize, len: usize) -> Class {
    if crate::wc::holds(at as u64, len as u64) { Class::Wc } else { Class::Private }
}

/// A refresh (`Shadow::update_free`) of `checked` bytes copied `copied`.
pub(crate) fn refreshed(class: Class, checked: usize, copied: usize, took: Duration) {
    add(class, REFRESHES, 1);
    add(class, CHECKED, checked as u64);
    add(class, COPIED, copied as u64);
    add(class, REFRESH_NS, took.as_nanos() as u64);
}

/// A refresh of `bytes` found to copy nothing without asking anything
/// (`Shadow::nothing_new`).
pub(crate) fn known(class: Class, bytes: usize) {
    add(class, KNOWN, 1);
    add(class, KNOWN_BYTES, bytes as u64);
}

/// `Shadow::nothing_new` could not tell: something would be asked.
pub(crate) fn must_ask(class: Class) {
    add(class, MUST_ASK, 1);
}

static REFUSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A kernel asking of `bytes` took `took` and found `pages` of 64 KiB
/// written; `failed`: the kernel refused it (view memory, or not watched).
pub(crate) fn kernel_ask(at: usize, bytes: usize, took: Duration, pages: usize, failed: bool) {
    if failed {
        REFUSED[0].fetch_add(1, Relaxed);
        REFUSED[1].fetch_add(took.as_nanos() as u64, Relaxed);
        return;
    }
    let class = watched_class(at, bytes);
    add(class, ASKS, 1);
    add(class, ASK_NS, took.as_nanos() as u64);
    add(class, ASK_PAGES, pages as u64);
}

/// A pass of the guards over a range of view memory (`watch::guard`) took
/// `took` and found `written` blocks written.
pub(crate) fn guard_pass(took: Duration, written: usize) {
    add(Class::Pool, GUARDS, 1);
    add(Class::Pool, GUARD_NS, took.as_nanos() as u64);
    add(Class::Pool, GUARD_BLOCKS, written as u64);
}

/// `n` blocks of view memory were made known by their bits.
pub(crate) fn published(n: usize) {
    add(Class::Pool, PUBLISHED, n as u64);
}

/// A write fault of the title's opened a guarded block, waiting `waited` for
/// the guards' lock.
pub(crate) fn fault(waited: Duration) {
    add(Class::Pool, FAULTS, 1);
    add(Class::Pool, FAULT_WAIT_NS, waited.as_nanos() as u64);
}

// ---- who holds the guards' lock alone ---------------------------------

thread_local! {
    /// Calls to the kernel (protections, queries) this thread made.
    static KERNEL_CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A call to the kernel made where the guards may be held alone.
pub(crate) fn kernel_call() {
    KERNEL_CALLS.with(|c| c.set(c.get().wrapping_add(1)));
}

const SITES: usize = 32;

/// By the line (of `watch.rs`) that took the lock alone: times taken, the
/// nanoseconds held and the longest, kernel calls made while held, the
/// nanoseconds waited and the longest wait.
pub(super) struct Site {
    line: AtomicU32,
    taken: AtomicU64,
    held_ns: AtomicU64,
    held_max: AtomicU64,
    kernel: AtomicU64,
    wait_ns: AtomicU64,
    wait_max: AtomicU64,
}

static OWNERS: [Site; SITES] = [const {
    Site {
        line: AtomicU32::new(0),
        taken: AtomicU64::new(0),
        held_ns: AtomicU64::new(0),
        held_max: AtomicU64::new(0),
        kernel: AtomicU64::new(0),
        wait_ns: AtomicU64::new(0),
        wait_max: AtomicU64::new(0),
    }
}; SITES];

/// The table's row of the line that takes the lock, found (or made) BEFORE
/// the lock is taken: a miss was a failed compare-and-swap per row, a
/// read-for-ownership of a shared cache line, and that was spent holding the
/// lock. Rows are only read here unless the line is new.
pub(super) fn site(line: u32) -> &'static Site {
    for owner in &OWNERS {
        let l = owner.line.load(Relaxed);
        if l == line {
            return owner;
        }
        if l == 0 {
            match owner.line.compare_exchange(0, line, Relaxed, Relaxed) {
                Ok(_) => return owner,
                Err(l) if l == line => return owner,
                Err(_) => {}
            }
        }
    }
    &OWNERS[SITES - 1]
}

/// The guards' lock held alone, timed: how long, by whom (the line that took
/// it), and how many kernel calls it made meanwhile.
///
/// What it costs is kept out of the time the lock is held, as the lock is
/// what it measures: while held it reads the clock once on each end and the
/// thread's own count of kernel calls (no shared memory is written); the
/// lock is let go BEFORE the totals are added to the table's row, and the
/// row was found before the lock was taken ([`site`]).
pub(super) struct Owned {
    guard: ManuallyDrop<std::sync::RwLockWriteGuard<'static, super::Guards>>,
    site: &'static Site,
    since: Instant,
    calls: u32,
    waited: Duration,
}

impl Owned {
    /// `guard` was taken (`site`: the row of the line that took it, from
    /// [`site`]) after waiting `waited` (zero: at once).
    pub(super) fn new(guard: std::sync::RwLockWriteGuard<'static, super::Guards>, site: &'static Site, waited: Duration) -> Owned {
        Owned { guard: ManuallyDrop::new(guard), site, since: Instant::now(), calls: KERNEL_CALLS.with(|c| c.get()), waited }
    }
}

impl Deref for Owned {
    type Target = super::Guards;
    fn deref(&self) -> &super::Guards {
        &self.guard
    }
}

impl DerefMut for Owned {
    fn deref_mut(&mut self) -> &mut super::Guards {
        &mut self.guard
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // The two reads that need the lock held: when it ends, and the calls
        // made up to then.
        let ns = self.since.elapsed().as_nanos() as u64;
        let calls = KERNEL_CALLS.with(|c| c.get()).wrapping_sub(self.calls);
        // SAFETY: dropped here once, never used after (`guard` is not read
        // again, and `Owned` has no other drop of it).
        unsafe { ManuallyDrop::drop(&mut self.guard) };
        // Lock let go: now the table's row.
        let site = self.site;
        if !self.waited.is_zero() {
            let w = self.waited.as_nanos() as u64;
            site.wait_ns.fetch_add(w, Relaxed);
            site.wait_max.fetch_max(w, Relaxed);
        }
        site.taken.fetch_add(1, Relaxed);
        site.held_ns.fetch_add(ns, Relaxed);
        site.held_max.fetch_max(ns, Relaxed);
        site.kernel.fetch_add(u64::from(calls), Relaxed);
    }
}

/// `VICTORY_GUARD_SPIN` (microseconds; or, with `VICTORY_AB` naming it, 50
/// while on): how long the guards' lock taken alone is tried again before the
/// thread sleeps for it. 0 (the default): not at all.
pub(crate) fn spin() -> Duration {
    static BIT: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    static US: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let asked = *US.get_or_init(|| std::env::var("VICTORY_GUARD_SPIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    #[cfg(any(feature = "diagnostics", feature = "ab"))]
    if let Some(bit) = *BIT.get_or_init(|| crate::ab::bit("VICTORY_GUARD_SPIN")) {
        return if crate::ab::on(bit) { Duration::from_micros(if asked == 0 { 50 } else { asked }) } else { Duration::ZERO };
    }
    #[cfg(not(any(feature = "diagnostics", feature = "ab")))]
    let _ = &BIT;
    Duration::from_micros(asked.min(1000))
}

/// Spins of the guards' lock: took it while spinning, went to sleep for it
/// after spinning, the nanoseconds spun.
static SPINS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Takes the lock alone by trying again for `spin`; `None` when it has to be
/// waited for.
pub(super) fn spun(lock: &'static std::sync::RwLock<super::Guards>, spin: Duration) -> Option<std::sync::RwLockWriteGuard<'static, super::Guards>> {
    let began = Instant::now();
    loop {
        if let Ok(g) = lock.try_write() {
            SPINS[0].fetch_add(1, Relaxed);
            SPINS[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
            return Some(g);
        }
        if began.elapsed() >= spin {
            SPINS[1].fetch_add(1, Relaxed);
            SPINS[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
            return None;
        }
        std::hint::spin_loop();
    }
}

// ---- the line ----------------------------------------------------------

/// With the frame line, per frame since the last: the counters by kind of
/// memory, and who held the guards' lock alone.
pub(crate) fn line(frames: f64) {
    let frames = frames.max(1e-9);
    let take = |class: usize, field: usize| COUNT[class][field].swap(0, Relaxed) as f64;
    let mut kinds = Vec::new();
    for (class, name) in NAMES.iter().enumerate() {
        let n: Vec<f64> = (0..FIELDS).map(|f| take(class, f)).collect();
        if n.iter().all(|&v| v == 0.0) {
            continue;
        }
        kinds.push(format!(
            "{name}: {:.0} refreshes ({:.2} ms of all threads, {:.1} MB checked, {:.2} MB copied), {:.0} known to copy nothing ({:.1} MB) and {:.0} left to ask; \
             {:.1} kernel askings ({:.2} ms, {:.1} pages of 64 KiB found written); {:.1} guard passes ({:.2} ms, {:.1} blocks found written, {:.1} made known by their bits); \
             {:.1} write faults ({:.2} ms waiting for the lock)",
            n[REFRESHES] / frames,
            n[REFRESH_NS] / 1e6 / frames,
            n[CHECKED] / 1e6 / frames,
            n[COPIED] / 1e6 / frames,
            n[KNOWN] / frames,
            n[KNOWN_BYTES] / 1e6 / frames,
            n[MUST_ASK] / frames,
            n[ASKS] / frames,
            n[ASK_NS] / 1e6 / frames,
            n[ASK_PAGES] / frames,
            n[GUARDS] / frames,
            n[GUARD_NS] / 1e6 / frames,
            n[GUARD_BLOCKS] / frames,
            n[PUBLISHED] / frames,
            n[FAULTS] / frames,
            n[FAULT_WAIT_NS] / 1e6 / frames,
        ));
    }
    let refused = [0, 1].map(|i| REFUSED[i].swap(0, Relaxed) as f64);
    let spins = [0, 1, 2].map(|i| SPINS[i].swap(0, Relaxed) as f64);
    let mut owners: Vec<(u32, [f64; 6])> = Vec::new();
    for owner in &OWNERS {
        let line = owner.line.load(Relaxed);
        let taken = owner.taken.swap(0, Relaxed) as f64;
        let held = owner.held_ns.swap(0, Relaxed) as f64;
        let max = owner.held_max.swap(0, Relaxed) as f64;
        let kernel = owner.kernel.swap(0, Relaxed) as f64;
        let wait = owner.wait_ns.swap(0, Relaxed) as f64;
        let wait_max = owner.wait_max.swap(0, Relaxed) as f64;
        if line != 0 && taken > 0.0 {
            owners.push((line, [taken, held, max, kernel, wait, wait_max]));
        }
    }
    if kinds.is_empty() && owners.is_empty() && refused[0] == 0.0 {
        return;
    }
    owners.sort_by(|a, b| b.1[1].total_cmp(&a.1[1]));
    let held: f64 = owners.iter().map(|o| o.1[1]).sum();
    let who: Vec<String> = owners
        .iter()
        .take(6)
        .map(|(line, o)| {
            format!(
                "watch.rs:{line} {:.1}x {:.2} ms held (mean {:.0} us, longest {:.0} us), {:.1} kernel calls under it, waited {:.2} ms (longest {:.0} us)",
                o[0] / frames,
                o[1] / 1e6 / frames,
                o[1] / 1e3 / o[0].max(1.0),
                o[2] / 1e3,
                o[3] / frames,
                o[4] / 1e6 / frames,
                o[5] / 1e3,
            )
        })
        .collect();
    tracing::info!(
        "title memory by kind, per frame (0B.0; refreshes counted in the threads that make them): {}. Kernel askings refused {:.1} ({:.2} ms). \
         The guards' lock held alone {:.2} ms of all threads: {}. Spin for it (VICTORY_GUARD_SPIN): {:.1} took it, {:.1} slept after, {:.2} ms spun",
        kinds.join("; "),
        refused[0] / frames,
        refused[1] / 1e6 / frames,
        held / 1e6 / frames,
        who.join("; "),
        spins[0] / frames,
        spins[1] / frames,
        spins[2] / 1e6 / frames,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lock taken alone is timed under the line that took it, with the
    /// kernel calls made while it was held.
    #[test]
    fn the_guards_lock_is_timed_by_the_line_that_took_it() {
        let at = line!() + 2;
        {
            let _g = super::super::guards();
            kernel_call();
            kernel_call();
        }
        let owner = OWNERS.iter().find(|o| o.line.load(Relaxed) == at).expect("noted under its line");
        assert!(owner.taken.load(Relaxed) >= 1);
        assert!(owner.kernel.load(Relaxed) >= 2);
    }

    /// A lock that stays taken is tried again for the time given, and
    /// then left to be waited for.
    #[test]
    fn spinning_gives_up_after_its_time() {
        let g = super::super::GUARDS.write().unwrap_or_else(|e| e.into_inner());
        let began = Instant::now();
        assert!(spun(&super::super::GUARDS, Duration::from_micros(300)).is_none());
        assert!(began.elapsed() >= Duration::from_micros(300));
        drop(g);
        assert!(spun(&super::super::GUARDS, Duration::from_micros(300)).is_some());
    }

    #[test]
    fn spin_is_off_unless_asked() {
        assert!(spin().is_zero() || std::env::var_os("VICTORY_GUARD_SPIN").is_some());
    }
}
