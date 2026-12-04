//! How long the slots wait in the queue of textures picked by index, by group, and the 60 s
//! windows the read detector's stage 2 is judged by (`DESIGN-DETECTOR-LEITURA.md` §6.2).
//!
//! The groups: **hot** (the card read the slot lately: served first once the stage is `Queue`),
//! **holdout** (read lately too, but `slot % VICTORY_READ_HOT_HOLDOUT == 0`: kept out of the
//! priority, the control group of the same window and the same scene), and **other** (no flag).
//! Stage 2 passes when the hot group's p50 wait is at most half the holdout's in the same window.
//! A wait is the time from a slot being written (or its memory arriving) to the pass bringing it up
//! to date (`crate::texlate::Kind::Ready`), or the same after waiting for memory the title had not
//! mapped yet (`Waited`): those two are kept apart, only the first measures the queue.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Who a served slot belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Hot = 0,
    Holdout = 1,
    Other = 2,
}

const NAMES: [&str; 3] = ["hot", "holdout", "other"];

/// The group of `slot`: `flagged` is whether the card read it lately; `holdout` is
/// `VICTORY_READ_HOT_HOLDOUT` (0: no control group, every flagged slot is hot).
pub(crate) fn group_of(flagged: bool, slot: u32, holdout: u32) -> Group {
    if !flagged {
        Group::Other
    } else if holdout > 0 && slot.is_multiple_of(holdout) {
        Group::Holdout
    } else {
        Group::Hot
    }
}

/// Upper bounds of the buckets, in ms (the last is open).
const BOUNDS: [u64; 22] = [
    16, 33, 50, 66, 100, 133, 166, 250, 333, 500, 750, 1000, 1500, 2000, 3000, 4000, 6000, 8000, 12000, 16000, 32000,
    u64::MAX,
];
const KINDS: usize = 6; // group * 2 + waited
/// The clocks a wait is counted by: from the slot's last write (the one stage 2 is judged by), and from
/// `since`, which a slot written again keeps (the first measure, kept as a column of its own).
const CLOCKS: usize = 2;

type Counts = [[[u64; BOUNDS.len()]; KINDS]; CLOCKS];

/// The counts of the window being filled, and the sums of the waits (ms).
static COUNTS: [[[AtomicU64; BOUNDS.len()]; KINDS]; CLOCKS] =
    [const { [const { [const { AtomicU64::new(0) }; BOUNDS.len()] }; KINDS] }; CLOCKS];
static SUMS: [[AtomicU64; KINDS]; CLOCKS] = [const { [const { AtomicU64::new(0) }; KINDS] }; CLOCKS];

/// A slot of `group` was served `from_write` ms after it was last written (or its memory last
/// changed) and `from_since` ms after the wait it inherited began; `waited`: it waited for its
/// memory meanwhile.
pub(crate) fn note(group: Group, waited: bool, from_write: u64, from_since: u64) {
    let kind = group as usize * 2 + usize::from(waited);
    for (clock, ms) in [from_write, from_since].into_iter().enumerate() {
        let bucket = BOUNDS.iter().position(|&b| ms < b).unwrap_or(BOUNDS.len() - 1);
        COUNTS[clock][kind][bucket].fetch_add(1, Relaxed);
        SUMS[clock][kind].fetch_add(ms, Relaxed);
    }
}

/// What a histogram says: how many, the wait the p50 and the p90 fall under (ms; the upper
/// bound of their bucket, `u64::MAX` for the open one) and the mean.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stats {
    pub n: u64,
    pub p50: u64,
    pub p90: u64,
    pub mean: f64,
}

/// The `quantile` of `counts`: the upper bound of the bucket where the running count first
/// reaches it (0 with nothing counted).
pub(crate) fn quantile(counts: &[u64; BOUNDS.len()], quantile: f64) -> u64 {
    let n: u64 = counts.iter().sum();
    if n == 0 {
        return 0;
    }
    let target = ((n as f64 * quantile).ceil() as u64).max(1);
    let mut run = 0;
    for (i, &c) in counts.iter().enumerate() {
        run += c;
        if run >= target {
            return BOUNDS[i];
        }
    }
    BOUNDS[BOUNDS.len() - 1]
}

pub(crate) fn stats(counts: &[u64; BOUNDS.len()], sum: u64) -> Stats {
    let n: u64 = counts.iter().sum();
    Stats { n, p50: quantile(counts, 0.5), p90: quantile(counts, 0.9), mean: if n == 0 { 0.0 } else { sum as f64 / n as f64 } }
}

/// Stage 2's test on one window: the hot group's p50 is at most half the holdout's (`None`
/// without at least `min` served slots in each group, or with the holdout's p50 at 0).
pub(crate) fn hot_beats_holdout(hot: &Stats, holdout: &Stats, min: u64) -> Option<bool> {
    if hot.n < min || holdout.n < min || holdout.p50 == 0 {
        return None;
    }
    Some(hot.p50 * 2 <= holdout.p50)
}

/// The window being filled: where it began and the counters of the day at that moment.
struct Window {
    began_ms: u64,
    frame: u64,
    drawn: u64,
    uploads: u64,
    changed: u64,
}

static WINDOW: std::sync::Mutex<Option<Window>> = std::sync::Mutex::new(None);

/// Draws a frame needs on average for a window to count as rendering the world (not a menu or a
/// loading screen).
pub(crate) const RENDERING_DRAWS: f64 = 1000.0;

/// The window length (ms).
pub(crate) const WINDOW_MS: u64 = 60_000;

/// What one closed window of 60 s says.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Closed {
    pub seconds: f64,
    pub frames: u64,
    pub draws_per_frame: f64,
    pub rendering: bool,
    pub uploads_per_min: f64,
    pub warn_changed: u64,
    /// Per group (hot, holdout, other), the waits from the last write of slots whose memory was
    /// there at once and of those that waited for it; and the same from the inherited `since`.
    pub ready: [Stats; 3],
    pub waited: [Stats; 3],
    pub ready_since: [Stats; 3],
    pub waited_since: [Stats; 3],
}

impl Closed {
    /// Stage 2's verdict for this window, on the waits whose memory was there at once.
    pub(crate) fn verdict(&self) -> Option<bool> {
        if !self.rendering {
            return None;
        }
        hot_beats_holdout(&self.ready[Group::Hot as usize], &self.ready[Group::Holdout as usize], 20)
    }

    /// The same on the waits from `since` (the first measure).
    pub(crate) fn verdict_since(&self) -> Option<bool> {
        if !self.rendering {
            return None;
        }
        hot_beats_holdout(&self.ready_since[Group::Hot as usize], &self.ready_since[Group::Holdout as usize], 20)
    }
}

/// One look of the sweep (about once a second) with the counters of the day: closes the window
/// of 60 s when it is over, and starts the next.
pub(crate) fn tick(now_ms: u64, frame: u64, drawn: u64, uploads: u64, changed: u64) -> Option<Closed> {
    let mut guard = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let Some(w) = guard.as_mut() else {
        reset_counts();
        *guard = Some(Window { began_ms: now_ms, frame, drawn, uploads, changed });
        return None;
    };
    if now_ms.saturating_sub(w.began_ms) < WINDOW_MS {
        return None;
    }
    let seconds = now_ms.saturating_sub(w.began_ms) as f64 / 1e3;
    let frames = frame.saturating_sub(w.frame);
    let draws = drawn.saturating_sub(w.drawn);
    let draws_per_frame = if frames == 0 { 0.0 } else { draws as f64 / frames as f64 };
    let (counts, sums) = take_counts();
    let stats_of = |clock: usize, waited: usize| {
        std::array::from_fn(|g| stats(&counts[clock][g * 2 + waited], sums[clock][g * 2 + waited]))
    };
    let closed = Closed {
        seconds,
        frames,
        draws_per_frame,
        rendering: draws_per_frame > RENDERING_DRAWS,
        uploads_per_min: uploads.saturating_sub(w.uploads) as f64 * 60.0 / seconds,
        warn_changed: changed.saturating_sub(w.changed),
        ready: stats_of(0, 0),
        waited: stats_of(0, 1),
        ready_since: stats_of(1, 0),
        waited_since: stats_of(1, 1),
    };
    *w = Window { began_ms: now_ms, frame, drawn, uploads, changed };
    Some(closed)
}

fn reset_counts() {
    let _ = take_counts();
}

/// The counts of the window, reset to zero as they are read.
fn take_counts() -> (Counts, [[u64; KINDS]; CLOCKS]) {
    let mut counts = [[[0; BOUNDS.len()]; KINDS]; CLOCKS];
    let mut sums = [[0; KINDS]; CLOCKS];
    for c in 0..CLOCKS {
        for k in 0..KINDS {
            for b in 0..BOUNDS.len() {
                counts[c][k][b] = COUNTS[c][k][b].swap(0, Relaxed);
            }
            sums[c][k] = SUMS[c][k].swap(0, Relaxed);
        }
    }
    (counts, sums)
}

/// The text of a window for the run log: `n/p50/p90` of each group, in ms.
pub(crate) fn describe(stats: &[Stats; 3]) -> String {
    let ms = |v: u64| if v == u64::MAX { ">32000".to_owned() } else { v.to_string() };
    NAMES
        .iter()
        .zip(stats)
        .map(|(name, s)| format!("{name} {}/{}/{}", s.n, ms(s.p50), ms(s.p90)))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn histogram(waits: &[u64]) -> ([u64; BOUNDS.len()], u64) {
        let mut counts = [0; BOUNDS.len()];
        for &ms in waits {
            counts[BOUNDS.iter().position(|&b| ms < b).unwrap()] += 1;
        }
        (counts, waits.iter().sum())
    }

    /// Flagged slots are hot unless they fall in the holdout; with no holdout every flagged one is hot.
    #[test]
    fn the_holdout_is_a_share_of_the_flagged_slots() {
        assert_eq!(group_of(false, 8, 8), Group::Other);
        assert_eq!(group_of(true, 8, 8), Group::Holdout);
        assert_eq!(group_of(true, 0, 8), Group::Holdout);
        assert_eq!(group_of(true, 9, 8), Group::Hot);
        assert_eq!(group_of(true, 8, 0), Group::Hot);
        let holdout = (0..8000).filter(|&s| group_of(true, s, 8) == Group::Holdout).count();
        assert_eq!(holdout, 1000);
    }

    /// p50 and p90 are the bounds of the buckets where the running count reaches half and nine
    /// tenths; a window with nothing says 0.
    #[test]
    fn quantiles_are_bucket_bounds() {
        let (counts, sum) = histogram(&[10, 10, 10, 10, 10, 10, 10, 10, 10, 700]);
        let s = stats(&counts, sum);
        assert_eq!((s.n, s.p50, s.p90), (10, 16, 16));
        assert!((s.mean - 79.0).abs() < 1e-9);
        let (counts, sum) = histogram(&[10, 10, 10, 10, 10, 700, 700, 700, 700, 40_000]);
        let s = stats(&counts, sum);
        assert_eq!((s.p50, s.p90), (16, 750));
        let (counts, sum) = histogram(&[40_000; 3]);
        assert_eq!(stats(&counts, sum).p50, u64::MAX);
        assert_eq!(stats(&[0; BOUNDS.len()], 0), Stats::default());
    }

    /// Stage 2: hot p50 at most half the holdout's in the same window; no verdict without enough
    /// slots in both groups.
    #[test]
    fn stage_two_asks_for_half_the_holdouts_median() {
        let mk = |waits: &[u64]| {
            let (c, s) = histogram(waits);
            stats(&c, s)
        };
        let hot = mk(&[40; 30]);
        let holdout = mk(&[200; 30]);
        assert_eq!(hot_beats_holdout(&hot, &holdout, 20), Some(true));
        // Equal medians: not good enough.
        assert_eq!(hot_beats_holdout(&holdout, &holdout, 20), Some(false));
        // 66 ms against 133 ms: at most half is not met by the buckets (66 * 2 = 132 <= 133).
        let near = mk(&[60; 30]);
        let far = mk(&[120; 30]);
        assert_eq!(hot_beats_holdout(&near, &far, 20), Some(true));
        // Too few served, or a holdout that waits nothing.
        assert_eq!(hot_beats_holdout(&mk(&[40; 5]), &holdout, 20), None);
        assert_eq!(hot_beats_holdout(&hot, &mk(&[1; 30]), 20), Some(false));
        assert_eq!(hot_beats_holdout(&hot, &Stats::default(), 20), None);
    }

    /// A window closes after 60 s with what happened in it: the counters' differences, the waits
    /// by group (reset for the next), and whether it was rendering.
    #[test]
    fn a_window_reports_the_differences_and_starts_again() {
        *WINDOW.lock().unwrap() = None;
        assert!(tick(1_000, 10, 100, 1000, 5).is_none());
        for _ in 0..30 {
            note(Group::Hot, false, 40, 9000);
            note(Group::Holdout, false, 200, 9500);
        }
        note(Group::Other, true, 5000, 5000);
        assert!(tick(30_000, 400, 400_000, 1500, 6).is_none());
        let c = tick(61_000, 1210, 1_210_100, 2000, 9).unwrap();
        assert_eq!((c.frames, c.warn_changed), (1200, 4));
        assert!((c.draws_per_frame - 1009.2).abs() < 1.0 && c.rendering);
        assert!((c.uploads_per_min - 1000.0).abs() < 1e-9);
        assert_eq!((c.ready[0].n, c.ready[0].p50, c.ready[1].n, c.ready[1].p50), (30, 50, 30, 250));
        assert_eq!((c.waited[2].n, c.waited[2].p50), (1, 6000));
        assert_eq!(c.verdict(), Some(true));
        // The inherited `since` column is a separate measure: here it says the slots waited long.
        assert_eq!((c.ready_since[0].p50, c.ready_since[1].p50), (12_000, 12_000));
        assert_eq!(c.verdict_since(), Some(false));
        // The next window starts empty, and a menu (few draws) gives no verdict.
        let next = tick(122_000, 1300, 1_210_300, 2000, 9).unwrap();
        assert_eq!((next.ready[0].n, next.warn_changed, next.rendering), (0, 0, false));
        assert_eq!(next.verdict(), None);
        *WINDOW.lock().unwrap() = None;
    }

    #[test]
    fn the_log_text_names_the_groups() {
        let mut s = [Stats::default(); 3];
        s[0] = Stats { n: 12, p50: 66, p90: 250, mean: 90.0 };
        s[2] = Stats { n: 1, p50: u64::MAX, p90: u64::MAX, mean: 40_000.0 };
        assert_eq!(describe(&s), "hot 12/66/250, holdout 0/0/0, other 1/>32000/>32000");
    }
}
