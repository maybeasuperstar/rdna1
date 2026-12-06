//! Release counters for the dry card (§6 of `ANALISE-PLACA-SECA`) and for the
//! batches of indirect mesh passes (§4.2.1 of `DESIGN-FASE3-CPU-GPU`). No
//! switch, nothing here changes what the code does: they read clocks and
//! count, and the frame line says them (every second, when not zero).
//!
//! * [`enter`] / [`working`]: which stage of a submission the submitting
//!   thread is working in. The card's clock ([`crate::host`]'s
//!   `CardClock`) takes a [`Snap`] when the card goes idle and, when the next
//!   send ends the stretch, [`idle_ended`] adds to each stage what the thread
//!   worked in it meanwhile: the 35.4 ms of "other" preparing, broken up.
//! * [`parking`]: the stretch the thread stood in `relay_wait(WHY_MOST)`
//!   (the ceiling of lists in the air) while the card was idle: if it is
//!   under ~2 ms, the idea of raising the ceiling dies.
//! * [`landing`]: the relay thread's landings, count, total and the largest.
//! * [`flushes`] / [`line`]: batches of mesh passes ended by cause, and the
//!   atomic mode's counters.
//! * [`sub`]: the sub-timers of the submitting thread's CPU work (the sweep,
//!   the batch's flushes, the lists' steps; Pacote 2.0), atomics only.
//! * [`boot_line`]: what is fixed for the run, said once at boot.

pub(crate) mod sub;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Where in its work the submitting thread is. Order is the order of the
/// frame line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Stage {
    /// Working, but not in `Host::submit` (landing, settling, a read-back).
    Outside,
    /// The submission lock and the steps given to the card.
    Lock,
    /// Waiting for (and settling) the flights it reads from.
    Flights,
    /// Syncing the descriptor heaps the title wrote.
    Heaps,
    /// The sweep.
    Sweep,
    /// Gathering what to ask about, the write watch, title bytes under
    /// flights' writes.
    Gather,
    /// The refreshes ahead of writes.
    Ahead,
    /// The lists' steps (copies and texture refreshes among them).
    Steps,
    /// The last refreshes.
    Last,
    /// Snapshots.
    Snapshots,
    /// Copies in the card's memory.
    CardCopies,
    /// Waiting for the heaps' records and for lists in the air.
    HeapsWait,
    /// Sending, and noting what is in the air.
    Send,
    /// Copying back.
    Back,
}

const STAGES: usize = 14;

/// The names of [`Stage`], in order.
const NAMES: [&str; STAGES] = [
    "outside_submit",
    "lock_and_steps",
    "flights_it_reads_from",
    "heaps_sync",
    "sweep",
    "gather_and_watch",
    "refreshes_ahead",
    "lists_steps",
    "last_refreshes",
    "snapshots",
    "card_copies",
    "heaps_records_and_lists_in_air",
    "send_and_note",
    "copying_back",
];

/// A stretch of the thread's work and of its standing at the ceiling.
struct Clock {
    stage: Stage,
    /// Since when the thread works (`now` of [`now`]); 0: it does not.
    since: u64,
    /// Microseconds worked in each stage so far (never reset: a [`Snap`]
    /// takes differences).
    worked: [u64; STAGES],
    /// Since when the thread stands at the ceiling; 0: it does not.
    parked_since: u64,
    /// Microseconds stood at the ceiling so far.
    parked: u64,
}

static CLOCK: Mutex<Clock> =
    Mutex::new(Clock { stage: Stage::Outside, since: 0, worked: [0; STAGES], parked_since: 0, parked: 0 });

/// Microseconds since the first call, plus one (0 is "not").
fn now() -> u64 {
    crate::host::now_us() + 1
}

fn clock() -> std::sync::MutexGuard<'static, Clock> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

impl Clock {
    /// What the working in the current stage has added since `since`.
    fn flush(&mut self, at: u64) {
        if self.since != 0 {
            self.worked[self.stage as usize] += at.saturating_sub(self.since);
            self.since = at;
        }
    }
}

/// The thread starts (`on`) or stops working (the host's `working`).
pub(crate) fn working(on: bool) {
    let at = now();
    let mut c = clock();
    c.flush(at);
    c.since = if on { at } else { 0 };
}

/// The thread moves to `stage` of a submission.
pub(crate) fn enter(stage: Stage) {
    let at = now();
    let mut c = clock();
    c.flush(at);
    c.stage = stage;
}

/// The thread starts or stops standing at the ceiling of lists in the air.
pub(crate) fn parking(on: bool) {
    let at = now();
    let mut c = clock();
    if c.parked_since != 0 {
        c.parked += at.saturating_sub(c.parked_since);
    }
    c.parked_since = if on { at } else { 0 };
}

/// The clocks as of a moment, for the card's clock to keep when the card goes
/// idle.
#[derive(Clone, Copy, Default)]
pub(crate) struct Snap {
    worked: [u64; STAGES],
    parked: u64,
}

/// The clocks now (the stretch under way counted).
pub(crate) fn snap() -> Snap {
    let at = now();
    let mut c = clock();
    c.flush(at);
    let mut parked = c.parked;
    if c.parked_since != 0 {
        parked += at.saturating_sub(c.parked_since);
    }
    Snap { worked: c.worked, parked }
}

/// Per stage, microseconds of the card's idle stretches the thread worked
/// there; then, last, those it stood at the ceiling.
static IDLE_BY: [AtomicU64; STAGES + 1] = [const { AtomicU64::new(0) }; STAGES + 1];

/// The card's idle stretch that began at `then` ends now.
pub(crate) fn idle_ended(then: &Snap) {
    let now = snap();
    for i in 0..STAGES {
        IDLE_BY[i].fetch_add(now.worked[i].saturating_sub(then.worked[i]), Relaxed);
    }
    IDLE_BY[STAGES].fetch_add(now.parked.saturating_sub(then.parked), Relaxed);
}

/// All the thread's work by stage, idle or not, for the line's scale. Taken
/// from [`CLOCK`] as the difference to what the last line saw.
static WORKED_SEEN: Mutex<[u64; STAGES]> = Mutex::new([0; STAGES]);

/// The relay thread landed flights for `us` microseconds: how many, the sum,
/// the largest.
static LANDINGS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub(crate) fn landing(us: u64) {
    LANDINGS[0].fetch_add(1, Relaxed);
    LANDINGS[1].fetch_add(us, Relaxed);
    LANDINGS[2].fetch_max(us, Relaxed);
}

/// The frame line's counters, per frame (`frames` of them since the last).
/// `behind_ms` is the card's idle time while the thread worked (the
/// `CARD_CLOCK_US` figure), to say the parts as a share of it.
pub(crate) fn line(frames: f64, behind_ms: f64) {
    let idle: Vec<f64> = (0..=STAGES).map(|i| IDLE_BY[i].swap(0, Relaxed) as f64 / 1000.0 / frames).collect();
    let all = idle[..STAGES].iter().sum::<f64>();
    if all > 0.0 || idle[STAGES] > 0.0 {
        let parts: Vec<String> = (0..STAGES).filter(|&i| idle[i] >= 0.05).map(|i| format!("{} {:.1}", NAMES[i], idle[i])).collect();
        tracing::info!(
            "the card idle behind the submitting thread, by where it was working, ms per frame (ANALISE-PLACA-SECA 6b): total {all:.1} \
             (the frame line's {behind_ms:.1}); {}; and parked at the ceiling of lists in the air (6a, VICTORY_LATE_WAIT_LISTS) while the card idled: {:.1} ms",
            parts.join(", "),
            idle[STAGES]
        );
    }
    let worked_now = {
        let at = now();
        let mut c = clock();
        c.flush(at);
        c.worked
    };
    {
        let mut seen = WORKED_SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let parts: Vec<String> = (0..STAGES)
            .map(|i| (i, worked_now[i].saturating_sub(seen[i]) as f64 / 1000.0 / frames))
            .filter(|&(_, ms)| ms >= 0.05)
            .map(|(i, ms)| format!("{} {ms:.1}", NAMES[i]))
            .collect();
        *seen = worked_now;
        if !parts.is_empty() {
            tracing::info!("the submitting thread's work by stage, ms per frame (idle card or not): {}", parts.join(", "));
        }
    }
    let [n, sum, largest] = [0, 1, 2].map(|i| LANDINGS[i].swap(0, Relaxed));
    if n > 0 {
        tracing::info!(
            "the relay thread's landings (ANALISE-PLACA-SECA 6c): {:.1} a frame, {:.1} ms a frame, mean {:.2} ms, the largest of the second {:.1} ms",
            n as f64 / frames,
            sum as f64 / 1000.0 / frames,
            sum as f64 / 1000.0 / n as f64,
            largest as f64 / 1000.0
        );
    }
    mesh_line(frames);
    sub::line(frames);
}

/// Said once, when the host device is ready: the switches that are fixed for
/// the whole run (Pacote 2.0), so that a run's log says which side it was.
/// Also measures what a sub-timer span costs ([`sub::calibrate`]).
pub(crate) fn boot_line() {
    let (states, ignored) = crate::watch::fixed_switches();
    let on = |on: bool| if on { "on" } else { "off" };
    let list: Vec<String> = states.iter().map(|(name, v)| format!("{name} {}", on(*v))).collect();
    tracing::info!(
        "switches fixed for the whole run (read once, never toggled by VICTORY_AB): {}; VICTORY_REFRESH_FRONT {} (refresh_ahead {}); \
         VICTORY_SWEEP_NO_SETTLE {}, VICTORY_LET_GO_FAST {} (resource::let_go_idle's short ways); \
         VICTORY_UNDER_FUSED {} (words_under {}, the compare of VICTORY_UPCOPY_CHECK {}: the fused compare-and-put runs only when the first is on, the second is on, and the third is off, and on a copy in the card's memory)",
        list.join(", "),
        on(crate::host::refresh_front()),
        on(crate::host::ahead_of_writes()),
        on(crate::host::sweep_no_settle_on()),
        on(crate::resource::let_go_fast()),
        on(crate::shadow::under_fused()),
        on(crate::host::words_under()),
        on(crate::host::upcheck::on()),
    );
    if !ignored.is_empty() {
        tracing::warn!(
            "VICTORY_AB names {}, which no longer toggles in the middle of a run (it mixed the guards' exclusive lock with the shared one's claims: black vehicles); \
             those are read from their own variables once, as the line above says",
            ignored.join(", ")
        );
    }
    crate::ebarrier::boot_line();
    let ns = sub::calibrate();
    tracing::info!("sub-timers (Pacote 2.0): one span costs about {ns} ns here");
}

/// Batches of indirect mesh passes ended, by cause, and the atomic mode.
fn mesh_line(frames: f64) {
    let flushes = crate::list::take_flushes();
    let total: u64 = flushes.iter().map(|f| f[0]).sum();
    if total > 0 {
        let parts: Vec<String> = flushes
            .iter()
            .enumerate()
            .filter(|(_, f)| f[0] > 0)
            .map(|(i, f)| {
                format!(
                    "{} {:.1} ({:.1} passes each)",
                    crate::list::FLUSH_WHY_NAMES[i],
                    f[0] as f64 / frames,
                    f[1] as f64 / f[0] as f64
                )
            })
            .collect();
        let passes: u64 = flushes.iter().map(|f| f[1]).sum();
        let same = crate::list::take_targets_unchanged();
        tracing::info!(
            "batches of indirect mesh passes ended per frame, by what ended them (§4.2.1): {:.1} batches of {:.1} passes on average; {}; \
             of the set_targets ones {:.1} a frame found the targets unchanged (the bind cache recorded nothing: that flush was for nothing)",
            total as f64 / frames,
            passes as f64 / total as f64,
            parts.join(", "),
            same as f64 / frames
        );
    }
    let [batches, passes, saved, refused] = crate::draw::take_mesh_atomic();
    if batches + refused > 0 {
        tracing::info!(
            "atomic indirect mesh batches per frame (VICTORY_MESH_ATOMIC=1): {:.1} batches, {:.1} passes, {:.1} UAV barriers between passes left out; {:.1} batches could not zero their counter and ran as before",
            batches as f64 / frames,
            passes as f64 / frames,
            saved as f64 / frames,
            refused as f64 / frames
        );
    }
    let ([dropped, induced, single, multi, bad, halved, doubled], cap) = crate::draw::take_mesh_drops();
    if dropped + halved + doubled > 0 {
        tracing::info!(
            "indirect mesh groups left out per frame (§4.2.1, Passo 1): {:.0} in all; {:.0} caused by the batch (the other passes took the room), {:.0} of a record too big for an empty output buffer (only a split record draws it), {:.0} of a record that fits an empty buffer but not after its own pass's earlier records (a pass split at records would draw it); \
             {} lists told the batch cap to halve, it halved {} and doubled {} times, now {} (VICTORY_MESH_K_INDUCED)",
            dropped as f64 / frames,
            induced as f64 / frames,
            single as f64 / frames,
            multi as f64 / frames,
            bad,
            halved,
            doubled,
            cap
        );
    }
}
