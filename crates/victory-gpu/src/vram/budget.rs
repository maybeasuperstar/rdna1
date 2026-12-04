//! The card's budget as the system gives it, and the one state every
//! regulator reads (replaces `resource::over_cap`'s percent bands,
//! `host::vram_keep`, `pool::spares` and the VRAM half of
//! `host::shared_pressure`).
//!
//! The system moves this process's budget while the title runs (it fell from
//! 11,242 MB to some 10,300 MB with the first world frame in runs 179 to
//! 185), so the number is sampled again whenever the system says it changed
//! ([`refresh_if_due`] waits on the event
//! `RegisterVideoMemoryBudgetChangeNotificationEvent` signals) and at least
//! every [`REFRESH_MS`].
//!
//! The state has hysteresis, so a use near a threshold does not toggle the
//! policy of every reader each sample:
//!
//! | state      | enters at           | leaves below   |
//! |------------|---------------------|----------------|
//! | `Normal`   | (start)             |                |
//! | `Tight`    | 92 % of the budget  | 87 %           |
//! | `Critical` | budget less 3 %     | 92 %           |

use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};

use super::ledger::{self, Class};

/// How the card's use compares with its budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum VramState {
    Normal = 0,
    Tight = 1,
    Critical = 2,
}

impl VramState {
    fn from_u8(n: u8) -> Self {
        match n {
            1 => Self::Tight,
            2 => Self::Critical,
            _ => Self::Normal,
        }
    }
}

/// The most of the budget the process may use: budget less 3 %. The system
/// moves what does not fit past the budget into the PC's memory, which ended
/// runs 20 and 24 and put 12.87 ms a frame into the paging fence.
pub(crate) const fn hard_cap(budget: u64) -> u64 {
    budget - budget / 100 * 3
}

/// Where `Tight` begins: 92 % of the budget.
pub(crate) const fn soft_cap(budget: u64) -> u64 {
    budget / 100 * 92
}

/// Below this `Tight` ends: 87 % of the budget.
const fn tight_exit(budget: u64) -> u64 {
    budget / 100 * 87
}

/// The state after `used` bytes of `budget` while it was `prev`.
pub(crate) fn next_state(prev: VramState, used: u64, budget: u64) -> VramState {
    if budget == 0 {
        return VramState::Normal;
    }
    let (soft, hard) = (soft_cap(budget), hard_cap(budget));
    match prev {
        _ if used >= hard => VramState::Critical,
        VramState::Critical if used >= soft => VramState::Critical,
        VramState::Critical | VramState::Tight if used < tight_exit(budget) => VramState::Normal,
        VramState::Critical | VramState::Tight => VramState::Tight,
        VramState::Normal if used >= soft => VramState::Tight,
        VramState::Normal => VramState::Normal,
    }
}

/// What the system said at the last look: `[budget, used, shared_budget,
/// shared_used]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) budget: u64,
    pub(crate) used: u64,
    pub(crate) shared_budget: u64,
    pub(crate) shared_used: u64,
    /// What the ledger held when the system was asked (`None`: not known, as in a
    /// sample made by hand). `used` knows nothing of what was made after.
    pub(crate) ledger: Option<u64>,
}

impl Sample {
    fn of(video: [u64; 4]) -> Self {
        Self { budget: video[0], used: video[1], shared_budget: video[2], shared_used: video[3], ledger: None }
    }

    /// What the ledger gained since the look (a block of the pool, a texture, a copy
    /// admitted by a gate after it): the system's `used` has not seen it yet. Never
    /// negative: what was let go since is not credited until the next look (the
    /// gates err toward refusing).
    pub(crate) fn pending(&self) -> u64 {
        self.pending_at(ledger::snapshot().total())
    }

    fn pending_at(&self, ledger_now: u64) -> u64 {
        self.ledger.map_or(0, |at| ledger_now.saturating_sub(at))
    }
}

/// The card's use as every gate of admission reads it: the system's `used` at the look
/// plus what the ledger gained since (`pending`). Counts the most `pending` seen.
pub(crate) fn effective_used(sample: Sample) -> u64 {
    let pending = sample.pending();
    PENDING_MAX.fetch_max(pending, Relaxed);
    sample.used.saturating_add(pending)
}

/// A gate refused what the sample's own `used` would have admitted.
pub(crate) fn note_refused_by_pending() {
    REFUSED_BY_PENDING.fetch_add(1, Relaxed);
}

/// For the log: gate refusals by what was admitted after the sample, and the most bytes of
/// that a gate saw.
pub(crate) fn pending_stats() -> (u64, u64) {
    (REFUSED_BY_PENDING.load(Relaxed), PENDING_MAX.load(Relaxed))
}

static SAMPLE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// The ledger's total when `SAMPLE` was taken (`NO_LEDGER`: none yet).
static SAMPLE_LEDGER: AtomicU64 = AtomicU64::new(NO_LEDGER);
const NO_LEDGER: u64 = u64::MAX;
/// Gate refusals that the sample's own `used` would have admitted, and the most bytes
/// admitted after a sample that a gate counted (`pending`).
static REFUSED_BY_PENDING: AtomicU64 = AtomicU64::new(0);
static PENDING_MAX: AtomicU64 = AtomicU64::new(0);
static STATE: AtomicU8 = AtomicU8::new(0);
/// Milliseconds ([`crate::host::now_ms`], from 1) of the last sample.
static LAST_MS: AtomicU64 = AtomicU64::new(0);
/// How often the state changed, for the log line and the tests.
static CHANGES: AtomicU32 = AtomicU32::new(0);

/// A sample is at most this old (milliseconds) when a reader that has none of
/// its own asks.
const REFRESH_MS: u64 = 100;

/// The last sample.
pub(crate) fn sample() -> Sample {
    Sample {
        budget: SAMPLE[0].load(Relaxed),
        used: SAMPLE[1].load(Relaxed),
        shared_budget: SAMPLE[2].load(Relaxed),
        shared_used: SAMPLE[3].load(Relaxed),
        ledger: Some(SAMPLE_LEDGER.load(Relaxed)).filter(|&l| l != NO_LEDGER),
    }
}

/// Takes `video` (as [`crate::host::Host::video_memory`] says it) as the
/// newest sample and moves the state by it. `None` (no adapter) leaves
/// everything as it was. Lock-free: readers on any thread may call it.
pub(crate) fn observe(video: Option<[u64; 4]>) -> Sample {
    let Some(video) = video else {
        return sample();
    };
    let mut now = Sample::of(video);
    let snapshot = ledger::snapshot();
    now.ledger = Some(snapshot.total());
    for (cell, v) in SAMPLE.iter().zip(video) {
        cell.store(v, Relaxed);
    }
    SAMPLE_LEDGER.store(snapshot.total(), Relaxed);
    LAST_MS.store(crate::host::now_ms().max(1), Relaxed);
    let prev = VramState::from_u8(STATE.load(Relaxed));
    let next = next_state(prev, now.used, now.budget);
    if next != prev && STATE.compare_exchange(prev as u8, next as u8, Relaxed, Relaxed).is_ok() {
        CHANGES.fetch_add(1, Relaxed);
        tracing::info!(
            from = ?prev,
            to = ?next,
            used_mb = now.used >> 20,
            budget_mb = now.budget >> 20,
            hard_cap_mb = hard_cap(now.budget) >> 20,
            targets_mb = snapshot.get(Class::Targets) >> 20,
            frame_buffers_mb = snapshot.get(Class::FrameBuffers) >> 20,
            scratch_mb = snapshot.get(Class::Scratch) >> 20,
            textures_mb = snapshot.textures() >> 20,
            frame = crate::frame::current(),
            "card memory state"
        );
    }
    now
}

/// Looks at the system's numbers now ([`observe`]).
pub(crate) fn refresh() -> Sample {
    observe(crate::host::host().and_then(|h| h.video_memory()))
}

/// [`refresh`] if the last sample is [`REFRESH_MS`] old or the system has
/// said the budget moved. One thread looks; the others keep what they read.
pub(crate) fn refresh_if_due() -> Sample {
    let now = crate::host::now_ms().max(1);
    let last = LAST_MS.load(Relaxed);
    let moved = notifier::signalled();
    if !moved && last != 0 && now.saturating_sub(last) < REFRESH_MS {
        return sample();
    }
    // (One thread looks: the one that moves the time on.)
    if LAST_MS.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return sample();
    }
    notifier::ensure();
    refresh()
}

/// The state, from a sample at most [`REFRESH_MS`] old.
pub(crate) fn state() -> VramState {
    refresh_if_due();
    VramState::from_u8(STATE.load(Relaxed))
}

/// The state at the last sample, without looking.
pub(crate) fn state_now() -> VramState {
    VramState::from_u8(STATE.load(Relaxed))
}

/// The most bytes of textures the card can hold with everything else it
/// holds as it is: the hard cap, less the render targets, the buffer copies
/// and the scratch, and less what the driver takes that no counter names
/// ([`driver_slack`]).
pub(crate) fn tex_quota(sample: Sample) -> u64 {
    if sample.budget == 0 {
        return u64::MAX;
    }
    let l = ledger::snapshot();
    quota_by(
        hard_cap(sample.budget),
        [l.get(Class::Targets), l.get(Class::FrameBuffers), l.get(Class::Scratch), driver_slack(sample, &l)],
        floors(),
    )
}

/// The quota by its numbers: `hard_cap` less `[targets, frame buffers,
/// scratch, driver slack]`, each of the first, second and last at least its
/// floor when there are floors ([`floors`]).
fn quota_by(hard_cap: u64, held: [u64; 4], floors: Option<Floors>) -> u64 {
    let [targets, frame_buffers, scratch, slack] = held;
    let (targets, frame_buffers, slack) = match floors {
        Some(f) => (targets.max(f.targets), frame_buffers.max(f.frame_buffers), slack.max(f.slack)),
        None => (targets, frame_buffers, slack),
    };
    hard_cap.saturating_sub(targets.saturating_add(frame_buffers).saturating_add(scratch).saturating_add(slack))
}

/// What the quota expects the other classes to hold: the render targets, the
/// buffer copies and the driver's slack of a world, which are made after the
/// first textures (run fase2a3: 2.6 GB of textures were admitted while the
/// targets stood at 0.73 GB and the frame buffers at 0.38 GB, and the card
/// went `Tight` and `Critical` a second after the world's first frame, never
/// to leave it). With the floors the quota is what the card can hold of
/// textures *when the world has made its own*.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Floors {
    pub targets: u64,
    pub frame_buffers: u64,
    pub slack: u64,
}

/// The floors, if on: `VICTORY_QUOTA_FLOORS=1` (off by default until approved:
/// it changes `DESIGN-FASE1-VRAM.md` §3.2), with `VICTORY_QUOTA_TARGETS_MB`
/// (1843, 1.8 GB), `VICTORY_QUOTA_FRAME_BUFFERS_MB` (512) and
/// `VICTORY_QUOTA_SLACK_MB` (1126, 1.1 GB), the values of runs fase2a to
/// fase2a3. The quota is the one every reader of it asks: the gate for a new
/// block of the pool, [`admit_texture`] and [`keep_policy`]'s excess.
pub(crate) fn floors() -> Option<Floors> {
    static FLOORS: std::sync::OnceLock<Option<Floors>> = std::sync::OnceLock::new();
    *FLOORS.get_or_init(|| {
        let on = std::env::var("VICTORY_QUOTA_FLOORS").is_ok_and(|v| v.trim() == "1");
        let mb = |name: &str, default: u64| {
            std::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default) << 20
        };
        let floors = on.then(|| Floors {
            targets: mb("VICTORY_QUOTA_TARGETS_MB", 1843),
            frame_buffers: mb("VICTORY_QUOTA_FRAME_BUFFERS_MB", 512),
            slack: mb("VICTORY_QUOTA_SLACK_MB", 1126),
        });
        tracing::info!(?floors, "texture quota floors (VICTORY_QUOTA_FLOORS=1 turns them on)");
        floors
    })
}

/// What the card's use holds that the ledger does not name (pipelines,
/// command buffers, alignment, the swap chain), at most 1.5 GiB. (Runs
/// fase2a/2a1/2a2 measured 1.05–1.16 GB with no owner, steady; the earlier
/// 512 MiB ceiling hid two thirds of it from [`tex_quota`].)
pub(crate) fn driver_slack(sample: Sample, l: &ledger::Snapshot) -> u64 {
    const MOST: u64 = 1536 << 20;
    // (Against what the ledger held when the system was asked: with the ledger of now, a
    // block admitted since would shrink the slack by its size and widen the quota by it.)
    sample.used.saturating_sub(sample.ledger.unwrap_or_else(|| l.total())).min(MOST)
}

/// Whether one more host copy of a texture the title fills may be made:
/// the card is not `Critical`, the textures held (less the free blocks of
/// the pool, which new textures take first) stay within [`tex_quota`], and
/// the card's use stays under the hard cap. `sample` is the caller's look at
/// the card (as fresh as it asked for).
pub(crate) fn admit_texture(sample: Sample, bytes: u64) -> bool {
    if sample.budget == 0 {
        return true;
    }
    let state = VramState::from_u8(STATE.load(Relaxed));
    if state == VramState::Critical {
        return false;
    }
    let l = ledger::snapshot();
    let free = crate::pool::texture_room();
    // The pool's free blocks are already in the card's use. (The state reads
    // the use raw; the pool keeps at most `pool::TEXTURE_KEPT` empty blocks of
    // 16 MiB, so the two bases differ by 128 MiB, 2.5 % of a 5 GiB budget, at
    // most, where they differed by 4 GiB with the blocks of 64 MiB.)
    let used = sample.used.saturating_sub(free);
    let held = l.textures().saturating_sub(free);
    let pending = sample.pending_at(l.total());
    PENDING_MAX.fetch_max(pending, Relaxed);
    gate(state, sample.budget, used, pending, held, bytes, tex_quota(sample))
}

/// [`admits`] with what was admitted since the look: the card's use is `used` plus `pending`
/// (the system's number is one look a frame old, and a gate that did not count what the
/// others let in after it passed N blocks at once: the pool went from 39 to 80 blocks in
/// 30 s, `Normal` to `Critical` in one frame). The state is the worse of the look's and what
/// that use makes it. A refusal the look alone would not make is counted.
fn gate(state: VramState, budget: u64, used: u64, pending: u64, held: u64, bytes: u64, quota: u64) -> bool {
    let now = used.saturating_add(pending);
    let state_now = state.max(next_state(state, now, budget));
    let admitted = admits(state_now, budget, now, held, bytes, quota);
    if !admitted && admits(state, budget, used, held, bytes, quota) {
        note_refused_by_pending();
    }
    admitted
}

/// [`admit_texture`]'s rule, by its numbers: `used` the card's use and `held`
/// the bytes of textures (less the pool's free blocks), `quota` from
/// [`tex_quota`]. `Critical` admits none. `Tight` admits only while the card
/// stays under 92 % of its budget ([`soft_cap`]): the policy lets go down to
/// 87 % in `Tight` ([`keep_policy`]), and admitting up to the hard cap there
/// made the textures go and come back at once (some 800 MB a minute made
/// again in run fase1b, against 111 with the card over its use).
fn admits(state: VramState, budget: u64, used: u64, held: u64, bytes: u64, quota: u64) -> bool {
    if state == VramState::Critical {
        return false;
    }
    if state == VramState::Tight && used.saturating_add(bytes) >= soft_cap(budget) {
        return false;
    }
    held.saturating_add(bytes) <= quota && used.saturating_add(bytes) < hard_cap(budget)
}

/// [`admits`] for a slot the card reads when `VICTORY_READ_HOT_ADMIT` is on: `Tight` is not a
/// reason to refuse below the hard cap (97 %); `Critical`, the quota and the hard cap still are.
fn admits_hot(state: VramState, budget: u64, used: u64, held: u64, bytes: u64, quota: u64) -> bool {
    if state == VramState::Critical {
        return false;
    }
    held.saturating_add(bytes) <= quota && used.saturating_add(bytes) < hard_cap(budget)
}

/// Whether a hot slot's texture of `bytes` may be made past the soft cap: `extra` is what this pass
/// already admitted so by the key (the sample is the last look at the card), and the answer is the
/// card's use with it if so.
pub(crate) fn admit_hot_texture(sample: Sample, extra: u64, bytes: u64) -> Option<u64> {
    if sample.budget == 0 {
        return None;
    }
    let state = VramState::from_u8(STATE.load(Relaxed));
    let l = ledger::snapshot();
    let free = crate::pool::texture_room();
    // (What was admitted since the look, by this pass or by others: the larger of the two,
    // for what the pass admitted is in the ledger's too.)
    let pending = sample.pending_at(l.total());
    PENDING_MAX.fetch_max(pending, Relaxed);
    let used = sample.used.saturating_sub(free).saturating_add(extra.max(pending));
    let held = l.textures().saturating_sub(free).saturating_add(extra);
    admits_hot(state, sample.budget, used, held, bytes, tex_quota(sample)).then_some(used.saturating_add(bytes))
}

/// Whether a card copy of a title buffer (or another frame buffer) of `size`
/// bytes may be made: the card is not `Critical` and its use with the copy
/// stays under the hard cap.
pub(crate) fn admit_frame_buffer(sample: Sample, size: u64) -> bool {
    if sample.budget == 0 {
        return true;
    }
    if VramState::from_u8(STATE.load(Relaxed)) == VramState::Critical {
        return false;
    }
    let (used, pending) = (sample.used, sample.pending());
    PENDING_MAX.fetch_max(pending, Relaxed);
    let admitted = used.saturating_add(pending).saturating_add(size) < hard_cap(sample.budget);
    if !admitted && used.saturating_add(size) < hard_cap(sample.budget) {
        note_refused_by_pending();
    }
    admitted
}

/// How long host copies of textures the title fills must have been idle to be
/// let go, in milliseconds, and how many bytes of them go at most (the
/// longest idle first). `used` is the card's use less the pool's free blocks;
/// `over_quota` the bytes of textures held past [`tex_quota`].
///
/// `Normal`: none but those of ten minutes. `Tight` and `Critical`: those
/// idle 5 s and 3 s, enough to come down to 87 % and to 90 % of the budget
/// (the targets lie at the edge of the state: `Tight` is left below 87 %,
/// `Critical` below 92 %, so letting go to those does not flip the state by
/// itself, and in `Critical` 90 % lets it down to `Tight`, where textures are
/// admitted again; to exactly 92 % it would stay `Critical`, which refuses
/// them all)
/// (by those times everything idle for 2.5 s went from 75 % of the budget on:
/// 61,000 of them in the first 300 s of session play-1125-0203, of which
/// 13,000 were made and uploaded again), and at least what is over the quota.
pub(crate) fn keep_policy(state: VramState, budget: u64, used: u64, over_quota: u64) -> (u64, u64) {
    const KEPT_MS: u64 = 600_000;
    const TIGHT_MS: u64 = 5_000;
    const CRITICAL_MS: u64 = 3_000;
    if budget == 0 {
        return (TIGHT_MS, u64::MAX);
    }
    let share = |percent: u64| budget / 100 * percent;
    match state {
        VramState::Normal => (KEPT_MS, u64::MAX),
        VramState::Tight => (TIGHT_MS, used.saturating_sub(share(87)).max(over_quota)),
        VramState::Critical => (CRITICAL_MS, used.saturating_sub(share(90)).max(over_quota)),
    }
}

/// The system's event for budget changes: signalled when it moves the
/// budget, so the state follows at once and not up to [`REFRESH_MS`] later.
mod notifier {
    use std::sync::OnceLock;

    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    use super::AtomicI64;
    use super::Relaxed;

    /// The event, or -1: none (no adapter, or the system refused).
    static EVENT: AtomicI64 = AtomicI64::new(0);
    static TRIED: OnceLock<()> = OnceLock::new();

    /// Registers the event once, when the host has an adapter.
    pub(super) fn ensure() {
        if TRIED.get().is_some() {
            return;
        }
        let Some(adapter) = crate::host::host().and_then(|h| h.adapter()) else {
            return;
        };
        let _ = TRIED.set(());
        // SAFETY: a plain event of our own; the system signals it for as long
        // as the process lives (never unregistered).
        let registered = unsafe {
            let event = CreateEventW(None, false, false, None);
            event.and_then(|event| adapter.RegisterVideoMemoryBudgetChangeNotificationEvent(event).map(|_| event))
        };
        match registered {
            Ok(event) => EVENT.store(event.0 as i64, Relaxed),
            Err(e) => {
                tracing::warn!(error = %e, "no event for the card's budget changes; it is sampled every 100 ms");
                EVENT.store(-1, Relaxed);
            }
        }
    }

    /// Whether the system moved the budget since the last call.
    pub(super) fn signalled() -> bool {
        let event = EVENT.load(Relaxed);
        if event <= 0 {
            return false;
        }
        // SAFETY: a live event handle, a plain wait of no time.
        unsafe { WaitForSingleObject(HANDLE(event as isize as *mut _), 0) == WAIT_OBJECT_0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: u64 = 1000;

    #[test]
    fn the_caps_are_three_and_eight_percent_below_the_budget() {
        assert_eq!(hard_cap(B), 970);
        assert_eq!(soft_cap(B), 920);
        assert_eq!(hard_cap(0), 0);
    }

    #[test]
    fn the_state_enters_late_and_leaves_early() {
        use VramState::*;
        assert_eq!(next_state(Normal, 919, B), Normal);
        assert_eq!(next_state(Normal, 920, B), Tight);
        // Tight holds until 87 %.
        assert_eq!(next_state(Tight, 900, B), Tight);
        assert_eq!(next_state(Tight, 870, B), Tight);
        assert_eq!(next_state(Tight, 869, B), Normal);
        // Critical from the hard cap, and until 92 %.
        assert_eq!(next_state(Normal, 970, B), Critical);
        assert_eq!(next_state(Tight, 970, B), Critical);
        assert_eq!(next_state(Critical, 960, B), Critical);
        assert_eq!(next_state(Critical, 920, B), Critical);
        assert_eq!(next_state(Critical, 919, B), Tight);
        // No budget, no pressure.
        assert_eq!(next_state(Critical, 5, 0), Normal);
    }

    #[test]
    fn a_use_that_hovers_does_not_toggle_the_state() {
        let mut state = VramState::Normal;
        let mut flips = 0;
        for used in [915, 921, 918, 925, 905, 921, 899, 915, 880, 872, 921] {
            let next = next_state(state, used, B);
            flips += usize::from(next != state);
            state = next;
        }
        // Normal -> Tight once; it never got below 87 %.
        assert_eq!((flips, state), (1, VramState::Tight));
    }

    #[test]
    fn nothing_is_let_go_while_the_card_has_room() {
        use VramState::*;
        let gib = 1 << 30;
        assert_eq!(keep_policy(Normal, 100 * gib, 84 * gib, 0).0, 600_000);
        assert_eq!(keep_policy(Normal, 100 * gib, 84 * gib, 0).1, u64::MAX);
        // Tight: idle 5 s, down to 87 %.
        assert_eq!(keep_policy(Tight, 100 * gib, 92 * gib, 0), (5_000, 5 * gib));
        // Critical: idle 3 s, down to 90 %.
        assert_eq!(keep_policy(Critical, 100 * gib, 98 * gib, 0), (3_000, 8 * gib));
        // What is over the quota goes at least.
        assert_eq!(keep_policy(Tight, 100 * gib, 80 * gib, 3 * gib), (5_000, 3 * gib));
        assert_eq!(keep_policy(Normal, 0, 7, 0).0, 5_000);
    }

    #[test]
    fn letting_go_to_the_targets_does_not_flip_the_state_by_itself_and_frees_critical() {
        use VramState::*;
        // (Whole percents of 100 units, as the state reads the use.)
        let b = 100u64;
        for (state, used) in [(Tight, 93), (Tight, 96), (Critical, 98), (Critical, 100)] {
            let (_, most) = keep_policy(state, b, used, 0);
            let after = used - most.min(used);
            let next = next_state(state, after, b);
            match state {
                // Down to 87 %: still Tight (it leaves below 87 %), so the
                // policy does not toggle to Normal and back.
                Tight => assert_eq!((after, next), (87, Tight)),
                // Down to 90 %: Critical leaves below 92 %, so it is Tight
                // and admits again; 92 % would have held it Critical.
                _ => assert_eq!((after, next), (90, Tight)),
            }
        }
        assert_eq!(next_state(Critical, 92, b), Critical);
    }

    /// The key for the slots the card reads (`VICTORY_READ_HOT_ADMIT`): `Tight` admits up to the hard cap
    /// (97 %), where the ordinary rule stops at the soft cap (92 %); `Critical`, the quota and the hard
    /// cap refuse all the same.
    #[test]
    fn the_hot_rule_admits_past_the_soft_cap_but_not_past_the_hard_one() {
        use VramState::*;
        let q = u64::MAX;
        // 930 of 1000 is past the soft cap (920) and under the hard cap (970).
        assert!(!admits(Tight, B, 930, 300, 10, q));
        assert!(admits_hot(Tight, B, 930, 300, 10, q));
        assert!(admits_hot(Tight, B, 960, 300, 9, q));
        assert!(!admits_hot(Tight, B, 960, 300, 10, q), "the hard cap");
        assert!(!admits_hot(Critical, B, 100, 0, 1, q), "critical");
        assert!(!admits_hot(Tight, B, 930, 995, 10, 1000), "the quota");
        assert!(admits_hot(Normal, B, 800, 300, 100, q));
    }

    #[test]
    fn tight_admits_textures_only_under_the_soft_cap() {
        use VramState::*;
        let q = u64::MAX;
        // Normal and Tight: under the caps and within the quota.
        assert!(admits(Normal, B, 800, 300, 100, q));
        assert!(admits(Tight, B, 880, 300, 39, q));
        // Tight stops at 92 % (920), where Normal goes on to the hard cap.
        assert!(!admits(Tight, B, 880, 300, 40, q));
        assert!(!admits(Tight, B, 930, 300, 1, q));
        assert!(admits(Normal, B, 880, 300, 60, q));
        // Critical admits none; the quota still holds.
        assert!(!admits(Critical, B, 100, 0, 1, q));
        assert!(!admits(Normal, B, 100, 950, 51, 1000));
        assert!(admits(Normal, B, 100, 950, 50, 1000));
    }

    /// The quota expects the targets, the buffer copies and the slack of a
    /// world before they are made: none of the three is counted below its floor.
    #[test]
    fn the_quota_counts_the_others_at_their_floors() {
        const G: u64 = 1 << 30;
        let hard = 4_950 * (1 << 20);
        let floors = Floors { targets: 1_843 << 20, frame_buffers: 512 << 20, slack: 1_126 << 20 };
        // The world's first frame (run fase2a3): targets 0.73, buffers 0.38,
        // scratch 0.11, slack 0.74 GB. As counted, 2.9 GB of room; with the
        // floors, what is left when the world is all made.
        let early = [750 << 20, 390 << 20, 110 << 20, 760 << 20];
        let free = quota_by(hard, early, None);
        let expected = quota_by(hard, early, Some(floors));
        assert!(free > 2 * G, "{free}");
        assert_eq!(expected, hard - ((1_843 + 512 + 110 + 1_126) << 20));
        assert!(expected < 1_400 << 20 && expected > 1_300 << 20, "about 1.3 GB: {expected}");
        // Past the floors the numbers stand: a world with more than the floor.
        let big = [2_000 << 20, 600 << 20, 300 << 20, 1_500 << 20];
        assert_eq!(quota_by(hard, big, Some(floors)), quota_by(hard, big, None));
        // Scratch has no floor: it is counted as it is.
        assert_eq!(
            quota_by(hard, [0, 0, 100 << 20, 0], Some(floors)) + (100 << 20),
            quota_by(hard, [0, 0, 0, 0], Some(floors))
        );
        // Never below nothing.
        assert_eq!(quota_by(1 << 20, big, Some(floors)), 0);
    }

    #[test]
    fn a_card_without_a_budget_admits_everything() {
        let none = Sample::default();
        assert!(admit_frame_buffer(none, 1 << 40));
        assert!(admit_texture(none, 1 << 40));
        assert_eq!(tex_quota(none), u64::MAX);
    }

    /// N admissions one after another with no new look at the card stop at the soft cap (the
    /// one that crosses it is the last): what each admitted is `pending` to the next.
    #[test]
    fn admissions_without_a_new_sample_stop_at_the_soft_cap() {
        let before = pending_stats().0;
        let sample = Sample { budget: B, used: 700, ledger: Some(700), ..Sample::default() };
        let (mut ledger_now, mut admitted) = (700u64, 0u64);
        for _ in 0..100 {
            if !gate(VramState::Normal, B, sample.used, sample.pending_at(ledger_now), 300, 10, u64::MAX) {
                break;
            }
            ledger_now += 10;
            admitted += 1;
        }
        // 700 + 10 n: the use reaches 920 with the 22nd and the 23rd is refused (at most one
        // admission past the cap).
        assert_eq!(admitted, 22);
        assert!(sample.used + admitted * 10 >= soft_cap(B) && sample.used + (admitted - 1) * 10 < soft_cap(B));
        // The look's own number would have admitted every one of the hundred.
        assert!(admits(VramState::Normal, B, sample.used, 300, 10, u64::MAX));
        assert!(pending_stats().0 > before, "the refusal is counted");
        // With a new look (the ledger as it was then) the count starts again.
        let again = Sample { ledger: Some(ledger_now), used: 930, ..sample };
        assert_eq!(again.pending_at(ledger_now), 0);
    }

    /// What the ledger lost since the look is not credited (never a negative `pending`), and a
    /// sample made by hand knows no ledger.
    #[test]
    fn pending_is_what_the_ledger_gained_and_never_less() {
        let s = Sample { budget: B, used: 500, ledger: Some(400), ..Sample::default() };
        assert_eq!((s.pending_at(450), s.pending_at(400), s.pending_at(100)), (50, 0, 0));
        assert_eq!(Sample::default().pending_at(1 << 40), 0);
    }

    /// The driver's slack is `used` less the ledger *of the look*: with the ledger of now a
    /// block admitted since would shrink it, and the quota would grow by what the block took.
    #[test]
    fn the_slack_is_read_against_the_ledger_of_the_look() {
        let l = ledger::Snapshot::of([100, 100, 100, 100, 100, 100]); // 600 now
        let s = Sample { budget: B, used: 700, ledger: Some(500), ..Sample::default() };
        assert_eq!(driver_slack(s, &l), 200);
        let by_hand = Sample { ledger: None, ..s };
        assert_eq!(driver_slack(by_hand, &l), 100);
    }

    #[test]
    fn frame_buffers_stop_at_the_hard_cap() {
        let s = Sample { budget: B, used: 900, ..Sample::default() };
        // The state is whatever the other tests left it; these are no
        // Critical, but the cap is by the sample.
        if state_now() != VramState::Critical {
            assert!(admit_frame_buffer(s, 69));
            assert!(!admit_frame_buffer(s, 70));
        }
    }
}
