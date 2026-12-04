//! `VICTORY_READ_TRACK` (`0` off, the default; `1` textures picked by an index the
//! shader computes; `2` also those a descriptor table names): beside every texture
//! handle it picks from the view heap, the program stores `1` into the dword of
//! that heap slot in the root UAV [`SLOT_READS`]. The host reads the buffer back
//! every so often and zeroes it, and learns which slots the card reads, which the
//! CPU cannot see for textures the shader picks by index (`DESIGN-DETECTOR-LEITURA.md`).
//!
//! * One store per handle made (not per sample): a handle made in a block that
//!   runs and not sampled marks a slot read that was not. Never fewer.
//! * Every lane stores its own index (the same dword, the same value: idempotent).
//!   A root descriptor is not bounds-checked by the hardware, so the index is
//!   clamped into [`READS_COUNT`] dwords first; the last dword is the sink.
//! * Pixel programs: the unordered write ends the early depth and stencil tests
//!   unless they are forced. Three cases (`DESIGN-DETECTOR-LEITURA.md` §2.1b):
//!   - the tests are already off (depth, stencil reference or coverage export, or an
//!     unordered view of its own): tracked as it is, no `[earlydepthstencil]`;
//!   - no discard either: tracked with `[earlydepthstencil]` (exact: nothing the
//!     program does depends on the late tests);
//!   - a discard alone (the tests run early, the writes late): not tracked; lowered
//!     again without stores ([`without_tracking`]). The one real hole.
//!
//! Part of the translation: the shader cache keys on the mode, only when it is on
//! (`victory-gpu`'s `shader_cache.rs`), so the translations cached without it keep
//! their key.

use super::super::shader::{EXPORT_COVERAGE, EXPORT_DEPTH, EXPORT_STENCIL, READS_COUNT, SLOT_READS, Shader};
use super::{Attr, Bin, Lower, RootType, Source, Tag, V};

#[cfg(test)]
thread_local! {
    /// For a test's thread alone: [`read_track`].
    pub(crate) static READ_TRACK_HERE: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
    /// Whether the last program finished here had the early tests forced.
    pub(crate) static FORCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// While a program is lowered again without its stores ([`without_tracking`]).
    static SUPPRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The program this thread lowered last: texture handles picked from the heap
    /// that tracking covers (made whether or not it stored), stores emitted, and
    /// whether it was lowered a second time without them ([`take_stats`]).
    static LAST: std::cell::Cell<Stats> = const { std::cell::Cell::new(Stats { index_reads: 0, tracked: 0, dropped: false, why: 0 }) };
}

/// What tracking did to the program a thread lowered last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Texture handles the mode covers.
    pub index_reads: u32,
    /// Stores emitted.
    pub tracked: u32,
    /// A pixel program that discards where the early tests run: lowered again without
    /// stores (the one real hole, `WHY_DISCARD` alone).
    pub dropped: bool,
    /// Why a pixel program is not simply early-tested: `WHY_*` bits.
    pub why: u8,
}

pub const WHY_DISCARD: u8 = 1;
pub const WHY_DEPTH: u8 = 2;
pub const WHY_STENCIL: u8 = 4;
pub const WHY_COVERAGE: u8 = 8;
pub const WHY_UAV: u8 = 16;

/// The `WHY_*` bits of a pixel program (0 for the other stages).
pub(super) fn why(s: &Shader) -> u8 {
    if !s.pixel {
        return 0;
    }
    let exports = s.exports;
    (u8::from(s.kills > 0) * WHY_DISCARD)
        | (u8::from(exports & EXPORT_DEPTH != 0) * WHY_DEPTH)
        | (u8::from(exports & EXPORT_STENCIL != 0) * WHY_STENCIL)
        | (u8::from(exports & EXPORT_COVERAGE != 0) * WHY_COVERAGE)
        | (u8::from(s.uav_use) * WHY_UAV)
}

/// The mode (`VICTORY_READ_TRACK`: 0, 1 or 2; anything else is 0).
pub fn read_track() -> u8 {
    #[cfg(test)]
    if let Some(mode) = READ_TRACK_HERE.get() {
        return mode;
    }
    static MODE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("VICTORY_READ_TRACK").as_deref().map(str::trim) {
        Ok("1") => 1,
        Ok("2") => 2,
        _ => 0,
    })
}

/// The mode this thread lowers with now (0 while a program is lowered again
/// without its stores).
fn active() -> u8 {
    if SUPPRESSED.get() { 0 } else { read_track() }
}

/// `f` with tracking off on this thread.
pub fn without_tracking<R>(f: impl FnOnce() -> R) -> R {
    let before = SUPPRESSED.replace(true);
    let r = f();
    SUPPRESSED.set(before);
    r
}

/// What tracking did to the program this thread lowered last (and forgets it).
pub fn take_stats() -> Stats {
    LAST.replace(Stats::default())
}

/// Records what a lowering did (the last one of a program is the one that counts).
pub(super) fn note(stats: Stats) {
    LAST.set(stats);
}

/// DXIL resource kinds of the textures (`Texture1D` to `TextureCubeArray`).
fn is_texture(kind: u32) -> bool {
    (1..=9).contains(&kind)
}

impl Lower<'_> {
    /// After the handle for descriptor `src` was made at heap index `index` (the
    /// title's, before any raw twin): the store of the read flag, if the mode
    /// covers this handle.
    pub(super) fn track_read(&mut self, src: &Source, index: V, sampler: bool, props: (u32, u32)) {
        let mode = read_track();
        if mode == 0 || sampler || !is_texture(props.0 & 0xFF) {
            return;
        }
        // Mode 1: only what some leaf of the descriptor picks from the heap itself.
        let by_index = src.leaves().iter().any(|leaf| {
            let (Source::Loaded { load, .. } | Source::Fetched { load, .. }) = leaf else {
                return false;
            };
            self.scalar
                .get(load)
                .and_then(|a| self.x.native.layout.get(a.param))
                .is_some_and(|p| p.root == RootType::ResourceHeap)
        });
        if mode == 1 && !by_index {
            return;
        }
        self.s.index_reads += 1;
        if active() == 0 {
            return;
        }
        let c = self.cur;
        let (i32t, void) = (self.s.t.i32, self.s.t.void);
        // Inside the buffer, whatever the index (`binary.i32` op 40 is UMin, as in
        // `heap_handle_at`).
        let last = self.s.m.i32(READS_COUNT - 1);
        let slot = self.s.op(c, "binary.i32", Attr::ReadNone, i32t, 40, &[index, last]);
        self.s.m.tag(slot, Tag::Clamp);
        let two = self.s.m.i32(2);
        let at = self.s.m.bin(c, Bin::Shl, slot, two);
        let reads = self.s.root_uav_handle(SLOT_READS);
        let (iu, one, mask, align) = (self.s.m.undef(i32t), self.s.m.i32(1), self.s.m.i8(1), self.s.m.i32(4));
        self.s.op(
            c,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[reads, at, iu, one, iu, iu, iu, mask, align],
        );
        self.s.tracked += 1;
    }
}
