//! Final ranges of title memory (`DESIGN-FASE3-0B-HOOKS` 0B.2): bytes the
//! title said, through one of its own calls, it will not write until a later
//! call of its own says otherwise. A host copy takes such a range once per
//! generation and from then on neither asks the write watch or the guards
//! about it nor copies it again ([`refresh`], [`all_held`]).
//!
//! The only class here is the streamed resources' physical chunks (the
//! title's pager: `place` makes them final, `release` and `release_map` end
//! them; the hooks are `apps/victory`'s `title_hooks`). The write-combined
//! heap's buffers (0B.3) and the table fills at close (0B.5) are not built:
//! the design makes them conditional on what the instruments of 0B.0 say.
//!
//! Nothing here acts unless the hooks are installed (`VICTORY_HOOKS_FILE`,
//! [`hooks_installed`]) and `VICTORY_FINALS=1` (or `VICTORY_AB=<s>,VICTORY_FINALS`,
//! release `ab` builds) says so, [`on`]. With the hooks installed the
//! registry is kept up to date whatever the switch says, so that a range the
//! title released while the switch was off is not final when it is turned on.
//!
//! Ported in idea from the larp fork's `larp-gpu/src/finals.rs` and
//! `streamed.rs` (GPL-3.0, the user's copy at `larp-amd-test`; no commit is
//! known on this machine), written again on this code: our write watch and
//! guards, no per-class table, `written` called from where our layer writes
//! title memory (`watch`: `writing`, `kernel_writing`, `title_memory_written`,
//! `landed_beside`, `wrote`, `put_beside`, `opened_for_writing`; unmapping,
//! remapping and freeing end a range too, where the larp fork only counts).
//!
//! **Lock order.** [`FINALS`] is a leaf: nothing is called with it held, and
//! the hooks, which run in the title's threads inside its own calls, only
//! take it and touch atomics (no D3D12 call, no `Host::submitted`, no log
//! above `debug` on the hot path).
//!
//! **The layer's own writes.** The title's statement is about its CPU. A
//! write of ours into title memory (a storage read, what shaders wrote put
//! back, a title copy we perform) ends the range it touches before the write
//! ([`written`]): the write watch and the guards cover it as before.
//!
//! **The check** (`diagnostics` builds, `VICTORY_FINALS_CHECK=1`): a
//! checksum of each final range's title bytes at its first copy and each time
//! a copy passes over it (once a frame per range); a difference is counted and
//! said once per range. 0 differences over six minutes of scene is what
//! passes ([`check`]). It looks only where copies use final ranges, so it
//! turns them on itself ([`on`]: `VICTORY_FINALS_CHECK=1` is `VICTORY_FINALS=1`
//! too, in a build that has the check); and where it cannot look (no hooks, or
//! a build without the check) the frame line says so ([`check_unmet`]).
//!
//! **Hooks that fail.** What a hook reads of the title's memory is read so as
//! not to fault, and refused if it is not the layout it was written for;
//! then, or if anything else says the title's statement cannot be trusted,
//! [`hooks_failed`] switches final ranges off for the rest of the run (the
//! registry is emptied, nothing is final, copies are as without hooks) and the
//! frame line says why. The hooks go on running the title's functions.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};

#[cfg(feature = "diagnostics")]
pub(crate) mod check;

/// The pager's windows, as the title's globals hold them at a call: window
/// A's base (the CPU's), the bytes of each, window B's base (the GPU's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Windows {
    pub cpu: usize,
    pub size: usize,
    pub gpu: usize,
}

impl Windows {
    /// The address the GPU is given for title address `at`: moved from
    /// window A to window B as the title's conversions do; else itself.
    pub fn bound(&self, at: usize) -> usize {
        if at >= self.cpu && at - self.cpu < self.size { at - self.cpu + self.gpu } else { at }
    }
}

/// The windows last told: our own writes in window A are found through them.
static WINDOWS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

fn note_windows(w: Windows) {
    for (slot, v) in WINDOWS.iter().zip([w.cpu, w.size, w.gpu]) {
        slot.store(v, Relaxed);
    }
}

/// The window-B address of `at` if it lies in window A (a write of ours there
/// meets a range made at that address).
fn alias(at: usize) -> Option<usize> {
    let w = Windows { cpu: WINDOWS[0].load(Relaxed), size: WINDOWS[1].load(Relaxed), gpu: WINDOWS[2].load(Relaxed) };
    (w.size != 0 && w.bound(at) != at).then(|| w.bound(at))
}

static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Why the hooks were switched off, 0 while they were not.
static FAILED: AtomicU8 = AtomicU8::new(0);
static FAILED_SAID: AtomicBool = AtomicBool::new(false);

/// Why a hook stopped trusting what it reads of the title's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Failure {
    /// A page of the resource map the title passed could not be read.
    MapUnreadable = 1,
    /// The map was read and is not the layout the hook knows.
    MapLayout = 2,
}

const FAILURES: [&str; 2] = ["a page of a resource map the title passed was not readable", "a resource map the title passed is not the layout the hook knows"];

/// The hooks are in the title (`title_hooks`): ranges are kept from now on
/// (unless they failed before).
pub fn hooks_installed(yes: bool) {
    INSTALLED.store(yes && FAILED.load(Relaxed) == 0, Relaxed);
}

/// A hook found the title's memory not as it knows it: no range is kept or
/// used from now on, the registry is emptied and the frame line says why.
/// Safe from a hook (it takes the registry, a leaf, and touches atomics; the
/// log is left to the frame line). Returns whether this was the first failure.
pub fn hooks_failed(why: Failure) -> bool {
    let first = FAILED.compare_exchange(0, why as u8, Relaxed, Relaxed).is_ok();
    // Before the registry is emptied: nothing new is made after it.
    INSTALLED.store(false, Relaxed);
    if first {
        clear(&mut finals_mut());
    }
    first
}

/// Every range stops being final.
fn clear(map: &mut BTreeMap<usize, Arc<Final>>) {
    #[cfg(feature = "diagnostics")]
    for f in map.values() {
        check::ended(f);
    }
    map.clear();
}

/// Reads title memory at `at` into `dst`, failing instead of faulting: false
/// if a page of it is not readable. For the hooks, which read what the
/// title passes them.
pub fn read_title(at: usize, dst: &mut [u8]) -> bool {
    crate::host::read_into(at as *const u8, dst)
}

/// Whether `VICTORY_FINALS_CHECK=1` asks for the check, whether or not this
/// build has it.
fn check_asked() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| std::env::var_os("VICTORY_FINALS_CHECK").is_some_and(|v| v == "1"))
}

/// Why `VICTORY_FINALS_CHECK=1` checks nothing in this run, if it does not.
fn check_unmet() -> Option<&'static str> {
    if !check_asked() {
        return None;
    }
    if !cfg!(feature = "diagnostics") {
        return Some("this build has no check (a `diagnostics` build has it)");
    }
    if FAILED.load(Relaxed) != 0 {
        return Some("the hooks were switched off");
    }
    if !installed() {
        return Some("the hooks are not installed (VICTORY_HOOKS_FILE with a table for this build, three hooks and three globals)");
    }
    None
}

/// Whether a range has ever been final: the layer's writes are told of
/// only then (`watch::finals_written`).
pub(crate) fn armed() -> bool {
    installed() && SPAN[1].load(Relaxed) != 0
}

fn installed() -> bool {
    #[cfg(test)]
    if IN_TEST.get() {
        return true;
    }
    INSTALLED.load(Relaxed)
}

#[cfg(test)]
thread_local! {
    /// [`on`] and [`installed`], for what this thread does.
    pub(crate) static IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether copies use final ranges now: hooks installed and the switch on.
pub(crate) fn on() -> bool {
    if !installed() {
        return false;
    }
    #[cfg(test)]
    if IN_TEST.get() {
        return true;
    }
    static BIT: std::sync::OnceLock<Result<bool, u32>> = std::sync::OnceLock::new();
    let asked = BIT.get_or_init(|| {
        #[cfg(any(feature = "diagnostics", feature = "ab"))]
        if let Some(bit) = crate::ab::bit("VICTORY_FINALS") {
            return Err(bit);
        }
        // The check looks only where copies use final ranges: asking for it
        // is asking for them (in a build that has it; `check_unmet` says the
        // rest).
        Ok(std::env::var_os("VICTORY_FINALS").is_some_and(|v| v == "1") || (cfg!(feature = "diagnostics") && check_asked()))
    });
    match *asked {
        Ok(on) => on,
        #[cfg(any(feature = "diagnostics", feature = "ab"))]
        Err(bit) => crate::ab::on(bit),
        #[cfg(not(any(feature = "diagnostics", feature = "ab")))]
        Err(_) => false,
    }
}

/// A final range: title addresses `[start, end)` (a streamed chunk's, at
/// the address the GPU is given).
pub(crate) struct Final {
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// No other range has had it.
    pub(crate) generation: u64,
    /// Where the title's call names it (a chunk's address in window A).
    #[allow(dead_code)]
    pub(crate) origin: usize,
}

/// Final ranges by start; they never overlap.
static FINALS: RwLock<BTreeMap<usize, Arc<Final>>> = RwLock::new(BTreeMap::new());
/// The lowest start and the highest end any final range had (never
/// narrowed): most ranges asked about lie outside and are answered with no
/// lock.
static SPAN: [AtomicUsize; 2] = [AtomicUsize::new(usize::MAX), AtomicUsize::new(0)];
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn finals() -> std::sync::RwLockReadGuard<'static, BTreeMap<usize, Arc<Final>>> {
    FINALS.read().unwrap_or_else(|e| e.into_inner())
}

fn finals_mut() -> std::sync::RwLockWriteGuard<'static, BTreeMap<usize, Arc<Final>>> {
    FINALS.write().unwrap_or_else(|e| e.into_inner())
}

/// Whether `[from, to)` may share a byte with a final range. No lock.
#[inline]
pub(crate) fn touches(from: usize, to: usize) -> bool {
    from < to && from < SPAN[1].load(Relaxed) && to > SPAN[0].load(Relaxed)
}

/// The final ranges sharing a byte with `[from, to)`, in address order.
fn overlapping(map: &BTreeMap<usize, Arc<Final>>, from: usize, to: usize) -> Vec<Arc<Final>> {
    // Ranges do not overlap, so their ends rise with their starts.
    let mut v: Vec<Arc<Final>> = map.range(..to).rev().take_while(|(_, f)| f.end > from).map(|(_, f)| f.clone()).collect();
    v.reverse();
    v
}

// ---- counts, per frame at the frame line --------------------------------

const EVENTS: usize = 0; // 3: place, release, release_map
const MADE: usize = 3;
const MADE_BYTES: usize = 4;
const ENDED: usize = 5; // 5: see `Ended`
const REFRESHES: usize = 10; // refreshes of copies that met final ranges
const SKIPPED: usize = 11; // bytes neither asked nor copied: held at their generation
const COPIED_ONCE: usize = 12; // bytes copied for the first time at a generation
const ALL_HELD: usize = 13; // refreshes told to copy nothing before any thread is woken
const ALL_HELD_BYTES: usize = 14;
const WRITTEN: usize = 15; // writes of ours that met a final range
const COUNTS: usize = 16;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// Since the start: events seen by the hooks (place, release, release_map).
static EVER: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn count(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// Why final ranges stopped being final.
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub(crate) enum Ended {
    /// A new placement over them (the pager hands a range to another resource).
    Replaced = 0,
    /// `xmem_stream_free_single_chunk_q`, `xmem_resource_map_release_q`.
    Released = 1,
    /// A write of ours into the range.
    Written = 2,
    /// The runtime mapped, unmapped or freed the memory.
    Remapped = 3,
    /// What shaders wrote was put back there.
    CopiedBack = 4,
}

const ENDED_NAMES: [&str; 5] = ["a placement over them", "a release", "a write of ours", "a mapping change or free", "a copy-back of shader writes"];

/// Takes the final ranges sharing a byte with `[from, to)` out of the registry.
fn end_in(map: &mut BTreeMap<usize, Arc<Final>>, from: usize, to: usize, why: Ended) -> usize {
    let gone = overlapping(map, from, to);
    for f in &gone {
        map.remove(&f.start);
        #[cfg(feature = "diagnostics")]
        check::ended(f);
    }
    count(ENDED + why as usize, gone.len() as u64);
    gone.len()
}

/// Ends the final ranges sharing a byte with `[from, to)`.
pub(crate) fn end(from: usize, to: usize, why: Ended) {
    if !installed() || !touches(from, to) {
        return;
    }
    if overlapping(&finals(), from, to).is_empty() {
        return;
    }
    end_in(&mut finals_mut(), from, to, why);
}

/// `[start, end)` is final from now on, with a new generation, in place of
/// any final range it overlaps.
fn make(start: usize, end: usize, origin: usize) -> u64 {
    let generation = GENERATION.fetch_add(1, Relaxed);
    let mut map = finals_mut();
    end_in(&mut map, start, end, Ended::Replaced);
    count(MADE, 1);
    count(MADE_BYTES, (end - start) as u64);
    map.insert(start, Arc::new(Final { start, end, generation, origin }));
    SPAN[0].fetch_min(start, Relaxed);
    SPAN[1].fetch_max(end, Relaxed);
    generation
}

/// A write of ours into title memory `[at, at + len)` is about to be made
/// (see the header): what is final there stops being so. Addresses in the
/// pager's window A are found at their window-B address too.
pub fn written(at: usize, len: usize) {
    if len == 0 || !installed() {
        return;
    }
    let to = at.saturating_add(len);
    if touches(at, to) {
        count(WRITTEN, 1);
        end(at, to, Ended::Written);
    }
    if let Some(bound) = alias(at) {
        let to = bound.saturating_add(len);
        if touches(bound, to) {
            end(bound, to, Ended::Written);
        }
    }
}

/// What shaders wrote is about to be put into title memory `[at, at + len)`.
pub fn copied_back(at: usize, len: usize) {
    if len == 0 || !installed() {
        return;
    }
    let to = at.saturating_add(len);
    end(at, to, Ended::CopiedBack);
    if let Some(bound) = alias(at) {
        end(bound, bound.saturating_add(len), Ended::CopiedBack);
    }
}

/// The runtime changes what title memory `[at, at + len)` shows, or frees
/// it: a range there is not what the title placed.
pub fn remapped(at: usize, len: usize) {
    if !installed() {
        return;
    }
    // (A length of 0 names the whole allocation at `at`: to the end of the registry's reach.)
    let to = if len == 0 { usize::MAX } else { at.saturating_add(len) };
    end(at, to, Ended::Remapped);
    if let Some(bound) = alias(at) {
        end(bound, if len == 0 { usize::MAX } else { bound.saturating_add(len) }, Ended::Remapped);
    }
}

// ---- the title's events (the hooks of `apps/victory`) --------------------

/// Which of the title's releases.
#[derive(Clone, Copy, Debug)]
pub enum Release {
    /// `xmem_stream_free_single_chunk_q` of a physical chunk.
    Chunk,
    /// A physical chunk of a map that `xmem_resource_map_release_q` releases
    /// other than through that function.
    InMap,
}

/// The title placed a resource whose physical chunks are `chunks` (address
/// in window A as its map names it, bytes): each is final from now on, in
/// place of any final range it overlaps. Called by the hook of
/// `xmem_pager_writeback_ranges_if_unaliased_q`, on the thread whose place
/// constructors ran, before the function itself.
pub fn placed(windows: Windows, chunks: &[(usize, usize)]) {
    EVER[0].fetch_add(1, Relaxed);
    count(EVENTS, 1);
    note_windows(windows);
    if !installed() {
        return;
    }
    for &(title, size) in chunks {
        if title == 0 || size == 0 {
            continue;
        }
        let start = windows.bound(title);
        if let Some(end) = start.checked_add(size) {
            make(start, end, title);
        }
    }
}

/// The title gives the physical chunk at `title` (window A), `size` bytes,
/// back to the pager: what is final there stops being so. Called before the
/// title's function runs, so before the range can be handed out again.
pub fn released(windows: Windows, title: usize, size: usize, how: Release) {
    let which = match how {
        Release::Chunk => 1,
        Release::InMap => 2,
    };
    EVER[which].fetch_add(1, Relaxed);
    count(EVENTS + which, 1);
    note_windows(windows);
    if !installed() {
        return;
    }
    let start = windows.bound(title);
    end(start, start.saturating_add(size.max(1)), Ended::Released);
}

// ---- host copies --------------------------------------------------------

type Parts = (u64, Vec<(usize, usize)>);

/// What a host copy holds of final ranges: per range (by start), its
/// generation and the parts of it copied at that generation, in order and
/// apart.
#[derive(Default)]
pub(crate) struct Held(Mutex<BTreeMap<usize, Parts>>);

impl Held {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<usize, Parts>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `[a, b)` of `f` is in the copy now, at `f`'s generation.
    fn mark(&self, f: &Final, a: usize, b: usize) {
        let mut held = self.lock();
        let entry = held.entry(f.start).or_insert_with(|| (f.generation, Vec::new()));
        if entry.0 != f.generation {
            // Another generation took the entry meanwhile: what was copied
            // here is not its bytes.
            return;
        }
        entry.1.push((a, b));
        entry.1.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::with_capacity(entry.1.len());
        for &(x, y) in &entry.1 {
            match joined.last_mut() {
                Some(last) if x <= last.1 => last.1 = last.1.max(y),
                _ => joined.push((x, y)),
            }
        }
        entry.1 = joined;
    }
}

/// `[a, b)` without `parts` (in order, apart).
fn missing(parts: &[(usize, usize)], a: usize, b: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = a;
    for &(x, y) in parts {
        if y <= at {
            continue;
        }
        if x >= b {
            break;
        }
        if x > at {
            out.push((at, x));
        }
        at = at.max(y);
        if at >= b {
            break;
        }
    }
    if at < b {
        out.push((at, b));
    }
    out
}

/// Whether `[from, to)` lies wholly in final ranges that `held` has copied at
/// their current generation: nothing to ask, nothing to copy.
pub(crate) fn all_held(held: &Held, from: usize, to: usize) -> bool {
    if !touches(from, to) {
        return false;
    }
    let over = overlapping(&finals(), from, to);
    if over.is_empty() || over[0].start > from {
        return false;
    }
    let h = held.lock();
    let mut at = from;
    for f in &over {
        if f.start > at {
            return false;
        }
        let b = f.end.min(to);
        match h.get(&f.start) {
            Some((generation, parts)) if *generation == f.generation && missing(parts, at.max(f.start), b).is_empty() => at = b,
            _ => return false,
        }
    }
    drop(h);
    if at < to {
        return false;
    }
    count(ALL_HELD, 1);
    count(ALL_HELD_BYTES, (to - from) as u64);
    true
}

/// Brings `[from, to)` of a host copy up to date as far as final ranges go:
/// the parts of final ranges the copy does not hold at their current
/// generation are copied with `copy` (from title memory into the copy,
/// returning the bytes it counts) and noted in `held`; the parts it holds
/// are left alone, nothing asked. Returns the parts outside final ranges, in
/// order, for the caller to bring up to date as before, and what `copy`
/// returned in all; `None` if no final range meets `[from, to)`: nothing was
/// done.
pub(crate) fn refresh(
    held: &Held,
    from: usize,
    to: usize,
    mut copy: impl FnMut(usize, usize) -> usize,
) -> Option<(Vec<(usize, usize)>, usize)> {
    if !touches(from, to) {
        return None;
    }
    let over = overlapping(&finals(), from, to);
    if over.is_empty() {
        return None;
    }
    let mut plain = Vec::new();
    let mut upload: Vec<(usize, usize, &Arc<Final>)> = Vec::new();
    let mut skipped = 0;
    {
        let mut h = held.lock();
        // Entries of ranges no longer final, inside what is asked: gone.
        h.retain(|&start, (generation, _)| !(from <= start && start < to) || over.iter().any(|f| f.start == start && f.generation == *generation));
        let mut at = from;
        for f in &over {
            let (a, b) = (f.start.max(from), f.end.min(to));
            if at < a {
                plain.push((at, a));
            }
            let entry = h.entry(f.start).or_insert_with(|| (f.generation, Vec::new()));
            if entry.0 != f.generation {
                *entry = (f.generation, Vec::new());
            }
            let wanted = missing(&entry.1, a, b);
            skipped += (b - a) - wanted.iter().map(|r| r.1 - r.0).sum::<usize>();
            upload.extend(wanted.into_iter().map(|(x, y)| (x, y, f)));
            at = b;
        }
        if at < to {
            plain.push((at, to));
        }
    }
    let mut copied = 0;
    for &(a, b, f) in &upload {
        // (Checked before it is copied: what the title wrote since its
        // event is what the check is for, and the copy takes it.)
        #[cfg(feature = "diagnostics")]
        check::taken(f);
        copied += copy(a, b);
        held.mark(f, a, b);
        count(COPIED_ONCE, (b - a) as u64);
    }
    #[cfg(feature = "diagnostics")]
    for f in &over {
        check::passed(f);
    }
    count(REFRESHES, 1);
    count(SKIPPED, skipped as u64);
    Some((plain, copied))
}

/// Final ranges now and their bytes.
fn now() -> (usize, usize) {
    let map = finals();
    (map.len(), map.values().map(|f| f.end - f.start).sum())
}

/// For the frame lines: per frame since the last. Nothing until a hook has
/// been told of an event.
pub(crate) fn line(frames: f64) {
    // Said once each, whatever else the line has.
    let failed = FAILED.load(Relaxed);
    if failed != 0 && !FAILED_SAID.swap(true, Relaxed) {
        tracing::warn!(
            "title hooks switched off for the rest of the run: {}; no range is final from now on and copies are as without hooks (VICTORY_HOOKS_FILE)",
            FAILURES[usize::from(failed) - 1]
        );
    }
    static UNMET_SAID: AtomicBool = AtomicBool::new(false);
    if let Some(why) = check_unmet()
        && !UNMET_SAID.swap(true, Relaxed)
    {
        tracing::warn!("VICTORY_FINALS_CHECK=1 checks nothing in this run: {why}");
    }
    let n: Vec<f64> = COUNT.iter().map(|c| c.swap(0, Relaxed) as f64).collect();
    if !installed() && n.iter().all(|&v| v == 0.0) {
        return;
    }
    let frames = frames.max(1e-9);
    let (ranges, bytes) = now();
    let ended: Vec<String> = ENDED_NAMES.iter().enumerate().map(|(i, name)| format!("{:.1} by {name}", n[ENDED + i] / frames)).collect();
    tracing::info!(
        "title final ranges (VICTORY_HOOKS_FILE, VICTORY_FINALS={}): hook events per frame: {:.1} placements, {:.1} releases, {:.1} releases in maps \
         (since the start {} / {} / {}); {ranges} ranges final now, {:.1} MB; per frame {:.1} made ({:.2} MB), ended: {}; writes of ours that met one {:.2}; \
         refreshes that met final ranges {:.0}: {:.2} MB neither asked nor copied, {:.2} MB copied once; {:.0} told to copy nothing before any thread was woken ({:.2} MB)",
        u8::from(on()),
        n[EVENTS] / frames,
        n[EVENTS + 1] / frames,
        n[EVENTS + 2] / frames,
        EVER[0].load(Relaxed),
        EVER[1].load(Relaxed),
        EVER[2].load(Relaxed),
        bytes as f64 / 1e6,
        n[MADE] / frames,
        n[MADE_BYTES] / 1e6 / frames,
        ended.join(", "),
        n[WRITTEN] / frames,
        n[REFRESHES] / frames,
        n[SKIPPED] / 1e6 / frames,
        n[COPIED_ONCE] / 1e6 / frames,
        n[ALL_HELD] / frames,
        n[ALL_HELD_BYTES] / 1e6 / frames,
    );
    #[cfg(feature = "diagnostics")]
    check::line();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Each test its own addresses: the registry is global.
    fn chunk(n: usize) -> (usize, usize) {
        let start = 0x7000_0000_0000 + n * 0x100_0000;
        (start, start + 0x40000)
    }

    fn windows() -> Windows {
        Windows { cpu: 0, size: 0, gpu: 0 }
    }

    fn setup() {
        IN_TEST.set(true);
    }

    /// What a failed hook does to the registry (on a registry of its own:
    /// the global one is shared with the tests running beside this).
    #[test]
    fn a_failed_hook_empties_the_registry() {
        let mut map = BTreeMap::new();
        for n in [20, 21, 22] {
            let (start, end) = chunk(n);
            map.insert(start, Arc::new(Final { start, end, generation: n as u64, origin: start }));
        }
        clear(&mut map);
        assert!(map.is_empty());
        // The failures are all said, and distinctly.
        assert_eq!(FAILURES.len(), Failure::MapLayout as usize);
        assert_ne!(FAILURES[Failure::MapUnreadable as usize - 1], FAILURES[Failure::MapLayout as usize - 1]);
    }

    #[test]
    fn a_placed_chunk_is_final_until_released() {
        setup();
        let (a, b) = chunk(1);
        assert!(!touches(a + 0x100_0000, a + 0x100_1000) || overlapping(&finals(), a + 0x100_0000, a + 0x100_1000).is_empty());
        placed(windows(), &[(a, b - a)]);
        assert!(touches(a, b));
        assert_eq!(overlapping(&finals(), a + 8, a + 16).len(), 1);
        released(windows(), a, b - a, Release::Chunk);
        assert!(overlapping(&finals(), a, b).is_empty());
    }

    #[test]
    fn a_new_placement_replaces_what_it_overlaps_with_a_new_generation() {
        setup();
        let (a, b) = chunk(2);
        placed(windows(), &[(a, 0x20000)]);
        let first = overlapping(&finals(), a, b)[0].generation;
        placed(windows(), &[(a + 0x10000, 0x20000)]);
        let over = overlapping(&finals(), a, b);
        assert_eq!(over.len(), 1);
        assert_eq!((over[0].start, over[0].end), (a + 0x10000, a + 0x30000));
        assert!(over[0].generation > first);
        released(windows(), a, 0x40000, Release::Chunk);
    }

    /// A copy takes a final range once; the second refresh asks and copies
    /// nothing; a range around it is left to the caller.
    #[test]
    fn a_copy_takes_a_final_range_once_per_generation() {
        setup();
        let (a, _) = chunk(3);
        placed(windows(), &[(a + 0x1000, 0x8000)]);
        let held = Held::default();
        let copies = RefCell::new(Vec::new());
        let copy = |x: usize, y: usize| {
            copies.borrow_mut().push((x, y));
            y - x
        };
        // The refresh of [a, a + 0xa000): the final range copied, the parts around it plain.
        let (plain, copied) = refresh(&held, a, a + 0xa000, copy).expect("a final range is there");
        assert_eq!((copied, plain.clone()), (0x8000, vec![(a, a + 0x1000), (a + 0x9000, a + 0xa000)]));
        assert_eq!(*copies.borrow(), vec![(a + 0x1000, a + 0x9000)]);
        // Again: nothing copied, the same plain parts.
        let (plain, copied) = refresh(&held, a, a + 0xa000, |_, _| panic!("copied again")).expect("a final range is there");
        assert_eq!((copied, plain), (0, vec![(a, a + 0x1000), (a + 0x9000, a + 0xa000)]));
        assert!(all_held(&held, a + 0x1000, a + 0x9000));
        assert!(all_held(&held, a + 0x2000, a + 0x3000));
        assert!(!all_held(&held, a, a + 0x9000), "a part is plain");
        // A part of the range not yet held: only it is copied.
        let held = Held::default();
        let copied = refresh(&held, a + 0x1000, a + 0x2000, |x, y| y - x).unwrap().1;
        assert_eq!(copied, 0x1000);
        assert!(!all_held(&held, a + 0x1000, a + 0x9000));
        let mut taken = Vec::new();
        refresh(&held, a + 0x1000, a + 0x9000, |x, y| {
            taken.push((x, y));
            y - x
        });
        assert_eq!(taken, vec![(a + 0x2000, a + 0x9000)]);
        assert!(all_held(&held, a + 0x1000, a + 0x9000));
        // Another generation: taken again.
        placed(windows(), &[(a + 0x1000, 0x8000)]);
        assert!(!all_held(&held, a + 0x1000, a + 0x9000));
        let copied = refresh(&held, a + 0x1000, a + 0x9000, |x, y| y - x).unwrap().1;
        assert_eq!(copied, 0x8000);
        released(windows(), a + 0x1000, 0x8000, Release::Chunk);
        assert!(!all_held(&held, a + 0x1000, a + 0x9000));
        assert!(refresh(&held, a + 0x1000, a + 0x9000, |_, _| 0).is_none());
    }

    /// A write of ours, a release in a map, a mapping change: the range is no longer final.
    #[test]
    fn writes_of_ours_and_changes_of_mapping_end_ranges() {
        setup();
        let (a, _) = chunk(4);
        for how in 0..4 {
            placed(windows(), &[(a, 0x10000), (a + 0x20000, 0x10000)]);
            match how {
                0 => written(a + 0x8000, 16),
                1 => remapped(a, 0x10000),
                2 => copied_back(a + 0xffff, 1),
                _ => released(windows(), a, 0x10000, Release::InMap),
            }
            assert!(overlapping(&finals(), a, a + 0x10000).is_empty(), "{how}");
            assert_eq!(overlapping(&finals(), a + 0x20000, a + 0x30000).len(), 1, "the other stays: {how}");
            remapped(a + 0x20000, 0);
            assert!(overlapping(&finals(), a + 0x20000, a + 0x30000).is_empty(), "a length of 0 is the allocation: {how}");
        }
    }

    /// The places where the layer writes title memory tell `finals`.
    #[test]
    fn the_layers_writes_end_final_ranges() {
        setup();
        let (a, _) = chunk(7);
        for how in 0..3 {
            placed(windows(), &[(a, 0x10000)]);
            assert!(armed());
            match how {
                0 => crate::watch::writing(a + 0x4000, 64),
                1 => drop(crate::watch::kernel_writing(a + 0x4000, 64)),
                _ => crate::watch::title_memory_written(a + 0x4000, 64, false),
            }
            assert!(overlapping(&finals(), a, a + 0x10000).is_empty(), "{how}");
        }
        placed(windows(), &[(a, 0x10000)]);
        crate::watch::landing(a + 0x8000, 8);
        assert!(overlapping(&finals(), a, a + 0x10000).is_empty());
        placed(windows(), &[(a, 0x10000)]);
        crate::watch::wrote(a + 0x8000, 8);
        assert!(overlapping(&finals(), a, a + 0x10000).is_empty());
    }

    #[test]
    fn nothing_is_kept_without_the_hooks() {
        IN_TEST.set(false);
        let (a, _) = chunk(5);
        placed(windows(), &[(a, 0x10000)]);
        assert!(overlapping(&finals(), a, a + 0x10000).is_empty());
        assert!(!on());
        setup();
    }

    #[test]
    fn the_windows_move_an_address_from_a_to_b() {
        let w = Windows { cpu: 0x1000, size: 0x100, gpu: 0x9000 };
        assert_eq!((w.bound(0x1000), w.bound(0x10ff), w.bound(0x1100), w.bound(0xfff)), (0x9000, 0x90ff, 0x1100, 0xfff));
        setup();
        let (a, _) = chunk(6);
        // The chunk is named in window A and made final at its window-B address.
        let w = Windows { cpu: a, size: 0x100000, gpu: a + 0x4000_0000 };
        placed(w, &[(a + 0x1000, 0x2000)]);
        assert!(overlapping(&finals(), a + 0x1000, a + 0x3000).is_empty());
        assert_eq!(overlapping(&finals(), a + 0x4000_1000, a + 0x4000_3000).len(), 1);
        // A write of ours in window A ends the one at B.
        written(a + 0x1800, 8);
        assert!(overlapping(&finals(), a + 0x4000_1000, a + 0x4000_3000).is_empty());
        note_windows(windows());
    }
}
