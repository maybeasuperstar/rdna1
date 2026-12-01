//! Diagnostics only: the time the title spends inside each method of our
//! command lists.
//!
//! Why: the title makes ~16,000 list calls a frame, and while its recording
//! threads are in them the card waits for the title to submit (run
//! `hd-gputiming`: ~30 ms a frame with the card idle). `copystat` adds up
//! every call, but not which method costs what, so the next cut has no
//! name. Each method that matters takes a [`time`] guard (the macro `timed!`
//! in `list.rs`; the methods that go through `with_state` are named by their
//! closure's type), and the report of `copystat` prints the costliest per
//! frame: calls, time, the longest call, and the calls of 50 us or more.
//!
//! A method inside another (`sync` calls `with_state`) is counted in both
//! rows; the total counts only the outermost, so it is comparable with the
//! `recording per frame` line.

use std::cell::{Cell, RefCell};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// A call this long or longer is counted apart (nanoseconds).
const SLOW_NS: u64 = 50_000;

/// What the calls of one method added up to since the last report.
struct Acc {
    name: &'static str,
    calls: AtomicU64,
    ns: AtomicU64,
    max_ns: AtomicU64,
    slow_calls: AtomicU64,
    slow_ns: AtomicU64,
    /// Of all the row's calls: their wall nanoseconds and the thread's CPU
    /// cycles in them, all and the slow ones only.
    outer_ns: AtomicU64,
    outer_cycles: AtomicU64,
    outer_slow_ns: AtomicU64,
    outer_slow_cycles: AtomicU64,
}

/// The CPU cycles and wall nanoseconds of the outermost calls shorter than
/// [`SLOW_NS`], which ran nearly all on the CPU: what the cycles of a slow
/// call are counted against (cycles a nanosecond).
static FAST_CYCLES: AtomicU64 = AtomicU64::new(0);
static FAST_NS: AtomicU64 = AtomicU64::new(0);

/// The cycles this thread has run so far.
fn cycles() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut c = 0u64;
    // SAFETY: the pseudo handle of the calling thread and a valid out pointer.
    unsafe { QueryThreadCycleTime(-2isize as *mut std::ffi::c_void, &mut c) };
    c
}

/// Every method seen. Entries live for the whole run.
static ALL: Mutex<Vec<&'static Acc>> = Mutex::new(Vec::new());
/// The outermost calls: how many, and their nanoseconds.
static OUTER_CALLS: AtomicU64 = AtomicU64::new(0);
static OUTER_NS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This thread's methods by the address of their name, so a call finds
    /// its row without the lock.
    static SEEN: RefCell<Vec<(usize, &'static Acc)>> = const { RefCell::new(Vec::new()) };
    /// How many timed methods this thread is inside.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

fn row(name: &'static str) -> &'static Acc {
    let key = name.as_ptr() as usize;
    if let Some(found) = SEEN.with(|s| s.borrow().iter().find(|e| e.0 == key).map(|e| e.1)) {
        return found;
    }
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let acc = match all.iter().find(|a| a.name == name) {
        Some(&a) => a,
        None => {
            let a: &'static Acc = Box::leak(Box::new(Acc {
                name,
                calls: AtomicU64::new(0),
                ns: AtomicU64::new(0),
                max_ns: AtomicU64::new(0),
                slow_calls: AtomicU64::new(0),
                slow_ns: AtomicU64::new(0),
                outer_ns: AtomicU64::new(0),
                outer_cycles: AtomicU64::new(0),
                outer_slow_ns: AtomicU64::new(0),
                outer_slow_cycles: AtomicU64::new(0),
            }));
            all.push(a);
            a
        }
    };
    drop(all);
    SEEN.with(|s| s.borrow_mut().push((key, acc)));
    acc
}

/// A running call; its time is added when it drops.
pub(crate) struct Timer {
    acc: &'static Acc,
    started: Instant,
    outer: bool,
    /// The thread's cycles when an outermost call began.
    cycles: u64,
}

/// Starts timing a call of the method `name`.
pub(crate) fn time(name: &'static str) -> Timer {
    let outer = DEPTH.with(|d| {
        let depth = d.get();
        d.set(depth + 1);
        depth == 0
    });
    let acc = row(name);
    let cycles = cycles();
    Timer { acc, started: Instant::now(), outer, cycles }
}

impl Drop for Timer {
    fn drop(&mut self) {
        let ns = self.started.elapsed().as_nanos() as u64;
        let ran = cycles().saturating_sub(self.cycles);
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        let a = self.acc;
        a.calls.fetch_add(1, Relaxed);
        a.ns.fetch_add(ns, Relaxed);
        a.max_ns.fetch_max(ns, Relaxed);
        if ns >= SLOW_NS {
            a.slow_calls.fetch_add(1, Relaxed);
            a.slow_ns.fetch_add(ns, Relaxed);
        }
        // The thread's cycles in every call, nested or not.
        a.outer_ns.fetch_add(ns, Relaxed);
        a.outer_cycles.fetch_add(ran, Relaxed);
        if ns >= SLOW_NS {
            a.outer_slow_ns.fetch_add(ns, Relaxed);
            a.outer_slow_cycles.fetch_add(ran, Relaxed);
        } else {
            FAST_NS.fetch_add(ns, Relaxed);
            FAST_CYCLES.fetch_add(ran, Relaxed);
        }
        if self.outer {
            OUTER_CALLS.fetch_add(1, Relaxed);
            OUTER_NS.fetch_add(ns, Relaxed);
        }
    }
}

/// `victory_gpu::list::dispatch_x::{{closure}}` -> `list::dispatch_x`.
fn short(name: &str) -> String {
    // The rows named by a closure's type are the work `with_state` ran; a
    // method with its own guard too is listed twice, told apart by this.
    let closure = name.contains("::{{closure}}");
    let name = name.replace("::{{closure}}", "");
    let name = name.strip_prefix("victory_gpu::").unwrap_or(&name).to_string();
    if closure { format!("{name} [state]") } else { name }
}

/// Logs the costliest methods per frame over the last `frames` frames and
/// starts the next count.
pub(crate) fn report(frames: f64) {
    let frames = frames.max(1.0);
    type Row = (&'static str, u64, u64, u64, u64, u64, [u64; 4]);
    let mut rows: Vec<Row> = ALL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|a| {
            (
                a.name,
                a.calls.swap(0, Relaxed),
                a.ns.swap(0, Relaxed),
                a.max_ns.swap(0, Relaxed),
                a.slow_calls.swap(0, Relaxed),
                a.slow_ns.swap(0, Relaxed),
                [
                    a.outer_ns.swap(0, Relaxed),
                    a.outer_cycles.swap(0, Relaxed),
                    a.outer_slow_ns.swap(0, Relaxed),
                    a.outer_slow_cycles.swap(0, Relaxed),
                ],
            )
        })
        .filter(|r| r.1 > 0)
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.2));
    // Cycles a nanosecond, from the short calls (all on the CPU).
    let (fast_cycles, fast_ns) = (FAST_CYCLES.swap(0, Relaxed), FAST_NS.swap(0, Relaxed));
    let per_ns = if fast_ns > 0 { fast_cycles as f64 / fast_ns as f64 } else { 0.0 };
    let calls = OUTER_CALLS.swap(0, Relaxed);
    let ns = OUTER_NS.swap(0, Relaxed);
    tracing::info!(
        "methods of the title's lists per frame ({frames:.0} frames, outermost calls only): {:.0} calls, {:.1} ms; {per_ns:.2} cycles a ns on the short calls; the costliest of {} rows follow",
        calls as f64 / frames,
        ns as f64 / 1e6 / frames,
        rows.len()
    );
    for (name, calls, ns, max_ns, slow_calls, slow_ns, [outer_ns, outer_cycles, slow_outer_ns, slow_outer_cycles]) in rows.into_iter().take(30) {
        tracing::info!(
            "  {}: {:.0} calls, {:.2} ms ({:.1} us each, longest {:.0} us); 50 us or more: {:.1} calls, {:.2} ms",
            short(name),
            calls as f64 / frames,
            ns as f64 / 1e6 / frames,
            ns as f64 / 1e3 / calls as f64,
            max_ns as f64 / 1e3,
            slow_calls as f64 / frames,
            slow_ns as f64 / 1e6 / frames,
        );
        // Of the wall time of the row's calls, how much the thread ran (the rest it was not on the CPU: preempted,
        // faulting, in the kernel, waiting for something not wrapped).
        if outer_ns > 0 && per_ns > 0.0 {
            let on = |cycles: u64| cycles as f64 / per_ns / 1e6 / frames;
            tracing::info!(
                "    all its calls: {:.2} ms, on the CPU {:.2} ms; the slow ones: {:.2} ms, on the CPU {:.2} ms",
                outer_ns as f64 / 1e6 / frames,
                on(outer_cycles),
                slow_outer_ns as f64 / 1e6 / frames,
                on(slow_outer_cycles),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_calls_count_in_both_rows_but_once_in_the_total() {
        let before = OUTER_CALLS.load(Relaxed);
        {
            let _outer = time("test::outer");
            let _inner = time("test::inner");
        }
        let all = ALL.lock().unwrap();
        let calls = |name: &str| all.iter().find(|a| a.name == name).map(|a| a.calls.load(Relaxed));
        assert_eq!(calls("test::outer"), Some(1));
        assert_eq!(calls("test::inner"), Some(1));
        assert!(OUTER_CALLS.load(Relaxed) > before);
        assert_eq!(short("victory_gpu::list::state::draw::{{closure}}"), "list::state::draw [state]");
    }

    #[test]
    fn the_thread_cycles_tell_running_from_not_running() {
        let before = cycles();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let slept = cycles() - before;
        let before = cycles();
        let start = Instant::now();
        while start.elapsed().as_millis() < 20 {
            std::hint::spin_loop();
        }
        let spun = cycles() - before;
        assert!(slept * 10 < spun, "slept {slept} cycles, spun {spun}");
    }
}
