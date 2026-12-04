//! Cleaning of the host descriptor heap's `kept` (Fase 1, package 2A.3).
//!
//! A slot of `HostHeap` holds the host resource it views (`kept`), so that a
//! slot the title has not rewritten may still be read after the title let the
//! texture go. Run fase2a2 found 1.3-1.8 GB of textures idle by time that
//! only such slots held. Whether they are idle is known for textures a draw
//! reads through a table (the read goes by `hosted`), not for those a shader
//! picks by index alone: nothing on the CPU sees that read.
//!
//! So the cleaning takes only textures all of whose slots a draw read through
//! a table at some time (`HostHeap::tabled_read_at`), none for 3 s
//! (`visible`); the others (`blind`, and those no placed-slot index names,
//! `unindexed`) are counted and left alone. (The first definition asked for a
//! read within the last 240 frames of a texture idle for 3 s, and found none
//! in 353 looks of run fase2a3; the sweep now also says how the slots were
//! read, and how long ago: [`Read`], [`AGES_MS`].) A cleaned slot shows the neutral texture (as a slot the title
//! streamed out does); the host copy is let go by `resource::let_go_idle` once
//! nothing else names its resource; a draw that reads the slot again makes it
//! again (`reactivated`).
//!
//! Leaf: atomics and mutexes of its own only; no D3D12 creation, no
//! `retire`, no lock of the host held while one of these is.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the cleaning runs (`VICTORY_KEPT_CLEAN=1`; unset or anything else:
/// off, only the counters). Off by default: the textures a shader reads only
/// by index are blind to it, so a cleaned slot there is a grey texture for
/// good until a detector of such reads exists (`DESIGN-DETECTOR-LEITURA.md`).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_KEPT_CLEAN").is_some_and(|v| v == "1"))
}

/// The most textures one look of the sweep cleans.
pub(crate) const PASS_TEXTURES: usize = 256;

/// A neutralized slot never made again for this long is the detector of a
/// grey texture on the screen.
const NEVER_BACK_MS: u64 = 30_000;

/// Textures (count, bytes) of one look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub count: u64,
    pub bytes: u64,
}

impl Tally {
    pub(crate) fn add(&mut self, bytes: u64) {
        self.count += 1;
        self.bytes += bytes;
    }
}

/// An idle texture whose host copy only something else than a list holds:
/// the title texture's address, where its memory starts (the key of the index
/// of the slots that view it) and the host copy's bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    pub at: usize,
    pub start: u64,
    pub bytes: u64,
    /// A piece of a block of the pool (else a texture of its own).
    pub pooled: bool,
    /// The block it is cut from, if it is cut from one (`vram::low` lowers a heap by its pieces).
    pub block: Option<usize>,
    /// Made level by level from the pool of tiles (its memory is not its own).
    pub tiled: bool,
}

/// What the sweep learnt of one held texture from the flags the shaders store, for
/// [`super::low`]: whether every slot that views it is cold, and the latest flag of any of them
/// (tenths of a second; 0: never).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cold {
    pub cold: bool,
    pub last_read: u32,
}

/// How a draw read the slots that view a texture, through a table, ever (the
/// stamp `HostHeap::tabled_read_at` keeps, tenths of a second, 0: never).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    /// Every slot was read through a table at some time: a candidate (the
    /// title reads the texture through tables).
    All = 0,
    /// Some were, some never: a shader may pick the others by index, unseen.
    Some = 1,
    /// None was read, but a table that holds one was made.
    OnlyMade = 2,
    /// No table ever held them.
    None = 3,
}

/// One slot's tables record: when a draw last read it (tenths of a second,
/// 0: never), and whether a table that holds it was ever made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SlotRead {
    pub read_at: u32,
    pub made: bool,
}

/// How the slots of a texture were read and, if any was, how long ago the
/// last read of any of them was (ms), at `now` (tenths of a second).
pub(crate) fn classify(slots: &[SlotRead], now: u32) -> (Read, Option<u64>) {
    let read = slots.iter().filter(|s| s.read_at != 0).count();
    let latest = slots.iter().map(|s| s.read_at).max().filter(|&at| at != 0);
    let age = latest.map(|at| u64::from(now.saturating_sub(at)) * 100);
    let class = if slots.is_empty() || read == 0 {
        if slots.iter().any(|s| s.made) { Read::OnlyMade } else { Read::None }
    } else if read == slots.len() {
        Read::All
    } else {
        Read::Some
    };
    (class, age)
}

/// Upper bounds (ms) of the buckets of "time since the last read through a
/// table"; the last bucket is everything older.
pub(crate) const AGES_MS: [u64; 5] = [3_000, 10_000, 30_000, 60_000, 300_000];

pub(crate) fn age_bucket(ms: u64) -> usize {
    AGES_MS.iter().position(|&limit| ms < limit).unwrap_or(AGES_MS.len())
}

/// The bucket of a texture of `n` slots: 1, 2, 3-4, 5 or more.
pub(crate) fn slots_bucket(n: usize) -> usize {
    match n {
        0 | 1 => 0,
        2 => 1,
        3 | 4 => 2,
        _ => 3,
    }
}

/// What one look of the sweep found among the textures idle by time that
/// only something else than a list holds.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pass {
    /// Every slot that holds them was read through a table at some time and
    /// none for 3 s, and none is pending: candidates.
    pub visible: Tally,
    /// Not every slot was ever read through a table: a shader may pick one by
    /// index, unseen. Not touched.
    pub blind: Tally,
    /// Every slot was read through a table, but one was lately (under 3 s),
    /// or a slot waits in the queue of textures or for a flip.
    pub pending: Tally,
    /// No placed-slot index names them (a texture that is no placed one, a
    /// holder that is no title slot).
    pub unindexed: Tally,
    /// Cleaned in this look (all their slots neutralized), and the slots.
    pub cleaned: Tally,
    pub slots: u64,
    /// What nothing that stores flags read (the card, cold for the cold time, and no table
    /// for 3 s): what the cleaning of the detector would let go with the gate open, and its
    /// slots (counted with the cleaning off too: the simulation).
    pub would: Tally,
    pub would_slots: u64,
    /// The indexed textures by [`Read`] and by whether they are pieces of the
    /// pool (`[class][pooled]`).
    pub read: [[Tally; 2]; 4],
    /// Of those some slot of which was read: by [`age_bucket`] of the last read.
    pub age: [Tally; 6],
    /// The indexed textures by [`slots_bucket`].
    pub slots_per: [u64; 4],
}

impl Pass {
    /// Notes an indexed texture of `bytes` bytes (`pooled`) with `slots`
    /// slots, read as `class`, last read `age` ms ago.
    pub(crate) fn note_read(&mut self, class: Read, age: Option<u64>, slots: usize, bytes: u64, pooled: bool) {
        self.read[class as usize][usize::from(pooled)].add(bytes);
        if let Some(ms) = age {
            self.age[age_bucket(ms)].add(bytes);
        }
        self.slots_per[slots_bucket(slots)] += 1;
    }
}

/// The last look, and how many there were.
static LAST: Mutex<Option<Pass>> = Mutex::new(None);
static LOOKS: AtomicU64 = AtomicU64::new(0);

/// Since the start.
static NEUTRALIZED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3]; // slots, textures, bytes
static REACTIVATED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3]; // count, ms sum, ms max
static RETURNED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4]; // count, bytes, pooled count, pooled bytes

/// Neutralized slots not made again yet: slot -> (tenths of a second it was
/// neutralized at, KiB of its share of the texture).
static SLOTS: Mutex<Option<HashMap<u32, (u32, u32)>>> = Mutex::new(None);

/// Neutral slots the card read again (a flag), put back in the queue first.
static ASKED_BACK: AtomicU64 = AtomicU64::new(0);

/// Textures with a neutralized slot whose host copy is not let go yet.
static TEXTURES: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);

/// Now in tenths of a second at the system's tick (a few nanoseconds: a
/// stamp of every slot a draw reads), never 0 (0 is "never").
pub(crate) fn coarse_tenths() -> u32 {
    ((crate::host::coarse_ms() / 100) as u32).max(1)
}

fn tenths() -> u32 {
    (crate::host::now_ms() / 100) as u32
}

/// The last look's numbers, kept for the report.
pub(crate) fn note_pass(pass: &Pass) {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(*pass);
    LOOKS.fetch_add(1, Relaxed);
    NEUTRALIZED[0].fetch_add(pass.slots, Relaxed);
    NEUTRALIZED[1].fetch_add(pass.cleaned.count, Relaxed);
    NEUTRALIZED[2].fetch_add(pass.cleaned.bytes, Relaxed);
}

/// The last look.
pub(crate) fn last_look() -> Pass {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or_default()
}

/// Slot `slot` was neutralized; `kib` is its share of the texture's bytes.
pub(crate) fn neutralized(slot: u32, kib: u32) {
    SLOTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(slot, (tenths(), kib));
}

/// The texture at `at` has a neutralized slot: its host copy, let go, is the
/// card's memory returned.
pub(crate) fn texture_cleaned(at: usize) {
    TEXTURES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(at, tenths());
}

/// `n` neutral slots were flagged by the card and are due anew.
pub(crate) fn asked_back(n: u64) {
    ASKED_BACK.fetch_add(n, Relaxed);
}

/// Since the start.
pub(crate) fn asked_back_total() -> u64 {
    ASKED_BACK.load(Relaxed)
}

/// Slot `slot` was made again (read again through a table, or written by the
/// title): after how long it showed the neutral texture.
pub(crate) fn reactivated(slot: u32) {
    let since = SLOTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(&slot));
    let Some((since, _)) = since else { return };
    let ms = u64::from(tenths().saturating_sub(since)) * 100;
    REACTIVATED[0].fetch_add(1, Relaxed);
    REACTIVATED[1].fetch_add(ms, Relaxed);
    REACTIVATED[2].fetch_max(ms, Relaxed);
}

/// The host copy of the texture at `at` of `bytes` bytes was let go: if a slot
/// of it had been neutralized, the card got that back (`pooled`: a piece of a
/// block, whose bytes are the card's when the whole block goes).
pub(crate) fn returned(at: usize, bytes: u64, pooled: bool) {
    let was = TEXTURES.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(&at));
    if was.is_none() {
        return;
    }
    RETURNED[0].fetch_add(1, Relaxed);
    RETURNED[1].fetch_add(bytes, Relaxed);
    if pooled {
        RETURNED[2].fetch_add(1, Relaxed);
        RETURNED[3].fetch_add(bytes, Relaxed);
    }
}

/// What the report says: slots neutralized, textures and bytes cleaned;
/// slots made again, the mean and the longest ms they showed the neutral
/// texture; the neutralized slots not made again for [`NEVER_BACK_MS`] (count,
/// KiB) and those still waiting; the host copies let go afterwards (count,
/// bytes, and of those pieces of blocks).
pub(crate) struct Report {
    pub neutralized: [u64; 3],
    pub reactivated: (u64, f64, u64),
    pub never_back: (u64, u64),
    pub waiting: u64,
    pub returned: [u64; 4],
    pub looks: u64,
}

pub(crate) fn report() -> Report {
    let now = tenths();
    let (mut never, mut kib, mut waiting) = (0u64, 0u64, 0u64);
    {
        let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = slots.as_mut() {
            for &(since, k) in m.values() {
                waiting += 1;
                if u64::from(now.saturating_sub(since)) * 100 >= NEVER_BACK_MS {
                    never += 1;
                    kib += u64::from(k);
                }
            }
        }
    }
    // Textures whose host copy was never let go (their slots were made
    // again): forgotten after ten minutes.
    if let Some(m) = TEXTURES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.retain(|_, &mut since| now.saturating_sub(since) < 6000);
    }
    let count = REACTIVATED[0].load(Relaxed);
    Report {
        neutralized: [0, 1, 2].map(|i| NEUTRALIZED[i].load(Relaxed)),
        reactivated: (
            count,
            if count == 0 { 0.0 } else { REACTIVATED[1].load(Relaxed) as f64 / count as f64 },
            REACTIVATED[2].load(Relaxed),
        ),
        never_back: (never, kib << 10),
        waiting,
        returned: [0, 1, 2, 3].map(|i| RETURNED[i].load(Relaxed)),
        looks: LOOKS.load(Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slot neutralized and made again is counted once, with its time; one
    /// never made again is counted as waiting; a host copy let go after a
    /// cleaning is a return, one that was never cleaned is none.
    #[test]
    fn neutralized_slots_are_counted_back_or_waiting() {
        let before = report();
        neutralized(9_000_001, 64);
        neutralized(9_000_002, 128);
        reactivated(9_000_001);
        reactivated(9_000_001); // not twice
        reactivated(9_000_099); // never neutralized
        let after = report();
        assert_eq!(after.reactivated.0, before.reactivated.0 + 1);
        assert_eq!(after.waiting, before.waiting + 1);
        texture_cleaned(0x7000_0000);
        returned(0x7000_0000, 4096, true);
        returned(0x7000_0000, 4096, true); // already counted
        returned(0x7000_0040, 4096, false); // never cleaned
        let end = report();
        assert_eq!(end.returned[0], before.returned[0] + 1);
        assert_eq!(end.returned[1], before.returned[1] + 4096);
        assert_eq!(end.returned[2], before.returned[2] + 1);
        // (Leave the shared table as it was.)
        reactivated(9_000_002);
    }

    /// A texture is read through tables "all", "some" or not by its slots;
    /// the age is that of the latest read of any.
    #[test]
    fn the_read_class_and_the_age_of_a_texture_follow_its_slots() {
        let slot = |read_at, made| SlotRead { read_at, made };
        let now = 1000;
        // All read: the latest was 995 -> 5 tenths = 500 ms ago.
        assert_eq!(classify(&[slot(900, true), slot(995, true)], now), (Read::All, Some(500)));
        // One never read: some.
        assert_eq!(classify(&[slot(900, true), slot(0, true)], now), (Read::Some, Some(10_000)));
        // None read, a table made one: only made; no age.
        assert_eq!(classify(&[slot(0, true), slot(0, false)], now), (Read::OnlyMade, None));
        assert_eq!(classify(&[slot(0, false)], now), (Read::None, None));
        assert_eq!(classify(&[], now), (Read::None, None));
    }

    #[test]
    fn ages_and_slot_counts_go_into_buckets() {
        // 3 s, 10 s, 30 s, 60 s, 5 min, older.
        let got: Vec<usize> = [0, 2_999, 3_000, 9_999, 10_000, 30_000, 59_999, 60_000, 299_999, 300_000, 9_000_000]
            .map(age_bucket)
            .to_vec();
        assert_eq!(got, [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5]);
        assert_eq!([1, 2, 3, 4, 5, 40].map(slots_bucket), [0, 1, 2, 2, 3, 3]);
        let mut pass = Pass::default();
        pass.note_read(Read::Some, Some(12_000), 3, 64 << 10, true);
        pass.note_read(Read::None, None, 1, 1 << 20, false);
        assert_eq!(pass.read[Read::Some as usize][1], Tally { count: 1, bytes: 64 << 10 });
        assert_eq!(pass.read[Read::None as usize][0].count, 1);
        assert_eq!(pass.age[2].count, 1);
        assert_eq!(pass.age.iter().map(|t| t.count).sum::<u64>(), 1, "no read, no age");
        assert_eq!(pass.slots_per, [1, 0, 1, 0]);
    }

    #[test]
    fn a_tally_adds() {
        let mut t = Tally::default();
        t.add(10);
        t.add(5);
        assert_eq!(t, Tally { count: 2, bytes: 15 });
    }
}
