//! Offline-costless Fase 1 instrumentation for Async Compute `S4 2d`
//! (`VICTORY_ASYNC_PROBE=1`, off by default):
//!
//! 1. Measures continuous runs of `MeshBatch`es closed back-to-back because of
//!    `IndirectFull` (the gross chunk units available for `R=2` ping-pong).
//! 2. Observes what resources each batched `MeshCS` compute pass binds via
//!    [`crate::draw::readable`], separating compute-queue-clean passes (buffers
//!    and static textures) from passes that touch RT/DS/UAV/depth-twin textures.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

const TEX_STATIC: u8 = 1 << 0;
const TEX_RT_DS_UAV: u8 = 1 << 1;
const TEX_UAV: u8 = 1 << 2;
const TEX_TWIN: u8 = 1 << 3;
const BUF: u8 = 1 << 4;
const ACTIVE: u8 = 1 << 7;

thread_local! {
    static PASS_FLAGS: Cell<u8> = const { Cell::new(0) };
}

static RUNS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static MAX_RUN: AtomicU64 = AtomicU64::new(0);
static BATCHES_TOTAL: AtomicU64 = AtomicU64::new(0);
static BATCHES_GE2: AtomicU64 = AtomicU64::new(0);
static BATCHES_GE4: AtomicU64 = AtomicU64::new(0);
static PASSES_TOTAL: AtomicU64 = AtomicU64::new(0);
static PASSES_GE2: AtomicU64 = AtomicU64::new(0);
static PASSES_GE4: AtomicU64 = AtomicU64::new(0);

static CS_PASSES: AtomicU64 = AtomicU64::new(0);
static CS_PURE_BUF: AtomicU64 = AtomicU64::new(0);
static CS_STATIC_TEX: AtomicU64 = AtomicU64::new(0);
static CS_RT_DS_TEX: AtomicU64 = AtomicU64::new(0);
static CS_TEX_UAV: AtomicU64 = AtomicU64::new(0);
static CS_TEX_TWIN: AtomicU64 = AtomicU64::new(0);
static CS_MEM: AtomicU64 = AtomicU64::new(0);
static CS_ROOT_UAV: AtomicU64 = AtomicU64::new(0);

/// `VICTORY_ASYNC_PROBE=1` (opt-in, off by default): logs `MeshBatch` run
/// lengths and `MeshCS` compute resource hazards every 10 s without changing
/// GPU/CPU execution behaviour.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_ASYNC_PROBE").is_some_and(|v| v != "0");
        if on {
            tracing::info!("async mesh probe on (VICTORY_ASYNC_PROBE=1)");
        }
        on
    })
}

/// Starts observing resource bindings for one batched `MeshCS` pass.
pub(crate) fn begin_cs_pass() {
    if on() {
        PASS_FLAGS.with(|f| f.set(ACTIVE));
    }
}

/// Records a buffer read/write observed inside an active `MeshCS` pass.
pub(crate) fn note_readable_buf() {
    PASS_FLAGS.with(|f| {
        let v = f.get();
        if v & ACTIVE != 0 {
            f.set(v | BUF);
        }
    });
}

/// Records a sampled texture SRV observed inside an active `MeshCS` pass.
pub(crate) fn note_readable_tex_srv(rt_ds_uav: bool, twin_or_tested: bool) {
    PASS_FLAGS.with(|f| {
        let v = f.get();
        if v & ACTIVE != 0 {
            let mut add = if rt_ds_uav { TEX_RT_DS_UAV } else { TEX_STATIC };
            if twin_or_tested {
                add |= TEX_TWIN;
            }
            f.set(v | add);
        }
    });
}

/// Records a texture UAV observed inside an active `MeshCS` pass.
pub(crate) fn note_readable_tex_uav() {
    PASS_FLAGS.with(|f| {
        let v = f.get();
        if v & ACTIVE != 0 {
            f.set(v | TEX_UAV);
        }
    });
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CsClass {
    pure_buf: bool,
    static_tex_only: bool,
    rt_ds_tex: bool,
    tex_uav: bool,
    tex_twin: bool,
}

fn classify_cs_pass(flags: u8) -> CsClass {
    let any_tex = flags & (TEX_STATIC | TEX_RT_DS_UAV | TEX_UAV | TEX_TWIN) != 0;
    let hazard_tex = flags & (TEX_RT_DS_UAV | TEX_UAV | TEX_TWIN) != 0;
    CsClass {
        pure_buf: !any_tex,
        static_tex_only: (flags & TEX_STATIC != 0) && !hazard_tex,
        rt_ds_tex: flags & TEX_RT_DS_UAV != 0,
        tex_uav: flags & TEX_UAV != 0,
        tex_twin: flags & TEX_TWIN != 0,
    }
}

/// Finishes observing one batched `MeshCS` pass and tallies its resource class.
pub(crate) fn end_cs_pass(uses_memory: bool, has_root_uav: bool) {
    if !on() {
        return;
    }
    let flags = PASS_FLAGS.with(|f| f.replace(0));
    let cls = classify_cs_pass(flags);
    CS_PASSES.fetch_add(1, Ordering::Relaxed);
    if cls.pure_buf {
        CS_PURE_BUF.fetch_add(1, Ordering::Relaxed);
    }
    if cls.static_tex_only {
        CS_STATIC_TEX.fetch_add(1, Ordering::Relaxed);
    }
    if cls.rt_ds_tex {
        CS_RT_DS_TEX.fetch_add(1, Ordering::Relaxed);
    }
    if cls.tex_uav {
        CS_TEX_UAV.fetch_add(1, Ordering::Relaxed);
    }
    if cls.tex_twin {
        CS_TEX_TWIN.fetch_add(1, Ordering::Relaxed);
    }
    if uses_memory {
        CS_MEM.fetch_add(1, Ordering::Relaxed);
    }
    if has_root_uav {
        CS_ROOT_UAV.fetch_add(1, Ordering::Relaxed);
    }
}

fn run_bucket(batches: u32) -> usize {
    match batches {
        0 | 1 => 0,
        2 | 3 => 1,
        4..=7 => 2,
        _ => 3,
    }
}

/// Records one finished continuous run of `MeshBatch`es (`batches >= 1`).
pub(crate) fn note_run(batches: u32, passes: u32) {
    if !on() || batches == 0 {
        return;
    }
    RUNS[run_bucket(batches)].fetch_add(1, Ordering::Relaxed);
    BATCHES_TOTAL.fetch_add(u64::from(batches), Ordering::Relaxed);
    PASSES_TOTAL.fetch_add(u64::from(passes), Ordering::Relaxed);
    if batches >= 2 {
        BATCHES_GE2.fetch_add(u64::from(batches), Ordering::Relaxed);
        PASSES_GE2.fetch_add(u64::from(passes), Ordering::Relaxed);
    }
    if batches >= 4 {
        BATCHES_GE4.fetch_add(u64::from(batches), Ordering::Relaxed);
        PASSES_GE4.fetch_add(u64::from(passes), Ordering::Relaxed);
    }
    MAX_RUN.fetch_max(u64::from(batches), Ordering::Relaxed);
}

/// Emits the 10 s telemetry line when `VICTORY_ASYNC_PROBE=1` and any mesh
/// batch activity occurred since the previous report.
pub(crate) fn report() {
    if !on() {
        return;
    }
    let runs_1 = RUNS[0].swap(0, Ordering::Relaxed);
    let runs_2_3 = RUNS[1].swap(0, Ordering::Relaxed);
    let runs_4_7 = RUNS[2].swap(0, Ordering::Relaxed);
    let runs_8p = RUNS[3].swap(0, Ordering::Relaxed);
    let max_run = MAX_RUN.swap(0, Ordering::Relaxed);
    let batches = BATCHES_TOTAL.swap(0, Ordering::Relaxed);
    let batches_ge2 = BATCHES_GE2.swap(0, Ordering::Relaxed);
    let batches_ge4 = BATCHES_GE4.swap(0, Ordering::Relaxed);
    let passes = PASSES_TOTAL.swap(0, Ordering::Relaxed);
    let passes_ge2 = PASSES_GE2.swap(0, Ordering::Relaxed);
    let passes_ge4 = PASSES_GE4.swap(0, Ordering::Relaxed);
    let cs_passes = CS_PASSES.swap(0, Ordering::Relaxed);
    let cs_pure_buf = CS_PURE_BUF.swap(0, Ordering::Relaxed);
    let cs_static_tex = CS_STATIC_TEX.swap(0, Ordering::Relaxed);
    let cs_rt_ds_tex = CS_RT_DS_TEX.swap(0, Ordering::Relaxed);
    let cs_tex_uav = CS_TEX_UAV.swap(0, Ordering::Relaxed);
    let cs_tex_twin = CS_TEX_TWIN.swap(0, Ordering::Relaxed);
    let cs_mem = CS_MEM.swap(0, Ordering::Relaxed);
    let cs_root_uav = CS_ROOT_UAV.swap(0, Ordering::Relaxed);

    if batches == 0 && cs_passes == 0 {
        return;
    }

    tracing::info!(
        runs_1,
        runs_2_3,
        runs_4_7,
        runs_8p,
        max_run,
        batches,
        batches_ge2,
        batches_ge4,
        passes,
        passes_ge2,
        passes_ge4,
        cs_passes,
        cs_pure_buf,
        cs_static_tex,
        cs_rt_ds_tex,
        cs_tex_uav,
        cs_tex_twin,
        cs_mem,
        cs_root_uav,
        "async mesh probe since the last line (VICTORY_ASYNC_PROBE)"
    );
}

#[cfg(test)]
mod tests {
    use super::{ACTIVE, BUF, CsClass, TEX_RT_DS_UAV, TEX_STATIC, TEX_TWIN, TEX_UAV, classify_cs_pass, run_bucket};

    #[test]
    fn run_histogram_buckets_match_bounds() {
        assert_eq!(run_bucket(1), 0);
        assert_eq!(run_bucket(2), 1);
        assert_eq!(run_bucket(3), 1);
        assert_eq!(run_bucket(4), 2);
        assert_eq!(run_bucket(7), 2);
        assert_eq!(run_bucket(8), 3);
        assert_eq!(run_bucket(20), 3);
    }

    #[test]
    fn cs_classification_separates_buffer_static_and_hazard_textures() {
        assert_eq!(
            classify_cs_pass(ACTIVE | BUF),
            CsClass { pure_buf: true, ..Default::default() }
        );
        assert_eq!(
            classify_cs_pass(ACTIVE | BUF | TEX_STATIC),
            CsClass { static_tex_only: true, ..Default::default() }
        );
        assert_eq!(
            classify_cs_pass(ACTIVE | TEX_STATIC | TEX_RT_DS_UAV),
            CsClass { rt_ds_tex: true, ..Default::default() }
        );
        assert_eq!(
            classify_cs_pass(ACTIVE | TEX_UAV),
            CsClass { tex_uav: true, ..Default::default() }
        );
        assert_eq!(
            classify_cs_pass(ACTIVE | TEX_RT_DS_UAV | TEX_TWIN),
            CsClass { rt_ds_tex: true, tex_twin: true, ..Default::default() }
        );
    }
}
