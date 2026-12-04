//! Low residency priority for the textures the card has not read for the cold time
//! (`DESIGN-FASE1-VRAM.md` §3.4, `DESIGN-DETECTOR-LEITURA.md` §11.3), `VICTORY_READ_LOW=1`.
//!
//! When the card is over its budget the system pages out what it likes; without a hint
//! it picks blindly. The read detector ([`super::reads`]) knows which slots no shader
//! read for 30 s, so the textures that only such slots view are told to the system as the
//! first to go: `SetResidencyPriority(LOW)`. Nothing is unmapped and nothing is evicted
//! (`Evict()` is not used: [`super::residency::may_evict`]), so a read of a texture marked
//! wrongly costs the system's paging, not a fault, and the priority goes back to normal
//! when a slot of it is flagged again, when the card is `Normal` again, or when the switch
//! goes off (the A/B phases of `VICTORY_AB=<s>,VICTORY_READ_LOW`).
//!
//! - A texture cut from a block of the pool has the priority of the *heap*: a block is low
//!   only if every piece it holds is cold (the pieces free or resting count as cold).
//!   A texture of its own (committed) is low by itself. Tiled ones, targets and twins are
//!   never touched.
//! - At most `VICTORY_READ_LOW_MAX_MB` (1024) are low at once, the coldest first, and none
//!   is made low while the PC's memory is critical (RAM is phase 2's).
//! - The decision is [`plan`], pure; the calls are one batch ([`super::residency::set_many`])
//!   made by the sweep after it let go of its locks, never by the relay.
//!
//! Leaf: a mutex of its own and atomics only.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the switch is on now (`VICTORY_READ_LOW=1`, or the A/B phase).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(all(windows, any(feature = "diagnostics", feature = "ab")))]
    if let Some(on) = crate::ab::pick("VICTORY_READ_LOW") {
        return on;
    }
    *ON.get_or_init(|| std::env::var("VICTORY_READ_LOW").is_ok_and(|v| v.trim() == "1"))
}

/// The most bytes low at once (`VICTORY_READ_LOW_MAX_MB`, 1024).
pub(crate) fn max_bytes() -> u64 {
    static MAX: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MAX.get_or_init(|| {
        std::env::var("VICTORY_READ_LOW_MAX_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(1024) << 20
    })
}

/// What the sweep knows of one idle texture that only slots hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cand {
    /// The title texture's address (the key of the host copy).
    pub at: usize,
    /// The block of the pool it is cut from, if it is.
    pub block: Option<usize>,
    pub tiled: bool,
    pub bytes: u64,
    /// Every slot that views it: none flagged for the cold time, none read through a
    /// table lately, none waiting for a flip, in a heap whose flags arrive.
    pub cold: bool,
    /// The latest flag of any of its slots (tenths of a second; 0: never).
    pub last_read: u32,
}

/// A resource or a block made low.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    /// For a block: its heap's address when it was made low (a block let go and its
    /// place used again is another heap).
    heap: usize,
    bytes: u64,
    /// When (tenths of a second).
    since: u32,
}

#[derive(Default)]
struct Registry {
    resources: HashMap<usize, Entry>,
    blocks: HashMap<usize, Entry>,
    /// Whether the switch was on at the last plan (to say when it flips).
    was_on: bool,
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

/// What to tell the system: resources (by title address) and blocks (by number).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub low_resources: Vec<usize>,
    pub low_blocks: Vec<usize>,
    pub normal_resources: Vec<usize>,
    pub normal_blocks: Vec<usize>,
}

impl Plan {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_empty(&self) -> bool {
        self.low_resources.is_empty()
            && self.low_blocks.is_empty()
            && self.normal_resources.is_empty()
            && self.normal_blocks.is_empty()
    }
}

/// The inputs of one plan that are not the textures.
pub(crate) struct Inputs<'a> {
    /// The switch is on and the card is `Tight` or `Critical` (nothing new is low otherwise,
    /// and what is low goes back).
    pub active: bool,
    /// The PC's memory is critical: nothing new is made low.
    pub ram_critical: bool,
    pub max_bytes: u64,
    pub now_tenths: u32,
    /// Bytes of a block of the pool.
    pub block_bytes: u64,
    /// The pieces each block holds now (taken, not given back), by block number.
    pub held_in: &'a [u32],
    /// The address of each block's heap (0: none).
    pub heaps: &'a [usize],
}

/// Whether a block is all cold: it holds pieces and each is a cold candidate (the free
/// ones are not counted among the held).
fn block_cold(block: usize, cold_in: &HashMap<usize, u32>, held_in: &[u32]) -> bool {
    let held = held_in.get(block).copied().unwrap_or(0);
    held > 0 && cold_in.get(&block).copied().unwrap_or(0) == held
}

/// The plan for this look at the textures. Updates the registry (what it says is low is
/// low once the batch is made) and the counters.
pub(crate) fn plan(cands: &[Cand], inputs: &Inputs) -> Plan {
    let mut guard = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let reg = guard.get_or_insert_default();
    plan_in(reg, cands, inputs)
}

fn plan_in(reg: &mut Registry, cands: &[Cand], inputs: &Inputs) -> Plan {
    let mut plan = Plan::default();
    if reg.was_on != inputs.active {
        reg.was_on = inputs.active;
        tracing::info!(
            on = inputs.active,
            low_resources = reg.resources.len(),
            low_blocks = reg.blocks.len(),
            "residency LOW (VICTORY_READ_LOW) {}",
            if inputs.active { "active: Tight/Critical" } else { "inactive: what is low goes back to normal" }
        );
    }
    let by_at: HashMap<usize, &Cand> = cands.iter().map(|c| (c.at, c)).collect();
    // Per block: the cold pieces, and the latest flag of any piece the sweep saw.
    let mut cold_in: HashMap<usize, u32> = HashMap::new();
    let mut last_in: HashMap<usize, u32> = HashMap::new();
    for c in cands.iter().filter(|c| !c.tiled) {
        if let Some(b) = c.block {
            *cold_in.entry(b).or_default() += u32::from(c.cold);
            let last = last_in.entry(b).or_default();
            *last = (*last).max(c.last_read);
        }
    }
    // What is low and must not be: back to normal, and a read since is a wrong guess.
    let mut then_read = 0u64;
    reg.resources.retain(|at, e| {
        let keep = inputs.active && by_at.get(at).is_some_and(|c| c.cold && !c.tiled && c.block.is_none());
        if !keep {
            then_read += u64::from(by_at.get(at).is_some_and(|c| c.last_read > e.since));
            plan.normal_resources.push(*at);
        }
        keep
    });
    reg.blocks.retain(|&b, e| {
        // (A block let go, or its place taken by another: nothing to tell.)
        if inputs.heaps.get(b).copied().unwrap_or(0) != e.heap {
            return false;
        }
        let keep = inputs.active && block_cold(b, &cold_in, inputs.held_in);
        if !keep {
            then_read += u64::from(last_in.get(&b).is_some_and(|&last| last > e.since));
            plan.normal_blocks.push(b);
        }
        keep
    });
    if then_read > 0 {
        STATS[THEN_READ].fetch_add(then_read, Relaxed);
    }
    STATS[BACK].fetch_add((plan.normal_resources.len() + plan.normal_blocks.len()) as u64, Relaxed);
    // What becomes low: the coldest first (the oldest flag, never flagged first), within the
    // ceiling.
    if inputs.active && !inputs.ram_critical {
        let mut low: u64 = reg.resources.values().chain(reg.blocks.values()).map(|e| e.bytes).sum();
        let mut want: Vec<(u32, bool, usize, u64)> = Vec::new(); // (last flag, is block, key, bytes)
        for c in cands.iter().filter(|c| c.cold && !c.tiled && c.block.is_none() && !reg.resources.contains_key(&c.at)) {
            want.push((c.last_read, false, c.at, c.bytes));
        }
        let mut seen: HashSet<usize> = HashSet::new();
        for c in cands.iter().filter(|c| !c.tiled) {
            let Some(b) = c.block else { continue };
            if !seen.insert(b) || reg.blocks.contains_key(&b) || inputs.heaps.get(b).copied().unwrap_or(0) == 0 {
                continue;
            }
            if block_cold(b, &cold_in, inputs.held_in) {
                want.push((last_in.get(&b).copied().unwrap_or(0), true, b, inputs.block_bytes));
            }
        }
        want.sort_unstable();
        for (last, is_block, key, bytes) in want {
            if low + bytes > inputs.max_bytes {
                STATS[CAPPED].fetch_add(1, Relaxed);
                continue;
            }
            low += bytes;
            let entry = Entry { heap: if is_block { inputs.heaps.get(key).copied().unwrap_or(0) } else { 0 }, bytes, since: inputs.now_tenths.max(last) };
            if is_block {
                reg.blocks.insert(key, entry);
                plan.low_blocks.push(key);
            } else {
                reg.resources.insert(key, entry);
                plan.low_resources.push(key);
            }
        }
    }
    STATS[MADE].fetch_add((plan.low_resources.len() + plan.low_blocks.len()) as u64, Relaxed);
    plan
}

/// A resource the plan named that is not there (let go, replaced) is no longer low.
pub(crate) fn forget_resource(at: usize) {
    if let Some(reg) = REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        reg.resources.remove(&at);
    }
}

/// Whether anything is low now (the sweep plans even with the switch off, to put it back).
pub(crate) fn any_low() -> bool {
    REGISTRY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|r| !r.resources.is_empty() || !r.blocks.is_empty())
}

const MADE: usize = 0;
const BACK: usize = 1;
const THEN_READ: usize = 2;
const CAPPED: usize = 3;
const SET_US: usize = 4;
const SET_MAX_US: usize = 5;
const SET_CALLS: usize = 6;
const SET_OBJECTS: usize = 7;
/// Since the start: made low, back to normal, flagged after being made low, refused by the ceiling,
/// the microseconds of the calls (sum, longest), calls and objects.
static STATS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// The time of one batch of `objects` priorities.
pub(crate) fn note_set(us: u64, objects: usize) {
    STATS[SET_US].fetch_add(us, Relaxed);
    STATS[SET_MAX_US].fetch_max(us, Relaxed);
    STATS[SET_CALLS].fetch_add(1, Relaxed);
    STATS[SET_OBJECTS].fetch_add(objects as u64, Relaxed);
}

/// For the log line `texture reads`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Report {
    pub on: bool,
    pub resources: u64,
    pub resource_bytes: u64,
    pub blocks: u64,
    pub block_bytes: u64,
    pub made: u64,
    pub back_to_normal: u64,
    pub then_read: u64,
    pub capped: u64,
    pub set_us: u64,
    pub set_max_us: u64,
    pub set_calls: u64,
    pub set_objects: u64,
}

pub(crate) fn report() -> Report {
    let mut r = Report { on: enabled(), ..Report::default() };
    if let Some(reg) = REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        r.resources = reg.resources.len() as u64;
        r.resource_bytes = reg.resources.values().map(|e| e.bytes).sum();
        r.blocks = reg.blocks.len() as u64;
        r.block_bytes = reg.blocks.values().map(|e| e.bytes).sum();
    }
    r.made = STATS[MADE].load(Relaxed);
    r.back_to_normal = STATS[BACK].load(Relaxed);
    r.then_read = STATS[THEN_READ].load(Relaxed);
    r.capped = STATS[CAPPED].load(Relaxed);
    r.set_us = STATS[SET_US].load(Relaxed);
    r.set_max_us = STATS[SET_MAX_US].load(Relaxed);
    r.set_calls = STATS[SET_CALLS].load(Relaxed);
    r.set_objects = STATS[SET_OBJECTS].load(Relaxed);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn cand(at: usize, block: Option<usize>, cold: bool, last_read: u32) -> Cand {
        Cand { at, block, tiled: false, bytes: 4 * MB, cold, last_read }
    }

    fn inputs<'a>(held_in: &'a [u32], heaps: &'a [usize]) -> Inputs<'a> {
        Inputs { active: true, ram_critical: false, max_bytes: 1024 * MB, now_tenths: 1000, block_bytes: 16 * MB, held_in, heaps }
    }

    #[test]
    fn a_committed_texture_goes_low_when_cold_and_back_when_flagged() {
        let mut reg = Registry::default();
        let held: [u32; 0] = [];
        let heaps: [usize; 0] = [];
        let p = plan_in(&mut reg, &[cand(1, None, true, 0), cand(2, None, false, 990)], &inputs(&held, &heaps));
        assert_eq!(p.low_resources, [1]);
        assert!(p.normal_resources.is_empty());
        // Nothing changes while it stays cold.
        let p = plan_in(&mut reg, &[cand(1, None, true, 0)], &inputs(&held, &heaps));
        assert!(p.is_empty());
        // A slot of it is flagged: back to normal, and it is counted as a wrong guess.
        let then = STATS[THEN_READ].load(Relaxed);
        let p = plan_in(&mut reg, &[cand(1, None, false, 1005)], &inputs(&held, &heaps));
        assert_eq!(p.normal_resources, [1]);
        assert!(reg.resources.is_empty());
        assert!(STATS[THEN_READ].load(Relaxed) > then);
    }

    /// A block is low only if all its pieces are cold (the free ones do not count among the
    /// held); a piece the sweep does not list (in a list's hands, in use) keeps it normal.
    #[test]
    fn a_block_goes_low_only_when_every_piece_it_holds_is_cold() {
        let mut reg = Registry::default();
        let heaps = [0xA000, 0xB000];
        // Block 0 holds three pieces, the sweep names two of them: normal. Block 1 holds two,
        // both cold: low.
        let held = [3u32, 2];
        let cands = [
            cand(1, Some(0), true, 0),
            cand(2, Some(0), true, 0),
            cand(3, Some(1), true, 0),
            cand(4, Some(1), true, 0),
        ];
        let p = plan_in(&mut reg, &cands, &inputs(&held, &heaps));
        assert_eq!(p.low_blocks, [1]);
        // The third piece of block 0 is named and warm: still normal. A cold piece of block 1
        // is flagged: back to normal.
        let cands = [cand(3, Some(1), true, 0), cand(4, Some(1), false, 1002)];
        let p = plan_in(&mut reg, &cands, &inputs(&held, &heaps));
        assert_eq!(p.normal_blocks, [1]);
        assert!(p.low_blocks.is_empty());
    }

    #[test]
    fn a_block_that_was_let_go_is_forgotten_without_a_call() {
        let mut reg = Registry::default();
        let held = [1u32];
        let p = plan_in(&mut reg, &[cand(1, Some(0), true, 0)], &inputs(&held, &[0xA000]));
        assert_eq!(p.low_blocks, [0]);
        // Its place is another heap now.
        let p = plan_in(&mut reg, &[], &inputs(&[0], &[0xC000]));
        assert!(p.normal_blocks.is_empty() && reg.blocks.is_empty());
    }

    #[test]
    fn nothing_is_low_when_the_card_is_normal_or_the_switch_is_off() {
        let mut reg = Registry::default();
        let (held, heaps): ([u32; 0], [usize; 0]) = ([], []);
        plan_in(&mut reg, &[cand(1, None, true, 0)], &inputs(&held, &heaps));
        let off = Inputs { active: false, ..inputs(&held, &heaps) };
        let p = plan_in(&mut reg, &[cand(1, None, true, 0)], &off);
        assert_eq!(p.normal_resources, [1]);
        assert!(p.low_resources.is_empty(), "and no new one");
    }

    #[test]
    fn the_ceiling_and_the_pc_memory_hold_new_ones_back_and_the_coldest_go_first() {
        let mut reg = Registry::default();
        let (held, heaps): ([u32; 0], [usize; 0]) = ([], []);
        // Room for two of 4 MiB: the never-flagged and the oldest flag.
        let small = Inputs { max_bytes: 8 * MB, ..inputs(&held, &heaps) };
        let cands = [cand(1, None, true, 500), cand(2, None, true, 0), cand(3, None, true, 900)];
        let p = plan_in(&mut reg, &cands, &small);
        let mut low = p.low_resources.clone();
        low.sort_unstable();
        assert_eq!(low, [1, 2]);
        // The PC's memory is critical: none new.
        let mut reg = Registry::default();
        let ram = Inputs { ram_critical: true, ..inputs(&held, &heaps) };
        assert!(plan_in(&mut reg, &cands, &ram).is_empty());
    }

    #[test]
    fn tiled_textures_and_the_ones_that_are_not_cold_are_left_alone() {
        let mut reg = Registry::default();
        let (held, heaps): ([u32; 0], [usize; 0]) = ([], []);
        let tiled = Cand { tiled: true, ..cand(1, None, true, 0) };
        let p = plan_in(&mut reg, &[tiled, cand(2, None, false, 0)], &inputs(&held, &heaps));
        assert!(p.is_empty());
    }
}
