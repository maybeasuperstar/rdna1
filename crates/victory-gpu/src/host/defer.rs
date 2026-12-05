//! Phase 3 switches (both off by default; each can be named in `VICTORY_AB`
//! to be flipped by phase in one run, `crate::ab`, or set by its own variable).
//!
//! * `VICTORY_SWEEP_NO_SETTLE=1`: with the present sent ahead
//!   ([`super::late_free_present`]) the sweep no longer makes a moment with
//!   nothing in the air every 1.5 s (a `settle` of every flight, after which
//!   the card waits for the submissions that follow). What the sweep lets go
//!   of is named by no list that is not yet reset (reference counts) or is
//!   dropped through `retire`, which keeps it until the submissions running
//!   have finished ("freed at once unless a submission is running after
//!   all"), so it does not need the air empty; only the diagnostic
//!   `upcheck::at_rest` does, and it is not run on this path.
//! * `VICTORY_WAIT_DEFER=1`: the wait for fewer than `VICTORY_LATE_WAIT_LISTS`
//!   lists in the air, which a submission sent ahead makes after sending
//!   (holding the submission lock, on the thread the title submits from, so
//!   that its next submission is not prepared meanwhile), is made by the next
//!   submission instead: after it has been prepared and before it is sent.
//!   The bound is the same, because the next submission is not sent before
//!   fewer than the limit are in the air; what changes is that its
//!   preparation (and the title's own work between the two calls) runs while
//!   the card works through the flights, not after.
//!
//! The order of `ExecuteCommandLists` and of the fence values is unchanged:
//! both are made, with the flight's entry in the line, under one hold of the
//! submission lock, and the deferred wait is inside the next hold, before
//! that submission takes its number. It waits on the line's condition only
//! (`relay_wait`), which the relay thread signals and which takes no lock
//! above it: `relay_worker` still never takes `Host::submitted`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Whether `name` is on: as `VICTORY_AB` says in the phase under way if it
/// names it, else by its own variable (`1`).
fn switch(name: &'static str, slot: &'static OnceLock<(Option<u32>, bool)>) -> bool {
    let (bit, set) = slot.get_or_init(|| {
        #[cfg(any(feature = "diagnostics", feature = "ab"))]
        let bit = crate::ab::bit(name);
        #[cfg(not(any(feature = "diagnostics", feature = "ab")))]
        let bit = None;
        (bit, std::env::var_os(name).is_some_and(|v| v == "1"))
    });
    #[cfg(any(feature = "diagnostics", feature = "ab"))]
    if let Some(bit) = bit {
        return crate::ab::on(*bit);
    }
    let _ = bit;
    *set
}

/// `VICTORY_SWEEP_NO_SETTLE`.
pub(super) fn sweep_without_settle() -> bool {
    static SLOT: OnceLock<(Option<u32>, bool)> = OnceLock::new();
    switch("VICTORY_SWEEP_NO_SETTLE", &SLOT)
}

/// `VICTORY_WAIT_DEFER`.
pub(super) fn wait_deferred() -> bool {
    static SLOT: OnceLock<(Option<u32>, bool)> = OnceLock::new();
    switch("VICTORY_WAIT_DEFER", &SLOT)
}

/// A submission sent ahead reached the limit of lists in the air and left
/// the wait to the next one.
static OWED: AtomicBool = AtomicBool::new(false);

/// Since the last line (`take_counts`): waits left to the next submission,
/// those it made, the microseconds they took, and sweeps made without a
/// settle. With the switches off all stay 0.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The wait is left to the next submission.
pub(super) fn owe() {
    COUNTS[0].fetch_add(1, Ordering::Relaxed);
    OWED.store(true, Ordering::Release);
}

/// The next submission made the wait it was left, and it took `took`.
pub(super) fn made(took: std::time::Duration) {
    COUNTS[1].fetch_add(1, Ordering::Relaxed);
    COUNTS[2].fetch_add(took.as_micros() as u64, Ordering::Relaxed);
}

/// A sweep was made with the flights in the air.
pub(super) fn swept() {
    COUNTS[3].fetch_add(1, Ordering::Relaxed);
}

/// `[owed, made, microseconds waited, sweeps without a settle]` since the
/// last call, and whether either switch is asked for (by its variable or by
/// `VICTORY_AB`), so that a line with zeros says the path did not run.
pub(super) fn take_counts() -> ([u64; 4], bool) {
    let counts = [0, 1, 2, 3].map(|i| COUNTS[i].swap(0, Ordering::Relaxed));
    let asked = ["VICTORY_WAIT_DEFER", "VICTORY_SWEEP_NO_SETTLE"].iter().any(|name| {
        std::env::var_os(name).is_some_and(|v| v == "1") || std::env::var("VICTORY_AB").is_ok_and(|v| v.contains(name))
    });
    (counts, asked)
}

/// Whether a wait is owed (and no longer: it is made now, or not needed).
pub(super) fn take() -> bool {
    OWED.swap(false, Ordering::AcqRel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_is_owed_once_and_taken_once() {
        // (Process-wide state: nothing else in the tests owes it.)
        assert!(!take());
        owe();
        owe();
        assert!(take());
        assert!(!take());
    }
}
