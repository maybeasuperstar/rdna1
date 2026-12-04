//! The ring of command allocators (Módulo B, B1; `VICTORY_ALLOC_RING=1`,
//! off by default for an A/B in one build).
//!
//! A host list was made with its own allocator and kept it for life: the
//! title's ~630 lists each held a host list, and with it an allocator, at
//! the most it ever recorded, between one frame and the next, and the pool
//! of idle host lists held as many again. The driver's share of the PC's
//! memory the card sees stayed at 1,090-1,150 MB with
//! `VICTORY_LIST_REUSE_MOST=16` (`crate::list::reuse_most`), most of it
//! those allocators.
//!
//! With the ring a host list holds an allocator only from the first
//! command recorded after it is parked ([`crate::host::HostList::park`]: the
//! title's reset, or its submission having run) to the landing of that
//! recording: allocators alive are about those recording and those in
//! flight. An allocator goes back to the ring of its class ([`Class`]: by
//! the most it recorded, as an allocator keeps that memory over a reset), and
//! is lent only for a recording of its class or a larger one: a large one
//! never serves a small list, a small one may grow. Each class keeps a few
//! idle ([`idle_most`]); more go.
//!
//! The ring holds no list and no fence: an allocator is given back only by
//! whoever knows that what it recorded has run (`crate::list::recycle`, after
//! the submission's landing) or never ran (the title's reset of a list not
//! submitted since; a host list made and never used).

#[cfg(windows)]
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};

#[cfg(windows)]
use windows::Win32::Graphics::Direct3D12::{D3D12_COMMAND_LIST_TYPE_DIRECT, ID3D12CommandAllocator, ID3D12Device};

/// Whether host lists borrow their allocators from the ring (read once).
#[cfg(windows)]
pub(crate) fn on() -> bool {
    #[cfg(test)]
    match FORCED.load(Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_ALLOC_RING"))
}

/// Tests: the ring forced off (1) or on (2) while a [`Forced`] lives.
#[cfg(all(windows, test))]
static FORCED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Tests: the ring on or off until this goes.
#[cfg(all(windows, test))]
pub(crate) struct Forced;

#[cfg(all(windows, test))]
impl Forced {
    pub(crate) fn new(on: bool) -> Forced {
        FORCED.store(if on { 2 } else { 1 }, Relaxed);
        Forced
    }
}

#[cfg(all(windows, test))]
impl Drop for Forced {
    fn drop(&mut self) {
        FORCED.store(0, Relaxed);
    }
}

/// What a recording asked of its allocator, by the uses of its list
/// (commands and the calls that set state, each a use of `crate::host::rec::Rec`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Class {
    Small = 0,
    Medium = 1,
    Large = 2,
}

pub(crate) const CLASSES: usize = 3;

/// Uses below which a recording is small, then medium (est.: a draw is
/// some 5 to 15 uses; the title's lists record some 100 draws on average,
/// the largest thousands). The ring's line says how recordings fall.
const SMALL_BELOW: u32 = 512;
const MEDIUM_BELOW: u32 = 8192;

impl Class {
    pub(crate) fn of(uses: u32) -> Class {
        if uses < SMALL_BELOW {
            Class::Small
        } else if uses < MEDIUM_BELOW {
            Class::Medium
        } else {
            Class::Large
        }
    }

    pub(crate) fn from_index(i: usize) -> Class {
        match i {
            0 => Class::Small,
            1 => Class::Medium,
            _ => Class::Large,
        }
    }
}

/// Idle things by class, with a most per class.
pub(crate) struct Ring<T> {
    idle: [Vec<T>; CLASSES],
    most: [usize; CLASSES],
}

impl<T> Ring<T> {
    pub(crate) fn new(most: [usize; CLASSES]) -> Self {
        Ring { idle: [Vec::new(), Vec::new(), Vec::new()], most }
    }

    /// One for a recording of class `want`: of that class, else of the
    /// largest smaller class there is (it grows to `want`), never of a
    /// larger one. `None`: make one.
    pub(crate) fn take(&mut self, want: Class) -> Option<(T, Class)> {
        (0..=want as usize).rev().find_map(|c| self.idle[c].pop().map(|t| (t, Class::from_index(c))))
    }

    /// Kept, as of class `class`; it comes back if its class has its most
    /// already (the caller lets it go).
    pub(crate) fn give(&mut self, t: T, class: Class) -> Option<T> {
        let c = class as usize;
        if self.idle[c].len() >= self.most[c] {
            return Some(t);
        }
        self.idle[c].push(t);
        None
    }

    pub(crate) fn idle(&self) -> [usize; CLASSES] {
        [0, 1, 2].map(|c| self.idle[c].len())
    }
}

/// Idle allocators kept per class (`VICTORY_ALLOC_RING_IDLE`, 64 by
/// default: about a frame's worth of lists landing before the next borrow).
#[cfg(windows)]
fn idle_most() -> usize {
    static MOST: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        std::env::var("VICTORY_ALLOC_RING_IDLE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(64)
    })
}

/// An allocator a host list records into, and the class of the most it
/// recorded so far.
#[cfg(windows)]
pub(crate) struct Lease {
    pub(crate) allocator: ID3D12CommandAllocator,
    class: Class,
    _alive: Alive,
}

// SAFETY: D3D12 objects are free-threaded; a lease has one owner at a time
// (moved, never shared), and the ring touches an idle one under its lock.
#[cfg(windows)]
unsafe impl Send for Lease {}
// SAFETY: as above; a shared lease is only read (the allocator's pointer).
#[cfg(windows)]
unsafe impl Sync for Lease {}

/// Counts allocators alive ([`ALIVE`]).
#[cfg(windows)]
struct Alive;

#[cfg(windows)]
impl Alive {
    fn new() -> Alive {
        STATS.alive.fetch_add(1, Relaxed);
        Alive
    }
}

#[cfg(windows)]
impl Drop for Alive {
    fn drop(&mut self) {
        STATS.alive.fetch_sub(1, Relaxed);
    }
}

#[cfg(windows)]
struct Stats {
    /// Allocators alive: lent, idle in the ring, or owned (ring off).
    alive: AtomicI64,
    /// Made since the start, let go by the ring for want of room since the
    /// start, lent from the ring since the last line.
    made: AtomicU64,
    let_go: AtomicU64,
    lent: AtomicU64,
    /// Recordings given back since the last line, by the class of what they
    /// recorded.
    recorded: [AtomicU64; CLASSES],
}

#[cfg(windows)]
static STATS: Stats = Stats {
    alive: AtomicI64::new(0),
    made: AtomicU64::new(0),
    let_go: AtomicU64::new(0),
    lent: AtomicU64::new(0),
    recorded: [const { AtomicU64::new(0) }; CLASSES],
};

/// Host lists by state of their D3D12 list (`crate::host::rec`): dormant
/// (no allocator: parked), open (recording), closed (holding its allocator
/// until it has run).
#[cfg(windows)]
pub(crate) static LISTS: [AtomicI64; 3] = [const { AtomicI64::new(0) }; 3];

#[cfg(windows)]
static RING: std::sync::Mutex<Option<Ring<Lease>>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn with_ring<R>(f: impl FnOnce(&mut Ring<Lease>) -> R) -> R {
    let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
    f(ring.get_or_insert_with(|| Ring::new([idle_most(); CLASSES])))
}

/// An allocator for a recording of about `want`: from the ring when it is
/// on and has one, else a new one.
#[cfg(windows)]
pub(crate) fn lease(device: &ID3D12Device, want: Class) -> windows::core::Result<Lease> {
    if on()
        && let Some((lease, _)) = with_ring(|ring| ring.take(want))
    {
        STATS.lent.fetch_add(1, Relaxed);
        return Ok(lease);
    }
    // SAFETY: plain object creation.
    let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)? };
    STATS.made.fetch_add(1, Relaxed);
    Ok(Lease { allocator, class: Class::Small, _alive: Alive::new() })
}

/// `lease` back, after a recording of `uses` uses (0: none) that has run or
/// never will: reset and kept in the ring, or let go if its class has
/// enough idle (or the ring is off).
///
/// # Safety
/// Nothing the allocator recorded is executing or will be executed.
#[cfg(windows)]
pub(crate) unsafe fn give_back(mut lease: Lease, uses: u32) {
    let recorded = Class::of(uses);
    STATS.recorded[recorded as usize].fetch_add(1, Relaxed);
    if !on() {
        return;
    }
    lease.class = lease.class.max(recorded);
    // SAFETY: the caller's: what it recorded is done with.
    if unsafe { lease.allocator.Reset() }.is_err() {
        STATS.let_go.fetch_add(1, Relaxed);
        return;
    }
    let class = lease.class;
    if with_ring(|ring| ring.give(lease, class)).is_some() {
        STATS.let_go.fetch_add(1, Relaxed);
    }
}

/// Lent from the ring and made, since the start (tests).
#[cfg(all(windows, test))]
pub(crate) fn lent_and_made() -> (u64, u64) {
    (STATS.lent.load(Relaxed), STATS.made.load(Relaxed))
}

/// The allocators' and host lists' numbers for the scoreboard
/// (`crate::vmem`): allocators alive, idle in the ring by class, made and
/// let go since the start, lent since the last call; host lists dormant,
/// open, closed; recordings given back since the last call by class.
#[cfg(windows)]
pub(crate) fn numbers() -> String {
    let idle = RING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or([0; CLASSES], Ring::idle);
    let lists = LISTS.each_ref().map(|n| n.load(Relaxed));
    let recorded = STATS.recorded.each_ref().map(|n| n.swap(0, Relaxed));
    format!(
        "command allocators (ring {}): {} alive, idle in the ring small/medium/large {}/{}/{}, made {}, let go {}, \
         lent from the ring {} since the last line; host lists dormant (no allocator) {}, recording {}, closed or in \
         flight {}; recordings given back by size small/medium/large {}/{}/{} since the last line",
        if on() { "on" } else { "off" },
        STATS.alive.load(Relaxed),
        idle[0],
        idle[1],
        idle[2],
        STATS.made.load(Relaxed),
        STATS.let_go.load(Relaxed),
        STATS.lent.swap(0, Relaxed),
        lists[0],
        lists[1],
        lists[2],
        recorded[0],
        recorded[1],
        recorded[2],
    )
}

#[cfg(test)]
mod tests {
    use super::{CLASSES, Class, Ring};

    #[test]
    fn classes_follow_the_uses() {
        assert_eq!(Class::of(0), Class::Small);
        assert_eq!(Class::of(511), Class::Small);
        assert_eq!(Class::of(512), Class::Medium);
        assert_eq!(Class::of(8191), Class::Medium);
        assert_eq!(Class::of(8192), Class::Large);
        assert!(Class::Small < Class::Medium && Class::Medium < Class::Large);
    }

    #[test]
    fn a_large_allocator_never_serves_a_small_recording() {
        let mut ring = Ring::new([4; CLASSES]);
        assert!(ring.give("large", Class::Large).is_none());
        assert_eq!(ring.take(Class::Small), None);
        assert_eq!(ring.take(Class::Medium), None);
        assert_eq!(ring.take(Class::Large), Some(("large", Class::Large)));
        assert_eq!(ring.take(Class::Large), None);
    }

    #[test]
    fn a_smaller_allocator_serves_a_larger_recording_when_its_class_has_none() {
        let mut ring = Ring::new([4; CLASSES]);
        assert!(ring.give("small", Class::Small).is_none());
        assert!(ring.give("medium", Class::Medium).is_none());
        // The largest smaller one first.
        assert_eq!(ring.take(Class::Large), Some(("medium", Class::Medium)));
        assert_eq!(ring.take(Class::Large), Some(("small", Class::Small)));
        assert_eq!(ring.take(Class::Large), None);
    }

    #[test]
    fn each_class_keeps_at_most_its_most_and_gives_back_the_rest() {
        let mut ring = Ring::new([2, 1, 0]);
        assert!(ring.give(1, Class::Small).is_none());
        assert!(ring.give(2, Class::Small).is_none());
        assert_eq!(ring.give(3, Class::Small), Some(3));
        assert!(ring.give(4, Class::Medium).is_none());
        assert_eq!(ring.give(5, Class::Medium), Some(5));
        assert_eq!(ring.give(6, Class::Large), Some(6));
        assert_eq!(ring.idle(), [2, 1, 0]);
    }

    #[test]
    fn what_is_taken_has_one_owner() {
        // Ownership moves out of the ring: what is taken is gone from it,
        // and comes back only by `give`.
        let mut ring = Ring::new([8; CLASSES]);
        for i in 0..3 {
            assert!(ring.give(Box::new(i), Class::Small).is_none());
        }
        let taken: Vec<Box<i32>> = (0..3).filter_map(|_| ring.take(Class::Small).map(|t| t.0)).collect();
        assert_eq!(ring.idle(), [0, 0, 0]);
        let mut seen: Vec<i32> = taken.iter().map(|b| **b).collect();
        seen.sort_unstable();
        assert_eq!(seen, [0, 1, 2]);
    }
}
