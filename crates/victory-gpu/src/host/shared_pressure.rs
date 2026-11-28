//! Tracks DXGI non-local (shared system RAM) memory pressure so the sweep
//! and window eviction react before shared allocations fail with `0x8007000E`.

use std::sync::atomic::{AtomicBool, Ordering};

const THRESHOLD_PCT: u64 = 80;

static PRESSURED: AtomicBool = AtomicBool::new(false);

/// Returns `true` when DXGI non-local usage reaches [`THRESHOLD_PCT`]% of
/// the shared budget in `[own_budget, own_used, shared_budget, shared_used]`.
pub(super) fn from_video(video: Option<[u64; 4]>) -> bool {
    let Some([_, _, shared_budget, shared_used]) = video else {
        return false;
    };
    shared_budget > 0 && shared_used.saturating_mul(100) >= shared_budget.saturating_mul(THRESHOLD_PCT)
}

pub(super) fn update(video: Option<[u64; 4]>) -> bool {
    let high = from_video(video);
    PRESSURED.store(high, Ordering::Relaxed);
    high
}

pub(crate) fn active() -> bool {
    PRESSURED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_pressure_threshold_matches_80_percent_of_shared_budget() {
        assert!(!from_video(None));
        assert!(!from_video(Some([100, 90, 0, 100])));
        assert!(!from_video(Some([100, 95, 1000, 799])));
        assert!(from_video(Some([100, 50, 1000, 800])));
        assert!(from_video(Some([100, 50, 7474, 7712])));
    }

    #[test]
    fn update_sets_and_clears_active_state() {
        assert!(update(Some([0, 0, 1000, 850])));
        assert!(active());
        assert!(!update(Some([0, 0, 1000, 500])));
        assert!(!active());
    }
}
