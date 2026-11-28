//! Tracks DXGI local (VRAM) and non-local (shared system RAM) memory pressure
//! so the sweep, window eviction, and scratch pools tighten before `0x8007000E`.

use std::sync::atomic::{AtomicBool, Ordering};

const THRESHOLD_PCT: u64 = 80;

static PRESSURED: AtomicBool = AtomicBool::new(false);
static VRAM_PRESSURED: AtomicBool = AtomicBool::new(false);

/// Returns `true` when DXGI non-local usage reaches [`THRESHOLD_PCT`]% of
/// the shared budget in `[own_budget, own_used, shared_budget, shared_used]`.
pub(super) fn from_video(video: Option<[u64; 4]>) -> bool {
    let Some([_, _, shared_budget, shared_used]) = video else {
        return false;
    };
    shared_budget > 0 && shared_used.saturating_mul(100) >= shared_budget.saturating_mul(THRESHOLD_PCT)
}

/// Returns `true` when DXGI local (card VRAM) usage reaches or exceeds its
/// budget (risk of WDDM demotion into shared memory).
pub(super) fn vram_from_video(video: Option<[u64; 4]>) -> bool {
    let Some([own_budget, own_used, _, _]) = video else {
        return false;
    };
    own_budget > 0 && own_used >= own_budget
}

pub(super) fn update(video: Option<[u64; 4]>) -> bool {
    let high = from_video(video);
    let vram_high = vram_from_video(video);
    PRESSURED.store(high, Ordering::Relaxed);
    VRAM_PRESSURED.store(vram_high, Ordering::Relaxed);
    high
}

pub(crate) fn active() -> bool {
    PRESSURED.load(Ordering::Relaxed)
}

pub(crate) fn vram_active() -> bool {
    VRAM_PRESSURED.load(Ordering::Relaxed)
}

pub(super) fn effective_bury_lag(env_override: Option<u64>, limited_ram: bool, shared_high: bool) -> u64 {
    if let Some(lag) = env_override {
        return lag;
    }
    if limited_ram || shared_high { 16 } else { 64 }
}

pub(super) fn scratch_spare_limit(
    keep_freed: bool,
    limited_ram: bool,
    shared_high: bool,
    spare_kept: u64,
    spare_most: u64,
) -> u64 {
    if shared_high {
        (32 << 20).min(spare_most)
    } else if keep_freed && !limited_ram {
        spare_kept
    } else {
        spare_most
    }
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
    fn vram_pressure_triggers_at_or_above_budget() {
        assert!(!vram_from_video(None));
        assert!(!vram_from_video(Some([0, 100, 1000, 0])));
        assert!(!vram_from_video(Some([4758, 4757, 7474, 5000])));
        assert!(vram_from_video(Some([4758, 4758, 7474, 5000])));
        assert!(vram_from_video(Some([4758, 5008, 7474, 7730])));
    }

    #[test]
    fn update_sets_and_clears_both_pressure_states() {
        assert!(update(Some([4758, 5008, 1000, 850])));
        assert!(active());
        assert!(vram_active());
        assert!(!update(Some([4758, 4200, 1000, 500])));
        assert!(!active());
        assert!(!vram_active());
    }

    #[test]
    fn bury_lag_and_scratch_spare_tighten_under_shared_pressure() {
        assert_eq!(effective_bury_lag(None, false, false), 64);
        assert_eq!(effective_bury_lag(None, true, false), 16);
        assert_eq!(effective_bury_lag(None, false, true), 16);
        assert_eq!(effective_bury_lag(Some(32), false, true), 32);

        const SPARE_KEPT: u64 = 1 << 30;
        const SPARE_MOST: u64 = 128 << 20;
        assert_eq!(scratch_spare_limit(true, false, false, SPARE_KEPT, SPARE_MOST), SPARE_KEPT);
        assert_eq!(scratch_spare_limit(true, true, false, SPARE_KEPT, SPARE_MOST), SPARE_MOST);
        assert_eq!(scratch_spare_limit(false, false, false, SPARE_KEPT, SPARE_MOST), SPARE_MOST);
        assert_eq!(scratch_spare_limit(true, false, true, SPARE_KEPT, SPARE_MOST), 32 << 20);
        assert_eq!(scratch_spare_limit(true, false, true, SPARE_KEPT, 16 << 20), 16 << 20);
    }
}
