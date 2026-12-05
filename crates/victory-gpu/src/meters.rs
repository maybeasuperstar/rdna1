//! Package 0B.0 of `DESIGN-FASE3-0B-HOOKS`, the instruments that are not of
//! the write watch (those are `watch::classes`): the preludes of a
//! submission and the spread of the `copies` figure of the frame line, which
//! sets how many windows a run needs (`DESIGN-FASE3-0B-HOOKS` 7). Release
//! builds, no switch; they change nothing the code does.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Since the last line: preludes the submitting thread had made or taken for
/// the lists of a submission, and the nanoseconds it took.
static PRELUDES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The submitting thread got a list's prelude (made, or already there), or
/// found it needed none: `took`, and whether there was one.
pub(crate) fn prelude(took: std::time::Duration, had_one: bool) {
    PRELUDES[1].fetch_add(took.as_nanos() as u64, Relaxed);
    if had_one {
        PRELUDES[0].fetch_add(1, Relaxed);
    }
}

/// For the frame line, per frame.
pub(crate) fn line(frames: f64) {
    let n = [0, 1].map(|i| PRELUDES[i].swap(0, Relaxed) as f64);
    if n[0] == 0.0 {
        return;
    }
    tracing::info!(
        "preludes of lists on the submitting thread per frame (0B.0): {:.1} lists had one, {:.2} ms getting them ({:.1} us each)",
        n[0] / frames.max(1e-9),
        n[1] / 1e6 / frames.max(1e-9),
        n[1] / 1e3 / n[0],
    );
}

/// The `copies` figure (ms a frame) of the last lines, with the draws a
/// frame of each: for the spread the next run is planned by.
static WINDOWS: Mutex<Vec<(f64, f64)>> = Mutex::new(Vec::new());
const KEEP: usize = 48;

/// Mean and standard deviation (sample, n - 1) of `values`.
fn spread(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n.max(1.0);
    let var = if values.len() > 1 { values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0) } else { 0.0 };
    (mean, var.sqrt())
}

/// A frame line (said every 5 s, of the second before it) has `copy_ms` of copies a frame and `draws` a
/// frame; said with the spread over the last windows that drew a world
/// (over 1000 draws a frame).
pub(crate) fn copies_window(copy_ms: f64, draws: f64) {
    let mut all = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
    all.push((copy_ms, draws));
    if all.len() > KEEP {
        all.remove(0);
    }
    let world: Vec<f64> = all.iter().filter(|w| w.1 > 1000.0).map(|w| w.0).collect();
    if world.len() < 2 {
        return;
    }
    let (mean, sd) = spread(&world);
    let (low, high) = world.iter().fold((f64::MAX, f64::MIN), |m, &v| (m.0.min(v), m.1.max(v)));
    tracing::info!(
        "copies of the frame line (0B.0): {copy_ms:.1} ms now, over the last {} windows with more than 1000 draws a frame: mean {mean:.1}, sd {sd:.2}, {low:.1} to {high:.1}",
        world.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spread_is_the_samples() {
        let (mean, sd) = spread(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]);
        assert_eq!(mean, 5.0);
        assert!((sd - 2.138).abs() < 1e-3, "{sd}");
        assert_eq!(spread(&[3.0]), (3.0, 0.0));
    }
}
