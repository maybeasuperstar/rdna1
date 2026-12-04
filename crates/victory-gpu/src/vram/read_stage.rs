//! The stages of the read detector and the gate of its last one
//! (`DESIGN-DETECTOR-LEITURA.md` §6). Leaf: atomics and mutexes of its own only.
//!
//! The stage is global and only goes up: `Off < Observe < Queue < Clean`. Observe
//! reads the flags the shaders store and keeps them (`reads.rs`); Queue also serves
//! the slots the card reads first (`TextureQueue::in_order`); Clean also lets go of
//! the textures nothing reads (`HostHeap::clean_held`). The one way down is the
//! emergency key `VICTORY_READ_CLEAN=0`, which only stops Clean.
//!
//! The gate of Clean is closed by anything that makes a "cold" slot possibly warm:
//! a drawn shader that picks textures by index and does not store flags (the 196
//! pixel programs that only discard, a pipeline made without the stores, a cache
//! entry without the word), a heap whose flags stopped arriving, or, in the
//! validation mode, a recall below the threshold. With the gate closed the
//! simulation ([`Sim`]) still says what the cleaning *would* have let go and in how
//! many of the 60 s windows the gate would have been open: the number that decides
//! whether a sampled variant of those programs is worth making.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};

/// How far the detector acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum Stage {
    Off = 0,
    Observe = 1,
    Queue = 2,
    Clean = 3,
}

impl Stage {
    fn from_u8(n: u8) -> Stage {
        match n {
            1 => Stage::Observe,
            2 => Stage::Queue,
            3 => Stage::Clean,
            _ => Stage::Off,
        }
    }
}

/// What the keys say (`VICTORY_READ_*`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Config {
    /// `VICTORY_READ_STAGE=off|observe|queue|clean`: a fixed stage.
    pub fixed: Option<Stage>,
    /// `auto`: the stages follow the times below (the default once the mode is on).
    pub auto: bool,
    /// Observe until this long after the first flags (ms), then Queue.
    pub t_obs_ms: u64,
    /// Queue for this long (ms), then Clean if the gate is open.
    pub t_queue_ms: u64,
    /// `VICTORY_READ_CLEAN`: `Some(false)` stops Clean; `Some(true)` allows it where
    /// the recall cannot be measured (mode 1); unset: Clean only with a measured recall.
    pub clean: Option<bool>,
    /// `VICTORY_READ_PERIOD_MS`: between two read-backs (at least 500).
    pub period_ms: u64,
    /// `VICTORY_READ_COLD_S`: without a flag this long, a slot is cold (s).
    pub cold_s: u64,
    /// `VICTORY_READ_GATE_PCT`, `VICTORY_READ_GATE_INDEX_PCT`.
    pub gate_pct: f64,
    pub gate_index_pct: f64,
    /// `VICTORY_READ_HOT_HOLDOUT=N`: the flagged slots with `slot % N == 0` are not served first
    /// (the control group of stage 2, `read_waits`); 0: none (the default).
    pub hot_holdout: u32,
    /// `VICTORY_READ_HOT_ADMIT=1` (off by default, awaiting the user's OK): a slot of a texture of one
    /// piece or less (64 KiB) that the card reads lately, served first (the stage `Queue`), is admitted in
    /// `Tight` up to the hard cap (97 %) instead of the soft cap (92 %); the holdout is not, so it
    /// remains the control group.
    pub hot_admit: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            fixed: None,
            auto: true,
            t_obs_ms: 240_000,
            t_queue_ms: 180_000,
            clean: None,
            period_ms: 2_000,
            cold_s: 30,
            gate_pct: 99.9,
            gate_index_pct: 99.9,
            hot_holdout: 0,
            hot_admit: false,
        }
    }
}

impl Config {
    /// The configuration `get` (an environment) names; what is not understood is
    /// left as it is.
    pub(crate) fn parse(get: impl Fn(&str) -> Option<String>) -> Config {
        let mut c = Config::default();
        if let Some(v) = get("VICTORY_READ_STAGE") {
            let v = v.trim().to_ascii_lowercase();
            match v.split_once(':').map_or((v.as_str(), None), |(a, b)| (a, Some(b))) {
                ("off", _) => (c.fixed, c.auto) = (Some(Stage::Off), false),
                ("observe", _) => (c.fixed, c.auto) = (Some(Stage::Observe), false),
                ("queue", _) => (c.fixed, c.auto) = (Some(Stage::Queue), false),
                ("clean", _) => (c.fixed, c.auto) = (Some(Stage::Clean), false),
                ("auto", times) => {
                    if let Some([a, b]) = times.map(|t| t.split(',').collect::<Vec<_>>()).as_deref().and_then(|p| <&[&str; 2]>::try_from(p).ok())
                        && let (Ok(a), Ok(b)) = (a.trim().parse::<u64>(), b.trim().parse::<u64>())
                    {
                        (c.t_obs_ms, c.t_queue_ms) = (a * 1000, b * 1000);
                    }
                }
                _ => {}
            }
        }
        c.clean = match get("VICTORY_READ_CLEAN").as_deref().map(str::trim) {
            Some("0") => Some(false),
            Some("1") => Some(true),
            _ => None,
        };
        let number = |name: &str| get(name).and_then(|v| v.trim().parse::<f64>().ok());
        if let Some(n) = number("VICTORY_READ_PERIOD_MS") {
            c.period_ms = (n as u64).max(500);
        }
        if let Some(n) = number("VICTORY_READ_COLD_S").filter(|&n| n >= 1.0) {
            c.cold_s = n as u64;
        }
        if let Some(n) = number("VICTORY_READ_GATE_PCT") {
            c.gate_pct = n;
        }
        if let Some(n) = number("VICTORY_READ_GATE_INDEX_PCT") {
            c.gate_index_pct = n;
        }
        if let Some(n) = number("VICTORY_READ_HOT_HOLDOUT").filter(|&n| n >= 2.0) {
            c.hot_holdout = n as u32;
        }
        c.hot_admit = get("VICTORY_READ_HOT_ADMIT").is_some_and(|v| v.trim() == "1");
        c
    }
}

/// The configuration of this run.
pub(crate) fn config() -> &'static Config {
    static CONFIG: std::sync::OnceLock<Config> = std::sync::OnceLock::new();
    CONFIG.get_or_init(|| Config::parse(|name| std::env::var(name).ok()))
}

/// Whether the shaders were translated to store flags (`VICTORY_READ_TRACK` 1 or 2).
pub(crate) fn tracking() -> bool {
    victory_shader::emit::read_track() != 0
}

static STAGE: AtomicU8 = AtomicU8::new(0);
/// When the first read-back landed, when Queue began (ms; 0: not yet).
static OBSERVED_AT: AtomicU64 = AtomicU64::new(0);
static QUEUED_AT: AtomicU64 = AtomicU64::new(0);

/// The stage now. Off while the shaders store nothing.
pub(crate) fn stage() -> Stage {
    Stage::from_u8(STAGE.load(Relaxed))
}

/// Whether Clean may act: the stage, and the emergency key.
pub(crate) fn clean_active() -> bool {
    stage() == Stage::Clean && config().clean != Some(false)
}

/// Whether the slots the card reads are served first.
pub(crate) fn queue_active() -> bool {
    stage() >= Stage::Queue
}

/// Up to `to`, never down.
fn raise(to: Stage) -> bool {
    STAGE.fetch_max(to as u8, Relaxed) < to as u8
}

/// What the gate looks at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GateInputs {
    /// Binds of shaders that may pick textures by index without stores, in the last
    /// 60 s (`untracked_index_binds`).
    pub untracked_60s: u64,
    /// The flags are arriving: every heap with a tracker landed lately and has been
    /// watched for the cold time.
    pub tracker_ready: bool,
    /// `recall_table` and `recall_index` (%), measured only with the mode 2.
    pub recall_table: Option<f64>,
    pub recall_index: Option<f64>,
}

/// Why the gate of Clean is closed, or `Ok` if it is open (`mode`: `VICTORY_READ_TRACK`).
pub(crate) fn gate(c: &Config, mode: u8, g: &GateInputs) -> Result<(), &'static str> {
    if !g.tracker_ready {
        return Err("the flags are not arriving yet");
    }
    if g.untracked_60s > 0 {
        return Err("a drawn shader that picks textures by index stores no flags");
    }
    if mode == 2 {
        if g.recall_table.is_none_or(|r| r < c.gate_pct) {
            return Err("recall_table below the threshold");
        }
        if g.recall_index.is_none_or(|r| r < c.gate_index_pct) {
            return Err("recall_index below the threshold");
        }
    } else if c.clean != Some(true) {
        // Mode 1 has no measured recall: Clean is the user's opt-in.
        return Err("no measured recall (mode 1): VICTORY_READ_CLEAN=1 allows it");
    }
    Ok(())
}

/// What `VICTORY_READ_HOT_ADMIT` did: slots admitted past the soft cap, their bytes, new blocks of the
/// pool made for them past the soft cap, the greatest use of the card (MiB) at an admission, and the
/// candidates the hard cap or the quota refused all the same.
pub(crate) static HOT_ADMIT: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
pub(crate) const ADMITTED: usize = 0;
pub(crate) const ADMITTED_BYTES: usize = 1;
pub(crate) const BLOCKS: usize = 2;
pub(crate) const USED_MAX_MB: usize = 3;
pub(crate) const REFUSED_HARD: usize = 4;

/// A hot slot of `bytes` was admitted past the soft cap with the card using `used`.
pub(crate) fn note_hot_admitted(bytes: u64, used: u64) {
    HOT_ADMIT[ADMITTED].fetch_add(1, Relaxed);
    HOT_ADMIT[ADMITTED_BYTES].fetch_add(bytes, Relaxed);
    HOT_ADMIT[USED_MAX_MB].fetch_max(used >> 20, Relaxed);
}

/// The gate as the last look of the sweep found it, and why it was closed.
static GATE_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GATE_WHY: Mutex<&'static str> = Mutex::new("not looked at yet");

pub(crate) fn set_gate(g: Result<(), &'static str>) {
    GATE_OPEN.store(g.is_ok(), Relaxed);
    *GATE_WHY.lock().unwrap_or_else(|e| e.into_inner()) = g.err().unwrap_or("open");
}

pub(crate) fn gate_open() -> bool {
    GATE_OPEN.load(Relaxed)
}

pub(crate) fn gate_why() -> &'static str {
    *GATE_WHY.lock().unwrap_or_else(|e| e.into_inner())
}

/// The governor: with more than a fifth of the slots neutralized in the last window made
/// again (the card read them), no new candidates are chosen for the next minute. Not a
/// stage going down: the stages stay, and the neutral slots come back as ever.
static PAUSED_UNTIL: AtomicU64 = AtomicU64::new(0);
static GOV_MARK: Mutex<(u64, u64, u64)> = Mutex::new((0, 0, 0)); // ms, neutralized, reactivated

pub(crate) fn governor_paused() -> bool {
    crate::host::now_ms() < PAUSED_UNTIL.load(Relaxed)
}

/// One look (about once a second) with the totals since the start.
pub(crate) fn governor(now_ms: u64, neutralized: u64, reactivated: u64) {
    let mut mark = GOV_MARK.lock().unwrap_or_else(|e| e.into_inner());
    if now_ms.saturating_sub(mark.0) < WINDOW_MS {
        return;
    }
    let (n, r) = (neutralized.saturating_sub(mark.1), reactivated.saturating_sub(mark.2));
    if n >= 20 && r * 5 > n {
        PAUSED_UNTIL.store(now_ms + WINDOW_MS, Relaxed);
    }
    *mark = (now_ms, neutralized, reactivated);
}

/// The window of the simulation: 60 s.
pub(crate) const WINDOW_MS: u64 = 60_000;

/// What the cleaning would have done with the gate closed, and how often the gate
/// would have been open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Sim {
    /// The last look: textures, slots and bytes nothing that stores flags read.
    pub textures: u64,
    pub slots: u64,
    pub bytes: u64,
    /// The most bytes of any look.
    pub max_bytes: u64,
    /// 60 s windows completed with the flags arriving, and how many of those had
    /// nothing untracked drawn (the gate, but for the stage and the opt-in).
    pub windows: u64,
    pub open: u64,
    /// Of the same windows, how many would have had the gate open if the pixel programs a
    /// `[earlydepthstencil]` variant could flag (holes in pipelines that write no depth or stencil)
    /// stored flags: log only, the gate itself counts them as untracked (`DESIGN-DETECTOR-LEITURA.md` §15).
    pub projected_open: u64,
}

impl Sim {
    /// Percent of the windows in which the gate would have been open.
    pub(crate) fn open_pct(&self) -> f64 {
        if self.windows == 0 { 0.0 } else { self.open as f64 * 100.0 / self.windows as f64 }
    }

    /// The same with the projection (`gate_projected_with_early_variant`).
    pub(crate) fn projected_open_pct(&self) -> f64 {
        if self.windows == 0 { 0.0 } else { self.projected_open as f64 * 100.0 / self.windows as f64 }
    }
}

struct Window {
    began_ms: u64,
    untracked_at_begin: u64,
    projected_at_begin: u64,
    ready_all: bool,
    sim: Sim,
}

static SIM: Mutex<Option<Window>> = Mutex::new(None);

/// One look of the sweep (about once a second): closes a 60 s window when it is
/// over. `untracked_total`: the binds counted since the start; `projected_total`: the same without
/// the holes a `[earlydepthstencil]` variant could flag; `ready`: the flags
/// are arriving now.
pub(crate) fn note_window(now_ms: u64, untracked_total: u64, projected_total: u64, ready: bool) {
    let mut guard = SIM.lock().unwrap_or_else(|e| e.into_inner());
    let w = guard.get_or_insert_with(|| Window { began_ms: now_ms, untracked_at_begin: untracked_total, projected_at_begin: projected_total, ready_all: true, sim: Sim::default() });
    w.ready_all &= ready;
    if now_ms.saturating_sub(w.began_ms) < WINDOW_MS {
        return;
    }
    if w.ready_all {
        w.sim.windows += 1;
        if untracked_total == w.untracked_at_begin {
            w.sim.open += 1;
        }
        if projected_total == w.projected_at_begin {
            w.sim.projected_open += 1;
        }
    }
    (w.began_ms, w.untracked_at_begin, w.projected_at_begin, w.ready_all) = (now_ms, untracked_total, projected_total, true);
}

/// What the cleaning would have done at this look.
pub(crate) fn note_would_clean(textures: u64, slots: u64, bytes: u64) {
    let mut guard = SIM.lock().unwrap_or_else(|e| e.into_inner());
    let w = guard.get_or_insert_with(|| Window { began_ms: 0, untracked_at_begin: 0, projected_at_begin: 0, ready_all: true, sim: Sim::default() });
    w.sim.textures = textures;
    w.sim.slots = slots;
    w.sim.bytes = bytes;
    w.sim.max_bytes = w.sim.max_bytes.max(bytes);
}

pub(crate) fn sim() -> Sim {
    SIM.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|w| w.sim).unwrap_or_default()
}

/// Binds in the last 60 s are the difference since the window of 60 s ago; the
/// sweep keeps the total and this keeps the mark.
static MARK: Mutex<(u64, u64)> = Mutex::new((0, 0));

/// Binds counted in the last (about) 60 s, given the total now.
pub(crate) fn untracked_recent(now_ms: u64, total: u64) -> u64 {
    let mut mark = MARK.lock().unwrap_or_else(|e| e.into_inner());
    if now_ms.saturating_sub(mark.0) >= WINDOW_MS {
        *mark = (now_ms, total);
    }
    total.saturating_sub(mark.1)
}

/// The stage this look of the sweep moves to (`now_ms`; `landings`: the read-backs
/// that landed since the start). Never down.
pub(crate) fn tick(now_ms: u64, mode: u8, landings: u64, gate: Result<(), &'static str>) -> Stage {
    let c = config();
    let wanted = if mode == 0 {
        Stage::Off
    } else if let Some(fixed) = c.fixed {
        fixed
    } else if c.auto {
        let observed = OBSERVED_AT.load(Relaxed);
        if landings == 0 {
            Stage::Off
        } else {
            if observed == 0 {
                OBSERVED_AT.store(now_ms.max(1), Relaxed);
            }
            let since = now_ms.saturating_sub(OBSERVED_AT.load(Relaxed).max(1));
            if since < c.t_obs_ms || landings < 10 {
                Stage::Observe
            } else {
                if QUEUED_AT.load(Relaxed) == 0 {
                    QUEUED_AT.store(now_ms.max(1), Relaxed);
                }
                let queued = now_ms.saturating_sub(QUEUED_AT.load(Relaxed).max(1));
                if queued >= c.t_queue_ms && gate.is_ok() { Stage::Clean } else { Stage::Queue }
            }
        }
    } else {
        Stage::Off
    };
    // The emergency key: Clean is never reached with `VICTORY_READ_CLEAN=0`.
    let wanted = if c.clean == Some(false) && wanted == Stage::Clean { Stage::Queue } else { wanted };
    raise(wanted);
    stage()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| pairs.iter().find(|p| p.0 == name).map(|p| p.1.to_owned())
    }

    #[test]
    fn the_keys_are_read_and_the_bad_ones_ignored() {
        assert_eq!(Config::parse(env(&[])), Config::default());
        let c = Config::parse(env(&[("VICTORY_READ_STAGE", "Queue"), ("VICTORY_READ_CLEAN", "0")]));
        assert_eq!((c.fixed, c.auto, c.clean), (Some(Stage::Queue), false, Some(false)));
        let c = Config::parse(env(&[("VICTORY_READ_STAGE", "auto:100,50"), ("VICTORY_READ_PERIOD_MS", "10"), ("VICTORY_READ_COLD_S", "0")]));
        assert_eq!((c.t_obs_ms, c.t_queue_ms, c.period_ms, c.cold_s), (100_000, 50_000, 500, 30));
        let c = Config::parse(env(&[("VICTORY_READ_STAGE", "auto:x"), ("VICTORY_READ_CLEAN", "maybe")]));
        assert_eq!((c.t_obs_ms, c.clean), (240_000, None));
        // The control group of stage 2: every Nth slot, from 2 on; 0, 1 or nonsense: none.
        assert_eq!(Config::parse(env(&[("VICTORY_READ_HOT_HOLDOUT", "8")])).hot_holdout, 8);
        // The admission key is off unless it is exactly 1.
        assert!(!Config::default().hot_admit);
        assert!(Config::parse(env(&[("VICTORY_READ_HOT_ADMIT", "1")])).hot_admit);
        assert!(!Config::parse(env(&[("VICTORY_READ_HOT_ADMIT", "0")])).hot_admit);
        assert!(!Config::parse(env(&[("VICTORY_READ_HOT_ADMIT", "yes")])).hot_admit);
        assert_eq!(Config::parse(env(&[("VICTORY_READ_HOT_HOLDOUT", "2")])).hot_holdout, 2);
        for bad in [&[("VICTORY_READ_HOT_HOLDOUT", "1")], &[("VICTORY_READ_HOT_HOLDOUT", "0")], &[("VICTORY_READ_HOT_HOLDOUT", "x")], &[("VICTORY_READ_HOT_HOLDOUT", "-3")]] {
            assert_eq!(Config::parse(env(bad)).hot_holdout, 0);
        }
    }

    /// Anything that may leave a cold slot warm closes the gate, in this order; mode 1
    /// has no measured recall and opens only by the opt-in; mode 2 by its recalls.
    #[test]
    fn the_gate_closes_for_anything_that_may_hide_a_read() {
        let c = Config::default();
        let ok = GateInputs { untracked_60s: 0, tracker_ready: true, recall_table: Some(99.95), recall_index: Some(99.95) };
        assert_eq!(gate(&c, 2, &ok), Ok(()));
        assert!(gate(&c, 2, &GateInputs { tracker_ready: false, ..ok }).is_err());
        assert!(gate(&c, 2, &GateInputs { untracked_60s: 1, ..ok }).is_err());
        assert!(gate(&c, 2, &GateInputs { recall_table: Some(99.0), ..ok }).is_err());
        assert!(gate(&c, 2, &GateInputs { recall_index: None, ..ok }).is_err());
        assert!(gate(&c, 1, &ok).is_err(), "mode 1: no opt-in");
        let optin = Config { clean: Some(true), ..Config::default() };
        assert_eq!(gate(&optin, 1, &ok), Ok(()));
        assert!(gate(&optin, 1, &GateInputs { untracked_60s: 3, ..ok }).is_err(), "the opt-in does not open it over untracked binds");
    }

    /// A window counts only when the flags arrived all through it; it is open when no
    /// untracked bind was made in it.
    #[test]
    fn windows_count_how_often_the_gate_would_open() {
        *SIM.lock().unwrap() = None;
        let (mut total, mut projected) = (0, 0);
        // Windows: clean; four binds of programs a `[earlydepthstencil]` variant could flag (the
        // gate counts them, the projection does not); the flags stopped midway; clean; one bind of
        // a program no variant helps (both count it).
        note_window(0, total, projected, true);
        note_window(30_000, total, projected, true);
        note_window(60_000, total, projected, true); // window 1 closes: open, projected open
        total += 4;
        note_window(90_000, total, projected, true);
        note_window(120_000, total, projected, true); // window 2: closed, projected open
        note_window(150_000, total, projected, false);
        note_window(180_000, total, projected, true); // window 3: not counted
        note_window(240_000, total, projected, true); // window 4: open, projected open
        total += 1;
        projected += 1;
        note_window(270_000, total, projected, true);
        note_window(300_000, total, projected, true); // window 5: closed, projected closed
        let s = sim();
        assert_eq!((s.windows, s.open, s.projected_open), (4, 2, 3));
        assert!((s.open_pct() - 50.0).abs() < 1e-9);
        assert!((s.projected_open_pct() - 75.0).abs() < 1e-9);
        // The projection is never below the gate: what the gate opens on it opens on too.
        assert!(s.projected_open >= s.open);
        note_would_clean(5, 9, 1 << 20);
        note_would_clean(2, 3, 1 << 10);
        let s = sim();
        assert_eq!((s.textures, s.slots, s.bytes, s.max_bytes), (2, 3, 1 << 10, 1 << 20));
        *SIM.lock().unwrap() = None;
    }

    #[test]
    fn untracked_binds_of_the_last_minute() {
        *MARK.lock().unwrap() = (0, 0);
        assert_eq!(untracked_recent(1_000, 5), 5);
        assert_eq!(untracked_recent(30_000, 9), 9);
        // The mark moves after 60 s: only what came since counts.
        assert_eq!(untracked_recent(61_000, 12), 0);
        assert_eq!(untracked_recent(70_000, 15), 3);
        *MARK.lock().unwrap() = (0, 0);
    }
}
