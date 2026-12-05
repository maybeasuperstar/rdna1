//! Host memory for the textures the title fills, and for their staging
//! buffers, cut from blocks made once.
//!
//! Each such texture had an allocation of its own and its staging buffer
//! another. On an RX 7900 XTX an allocation takes about 310 microseconds
//! whatever its size, on one thread (`texture::allocation_costs`), and a
//! texture cut from a block 6: the pass that makes the textures shaders
//! pick by index (`draw.rs` `heap_textures`) got through 350-500 of the
//! 24,000 queued when the world loads in each of its 250 ms turns, some
//! forty seconds of a world without its textures.
//! `VICTORY_TEXTURE_POOL=0` makes every one an allocation of its own again.
//!
//! A piece given back is used again only two seconds later (nothing the card
//! was told before that is still running: Windows resets a card that takes
//! that long over one submission), and by then no list names it (the owners' rule, as for allocations of their own): a
//! texture's piece comes back when the last reference to the host texture
//! goes (an object of ours the texture holds says so), a staging buffer's
//! when the last list that recorded its copy is reset.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// Bytes of a block of staging buffers (the PC's memory); pieces of more than
/// half of one are not pooled.
const STAGING_BLOCK: u64 = 64 << 20;
/// Bytes of a block of texture memory (the card's): `VICTORY_TEX_BLOCK_MB`,
/// 16 by default, 4 to 64.
fn texture_block() -> u64 {
    static BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| {
        let mb = std::env::var("VICTORY_TEX_BLOCK_MB").ok().and_then(|v| v.trim().parse::<u64>().ok());
        mb.unwrap_or(16).clamp(4, 64) << 20
    })
}
/// The one size of a piece of a texture block: 64 KiB. Only a texture whose
/// allocation is that or less is cut from a block (run fase2a: with the
/// textures of every size cut from blocks, the free bytes of a block
/// were stranded between larger pieces, the card stayed over its budget for
/// sixteen minutes and the blocks never went back). Every piece fits every
/// texture, so a free piece is a free place, and a larger texture is a placed
/// allocation of its own that goes back to the card when it is let go.
pub(crate) const PIECE: u64 = 64 << 10;
/// Blocks with nothing in them that are kept.
const SPARE: usize = 2;
/// The same while the card has room ([`room`]); the pools' own `most` caps it.
const SPARE_KEPT: usize = 64;
/// The most empty blocks of textures ever kept: one of 16 MiB (they count in
/// the card's use, which the state reads raw: [`crate::vram::budget`]).
const TEXTURE_KEPT: usize = 1;
/// The same of blocks of staging buffers, which are the PC's memory: two of
/// 64 MiB, whatever the state (run crash-1 held 5.2 GB of them, with 8 kept
/// 512 MiB).
const STAGING_KEPT: usize = 2;
/// The most blocks of staging buffers there are (the pool is asked for no
/// more past it, and a staging buffer is made on its own as without the pool):
/// 1 GiB, or 512 MiB on a PC of 32 GiB or less (Phase 2, §3.4: it is the PC's memory, and the
/// title takes 16-18 GB of it), or `VICTORY_STAGING_POOL_MB`.
fn staging_most() -> usize {
    static BLOCKS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BLOCKS.get_or_init(|| {
        let mb = std::env::var("VICTORY_STAGING_POOL_MB").ok().and_then(|v| v.trim().parse::<u64>().ok());
        (mb.unwrap_or(if crate::residency::small_host_ram() { 512 } else { 1024 }).max(STAGING_BLOCK >> 20) / (STAGING_BLOCK >> 20)) as usize
    })
}
/// How many are kept now.
static SPARES: AtomicUsize = AtomicUsize::new(SPARE);

/// Sets how many empty blocks stay, by the card's memory (budget and use):
/// [`SPARE_KEPT`] while the card is `Normal` ([`crate::host::keep_freed`]), else [`SPARE`].
/// Asked once a second.
pub(crate) fn room(memory: Option<[u64; 4]>) {
    if !crate::residency::on() {
        SPARES.store(spares(memory, crate::host::keep_freed()), Ordering::Relaxed);
        return;
    }
    // (`VICTORY_RESIDENCY=1`, codec-d/cool_fox c64fc9b4/e94d277a: fewer
    // spares while the system is short of memory, and idle blocks let go now,
    // not at the pool's next allocation.)
    let pressure = crate::residency::pressured();
    let limit = spares(memory, crate::host::keep_freed() && !pressure);
    SPARES.store(limit, Ordering::Relaxed);
    let tick = now();
    if let Ok(mut pool) = TEXTURES.try_lock() {
        pool.reclaim(tick, limit, true);
    }
    if let Ok(mut pool) = STAGING.try_lock() {
        let staging_limit = if crate::residency::critical_commit() {
            0
        } else if pressure {
            1
        } else {
            limit
        };
        pool.reclaim(tick, staging_limit, true);
    }
}

fn spares(memory: Option<[u64; 4]>, keep: bool) -> usize {
    use crate::vram::budget;
    let state = memory.map(|_| {
        budget::observe(memory);
        budget::state_now()
    });
    spares_in(state, keep)
}

/// [`SPARE_KEPT`] empty blocks while the card's memory is `Normal`
/// ([`crate::vram::budget`]: below 92 % of the budget, and below 87 % after it
/// was tight), else [`SPARE`].
fn spares_in(state: Option<crate::vram::budget::VramState>, keep: bool) -> usize {
    match state {
        Some(crate::vram::budget::VramState::Normal) if keep => SPARE_KEPT,
        _ => SPARE,
    }
}

/// Milliseconds a piece given back rests at least before it is used again.
///
/// It was 2500 (a piece was reused when no submission begun before could
/// still run: Windows resets a card that takes 2 s over one). Now a piece
/// comes back to use when every submission begun when it was given has
/// finished ([`Pool::give`], [`crate::host::submissions`]: what the card was
/// told before is done) and this floor has passed, for the lists recorded and
/// not yet sent. `VICTORY_POOL_REST_MS` sets the floor, and
/// `VICTORY_POOL_REST_FENCE=0` makes it the whole rule again (2500 ms unless
/// set).
const REST: u64 = 250;

/// The floor of a piece's rest, in milliseconds, and whether the fence also
/// counts ([`REST`]).
fn rest() -> (u64, bool) {
    static REST_RULE: std::sync::OnceLock<(u64, bool)> = std::sync::OnceLock::new();
    *REST_RULE.get_or_init(|| {
        let fence = std::env::var_os("VICTORY_POOL_REST_FENCE").is_none_or(|v| v != "0");
        let default = if fence { REST } else { 2500 };
        let ms = std::env::var("VICTORY_POOL_REST_MS").ok().and_then(|v| v.trim().parse().ok());
        (ms.unwrap_or(default), fence)
    })
}

fn now() -> u64 {
    crate::host::now_ms()
}

/// `VICTORY_TEXTURE_POOL=0` turns both pools off, as it always did.
fn pools() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TEXTURE_POOL").is_none_or(|v| v != "0"))
}

/// A switch of one pool: its own key (`1`/`0`) if set, else [`pools`].
fn pool_switch(key: &str) -> bool {
    match std::env::var(key).ok().as_deref().map(str::trim) {
        Some("0") => false,
        Some(_) => true,
        None => pools(),
    }
}

/// Whether textures the title fills are cut from blocks of the card's memory
/// (`VICTORY_TEXTURE_BLOCKS`; else `VICTORY_TEXTURE_POOL`).
pub(crate) fn textures_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| pool_switch("VICTORY_TEXTURE_BLOCKS"))
}

/// Whether staging buffers are cut from blocks of upload memory, which is the
/// PC's (`VICTORY_STAGING_POOL`; else `VICTORY_TEXTURE_POOL`).
pub(crate) fn staging_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| pool_switch("VICTORY_STAGING_POOL"))
}

/// How many blocks of textures are made ahead, so that one has been there
/// for a while when its first piece is taken (`VICTORY_RIPE_BLOCKS`, 1 block
/// of 16 MiB, was 12 of 64 MiB; 0: none, and new blocks are used at once, as
/// before). Not more than [`TEXTURE_KEPT`], or they would be made and let go
/// again.
///
/// A page fault of lists already on the card, in a texture made the same
/// tenth of a second as the first piece of a block made for it, lost the
/// device in runs n08 and n11 (2026-11-25): the title gives a slot that
/// those lists read by index a new texture. Why the card does not have the
/// new block's addresses yet is not known (n11 waited for `MakeResident`;
/// `indirect::tests::new_blocks_under_readers` never loses it). A block that
/// every submission begun before its making has left behind ([`Ripe`]) has
/// no such lists: pieces are cut from those first.
fn ahead() -> usize {
    static AHEAD: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *AHEAD.get_or_init(|| {
        std::env::var("VICTORY_RIPE_BLOCKS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1).min(TEXTURE_KEPT)
    })
}

/// Submissions begun and finished ([`crate::host::submissions`]), and how
/// many blocks to make ahead (0: every block is ripe at once).
#[derive(Clone, Copy)]
struct Ripe {
    started: u64,
    finished: u64,
    ahead: usize,
}

impl Ripe {
    const ALL: Ripe = Ripe { started: 0, finished: 0, ahead: 0 };

    fn now() -> Ripe {
        let (started, finished) = crate::host::submissions();
        // Not more than are kept ([`room`]): they would go and be made again.
        Ripe { started, finished, ahead: ahead().min(SPARES.load(Ordering::Relaxed)) }
    }

    fn is<B>(self, block: &Block<B>) -> bool {
        self.ahead == 0 || block.made <= self.finished
    }
}

/// Pieces cut from blocks that were not ripe, for want of a ripe one.
static UNRIPE: AtomicU64 = AtomicU64::new(0);

/// The free ranges of a block: start and length, never two that touch.
struct Ranges(BTreeMap<u64, u64>);

impl Ranges {
    fn new(size: u64) -> Ranges {
        Ranges(BTreeMap::from([(0, size)]))
    }

    /// The lowest place for `len` bytes at a multiple of `align`.
    fn take(&mut self, len: u64, align: u64) -> Option<u64> {
        let (start, size, at) = self.0.iter().find_map(|(&start, &size)| {
            let at = start.next_multiple_of(align);
            (at + len <= start + size).then_some((start, size, at))
        })?;
        self.0.remove(&start);
        if at > start {
            self.0.insert(start, at - start);
        }
        if at + len < start + size {
            self.0.insert(at + len, start + size - at - len);
        }
        Some(at)
    }

    fn give(&mut self, mut start: u64, mut len: u64) {
        if let Some((&before, &size)) = self.0.range(..start).next_back()
            && before + size == start
        {
            self.0.remove(&before);
            (start, len) = (before, len + size);
        }
        if let Some(size) = self.0.remove(&(start + len)) {
            len += size;
        }
        self.0.insert(start, len);
    }

    fn whole(&self, size: u64) -> bool {
        self.0.get(&0) == Some(&size)
    }
}

/// A part of a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    block: usize,
    start: u64,
    len: u64,
}

struct Block<B> {
    memory: B,
    free: Ranges,
    /// The end of the highest piece ever taken: above it the memory is as
    /// it was made (zeros).
    used_to: u64,
    /// Pieces taken and not given back (the resting ones are given back).
    held: u32,
    /// Being drained: no new piece is cut from it, and it goes when it is
    /// empty, whatever the empty blocks kept ([`drain_only`]).
    draining: bool,
    /// The newest submission begun when it was made ([`Ripe`]).
    made: u64,
    /// When that was (ms).
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    since: u64,
}

struct Pool<B> {
    /// `None`: a block let go, its place to be used again.
    blocks: Vec<Option<Block<B>>>,
    /// Pieces given back: the time before which each rests, and the
    /// submissions begun when it was given (it is used again once those have
    /// finished too, [`rest`]). Both only grow along the queue.
    resting: VecDeque<(u64, u64, Piece)>,
    /// The empty blocks it was last told to keep, and the most it keeps.
    spare: usize,
    most: usize,
    /// Bytes of a block, and the most blocks there are at once.
    block: u64,
    cap: usize,
    /// Times a new block was wanted and the cap was there, blocks made in
    /// all, and the most there were at once.
    capped: u64,
    created: u64,
    peak: usize,
    /// Blocks let go of (to the card or the PC).
    returned: u64,
    /// No new block is asked for before this time after one was refused
    /// ([`Pool::grow`]).
    retry_growth_at: u64,
    /// Bytes of the blocks there are, kept where the ledger reads them without the pool's
    /// lock (a gate asked under the lock read the count of the last unlocked look: the
    /// blocks made since were missing from its quota).
    mirror: Option<&'static AtomicU64>,
}

impl<B: Clone> Pool<B> {
    const fn new(most: usize, block: u64, cap: usize) -> Pool<B> {
        Pool { blocks: Vec::new(), resting: VecDeque::new(), spare: 0, most, block, cap, capped: 0, created: 0, peak: 0, returned: 0, retry_growth_at: 0, mirror: None }
    }

    const fn mirrored(mut self, bytes: &'static AtomicU64) -> Pool<B> {
        self.mirror = Some(bytes);
        self
    }

    /// Says the bytes of the blocks now.
    fn sync(&self) {
        if let Some(m) = self.mirror {
            m.store(self.blocks() as u64 * self.block, Ordering::Relaxed);
        }
    }

    /// A piece of `len` bytes and the memory it lies in, and whether that
    /// part was ever used before; `make` makes a block when none has room.
    fn take(&mut self, len: u64, align: u64, now: u64, make: impl FnMut() -> Option<B>) -> Option<(Piece, B, bool)> {
        self.take_ripe(len, align, now, Ripe::ALL, make)
    }

    /// The same from a block that is ripe, if one has room; `make` makes one
    /// ahead too, when few are empty.
    fn take_ripe(
        &mut self,
        len: u64,
        align: u64,
        now: u64,
        ripe: Ripe,
        mut make: impl FnMut() -> Option<B>,
    ) -> Option<(Piece, B, bool)> {
        // With blocks made ahead, what would be an allocation of its own (and
        // new when the card first reads it) lies in one of those too.
        if len == 0 || len > if ripe.ahead > 0 { self.block } else { self.block / 2 } {
            return None;
        }
        self.rested(now);
        let mut found = None;
        for (i, block) in self.blocks.iter_mut().enumerate() {
            if let Some(block) = block
                && !block.draining
                && ripe.is(block)
                && let Some(start) = block.free.take(len, align)
            {
                found = Some((i, start));
                break;
            }
        }
        if found.is_none() && ripe.ahead > 0 {
            // The one that has been there the longest.
            let mut unripe: Vec<(u64, usize)> =
                self.blocks.iter().enumerate().filter_map(|(i, b)| Some((b.as_ref().filter(|b| !b.draining)?.made, i))).collect();
            unripe.sort_unstable();
            found = unripe.into_iter().find_map(|(_, i)| Some((i, self.blocks[i].as_mut()?.free.take(len, align)?)));
        }
        let (i, start) = match found {
            Some(found) => found,
            None => {
                let memory = self.grow(now, &mut make)?;
                let i = self.add(memory, ripe.started);
                (i, self.blocks[i].as_mut()?.free.take(len, align)?)
            }
        };
        if ripe.ahead > 0 {
            if !ripe.is(self.blocks[i].as_ref()?) {
                let n = UNRIPE.fetch_add(1, Ordering::Relaxed) + 1;
                if n.is_power_of_two() {
                    tracing::info!("textures cut from blocks made while lists ran that still run: {n}");
                }
            }
            let empty = self.blocks.iter().flatten().filter(|b| !b.draining && b.free.whole(self.block)).count();
            if empty < ripe.ahead
                && let Some(memory) = self.grow(now, &mut make)
            {
                self.add(memory, ripe.started);
            }
        }
        let block = self.blocks[i].as_mut()?;
        let again = start < block.used_to;
        block.used_to = block.used_to.max(start + len);
        block.held += 1;
        Some((Piece { block: i, start, len }, block.memory.clone(), again))
    }

    /// A new block from `make`, unless one was refused less than 500 ms ago
    /// (codec-d/cool_fox 08e4574d: a refused 64 MiB block is not asked for
    /// again for each small texture; the blocks there are still used).
    fn grow(&mut self, now: u64, make: &mut impl FnMut() -> Option<B>) -> Option<B> {
        if now < self.retry_growth_at {
            return None;
        }
        if self.blocks() >= self.cap {
            self.capped += 1;
            return None;
        }
        let block = make();
        if block.is_none() {
            self.retry_growth_at = now.saturating_add(500);
        }
        block
    }

    fn add(&mut self, memory: B, made: u64) -> usize {
        let i = match self.blocks.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.blocks.push(None);
                self.blocks.len() - 1
            }
        };
        self.blocks[i] =
            Some(Block { memory, free: Ranges::new(self.block), used_to: 0, held: 0, draining: false, made, since: crate::host::now_ms() });
        self.created += 1;
        self.peak = self.peak.max(self.blocks());
        self.sync();
        i
    }

    /// Whether some block has a free place for `len` bytes at a multiple of
    /// `align`, as [`Pool::take`] would find it (pieces that rested long
    /// enough are free first).
    fn has_room(&mut self, len: u64, align: u64, now: u64) -> bool {
        self.rested(now);
        self.blocks
            .iter()
            .flatten()
            .filter(|b| !b.draining)
            .any(|b| b.free.0.iter().any(|(&start, &size)| start.next_multiple_of(align) + len <= start + size))
    }

    /// A piece given back at `now`, with `begun` submissions begun so far.
    fn give_at(&mut self, piece: Piece, now: u64, begun: u64) {
        let (floor, fence) = rest();
        if let Some(block) = self.blocks.get_mut(piece.block).and_then(Option::as_mut) {
            block.held = block.held.saturating_sub(1);
        }
        self.resting.push_back((now + floor, if fence { begun } else { 0 }, piece));
    }

    fn give(&mut self, piece: Piece, now: u64) {
        self.give_at(piece, now, crate::host::submissions().0);
    }

    /// Makes the pieces that rested long enough free, and lets go of empty
    /// blocks past [`SPARE`].
    fn rested(&mut self, now: u64) {
        self.reclaim(now, SPARES.load(Ordering::Relaxed), false);
    }

    /// [`Pool::rested`] with at most `limit` empty blocks kept; `sweep`: the
    /// empty blocks are looked at even if no piece came back.
    fn reclaim(&mut self, now: u64, limit: usize, sweep: bool) {
        self.reclaim_at(now, crate::host::submissions().1, limit, sweep);
    }

    /// [`Pool::reclaim`] when `finished` submissions have finished.
    fn reclaim_at(&mut self, now: u64, finished: u64, limit: usize, sweep: bool) {
        let mut any = false;
        while let Some(&(ready, begun, piece)) = self.resting.front()
            && ready <= now
            && begun <= finished
        {
            self.resting.pop_front();
            if let Some(block) = self.blocks[piece.block].as_mut() {
                block.free.give(piece.start, piece.len);
                any |= block.free.whole(self.block);
            }
        }
        // (Without a piece given back too, once there is less room.)
        let most = limit.min(self.most);
        if sweep || any || most < self.spare {
            self.spare = most;
            let mut spare = 0;
            let mut returned = 0;
            for block in &mut self.blocks {
                if let Some(b) = block
                    && b.free.whole(self.block)
                {
                    // A block being drained that is empty goes at once; the
                    // others are spares, up to `most`.
                    if b.draining {
                        *block = None;
                        returned += 1;
                        continue;
                    }
                    spare += 1;
                    if spare > most {
                        *block = None;
                        returned += 1;
                    }
                }
            }
            self.returned += returned;
            self.sync();
        }
    }

    /// Marks the blocks named as being drained and no other: no new piece is
    /// cut from them (the pieces they hold go back as the textures in them
    /// go), and each goes when it is empty. Returns how many blocks drain.
    fn drain_only(&mut self, which: &[usize]) -> usize {
        let mut draining = 0;
        for (i, block) in self.blocks.iter_mut().enumerate() {
            if let Some(block) = block {
                block.draining = which.contains(&i);
                draining += usize::from(block.draining);
            }
        }
        draining
    }

    fn blocks(&self) -> usize {
        self.blocks.iter().flatten().count()
    }
}

/// A mapped upload buffer's memory.
#[derive(Clone)]
struct Upload(ID3D12Resource, *mut u8);
// SAFETY: the mapping is written by the owners of its pieces, each its own.
unsafe impl Send for Upload {}

static TEXTURES: std::sync::LazyLock<Mutex<Pool<ID3D12Heap>>> =
    std::sync::LazyLock::new(|| Mutex::new(Pool::new(TEXTURE_KEPT, texture_block(), usize::MAX).mirrored(&TEXTURE_BLOCKS_BYTES)));
/// Bytes of the texture blocks made (the free part of them included), by [`Pool::sync`].
static TEXTURE_BLOCKS_BYTES: AtomicU64 = AtomicU64::new(0);
static STAGING: std::sync::LazyLock<Mutex<Pool<Upload>>> =
    std::sync::LazyLock::new(|| Mutex::new(Pool::new(STAGING_KEPT, STAGING_BLOCK, staging_most())));

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// New blocks refused: of textures for want of room on the card
/// ([`room_for_block`]), and of staging for the PC's memory ([`staging`]).
static REFUSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// For the memory line: new blocks refused for want of the card's room, for
/// the PC's memory, and of staging for the cap ([`staging_most`]).
pub(crate) fn refused() -> [u64; 3] {
    [REFUSED[0].load(Ordering::Relaxed), REFUSED[1].load(Ordering::Relaxed), lock(&STAGING).capped]
}

thread_local! {
    /// Set while the texture of a hot slot admitted past the soft cap is made ([`HotScope`]).
    static HOT_ADMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, a new block of the pool for this thread may be made up to the hard cap
/// (`VICTORY_READ_HOT_ADMIT`).
pub(crate) struct HotScope;

impl HotScope {
    pub(crate) fn enter() -> Self {
        HOT_ADMIT.set(true);
        HotScope
    }
}

impl Drop for HotScope {
    fn drop(&mut self) {
        HOT_ADMIT.set(false);
    }
}

/// Whether the card has room for a new block of `bytes` without leaving
/// `Normal`: the use with it stays under 92 % of the budget
/// ([`crate::vram::budget::soft_cap`]). Past that a texture is a placed
/// allocation of its own, which takes its own bytes and no more (a block
/// with one small texture in it takes all of them); the blocks there are
/// still used.
fn room_for_block(bytes: u64) -> bool {
    use crate::vram::{budget, ledger};
    let sample = budget::refresh_if_due();
    if sample.budget == 0 {
        return true;
    }
    // A slot the card reads, admitted past the soft cap by `VICTORY_READ_HOT_ADMIT` ([`HotScope`]),
    // may have its block up to the hard cap (the quota below still applies).
    // (The use is the look's plus what the ledger gained since: N blocks asked for between two
    // looks stop at the cap, and not at the Nth past it.)
    let used = budget::effective_used(sample);
    let past_soft = used.saturating_add(bytes) >= budget::soft_cap(sample.budget);
    if past_soft {
        if !HOT_ADMIT.get() || used.saturating_add(bytes) >= budget::hard_cap(sample.budget) {
            if sample.used.saturating_add(bytes) < budget::soft_cap(sample.budget) {
                budget::note_refused_by_pending();
            }
            return false;
        }
        crate::vram::read_stage::HOT_ADMIT[crate::vram::read_stage::BLOCKS].fetch_add(1, Ordering::Relaxed);
    }
    // And the textures there are (blocks and those made on their own, the
    // zombies among them) with it stay within the quota, which falls as the
    // targets grow ([`budget::tex_quota`]). (Asked under the pool's lock: the ledger reads the
    // pool's size from an atomic the pool keeps up to date, [`blocks_bytes`].)
    ledger::snapshot().textures().saturating_add(bytes) <= budget::tex_quota(sample)
}

/// Bytes of the pieces textures hold now.
static HELD: AtomicU64 = AtomicU64::new(0);

/// Bytes of the texture blocks no texture holds: the card's memory in use
/// by us that new textures take first.
pub(crate) fn texture_room() -> u64 {
    let pool = lock(&TEXTURES);
    (pool.blocks() as u64 * pool.block).saturating_sub(HELD.load(Ordering::Relaxed))
}

/// Bytes of the pieces textures hold now ([`texture_room`] is what is not
/// held of the blocks).
pub(crate) fn held_bytes() -> u64 {
    HELD.load(Ordering::Relaxed)
}

/// Bytes of the texture blocks made (the free part of them included).
pub(crate) fn blocks_bytes() -> u64 {
    // The ledger reads this from anywhere (even under the pool's own lock, as a gate for a
    // new block does): the pool says its size where it changes ([`Pool::sync`]).
    TEXTURE_BLOCKS_BYTES.load(Ordering::Relaxed)
}

/// For the memory line: blocks of textures and of staging buffers, in MiB.
pub(crate) fn memory() -> [u64; 2] {
    let (textures, staging) = (lock(&TEXTURES), lock(&STAGING));
    [textures.blocks() as u64 * (textures.block >> 20), staging.blocks() as u64 * (staging.block >> 20)]
}

/// For the memory line: pieces resting before they are used again, in the
/// pool of textures and in the one of staging buffers.
pub(crate) fn resting() -> [usize; 2] {
    [lock(&TEXTURES).resting.len(), lock(&STAGING).resting.len()]
}

/// For the memory line: blocks made in all and the most there were at once,
/// in the pool of textures and in the one of staging buffers (a pool of two
/// blocks kept empty that makes many is in churn).
pub(crate) fn churn() -> [(u64, usize, u64); 2] {
    let (textures, staging) = (lock(&TEXTURES), lock(&STAGING));
    [(textures.created, textures.peak, textures.returned), (staging.created, staging.peak, staging.returned)]
}

/// Drains the blocks of textures named (and no other): no new piece is cut
/// from them and each goes back to the card when its last piece does. Returns
/// how many blocks drain now.
pub(crate) fn drain_only(blocks: &[usize]) -> usize {
    let draining = lock(&TEXTURES).drain_only(blocks);
    DRAINING.store(draining, Ordering::Relaxed);
    draining
}

/// Blocks of textures being drained now ([`drain_only`]).
static DRAINING: AtomicUsize = AtomicUsize::new(0);

/// How many blocks of textures drain now.
pub(crate) fn draining() -> usize {
    DRAINING.load(Ordering::Relaxed)
}

/// Whether a block of textures has a free piece: a texture of [`PIECE`] bytes
/// or less can be cut from the blocks there are, with no new block.
pub(crate) fn has_free_piece() -> bool {
    textures_on() && lock(&TEXTURES).has_room(PIECE, PIECE, now())
}

/// The pieces each block of textures holds now, by block number (`0` for a
/// block let go).
pub(crate) fn blocks_held() -> Vec<u32> {
    lock(&TEXTURES).blocks.iter().map(|b| b.as_ref().map_or(0, |b| b.held)).collect()
}

/// The address of each block's heap, by block number (0 for a block let go): `vram::low` knows a
/// block by it, for a place used again by another block is another heap.
pub(crate) fn heap_ptrs() -> Vec<usize> {
    lock(&TEXTURES).blocks.iter().map(|b| b.as_ref().map_or(0, |b| b.memory.as_raw() as usize)).collect()
}

/// A reference to the heap of block `block`, if there is one: for a priority, which the caller
/// sets after it let go of every lock (the reference is let go with it).
pub(crate) fn heap_of(block: usize) -> Option<ID3D12Heap> {
    lock(&TEXTURES).blocks.get(block)?.as_ref().map(|b| b.memory.clone())
}

/// Bytes of a block of textures.
pub(crate) fn block_bytes() -> u64 {
    lock(&TEXTURES).block
}

/// The block `texture` is cut from, if it is cut from one.
pub(crate) fn block_of(texture: &ID3D12Resource) -> Option<usize> {
    PIECES.lock().unwrap_or_else(|e| e.into_inner()).get(&(texture.as_raw() as usize)).copied()
}

/// Textures let go only to give their pieces to new ones (the pool had none
/// free while the card was `Tight` or `Critical`), since the start.
static RECYCLED: AtomicU64 = AtomicU64::new(0);

/// Counts `n` such textures.
pub(crate) fn note_recycled(n: u64) {
    RECYCLED.fetch_add(n, Ordering::Relaxed);
}

/// Textures let go to recycle their pieces so far ([`note_recycled`]).
pub(crate) fn recycled() -> u64 {
    RECYCLED.load(Ordering::Relaxed)
}

/// Pooled textures (the address of each) and the block each is cut from.
static PIECES: std::sync::LazyLock<Mutex<std::collections::HashMap<usize, usize>>> =
    std::sync::LazyLock::new(Default::default);

/// Part of a block of mapped upload memory, back in the pool when dropped.
pub(crate) struct StagingPiece(Piece);

impl Drop for StagingPiece {
    fn drop(&mut self) {
        lock(&STAGING).give(self.0, now());
    }
}

/// `bytes` of upload memory, all zeros: the buffer it lies in, where in
/// that buffer, and its mapping. `None`: not pooled.
pub(crate) fn staging(host: &crate::host::Host, bytes: u64) -> Option<(StagingPiece, ID3D12Resource, u64, *mut u8)> {
    if !staging_on() {
        return None;
    }
    // Copies from a buffer begin at multiples of 512.
    let bytes = bytes.next_multiple_of(512);
    let (piece, memory, again) = lock(&STAGING).take(bytes, 512, now(), || {
        // (`VICTORY_RESIDENCY=1`: no new block for a texture picked by index
        // while commit is short; those a draw samples now still get one.)
        let speculative = crate::texture::PICKING.get().is_some() && !crate::texture::BAKING.get();
        if speculative && !crate::residency::allow_staging_growth(false) {
            return None;
        }
        // The PC's memory the card shares is nearly all in use: no new block,
        // the buffer is made on its own, which `texture.rs` refuses for a
        // texture picked by index, as without the pool.
        if crate::host::shared_pressure::critical() {
            REFUSED[1].fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let (buffer, data) = host.upload_buffer(STAGING_BLOCK)?;
        crate::host::name(&buffer, || "staging of textures (a block)".into());
        Some(Upload(buffer, data))
    })?;
    let owned = StagingPiece(piece);
    // SAFETY: the piece lies in the block's mapping.
    let data = unsafe { memory.1.add(piece.start as usize) };
    if again {
        // What is not detiled into it (an unmapped texture) uploads zeros,
        // as from a buffer of its own.
        // SAFETY: the piece is ours alone.
        unsafe { std::ptr::write_bytes(data, 0, bytes as usize) };
    }
    Some((owned, memory.0, piece.start, data))
}

/// An object the host texture holds and releases when it goes: its piece
/// is free then.
#[repr(C)]
struct Reclaim {
    methods: &'static [*const (); 3],
    references: AtomicU32,
    piece: Piece,
    /// The texture's address, the key in [`PIECES`].
    raw: usize,
}

struct Methods([*const (); 3]);
// SAFETY: function addresses only.
unsafe impl Sync for Methods {}

static RECLAIM: Methods = Methods([query as *const (), add_ref as *const (), release as *const ()]);

unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    const E_NOINTERFACE: HRESULT = HRESULT(0x8000_4002_u32 as i32);
    // SAFETY: COM's arguments.
    unsafe {
        if out.is_null() {
            return HRESULT(0x8000_4003_u32 as i32);
        }
        if iid.as_ref().is_some_and(|iid| *iid == IUnknown::IID) {
            add_ref(this);
            *out = this;
            return HRESULT(0);
        }
        *out = std::ptr::null_mut();
    }
    E_NOINTERFACE
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: one of ours, alive while a reference to it is.
    unsafe { (*this.cast::<Reclaim>()).references.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // SAFETY: as above; the last reference frees the box it was made as.
    unsafe {
        let left = (*this.cast::<Reclaim>()).references.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            let gone = Box::from_raw(this.cast::<Reclaim>());
            PIECES.lock().unwrap_or_else(|e| e.into_inner()).remove(&gone.raw);
            HELD.fetch_sub(gone.piece.len, Ordering::Relaxed);
            lock(&TEXTURES).give(gone.piece, now());
        }
        left
    }
}

/// Whether textures of 64 KiB and less are placed at multiples of 4 KiB in
/// their block, where the host allows it (`VICTORY_POOL_SMALL=1`; otherwise
/// at multiples of 64 KiB, as every other texture).
///
/// The two device losses of the night of 2026-11-25 with the pool in the
/// report (runs steps-ab2 and start-3) faulted in the same kind of texture:
/// 256x256, block-compressed, 7 levels, placed at a 4 KiB multiple that is no
/// 64 KiB one (offsets 0x406000 and 0x3fe6000 of their blocks), never used
/// before, read by the card the moment its slot was made; the descriptor's
/// base of both lies 0xa000 into the piece, on a 64 KiB multiple, and its
/// first level of 32 KiB from there ends 0x2000 past the piece. Why the card
/// faulted there is not proven; textures at 64 KiB multiples have none of
/// that, for some memory (at most 60 KiB a small texture).
fn small_placement() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_POOL_SMALL") {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_POOL_SMALL").is_some_and(|v| v != "0"))
}

/// Diagnostics: whether the card reads a pooled texture inside the piece it
/// was placed in. A block's address is taken as the lowest of its textures'
/// descriptor bases less their pieces' starts (a texture's first level may
/// lie past its piece's start, never before it); a texture whose first level
/// the card would read from past its piece's end is said loudly.
#[cfg(feature = "diagnostics")]
fn where_the_card_reads(heap: &ID3D12Heap, texture: &ID3D12Resource, piece: Piece) {
    static BLOCKS: Mutex<Vec<(usize, u64)>> = Mutex::new(Vec::new());
    static SAID: AtomicU64 = AtomicU64::new(0);
    let Some(base) = crate::book::address(texture) else { return };
    let Some(seen) = base.checked_sub(piece.start) else { return };
    let raw = heap.as_raw() as usize;
    let block = {
        let mut blocks = BLOCKS.lock().unwrap_or_else(|e| e.into_inner());
        match blocks.iter_mut().find(|b| b.0 == raw) {
            Some(b) => {
                b.1 = b.1.min(seen);
                b.1
            }
            None => {
                if blocks.len() >= 4096 {
                    blocks.remove(0);
                }
                blocks.push((raw, seen));
                seen
            }
        }
    };
    let into = base - block - piece.start;
    // SAFETY: a live texture.
    let desc = unsafe { texture.GetDesc() };
    // The first level's bytes, as a copy would have them.
    let mut level = 0u64;
    if let Some(host) = crate::host::made_host() {
        // SAFETY: plain query of a valid description.
        unsafe { host.device.GetCopyableFootprints(&desc, 0, 1, 0, None, None, None, Some(&raw mut level)) };
    }
    if into + level > piece.len {
        let n = SAID.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 50 || n.is_power_of_two() {
            // (Debug only: it assumes a texture's address is its block's
            // start and its piece's offset, which this driver does not
            // keep: 56 false alarms in run pool-1.)
            tracing::debug!(
                times = n,
                base = format_args!("{base:#x}"),
                piece_start = format_args!("{:#x}", piece.start),
                piece_len = format_args!("{:#x}", piece.len),
                into = format_args!("{into:#x}"),
                first_level_bytes = format_args!("{level:#x}"),
                width = desc.Width,
                height = desc.Height,
                levels = desc.MipLevels,
                format = desc.Format.0,
                "POOL: the card reads a pooled texture's first level past the end of the piece it was placed in"
            );
        }
    }
    // Every placement offset and where the first level lies, a few of them.
    static SHOWN: AtomicU64 = AtomicU64::new(0);
    if into > 0 && SHOWN.fetch_add(1, Ordering::Relaxed) < 40 {
        tracing::info!(
            into = format_args!("{into:#x}"),
            piece_start = format_args!("{:#x}", piece.start),
            piece_len = format_args!("{:#x}", piece.len),
            width = desc.Width,
            height = desc.Height,
            levels = desc.MipLevels,
            format = desc.Format.0,
            alignment = desc.Alignment,
            "pool: a texture's first level lies past its piece's start"
        );
    }
}

/// Textures made in the last second ([`fresh`]), and when.
static RECENT: Mutex<VecDeque<(usize, u64)>> = Mutex::new(VecDeque::new());

/// Whether `texture` was made in a block in the last second.
pub(crate) fn fresh(texture: &ID3D12Resource) -> bool {
    let raw = texture.as_raw() as usize;
    let since = now().saturating_sub(1000);
    RECENT.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().take_while(|r| r.1 >= since).any(|r| r.0 == raw)
}

fn made_now(texture: &ID3D12Resource) {
    let now = now();
    let raw = texture.as_raw() as usize;
    {
        let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
        while recent.front().is_some_and(|r| r.1 + 1000 < now) {
            recent.pop_front();
        }
        recent.push_back((raw, now));
    }
    let begun = crate::host::submissions().0;
    NEWEST_BEGUN.fetch_max(begun, Ordering::Relaxed);
    let mut unseen = UNSEEN.lock().unwrap_or_else(|e| e.into_inner());
    let finished = crate::host::submissions().1;
    // Those every submission begun before them has left behind are no
    // one's concern any more (and a raw pointer may come again).
    unseen.retain(|_, b| *b > finished);
    unseen.insert(raw, begun);
}

/// Pooled textures made while submissions begun before them may still run:
/// the submissions begun when each was made.
static UNSEEN: std::sync::LazyLock<Mutex<std::collections::HashMap<usize, u64>>> = std::sync::LazyLock::new(Default::default);
/// The newest of those numbers (nothing to look up once it has finished).
static NEWEST_BEGUN: AtomicU64 = AtomicU64::new(0);

/// Whether a texture was made in a block while a submission begun before
/// it may still run ([`begun_before`]).
pub(crate) fn any_unseen() -> bool {
    NEWEST_BEGUN.load(Ordering::Relaxed) > crate::host::submissions().1
}

/// The submissions begun when `texture` was made in a block, if one of
/// those may still be on the card: lists already sent then must not find it
/// in a slot they read by index ([`crate::descriptor::host::show_new_later`]).
/// Every device loss with the pool in the report (runs n08, n11, n15,
/// steps-ab2, start-3 and the user's play-1125-2107) was a page fault at the
/// first byte of a texture made that very millisecond, its title slot
/// changed "at once" while lists sent before it read that slot by index.
pub(crate) fn begun_before(texture: &ID3D12Resource) -> Option<u64> {
    if !any_unseen() {
        return None;
    }
    let finished = crate::host::submissions().1;
    let raw = texture.as_raw() as usize;
    let unseen = UNSEEN.lock().unwrap_or_else(|e| e.into_inner());
    unseen.get(&raw).copied().filter(|&begun| begun > finished)
}

/// Makes `texture` give `piece` back when the last reference to it goes.
fn give_back_with(texture: &ID3D12Resource, piece: Piece) {
    const KEY: GUID = GUID::from_u128(0x6f0e2f0c_5a59_4b1e_9a3f_7f4d2c9be713);
    let raw = texture.as_raw() as usize;
    PIECES.lock().unwrap_or_else(|e| e.into_inner()).insert(raw, piece.block);
    let made = Box::into_raw(Box::new(Reclaim { methods: &RECLAIM.0, references: AtomicU32::new(1), piece, raw }));
    // SAFETY: a COM object of ours with one reference, which this takes and
    // drops at the end; the texture takes its own.
    unsafe {
        let object = IUnknown::from_raw(made.cast());
        if texture.SetPrivateDataInterface(&KEY, &object).is_err() {
            // Never given back: the piece stays taken, nothing is reused
            // under a texture that may be alive.
            std::mem::forget(object);
        }
    }
}

/// A texture of `desc` (no target, depth or unordered access) in a block;
/// `None`: not pooled, or the host refused.
///
/// # Safety
/// `desc` is a valid description.
pub(crate) unsafe fn texture(
    device: &ID3D12Device,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    if !textures_on() {
        return None;
    }
    // Small textures lie at multiples of 4 KiB where the host allows it
    // (the top mip is 64 KiB at most) and [`small_placement`] says so: 64 KiB
    // each otherwise.
    // SAFETY: the caller's description.
    let mut d = unsafe { *desc };
    d.Alignment = if small_placement() { u64::from(D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT) } else { 0 };
    // SAFETY: plain queries.
    let mut info = unsafe { device.GetResourceAllocationInfo(0, &[d]) };
    if info.SizeInBytes == u64::MAX || info.Alignment != d.Alignment {
        d.Alignment = 0;
        info = unsafe { device.GetResourceAllocationInfo(0, &[d]) };
    }
    // Only a texture of one piece or less: a larger one is an allocation of
    // its own, which goes back to the card when it is let go ([`PIECE`]).
    if info.SizeInBytes == u64::MAX || info.SizeInBytes > PIECE {
        return None;
    }
    #[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
    let (piece, heap, again) = lock(&TEXTURES).take_ripe(info.SizeInBytes, info.Alignment.max(1), now(), Ripe::now(), || {
        let block = texture_block();
        if !room_for_block(block) {
            REFUSED[0].fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: block,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES | crate::host::not_resident(),
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        if let Err(e) = unsafe { device.CreateHeap(&desc, &mut heap) } {
            crate::residency::allocation_error(&e);
            tracing::warn!(error = %e, "no block of texture memory");
        }
        if let Some(h) = &heap
            && let Err(e) = crate::host::resident(device, h).and_then(|()| crate::host::mapped(device))
        {
            tracing::warn!(error = %e, "a block of texture memory is not resident");
            return None;
        }
        heap
    })?;
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: the piece is no one else's; the heap lives while a piece of
    // it is taken.
    let result = unsafe { device.CreatePlacedResource(&heap, piece.start, &d, state, None, &mut made) };
    match (result, made) {
        (Ok(()), Some(made)) => {
            HELD.fetch_add(piece.len, Ordering::Relaxed);
            give_back_with(&made, piece);
            made_now(&made);
            #[cfg(feature = "diagnostics")]
            {
                crate::book::made(&made, || "a texture in a block".into());
                where_the_card_reads(&heap, &made, piece);
                crate::book::block(&heap, &made, piece.start, texture_block());
                crate::book::note(made.as_raw() as usize, || {
                    let block = lock(&TEXTURES).blocks.get(piece.block).and_then(Option::as_ref).map(|b| (b.made, b.since));
                    let (submission, since) = block.unwrap_or_default();
                    format!(
                        "; piece {:#x}+{:#x} of block {} {:#x} made {:.1} s before it at submission {submission}, used before: {again}, made at submissions {:?}",
                        piece.start,
                        piece.len,
                        piece.block,
                        heap.as_raw() as usize,
                        now().saturating_sub(since) as f64 / 1e3,
                        crate::host::submissions()
                    )
                });
            }
            Some(made)
        }
        _ => {
            lock(&TEXTURES).give(piece, now());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The block of the tests' pools (the staging one; textures' is 16 MiB by default).
    const BLOCK: u64 = STAGING_BLOCK;

    #[test]
    fn a_failed_block_is_not_retried_for_each_small_upload() {
        let mut pool: Pool<u32> = Pool::new(2, BLOCK, usize::MAX);
        let calls = std::cell::Cell::new(0);
        let refuse = || {
            calls.set(calls.get() + 1);
            None
        };
        for size in [704008, 179720, 179720, 24080, 48648, 524288, 89616, 351760] {
            assert!(pool.take(size, 512, 12, refuse).is_none());
        }
        assert_eq!(calls.get(), 1);
        assert!(pool.take(24080, 512, 1012, || Some(1)).is_some());
    }

    #[test]
    fn budget_tick_reclaims_idle_blocks_without_reusing_live_or_resting_pieces() {
        let mut pool = Pool::new(STAGING_KEPT, BLOCK, usize::MAX);
        let (held, _, _) = pool.take(BLOCK / 2, 1, 0, || Some(1)).unwrap();
        let (resting, _, _) = pool.take(BLOCK / 2, 1, 0, || Some(2)).unwrap();
        pool.give_at(resting, 0, 0);
        for i in 0..12 {
            pool.add(i, 0);
        }
        pool.reclaim(0, SPARE_KEPT, true);
        assert_eq!(pool.blocks(), STAGING_KEPT + 1);
        pool.reclaim(REST - 1, SPARE, true);
        assert_eq!(pool.blocks(), SPARE + 1);
        assert_eq!(pool.resting.len(), 1);
        pool.reclaim(REST, 0, true);
        assert_eq!(pool.blocks(), 1);
        assert!(pool.resting.is_empty());
        pool.give_at(held, REST, 0);
        pool.reclaim(2 * REST, 0, true);
        assert_eq!(pool.blocks(), 0);
    }

    /// The pool says its bytes where they change, so a gate asked under its lock (the ledger
    /// cannot take the lock) sees the block made a moment ago, and the one let go.
    #[test]
    fn the_mirror_follows_the_blocks_made_and_let_go() {
        static BYTES: AtomicU64 = AtomicU64::new(0);
        let mut pool: Pool<u32> = Pool::new(0, 1 << 20, usize::MAX).mirrored(&BYTES);
        let (a, _, _) = pool.take(1 << 19, 1, 0, || Some(1)).unwrap();
        assert_eq!(BYTES.load(Ordering::Relaxed), 1 << 20);
        let (_b, _, _) = pool.take(1 << 19, 1, 0, || Some(2)).unwrap();
        let (_c, _, _) = pool.take(1 << 19, 1, 0, || Some(3)).unwrap();
        assert_eq!(BYTES.load(Ordering::Relaxed), 2 << 20, "the third piece made a second block");
        pool.give_at(a, 0, 0);
        pool.reclaim(10 * REST, 0, true);
        assert_eq!(BYTES.load(Ordering::Relaxed), pool.blocks() as u64 * (1 << 20));
    }

    #[test]
    fn ranges_are_cut_aligned_and_join_again() {
        let mut r = Ranges::new(1024);
        assert_eq!(r.take(100, 64), Some(0));
        assert_eq!(r.take(100, 64), Some(128));
        assert_eq!(r.take(28, 4), Some(100));
        assert_eq!(r.take(2000, 4), None);
        r.give(128, 100);
        r.give(0, 100);
        assert!(!r.whole(1024));
        r.give(100, 28);
        assert!(r.whole(1024));
    }

    /// A piece comes back when the floor has passed and every submission
    /// begun when it was given has finished, whichever is later.
    #[test]
    fn a_piece_rests_until_the_submissions_it_was_given_among_have_finished() {
        let mut pool: Pool<u32> = Pool::new(SPARE, 1 << 20, usize::MAX);
        let (piece, _, _) = pool.take(1 << 19, 1, 0, || Some(1)).unwrap();
        // Given at 100 while submission 7 was the newest begun.
        pool.give_at(piece, 100, 7);
        let (floor, fence) = rest();
        assert!(fence, "the fence counts unless VICTORY_POOL_REST_FENCE=0");
        // Past the floor, but 6 is the newest finished: it rests.
        pool.reclaim_at(100 + floor, 6, SPARE, false);
        assert_eq!(pool.resting.len(), 1);
        // 7 has finished, the floor has not passed: it rests.
        pool.reclaim_at(100 + floor - 1, 7, SPARE, false);
        assert_eq!(pool.resting.len(), 1);
        // Both: free again, and the empty block stays as a spare.
        pool.reclaim_at(100 + floor, 7, SPARE, false);
        assert!(pool.resting.is_empty());
        assert!(pool.blocks[0].as_ref().unwrap().free.whole(1 << 20));
    }

    /// Pieces given later never come back before those given earlier (the
    /// queue is read from its front).
    #[test]
    fn pieces_come_back_in_the_order_they_were_given() {
        let mut pool: Pool<u32> = Pool::new(SPARE, 1 << 20, usize::MAX);
        let (a, _, _) = pool.take(1 << 19, 1, 0, || Some(1)).unwrap();
        let (b, _, _) = pool.take(1 << 19, 1, 0, || Some(1)).unwrap();
        pool.give_at(a, 0, 9);
        pool.give_at(b, 0, 5);
        // 5 finished, 9 not: `b` waits behind `a`.
        pool.reclaim_at(u64::MAX, 5, SPARE, false);
        assert_eq!(pool.resting.len(), 2);
        pool.reclaim_at(u64::MAX, 9, SPARE, false);
        assert!(pool.resting.is_empty());
    }

    /// A pool at its cap makes no new block, counts the times it was asked,
    /// and still cuts from the blocks it has.
    #[test]
    fn a_pool_at_its_cap_makes_no_new_block() {
        let mut pool: Pool<u32> = Pool::new(SPARE, 1 << 20, 2);
        let make = || Some(1);
        // Two blocks of 1 MiB, filled by four halves.
        let halves: Vec<Piece> = (0..4).map(|_| pool.take(1 << 19, 1, 0, make).unwrap().0).collect();
        assert_eq!(pool.blocks(), 2);
        assert!(pool.take(1 << 19, 1, 0, make).is_none());
        assert_eq!(pool.capped, 1);
        // One given back and rested: its place is used, no third block made.
        pool.give_at(halves[0], 0, 0);
        pool.reclaim_at(u64::MAX, u64::MAX, SPARE, false);
        assert!(pool.take(1 << 19, 1, 0, make).is_some());
        assert_eq!(pool.blocks(), 2);
    }

    /// A block of 16 MiB takes pieces to 8 MiB, and with blocks made ahead to
    /// 16; a texture past that is not pooled.
    #[test]
    fn a_small_block_pools_what_fits_it() {
        let block = 16 << 20;
        let mut pool: Pool<u32> = Pool::new(TEXTURE_KEPT, block, usize::MAX);
        assert!(pool.take(block / 2, 65536, 0, || Some(1)).is_some());
        assert!(pool.take(block / 2 + 65536, 65536, 0, || Some(1)).is_none());
        let at = Ripe { started: 0, finished: 0, ahead: 2 };
        assert!(pool.take_ripe(block, 65536, 0, at, || Some(1)).is_some());
        assert!(pool.take_ripe(block + 65536, 65536, 0, at, || Some(1)).is_none());
    }

    #[test]
    fn what_the_pools_keep_empty_is_one_block_and_two() {
        // One block of 16 MiB of the card, which the state reads raw; two of
        // 64 MiB of the PC's memory.
        const { assert!(TEXTURE_KEPT == 1) };
        const { assert!(STAGING_KEPT == 2) };
        // Whatever the state says (`Normal` too), no more empty ones stay.
        let kept = |pool_most: usize, state_limit: usize| state_limit.min(pool_most);
        assert_eq!(kept(STAGING_KEPT, spares_in(Some(crate::vram::budget::VramState::Normal), true)), 2);
        assert_eq!(kept(STAGING_KEPT, spares_in(Some(crate::vram::budget::VramState::Tight), true)), 2);
        assert_eq!(kept(TEXTURE_KEPT, spares_in(Some(crate::vram::budget::VramState::Normal), true)), 1);
        // The staging pool keeps two empty blocks of many that went empty.
        let mut pool: Pool<u32> = Pool::new(STAGING_KEPT, BLOCK, usize::MAX);
        for i in 0..6 {
            pool.add(i, 0);
        }
        pool.reclaim_at(0, 0, SPARE_KEPT, true);
        assert_eq!(pool.blocks(), STAGING_KEPT);
    }

    /// A block being drained takes no new piece, has no free place for the
    /// others to count on, and goes when its last piece is given back, even
    /// within the empty blocks kept.
    #[test]
    fn a_draining_block_takes_no_piece_and_goes_when_empty() {
        let mut pool: Pool<u32> = Pool::new(TEXTURE_KEPT, 4 * PIECE, usize::MAX);
        let first: Vec<Piece> = (0..4).map(|_| pool.take(PIECE, PIECE, 0, || Some(1)).unwrap().0).collect();
        let other = pool.take(PIECE, PIECE, 0, || Some(2)).unwrap().0;
        assert_eq!((first[0].block, other.block), (0, 1));
        assert_eq!(pool.drain_only(&[0]), 1);
        // A piece of the draining block comes back and rests; once it has,
        // the free place is the other block's, not the draining one's.
        pool.give_at(first[0], 0, 0);
        let (taken, _, _) = pool.take(PIECE, PIECE, u64::MAX, || Some(3)).unwrap();
        assert_eq!(taken.block, 1);
        assert!(pool.blocks[0].as_ref().unwrap().free.0.contains_key(&0), "its piece is free, and not taken");
        // Everyone else gives theirs back: the block goes whole, though one
        // empty block is kept: the other one has pieces held yet.
        for p in &first[1..] {
            pool.give_at(*p, 0, 0);
        }
        pool.reclaim_at(u64::MAX, u64::MAX, TEXTURE_KEPT, false);
        assert!(pool.blocks[0].is_none());
        assert_eq!(pool.returned, 1);
        assert_eq!(pool.blocks(), 1);
        // Marking none drains none.
        assert_eq!(pool.drain_only(&[]), 0);
    }

    /// A free piece is a free place, and a block's count of held pieces
    /// follows the pieces taken and given back.
    #[test]
    fn free_pieces_and_held_pieces_are_counted() {
        let mut pool: Pool<u32> = Pool::new(TEXTURE_KEPT, 4 * PIECE, 1);
        assert!(!pool.has_room(PIECE, PIECE, 0));
        let taken: Vec<Piece> = (0..4).map(|_| pool.take(PIECE, PIECE, 0, || Some(1)).unwrap().0).collect();
        assert_eq!(pool.blocks().min(1), 1);
        assert_eq!(pool.blocks[0].as_ref().unwrap().held, 4);
        // The block is full, and no second one is made (cap 1): no free piece.
        assert!(!pool.has_room(PIECE, PIECE, 0));
        assert!(pool.take(PIECE, PIECE, 0, || Some(1)).is_none());
        pool.give_at(taken[1], 0, 0);
        assert_eq!(pool.blocks[0].as_ref().unwrap().held, 3);
        // Given back but resting: not free yet; free once it has rested.
        assert!(!pool.has_room(PIECE, PIECE, 0));
        assert!(pool.has_room(PIECE, PIECE, u64::MAX));
        // Three left; the one that empties the block is the last.
        for p in [taken[0], taken[2], taken[3]] {
            pool.give_at(p, 0, 0);
        }
        assert_eq!(pool.blocks[0].as_ref().unwrap().held, 0);
    }

    #[test]
    fn empty_blocks_stay_while_the_card_has_room() {
        use crate::vram::budget::VramState::*;
        assert_eq!(spares_in(Some(Normal), true), SPARE_KEPT);
        assert_eq!(spares_in(Some(Tight), true), SPARE);
        assert_eq!(spares_in(Some(Critical), true), SPARE);
        assert_eq!(spares_in(Some(Normal), false), SPARE);
        assert_eq!(spares_in(None, true), SPARE);
    }

    #[test]
    fn pieces_never_overlap_and_rest_before_they_are_used_again() {
        let mut pool: Pool<u32> = Pool::new(SPARE, BLOCK, usize::MAX);
        let made = std::cell::Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            Some(made.get())
        };
        let mut taken: Vec<Piece> = Vec::new();
        for i in 0..500u64 {
            let (p, _, again) = pool.take(65536 * (1 + i % 7), 65536, 0, make).unwrap();
            assert!(!again);
            assert!(taken.iter().all(|q| q.block != p.block || p.start + p.len <= q.start || q.start + q.len <= p.start));
            taken.push(p);
        }
        let blocks = pool.blocks();
        assert!(blocks >= 2);
        // Given back at 10: not used again before 10 + REST.
        let first = taken[0];
        pool.give_at(first, 10, 0);
        let (p, _, _) = pool.take(first.len, 65536, 10 + REST - 1, make).unwrap();
        assert_ne!((p.block, p.start), (first.block, first.start));
        let (q, _, again) = pool.take(first.len, 65536, 10 + REST, make).unwrap();
        assert_eq!((q.block, q.start, again), (first.block, first.start, true));
        // Everything back: the empty blocks past the spare ones go.
        for p in taken.drain(1..).chain([p, q]) {
            pool.give_at(p, 20, 0);
        }
        pool.rested(20 + REST);
        assert_eq!(pool.blocks(), blocks.min(SPARE));
        // Too big for a block, and a block that cannot be made.
        assert!(pool.take(BLOCK, 65536, 30, make).is_none());
        let mut none: Pool<u32> = Pool::new(SPARE, BLOCK, usize::MAX);
        assert!(none.take(65536, 65536, 0, || None).is_none());
    }

    #[test]
    fn pieces_come_from_blocks_older_than_the_lists_that_run() {
        let mut pool: Pool<u64> = Pool::new(SPARE_KEPT, BLOCK, usize::MAX);
        let made = std::cell::Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            Some(made.get())
        };
        let at = |started, finished| Ripe { started, finished, ahead: 2 };
        let take = |pool: &mut Pool<u64>, ripe| pool.take_ripe(BLOCK / 2, 65536, 0, ripe, make).unwrap().1;
        // Nothing runs: at once, and two are made ahead, one a time.
        assert_eq!(take(&mut pool, at(0, 0)), 1);
        assert_eq!(made.get(), 2);
        assert_eq!(take(&mut pool, at(0, 0)), 1);
        assert_eq!(made.get(), 3);
        // 4 is made while submission 5 runs.
        assert_eq!(take(&mut pool, at(5, 4)), 2);
        assert_eq!(made.get(), 4);
        assert_eq!(take(&mut pool, at(5, 4)), 2);
        assert_eq!(take(&mut pool, at(6, 4)), 3);
        assert_eq!(take(&mut pool, at(6, 4)), 3);
        // None is ripe: the oldest; it is ripe once 5 has finished.
        assert_eq!(take(&mut pool, at(7, 4)), 4);
        assert_eq!(take(&mut pool, at(7, 5)), 4);
        // A whole block's worth too.
        assert_eq!(pool.take_ripe(BLOCK, 65536, 0, at(8, 7), make).unwrap().1, 5);
        // Off: the first with room, whatever its age, none ahead.
        let n = made.get();
        assert_eq!(pool.take(BLOCK / 2, 65536, 0, make).unwrap().1, 6);
        assert_eq!(made.get(), n);
        assert!(pool.take(BLOCK, 65536, 0, make).is_none());
    }

    /// A texture placed in a heap holds no reference to it that its count
    /// shows (this host, 2026-11-25: 1 before placing, 1 with the texture):
    /// the pool must not count on one, and does not (a block goes only with
    /// every piece back and rested, [`Pool::rested`]). Said here, and the
    /// count is the same again once the texture went.
    #[test]
    fn a_placed_texture_holds_its_heap() {
        let Some(host) = crate::host::host() else { return };
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: 1 << 20,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES,
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        unsafe { host.device.CreateHeap(&desc, &mut heap) }.unwrap();
        let heap = heap.unwrap();
        let before = crate::host::references(&heap);
        let texture_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 256,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a live heap, a valid description.
        unsafe { host.device.CreatePlacedResource(&heap, 0, &texture_desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.unwrap();
        let made = made.unwrap();
        let held = crate::host::references(&heap);
        println!("heap references: {before} before placing, {held} with a texture in it");
        assert!(held >= before);
        drop(made);
        assert_eq!(crate::host::references(&heap), before);
    }

    /// A pooled texture's piece comes back when its last reference goes, not
    /// before; its staging piece begins as zeros.
    #[test]
    fn a_texture_gives_its_piece_back_when_it_goes() {
        let Some(host) = crate::host::host() else { return };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 256,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        // SAFETY: a valid description.
        let Some(t) = (unsafe { texture(&host.device, &desc, D3D12_RESOURCE_STATE_COMMON) }) else { return };
        assert_eq!(crate::host::references(&t), 1, "what the texture holds is no reference to it");
        let resting = || lock(&TEXTURES).resting.len();
        let before = resting();
        let other = t.clone();
        drop(t);
        assert_eq!(resting(), before);
        drop(other);
        assert_eq!(resting(), before + 1);
        // SAFETY: the piece's mapping, 4096 bytes of it ours.
        unsafe {
            let (piece, _, at, data) = staging(host, 4096).unwrap();
            assert!(at.is_multiple_of(512));
            std::ptr::write_bytes(data, 0xAB, 4096);
            drop(piece);
            lock(&STAGING).rested(u64::MAX);
            let (_piece, _, _, data) = staging(host, 4096).unwrap();
            assert!((0..4096).all(|i| *data.add(i) == 0));
            // SAFETY: plain query.
            assert!(host.device.GetDeviceRemovedReason().is_ok());
        }
    }
}
