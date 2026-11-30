//! Tracks DXGI local (VRAM) and non-local (shared system RAM) memory pressure
//! so the sweep, window eviction, and scratch pools tighten before `0x8007000E`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const THRESHOLD_PCT: u64 = 80;
const CRITICAL_PCT: u64 = 90;
/// Card memory (DXGI local) use, in percent of its budget, from which the
/// mesh fallback's idle chunks go back and objects let go are dropped sooner
/// (room for the buffers copied into the card, before the budget is full).
const VRAM_HIGH_PCT: u64 = 90;
const LOG_INTERVAL_MS: u64 = 10_000;

static PRESSURED: AtomicBool = AtomicBool::new(false);
static CRITICAL: AtomicBool = AtomicBool::new(false);
static VRAM_PRESSURED: AtomicBool = AtomicBool::new(false);
static VRAM_HIGH: AtomicBool = AtomicBool::new(false);
static LAST_LOG_MS: AtomicU64 = AtomicU64::new(0);

/// Returns `true` when DXGI non-local usage reaches [`THRESHOLD_PCT`]% of
/// the shared budget in `[own_budget, own_used, shared_budget, shared_used]`.
pub(super) fn from_video(video: Option<[u64; 4]>) -> bool {
    let Some([_, _, shared_budget, shared_used]) = video else {
        return false;
    };
    shared_budget > 0 && shared_used.saturating_mul(100) >= shared_budget.saturating_mul(THRESHOLD_PCT)
}

/// Returns `true` when DXGI non-local usage reaches [`CRITICAL_PCT`]% of
/// the shared budget in `[own_budget, own_used, shared_budget, shared_used]`.
pub(super) fn critical_from_video(video: Option<[u64; 4]>) -> bool {
    let Some([_, _, shared_budget, shared_used]) = video else {
        return false;
    };
    shared_budget > 0 && shared_used.saturating_mul(100) >= shared_budget.saturating_mul(CRITICAL_PCT)
}

/// Returns `true` when DXGI local (card VRAM) usage reaches or exceeds its
/// budget (risk of WDDM demotion into shared memory).
pub(super) fn vram_from_video(video: Option<[u64; 4]>) -> bool {
    let Some([own_budget, own_used, _, _]) = video else {
        return false;
    };
    own_budget > 0 && own_used >= own_budget
}

/// Returns `true` when DXGI local (card VRAM) usage reaches
/// [`VRAM_HIGH_PCT`]% of its budget.
pub(super) fn vram_high_from_video(video: Option<[u64; 4]>) -> bool {
    let Some([own_budget, own_used, _, _]) = video else {
        return false;
    };
    own_budget > 0 && own_used.saturating_mul(100) >= own_budget.saturating_mul(VRAM_HIGH_PCT)
}

pub(super) fn update(video: Option<[u64; 4]>) -> bool {
    let high = from_video(video);
    let crit = critical_from_video(video);
    let vram_high = vram_from_video(video);
    PRESSURED.store(high, Ordering::Relaxed);
    CRITICAL.store(crit, Ordering::Relaxed);
    VRAM_PRESSURED.store(vram_high, Ordering::Relaxed);
    VRAM_HIGH.store(vram_high_from_video(video), Ordering::Relaxed);
    high
}

/// Card memory is at [`VRAM_HIGH_PCT`]% of its budget or more.
pub(crate) fn vram_high() -> bool {
    VRAM_HIGH.load(Ordering::Relaxed)
}

pub(crate) fn active() -> bool {
    PRESSURED.load(Ordering::Relaxed)
}

pub(crate) fn critical() -> bool {
    CRITICAL.load(Ordering::Relaxed)
}

pub(crate) fn vram_active() -> bool {
    VRAM_PRESSURED.load(Ordering::Relaxed)
}

fn idle_limits(ram_idle_ms: u64, shared_high: bool, shared_critical: bool) -> (u64, u64) {
    if shared_critical {
        (ram_idle_ms.min(500), 1)
    } else if shared_high {
        (ram_idle_ms.min(1_000), 2)
    } else {
        (ram_idle_ms, 4)
    }
}

/// Returns `(idle_ms, idle_frames)` limits for texture staging eviction under shared pressure.
pub(crate) fn staging_idle_limits(ram_idle_ms: u64, shared_high: bool, shared_critical: bool) -> (u64, u64) {
    idle_limits(ram_idle_ms, shared_high, shared_critical)
}

/// Returns `(idle_ms, idle_frames)` limits for loose shadow window eviction under shared pressure.
pub(crate) fn window_idle_limits(ram_idle_ms: u64, shared_high: bool, shared_critical: bool) -> (u64, u64) {
    idle_limits(ram_idle_ms, shared_high, shared_critical)
}

fn should_log(now_ms: u64, last_ms: u64, shared_high: bool) -> bool {
    shared_high && (last_ms == 0 || now_ms.saturating_sub(last_ms) >= LOG_INTERVAL_MS)
}

/// Logs a throttled per-pool shared memory breakdown in both release and diagnostics builds.
pub(super) fn maybe_log(now_ms: u64, video: Option<[u64; 4]>) {
    let Some([own_budget, own_used, shared_budget, shared_used]) = video else {
        return;
    };
    let shared_high = from_video(video);
    let last = LAST_LOG_MS.load(Ordering::Relaxed);
    if !should_log(now_ms, last, shared_high) {
        return;
    }
    if LAST_LOG_MS
        .compare_exchange(last, now_ms.max(1), Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let shadow = crate::shadow::memory();
    let staging = crate::texture::memory();
    let mesh = crate::mesh_scratch::chunk_bytes();
    tracing::info!(
        vram_mib = own_used >> 20,
        vram_budget_mib = own_budget >> 20,
        shared_mib = shared_used >> 20,
        shared_budget_mib = shared_budget >> 20,
        critical = critical(),
        shadow_live = shadow[0],
        shadow_mib = shadow[1] >> 20,
        loose_windows = shadow[2],
        loose_mib = shadow[3] >> 20,
        snap_mib = shadow[5] >> 20,
        staging_live = staging[0],
        staging_mib = staging[1] >> 20,
        staging_kept = staging[2],
        scratch_mib = super::ALIVE[2].load(Ordering::Relaxed) >> 20,
        spare_mib = super::ALIVE[4].load(Ordering::Relaxed) >> 20,
        other_upload_mib = super::ALIVE[7].load(Ordering::Relaxed) >> 20,
        send_spare_mib = super::send::spare_bytes() >> 20,
        mesh_mib = mesh.total >> 20,
        mesh_live_mib = mesh.live >> 20,
        mesh_free_mib = mesh.free >> 20,
        mesh_retiring_mib = mesh.retiring >> 20,
        retired = super::retired_pending(),
        "shared memory pressure"
    );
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
    fn critical_threshold_triggers_at_90_percent() {
        assert!(!critical_from_video(None));
        assert!(!critical_from_video(Some([100, 90, 0, 100])));
        assert!(!critical_from_video(Some([100, 90, 1000, 899])));
        assert!(critical_from_video(Some([100, 90, 1000, 900])));
        assert!(critical_from_video(Some([4758, 4737, 7474, 7730])));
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
    fn vram_high_triggers_at_90_percent_of_the_budget() {
        assert!(!vram_high_from_video(None));
        assert!(!vram_high_from_video(Some([0, 100, 1000, 0])));
        assert!(!vram_high_from_video(Some([1000, 899, 7474, 0])));
        assert!(vram_high_from_video(Some([1000, 900, 7474, 0])));
        assert!(vram_high_from_video(Some([4758, 5008, 7474, 0])));
        // Below the budget (no demotion yet) but already high.
        assert!(vram_high_from_video(Some([4758, 4300, 7474, 0])) && !vram_from_video(Some([4758, 4300, 7474, 0])));
    }

    #[test]
    fn update_sets_and_clears_both_pressure_states() {
        assert!(update(Some([4758, 5008, 1000, 850])));
        assert!(active());
        assert!(!critical());
        assert!(vram_active());
        assert!(vram_high());
        assert!(update(Some([4758, 5008, 1000, 920])));
        assert!(active());
        assert!(critical());
        assert!(!update(Some([4758, 4200, 1000, 500])));
        assert!(!active());
        assert!(!critical());
        assert!(!vram_active());
        assert!(!vram_high());
    }

    #[test]
    fn idle_limits_tighten_at_80_and_90_percent() {
        assert_eq!(staging_idle_limits(10_000, false, false), (10_000, 4));
        assert_eq!(window_idle_limits(10_000, false, false), (10_000, 4));
        assert_eq!(staging_idle_limits(10_000, true, false), (1_000, 2));
        assert_eq!(window_idle_limits(10_000, true, false), (1_000, 2));
        assert_eq!(staging_idle_limits(10_000, true, true), (500, 1));
        assert_eq!(window_idle_limits(10_000, true, true), (500, 1));
        assert_eq!(staging_idle_limits(250, true, true), (250, 1));
        assert_eq!(window_idle_limits(250, true, false), (250, 2));
    }

    #[test]
    fn should_log_throttles_to_interval_and_requires_pressure() {
        assert!(!should_log(20_000, 0, false));
        assert!(!should_log(20_000, 5_000, false));
        assert!(should_log(1_000, 0, true));
        assert!(!should_log(10_999, 1_000, true));
        assert!(should_log(11_000, 1_000, true));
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
