//! Sub-timers of the submitting thread's CPU work (Pacote 2.0 of
//! `DESIGN-FASE3-CPU-GPU`): where the 95% of the card's idle time "behind"
//! the thread goes (`sweep`, the batch's flushes, the lists' steps).
//!
//! Release builds, no switch, nothing here changes what the code does. The
//! cost is held under 0.1 ms a frame by how they are made:
//!
//! * only atomics (`Relaxed`) and `Instant`s, never [`super::enter`] (its
//!   `CLOCK` lock is for the stages of a submission, not for loops);
//! * nothing is formatted or locked on the hot path: the counters are taken
//!   (`swap(0)`) by [`line`] once a second, with the frame line;
//! * what happens thousands of times a frame (a copy's steps, a refresh
//!   noted, a page compared) is timed one time in 2^k (8 to 128) ([`sample`], [`Lap`]),
//!   counted in all, and said as an estimate: mean of the sampled times times
//!   the count. What is rare or whose tail is the question (a sweep's
//!   blocks, a flush, a `Run` step, the threads' straggler) is timed whole;
//! * [`line`] says what the spans themselves cost (a calibration at boot,
//!   [`calibrate`], times the spans made).

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

macro_rules! names {
    ($(#[$m:meta])* $enum:ident, $names:ident: $($id:ident $name:literal,)*) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(usize)]
        pub(crate) enum $enum { $($id),* }
        const $names: &[&str] = &[$($name),*];
    };
}

names! {
    /// A span of time, counted (how many, the sum, the largest).
    T, T_NAMES:
    // sweep() and its blocks.
    SweepCall "call",
    SweepInplace "inplace::tick",
    SweepFull "full run",
    SweepResidency "residency::refresh",
    SweepVideo "video_memory+vram budget/read_tick/report",
    SweepShared "shared_pressure",
    SweepTrim "trim_spare_chunks+send::trim",
    SweepMeshTrim "mesh_scratch::trim_*",
    SweepPoolRoom "pool::room",
    SweepPipeTrim "pipeline::trim_library",
    SweepLetShadow "shadow::let_go_idle",
    SweepLetTexture "texture::let_go_idle",
    SweepLetResource "resource::let_go_idle",
    SweepSettle "settle(WHY_SYNC) for the sweep",
    // resource::let_go_idle's parts (VICTORY_LET_GO_FAST), timed whole: one look a sweep.
    LetPrep "replaced + video memory + keep policy",
    LetScan "scan of the textures + sort",
    LetClean "clean_kept",
    LetBlocks "pool blocks' idle count",
    LetMain "main loop",
    LetLow "low_batch + residency",
    // The batch's flushes (only the ones that had something to do are timed).
    FlushLoop "flush in the steps' loop (title_written)",
    FlushFinal "final flush",
    RefreshTextures "refresh_textures",
    FillDo "fill (wide fills)",
    NothingNew "nothing_new, one at a time",
    AskAhead "ask_ahead",
    FlushSerial "refreshes one by one",
    AskAheadDone "ask_ahead_done",
    AskOnceEndFinal "ask_once_end at the end",
    FlushOne "flush_one (before shader writes)",
    // refresh_front / refresh_ahead (VICTORY_REFRESH_FRONT).
    FrontTotal "refresh_front, all",
    FrontNothingNew "nothing_new, one at a time",
    FrontAskAhead "ask_ahead",
    FrontAskDone "ask_ahead_done",
    AheadTotal "refresh_ahead, all",
    // Shadow::update, sampled.
    UpdatePending "pending (lock + Vec)",
    UpdateFree "update_free",
    MergeFused "compare and put in, fused",
    MergeCompare "compare (word_runs / changed_runs)",
    MergeCopy "copy of the runs",
    // The lists' steps, sampled except where said.
    CopyFill "fill",
    CopyTextures "refresh_textures",
    CopyTitleWritten "title_written (a flush's wait among it)",
    CopyPort "port::copied",
    CopyPrep "prep_wrote",
    CopyMapped "copy_mapped",
    CopyWatch "watch::wrote",
    CopySend "send_copied",
    PlacedPre "fill+textures+title_written",
    PlacedPrepare "p.prepare",
    RefreshAdd "batch.add",
    GpuWriting "shadow.writing",
    RunPre "fill+textures+title_written+prep_wrote",
    RunWork "work()",
    RunAskEnd "ask_once_end",
    HostWork "work() with its fill",
    TexTail "refresh_textures + finish_refresh (the tail)",
    ListSteps "run_deferred, a list",
    Prelude "prelude",
    Runnable "runnable()",
    Calibration "calibration",
}
const NT: usize = T_NAMES.len();

names! {
    /// A count.
    C, C_NAMES:
    SweepQuick "sweep returns at the 1 s clock",
    SweepNoSettle "sweeps behind flights without settling",
    LetAll "textures the scan walked",
    LetNoHost "of them used once with no host copy now (left out)",
    LetAged "idle with a host copy (by_age)",
    LetCleanSkipped "clean_kept skipped",
    LetLooked "looked at in the main loop",
    LetWent "host copies let go",
    Submits "submissions",
    FlushLoopTrivial "title_written with nothing to flush",
    FlushRefreshes "refreshes in the flushes",
    NnIn "nothing_new in",
    NnOut "nothing_new out",
    AskAheadRanges "ask_ahead ranges",
    TexDue "textures due",
    FillsDone "fills done",
    FrontIn "front nothing_new in",
    FrontOut "front nothing_new out",
    StepCopy "copy steps",
    StepFill "fill steps",
    StepPlaced "placed steps",
    StepRefresh "refresh steps",
    StepRun "run steps",
    StepHost "host steps",
    StepGpuWrite "gpu-write steps",
    StepTexture "texture steps",
    Lists "lists",
    UpdateCalls "Shadow::update",
    UpdateBusy "updates around shader writes",
    UpdateGaps "gaps between those",
    UpdateFreeCalls "update_free",
    MergeFusedPages "pages merged fused",
    MergeOtherPages "pages merged not fused",
}
const NC: usize = C_NAMES.len();

static NS: [AtomicU64; NT] = [const { AtomicU64::new(0) }; NT];
static N: [AtomicU64; NT] = [const { AtomicU64::new(0) }; NT];
static MAX: [AtomicU64; NT] = [const { AtomicU64::new(0) }; NT];
static COUNTS: [AtomicU64; NC] = [const { AtomicU64::new(0) }; NC];

/// Adds `ns` to the span `t`.
pub(crate) fn add(t: T, ns: u64) {
    NS[t as usize].fetch_add(ns, Relaxed);
    N[t as usize].fetch_add(1, Relaxed);
    MAX[t as usize].fetch_max(ns, Relaxed);
}

/// Adds `n` to the count `c`.
pub(crate) fn count(c: C, n: u64) {
    if n != 0 {
        COUNTS[c as usize].fetch_add(n, Relaxed);
    }
}

/// The time from its making to its drop goes to the span.
pub(crate) struct Span(T, Instant);

impl Drop for Span {
    fn drop(&mut self) {
        add(self.0, self.1.elapsed().as_nanos() as u64);
    }
}

pub(crate) fn span(t: T) -> Span {
    Span(t, Instant::now())
}

thread_local! {
    static TICK: Cell<u32> = const { Cell::new(0) };
}

/// True one time in `mask + 1` (a power of two minus one), for this thread:
/// what is sampled is said as an estimate.
pub(crate) fn sample(mask: u32) -> bool {
    TICK.with(|t| {
        let v = t.get().wrapping_add(1);
        t.set(v);
        v & mask == 0
    })
}

/// [`span`] one time in `mask + 1`.
pub(crate) fn sampled(t: T, mask: u32) -> Option<Span> {
    sample(mask).then(|| span(t))
}

/// Marks along a sampled stretch: each mark adds the time since the last to
/// its span. Made unsampled, every mark is a branch.
pub(crate) struct Lap(Option<Instant>);

impl Lap {
    pub(crate) fn new(sampled: bool) -> Lap {
        Lap(sampled.then(Instant::now))
    }

    pub(crate) fn mark(&mut self, t: T) {
        if let Some(at) = self.0 {
            let now = Instant::now();
            add(t, (now - at).as_nanos() as u64);
            self.0 = Some(now);
        }
    }
}

/// What kind of step a list's steps were, counted in the loop and added once.
#[derive(Default)]
pub(crate) struct Kinds {
    pub(crate) copy: u64,
    pub(crate) fill: u64,
    pub(crate) placed: u64,
    pub(crate) refresh: u64,
    pub(crate) run: u64,
    pub(crate) host: u64,
    pub(crate) gpu_write: u64,
    pub(crate) texture: u64,
}

impl Kinds {
    pub(crate) fn add(&self) {
        count(C::Lists, 1);
        count(C::StepCopy, self.copy);
        count(C::StepFill, self.fill);
        count(C::StepPlaced, self.placed);
        count(C::StepRefresh, self.refresh);
        count(C::StepRun, self.run);
        count(C::StepHost, self.host);
        count(C::StepGpuWrite, self.gpu_write);
        count(C::StepTexture, self.texture);
    }
}

names! {
    /// Work spread over the kept threads (`shadow::wide`), by who asked.
    W, W_NAMES:
    FlushEach "flush, a number to a free thread (wide_each)",
    FlushRun "flush, a job to each copy (wide_run)",
    FrontEach "refresh_front's spans (wide_each)",
    FrontPlan "refresh_front's planning of the lists (wide_each)",
    AheadEach "refresh_ahead (wide_each)",
}
const NW: usize = W_NAMES.len();

/// Per [`W`]: calls, wall (ns, as the asker saw it), the jobs' summed time,
/// the sum over calls of the longest job, the sum of the first start of a
/// job on a kept thread (ns after the call began), calls where no kept
/// thread started a job at all, items.
static WIDE: [[AtomicU64; 7]; NW] = [const { [const { AtomicU64::new(0) }; 7] }; NW];

/// One call of the spread work, watched: the jobs are made through [`Seen::job`].
pub(crate) struct Seen {
    began: Instant,
    caller: std::thread::ThreadId,
    first: AtomicU64,
    sum: AtomicU64,
    longest: AtomicU64,
}

impl Seen {
    pub(crate) fn new() -> Arc<Seen> {
        Arc::new(Seen {
            began: Instant::now(),
            caller: std::thread::current().id(),
            first: AtomicU64::new(u64::MAX),
            sum: AtomicU64::new(0),
            longest: AtomicU64::new(0),
        })
    }

    /// `job`, timed: when it starts (if on a kept thread) and how long it takes.
    pub(crate) fn job(self: &Arc<Self>, job: impl FnOnce() + Send + 'static) -> impl FnOnce() + Send + 'static {
        let this = self.clone();
        move || {
            let started = Instant::now();
            if std::thread::current().id() != this.caller {
                this.first.fetch_min((started - this.began).as_nanos() as u64, Relaxed);
            }
            job();
            let took = started.elapsed().as_nanos() as u64;
            this.sum.fetch_add(took, Relaxed);
            this.longest.fetch_max(took, Relaxed);
        }
    }

    /// The call is over (every job done): its figures go to `tag`.
    pub(crate) fn done(&self, tag: W, items: usize) {
        let w = &WIDE[tag as usize];
        w[0].fetch_add(1, Relaxed);
        w[1].fetch_add(self.began.elapsed().as_nanos() as u64, Relaxed);
        w[2].fetch_add(self.sum.load(Relaxed), Relaxed);
        w[3].fetch_add(self.longest.load(Relaxed), Relaxed);
        match self.first.load(Relaxed) {
            u64::MAX => w[5].fetch_add(1, Relaxed),
            first => w[4].fetch_add(first, Relaxed),
        };
        w[6].fetch_add(items as u64, Relaxed);
    }
}

/// What one span costs (ns), measured at boot by [`calibrate`].
static SPAN_NS: AtomicU64 = AtomicU64::new(0);

/// Measures the cost of a span (made and dropped), for the line to say what
/// the instruments cost. Once, at boot.
pub(crate) fn calibrate() -> u64 {
    const ROUNDS: u64 = 20_000;
    let began = Instant::now();
    for _ in 0..ROUNDS {
        drop(std::hint::black_box(span(T::Calibration)));
    }
    let ns = began.elapsed().as_nanos() as u64 / ROUNDS;
    let t = T::Calibration as usize;
    NS[t].store(0, Relaxed);
    N[t].store(0, Relaxed);
    MAX[t].store(0, Relaxed);
    SPAN_NS.store(ns, Relaxed);
    ns
}

/// A span taken: how many, the sum (ns), the largest (ns).
#[derive(Clone, Copy, Default)]
struct Took {
    n: f64,
    ns: f64,
    max: f64,
}

impl Took {
    fn ms(self) -> f64 {
        self.ns / 1e6
    }

    fn mean_us(self) -> f64 {
        if self.n > 0.0 { self.ns / self.n / 1e3 } else { 0.0 }
    }

    /// The span's time in all, ms, for `total` events of which this was a
    /// sample (or the span's own sum if it was not).
    fn est_ms(self, total: f64) -> f64 {
        if self.n > 0.0 { self.ns / self.n * total / 1e6 } else { 0.0 }
    }
}

struct All {
    t: [Took; NT],
    c: [f64; NC],
    w: [[f64; 7]; NW],
}

fn take_all() -> All {
    All {
        t: std::array::from_fn(|i| Took {
            n: N[i].swap(0, Relaxed) as f64,
            ns: NS[i].swap(0, Relaxed) as f64,
            max: MAX[i].swap(0, Relaxed) as f64,
        }),
        c: std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed) as f64),
        w: std::array::from_fn(|i| std::array::from_fn(|j| WIDE[i][j].swap(0, Relaxed) as f64)),
    }
}

impl All {
    fn t(&self, t: T) -> Took {
        self.t[t as usize]
    }

    fn c(&self, c: C) -> f64 {
        self.c[c as usize]
    }

    /// `name mean ms (largest ms, n)` for the spans that happened.
    fn runs(&self, of: &[T]) -> String {
        of.iter()
            .filter(|&&t| self.t(t).n > 0.0)
            .map(|&t| {
                let x = self.t(t);
                format!("{} {:.2} ms (largest {:.2}, {:.0}x)", T_NAMES[t as usize], x.ns / x.n / 1e6, x.max / 1e6, x.n)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Sampled spans: `name est. ms a frame (mean us)`, for `total` events a second.
    fn sampled(&self, of: &[T], total: f64, frames: f64) -> String {
        of.iter()
            .filter(|&&t| self.t(t).n > 0.0)
            .map(|&t| {
                let x = self.t(t);
                format!("{} ~{:.2} (mean {:.2} us)", T_NAMES[t as usize], x.est_ms(total) / frames, x.mean_us())
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The frame line's sub-timers, per frame (`frames` of them since the last).
pub(crate) fn line(frames: f64) {
    let frames = frames.max(1e-9);
    let a = take_all();
    let spans: f64 = a.t.iter().map(|t| t.n).sum();
    if spans == 0.0 && a.c.iter().all(|&c| c == 0.0) {
        return;
    }
    sweep_line(&a, frames);
    let_line(&a, frames);
    flush_line(&a, frames);
    wide_line(&a, frames);
    steps_line(&a, frames);
    update_line(&a, frames);
    let cost = SPAN_NS.load(Relaxed);
    tracing::info!(
        "the sub-timers' own cost (Pacote 2.0): {spans:.0} spans a second at about {cost} ns each (measured at boot) = about {:.3} ms a frame; \
         the sampled ones are timed one in 8 to 128",
        spans * cost as f64 / 1e6 / frames
    );
}

fn sweep_line(a: &All, frames: f64) {
    use T::*;
    let call = a.t(SweepCall);
    let full = a.t(SweepFull);
    if call.n == 0.0 {
        return;
    }
    tracing::info!(
        "sweep() per frame (Pacote 2.0, behind/last_refreshes): {:.1} calls, {:.1} returned at the 1 s clock, {:.2} full runs ({:.2} behind flights without settling, {:.2} settled the card first, {:.1} ms in those); \
         the calls took {:.3} ms in all (inplace::tick {:.3}); a full run took {:.2} ms on average, largest {:.2}; blocks, per run: {}",
        call.n / frames,
        a.c(C::SweepQuick) / frames,
        full.n / frames,
        a.c(C::SweepNoSettle) / frames,
        a.t(SweepSettle).n / frames,
        a.t(SweepSettle).ms() / a.t(SweepSettle).n.max(1.0),
        call.ms() / frames,
        a.t(SweepInplace).ms() / frames,
        full.ns / full.n.max(1.0) / 1e6,
        full.max / 1e6,
        a.runs(&[SweepResidency, SweepVideo, SweepShared, SweepTrim, SweepMeshTrim, SweepPoolRoom, SweepPipeTrim, SweepLetShadow, SweepLetTexture, SweepLetResource, SweepSettle]),
    );
}

fn let_line(a: &All, frames: f64) {
    use T::*;
    let runs = a.t(LetScan);
    if runs.n == 0.0 {
        return;
    }
    tracing::info!(
        "resource::let_go_idle per frame (Pacote 2.0, the fix of the 2C run): {:.2} looks with a limit ({:.0} a second); per look: {}; \
         per look, textures walked {:.0}, used once with no host copy now {:.0} (left out), idle with a host copy {:.0}, looked at in the main loop {:.0}, host copies let go {:.1}, clean_kept skipped {:.0} of {:.0}",
        runs.n / frames,
        runs.n,
        a.runs(&[LetPrep, LetScan, LetClean, LetBlocks, LetMain, LetLow]),
        a.c(C::LetAll) / runs.n,
        a.c(C::LetNoHost) / runs.n,
        a.c(C::LetAged) / runs.n,
        a.c(C::LetLooked) / runs.n,
        a.c(C::LetWent) / runs.n,
        a.c(C::LetCleanSkipped),
        runs.n,
    );
}

fn flush_line(a: &All, frames: f64) {
    use T::*;
    let (lp, fin) = (a.t(FlushLoop), a.t(FlushFinal));
    if lp.n + fin.n + a.t(FrontTotal).n + a.t(AheadTotal).n == 0.0 {
        return;
    }
    let subs = a.c(C::Submits).max(1.0);
    tracing::info!(
        "the batch's flushes per frame (Pacote 2.0, last_refreshes/lists_steps): in the steps' loop (title_written) {:.1} flushes with refreshes ({:.1} a submission; {:.0} calls had nothing) took {:.2} ms (mean {:.0} us, largest {:.2} ms); \
         the final one {:.2} flushes took {:.2} ms (mean {:.0} us, largest {:.2} ms); {:.0} refreshes entered flushes; nothing_new one at a time {:.0} -> {:.0} ({:.2} ms), ask_ahead {:.1} times over {:.0} ranges ({:.2} ms), \
         ask_ahead_done {:.2} ms, the refreshes one by one {:.2} ms, refresh_textures {:.2} ms for {:.0} due ({:.1}x), fills {:.2} ms ({:.0} done), flush_one {:.2} ms ({:.1}x), ask_once_end at the end {:.2} ms; \
         refresh_front all {:.2} ms (nothing_new when not left to the threads {:.0} -> {:.0} {:.2} ms, ask_ahead {:.2} ms, ask_ahead_done {:.2} ms), refresh_ahead {:.2} ms",
        lp.n / frames,
        lp.n / subs,
        a.c(C::FlushLoopTrivial) / frames,
        lp.ms() / frames,
        lp.mean_us(),
        lp.max / 1e6,
        fin.n / frames,
        fin.ms() / frames,
        fin.mean_us(),
        fin.max / 1e6,
        a.c(C::FlushRefreshes) / frames,
        a.c(C::NnIn) / frames,
        a.c(C::NnOut) / frames,
        a.t(NothingNew).ms() / frames,
        a.t(AskAhead).n / frames,
        a.c(C::AskAheadRanges) / frames,
        a.t(AskAhead).ms() / frames,
        a.t(AskAheadDone).ms() / frames,
        a.t(FlushSerial).ms() / frames,
        a.t(RefreshTextures).ms() / frames,
        a.c(C::TexDue) / frames,
        a.t(RefreshTextures).n / frames,
        a.t(FillDo).ms() / frames,
        a.c(C::FillsDone) / frames,
        a.t(FlushOne).ms() / frames,
        a.t(FlushOne).n / frames,
        a.t(AskOnceEndFinal).ms() / frames,
        a.t(FrontTotal).ms() / frames,
        a.c(C::FrontIn) / frames,
        a.c(C::FrontOut) / frames,
        a.t(FrontNothingNew).ms() / frames,
        a.t(FrontAskAhead).ms() / frames,
        a.t(FrontAskDone).ms() / frames,
        a.t(AheadTotal).ms() / frames,
    );
}

fn wide_line(a: &All, frames: f64) {
    let parts: Vec<String> = (0..NW)
        .filter(|&i| a.w[i][0] > 0.0)
        .map(|i| {
            let w = a.w[i];
            let (n, started) = (w[0], w[0] - w[5]);
            format!(
                "{}: {:.1} calls of {:.0} items, wall {:.2} ms ({:.2} ms a frame), the jobs' sum {:.2} ms, the longest job {:.2} ms (the straggler), \
                 the first kept thread started {} after the call began, {:.0} calls had no kept thread start a job",
                W_NAMES[i],
                n / frames,
                w[6] / n,
                w[1] / n / 1e6,
                w[1] / 1e6 / frames,
                w[2] / n / 1e6,
                w[3] / n / 1e6,
                if started > 0.0 { format!("{:.0} us", w[4] / started / 1e3) } else { "never".to_string() },
                w[5],
            )
        })
        .collect();
    if !parts.is_empty() {
        tracing::info!("work spread over the kept threads, per call (Pacote 2.0): {}", parts.join("; "));
    }
}

fn steps_line(a: &All, frames: f64) {
    use T::*;
    if a.c(C::Lists) == 0.0 {
        return;
    }
    let c = |c: C| a.c(c);
    tracing::info!(
        "the lists' steps per frame (Pacote 2.0, lists_steps): {:.1} lists, {:.0} steps: {:.0} copy, {:.0} fill, {:.0} placed, {:.0} refresh, {:.1} run, {:.1} host, {:.0} gpu-write, {:.0} texture; \
         a list's run_deferred {:.2} ms in all (mean {:.0} us), prelude {:.2} ms, runnable() {:.2} ms; \
         copies (estimated from one in 128, per frame): {}; placed (one in 32): {}; refresh noted (one in 64): {}; gpu-write (one in 32): {}; \
         run (all): pre {:.2} ms, work() {:.2} ms, ask_once_end {:.2} ms; host (all): {:.2} ms; the textures' tail {:.2} ms",
        c(C::Lists) / frames,
        (c(C::StepCopy) + c(C::StepFill) + c(C::StepPlaced) + c(C::StepRefresh) + c(C::StepRun) + c(C::StepHost) + c(C::StepGpuWrite) + c(C::StepTexture)) / frames,
        c(C::StepCopy) / frames,
        c(C::StepFill) / frames,
        c(C::StepPlaced) / frames,
        c(C::StepRefresh) / frames,
        c(C::StepRun) / frames,
        c(C::StepHost) / frames,
        c(C::StepGpuWrite) / frames,
        c(C::StepTexture) / frames,
        a.t(ListSteps).ms() / frames,
        a.t(ListSteps).mean_us(),
        a.t(Prelude).ms() / frames,
        a.t(Runnable).ms() / frames,
        a.sampled(&[CopyFill, CopyTextures, CopyTitleWritten, CopyPort, CopyPrep, CopyMapped, CopyWatch, CopySend], c(C::StepCopy), frames),
        a.sampled(&[PlacedPre, PlacedPrepare], c(C::StepPlaced), frames),
        a.sampled(&[RefreshAdd], c(C::StepRefresh), frames),
        a.sampled(&[GpuWriting], c(C::StepGpuWrite), frames),
        a.t(RunPre).ms() / frames,
        a.t(RunWork).ms() / frames,
        a.t(RunAskEnd).ms() / frames,
        a.t(HostWork).ms() / frames,
        a.t(TexTail).ms() / frames,
    );
}

fn update_line(a: &All, frames: f64) {
    use T::*;
    let calls = a.c(C::UpdateCalls);
    let (fused, other) = (a.c(C::MergeFusedPages), a.c(C::MergeOtherPages));
    if calls + fused + other == 0.0 {
        return;
    }
    tracing::info!(
        "Shadow::update per frame, all threads' time (Pacote 2.0, sampled one in 8 to 16): {:.0} calls ({:.0} around shader writes, {:.0} gaps between those, {:.0} update_free); \
         pending ~{:.2} ms (mean {:.2} us), update_free ~{:.2} ms (mean {:.1} us); pages merged under flights' writes: {:.0} fused (~{:.2} ms, mean {:.2} us), {:.0} not (compare ~{:.2} ms, mean {:.2} us; copy of the runs ~{:.2} ms, mean {:.2} us)",
        calls / frames,
        a.c(C::UpdateBusy) / frames,
        a.c(C::UpdateGaps) / frames,
        a.c(C::UpdateFreeCalls) / frames,
        a.t(UpdatePending).est_ms(calls) / frames,
        a.t(UpdatePending).mean_us(),
        a.t(UpdateFree).est_ms(a.c(C::UpdateFreeCalls)) / frames,
        a.t(UpdateFree).mean_us(),
        fused / frames,
        a.t(MergeFused).est_ms(fused) / frames,
        a.t(MergeFused).mean_us(),
        other / frames,
        a.t(MergeCompare).est_ms(other) / frames,
        a.t(MergeCompare).mean_us(),
        a.t(MergeCopy).est_ms(other) / frames,
        a.t(MergeCopy).mean_us(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_is_one_in_mask_plus_one() {
        let hits = (0..1024).filter(|_| sample(63)).count();
        assert_eq!(hits, 16);
    }

    #[test]
    fn the_estimate_scales_the_sampled_mean_to_all() {
        // 4 samples of 2 us each of 1000 events = 2 ms.
        let t = Took { n: 4.0, ns: 8000.0, max: 3000.0 };
        assert!((t.est_ms(1000.0) - 2.0).abs() < 1e-9);
        assert!((t.mean_us() - 2.0).abs() < 1e-9);
        assert_eq!(Took::default().est_ms(1000.0), 0.0);
    }

    #[test]
    fn the_names_are_all_there() {
        assert_eq!(T_NAMES.len(), T::Calibration as usize + 1);
        assert_eq!(C_NAMES.len(), C::MergeOtherPages as usize + 1);
        assert_eq!(W_NAMES.len(), W::AheadEach as usize + 1);
    }

    #[test]
    fn a_watched_call_is_counted_with_its_longest_job() {
        let seen = Seen::new();
        let (a, b) = (seen.job(|| std::thread::sleep(std::time::Duration::from_millis(1))), seen.job(|| {}));
        a();
        b();
        seen.done(W::AheadEach, 2);
        let w = &WIDE[W::AheadEach as usize];
        assert_eq!(w[0].load(Relaxed), 1);
        assert!(w[3].load(Relaxed) >= 1_000_000);
        // Both ran on the calling thread: no kept thread started one.
        assert_eq!(w[5].load(Relaxed), 1);
    }
}
