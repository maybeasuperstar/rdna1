//! The bytes of the card's memory this process holds, by kind, each counted
//! once. Nothing is reserved here: a kind of memory not made yet holds no
//! bytes (`resource::targets_room_kept` kept 718 MB for render targets that
//! were already made, `shadow::card_room_kept` 136 to 512 MB for copies the
//! title never asked for).
//!
//! Most kinds already have a counter where their memory is made; the
//! [`snapshot`] reads those (so no byte has two books to disagree) and adds
//! what a kind counts explicitly through [`add`] and [`sub`] (the frame ring
//! and the buffers made past it).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// A kind of card memory, by who takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// Render targets, depth textures, unordered-access textures and the
    /// twins of depth textures. Priority high; never refused here.
    Targets = 0,
    /// Card copies of title buffers and of windows, and their "before" twins.
    FrameBuffers = 1,
    /// The frame ring, the buffers made when it is full, the mesh chunks.
    Scratch = 2,
    /// Host copies of textures the title fills, each in memory of its own.
    CommittedTex = 3,
    /// Blocks of the texture pool (their free part included).
    TexPoolHeaps = 4,
    /// Heaps of the pool of tiles of textures made level by level.
    TilePoolHeaps = 5,
}

const CLASSES: usize = 6;

/// Bytes counted explicitly ([`add`], [`sub`]), by class.
static EXPLICIT: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];

/// `bytes` more of `class` are held.
pub(crate) fn add(class: Class, bytes: u64) {
    EXPLICIT[class as usize].fetch_add(bytes, Relaxed);
}

/// `bytes` of `class` were let go (nothing counts explicitly what it lets go
/// yet: the ring is never released).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn sub(class: Class, bytes: u64) {
    // (Saturating: a book that goes wrong must not wrap into exabytes.)
    let _ = EXPLICIT[class as usize].fetch_update(Relaxed, Relaxed, |held| Some(held.saturating_sub(bytes)));
}

/// What each class holds at one look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    by_class: [u64; CLASSES],
}

impl Snapshot {
    pub(crate) fn get(&self, class: Class) -> u64 {
        self.by_class[class as usize]
    }

    /// Bytes of textures the title fills, wherever they lie: in memory of
    /// their own, in the pool's blocks, in the tile pool's heaps.
    pub(crate) fn textures(&self) -> u64 {
        self.get(Class::CommittedTex)
            .saturating_add(self.get(Class::TexPoolHeaps))
            .saturating_add(self.get(Class::TilePoolHeaps))
    }

    /// Everything counted.
    pub(crate) fn total(&self) -> u64 {
        self.by_class.iter().fold(0u64, |all, c| all.saturating_add(*c))
    }

    /// A snapshot of the given bytes, in class order (tests).
    #[cfg(test)]
    pub(crate) fn of(by_class: [u64; CLASSES]) -> Self {
        Self { by_class }
    }
}

/// The classes' bytes now.
pub(crate) fn snapshot() -> Snapshot {
    let explicit = |class: Class| EXPLICIT[class as usize].load(Relaxed);
    let filled = crate::resource::KINDS[1].load(Relaxed);
    let pooled = crate::pool::held_bytes();
    let tiled = crate::tiles::given_total();
    let mut by_class = [0u64; CLASSES];
    // Every host texture's bytes less those of the copies the title fills.
    by_class[Class::Targets as usize] =
        crate::resource::HOST_TEXTURES[1]
            .load(Relaxed)
            .saturating_sub(filled)
            .saturating_add(explicit(Class::Targets));
    by_class[Class::FrameBuffers as usize] = crate::shadow::frame_buffer_bytes().saturating_add(explicit(Class::FrameBuffers));
    by_class[Class::Scratch as usize] = crate::mesh_scratch::chunk_bytes().total.saturating_add(explicit(Class::Scratch));
    // A copy cut from a block or made level by level lies in memory counted
    // below: the bytes of its own are what is left.
    // (And those it let go of whose resource lives on, until it is
    // destroyed: `zombies`. A piece of the pool is in its block's heap,
    // counted below whole.)
    by_class[Class::CommittedTex as usize] = filled
        .saturating_sub(pooled)
        .saturating_sub(tiled)
        .saturating_add(super::zombies::bytes(super::zombies::Kind::Committed))
        .saturating_add(explicit(Class::CommittedTex));
    by_class[Class::TexPoolHeaps as usize] = crate::pool::blocks_bytes().saturating_add(explicit(Class::TexPoolHeaps));
    by_class[Class::TilePoolHeaps as usize] =
        crate::tiles::STATS[3].load(Relaxed).saturating_add(explicit(Class::TilePoolHeaps));
    Snapshot { by_class }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_bytes_add_up_and_never_wrap() {
        let before = EXPLICIT[Class::Scratch as usize].load(Relaxed);
        add(Class::Scratch, 1000);
        sub(Class::Scratch, 400);
        assert_eq!(EXPLICIT[Class::Scratch as usize].load(Relaxed), before + 600);
        // More let go than held: zero, not 2^64.
        sub(Class::TilePoolHeaps, u64::MAX);
        assert_eq!(EXPLICIT[Class::TilePoolHeaps as usize].load(Relaxed), 0);
        sub(Class::Scratch, 600);
    }

    #[test]
    fn textures_are_counted_where_they_lie() {
        let s = Snapshot::of([10, 20, 30, 1, 2, 4]);
        assert_eq!(s.textures(), 7);
        assert_eq!(s.total(), 67);
        assert_eq!(s.get(Class::FrameBuffers), 20);
    }
}
