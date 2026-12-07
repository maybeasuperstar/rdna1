//! A few buffers every list's mesh data is cut from in turn, instead of a
//! region of a ring each list holds until it lands
//! (on by default: `VICTORY_DATA_SLOTS=0` gives lists regions of the data ring again; a switch of `VICTORY_AB`).
//!
//! The first run of the frame rings showed the data ring (128 MiB) refused
//! 71% of the requests: a list that draws indirect mesh asks for a chunk of
//! 16 MiB (`mesh_indirect::bytes`) and holds it until it lands, with dozens
//! of lists in the air. The memory a list's mesh passes write is read only
//! by the same list, so what it needs is a buffer *while it runs*, and the
//! card runs lists one after another on one queue: [`SLOTS`] buffers of
//! [`SLOT_BYTES`] taken in turn serve any number of lists.
//!
//! What makes it safe, and where the code that does it is:
//!
//! - Every list that runs mesh data runs on the host's direct queue (the
//!   other queues copy, or run the card's own wake-up passes);
//! - A list's mesh data is read only by that list: the batch of indirect
//!   passes is ended before a list is cut or submitted
//!   (`crate::list::flush_mesh`);
//! - A buffer is one resource, so a list takes it out of COMMON before its
//!   first use (`crate::mesh_scratch::ScratchRegion::first`) and puts it
//!   back when it closes (`HostList::rings_common`): a list that uses a
//!   buffer after another waits for that one's writes and reads at its
//!   first barrier, and no state is left to the system's decay;
//! - A list never takes the same buffer twice ([`take`]'s mask): at most
//!   [`SLOTS`] chunks, the next goes to the old path, so a buffer is never
//!   handed out again inside a list before the list's draws were over with
//!   it. (The list's own draws are ordered by `mesh_scratch_recycle`'s
//!   barriers, as before.)
//!
//! With four buffers the lists that follow each other use different ones,
//! so the barrier of one list's first use does not wait for the list just
//! before it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;

use super::ledger::{self, Class as Ledger};
use super::residency::{self, Priority};

/// How many buffers there are.
pub(crate) const SLOTS: usize = 4;

/// Default bytes of a slot (`16 MiB`).
const DEFAULT_SLOT_BYTES: u64 = 16 << 20;

/// The bytes of each slot: matches `VICTORY_MESH_INDIRECT_MB` (at least `16 MiB`)
/// so raising the indirect mesh buffer to 32/64 MiB still uses the 4 shared slots
/// instead of falling back to per-list committed buffers.
pub(crate) fn slot_bytes() -> u64 {
    crate::mesh_indirect::bytes().max(DEFAULT_SLOT_BYTES)
}

static BUFFERS: [OnceLock<Option<ID3D12Resource>>; SLOTS] = [const { OnceLock::new() }; SLOTS];

/// The buffer handed out next, counted since the start.
static ROTOR: AtomicU32 = AtomicU32::new(0);

/// Since the start: chunks given, and requests that went the old way because
/// they were bigger than a buffer or the list held every buffer already.
static GIVEN: AtomicU64 = AtomicU64::new(0);
static TOO_BIG: AtomicU64 = AtomicU64::new(0);
static ALL_HELD: AtomicU64 = AtomicU64::new(0);

/// Whether lists take their mesh data from the buffers (on unless
/// `VICTORY_DATA_SLOTS=0`; a switch of `VICTORY_AB` while a run alternates).
/// The data ring is not made while this is on: a list asks it only for what
/// no slot serves (a fifth chunk, or more than a slot), and its bytes reach
/// the ledger when it is made.
pub(crate) fn on() -> bool {
    #[cfg(any(feature = "diagnostics", feature = "ab"))]
    if let Some(on) = crate::ab::pick("VICTORY_DATA_SLOTS") {
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_DATA_SLOTS").is_none_or(|v| v != "0");
        if on {
            tracing::info!("mesh data comes from {SLOTS} shared buffers of {} MiB (VICTORY_DATA_SLOTS=0: from the data ring)", slot_bytes() >> 20);
        }
        on
    })
}

/// Whether a buffer of the slots could not be made (the lists then use the
/// ring, as with the slots off).
static FAILED: AtomicBool = AtomicBool::new(false);

/// Whether a request for mesh data no slot serves (more than a slot, or a
/// list that holds every slot) may take a region of the data ring: only with
/// the slots off or failed. With them on it goes to a temporary buffer of its
/// own (`uav_buffer_local`, kept as a free chunk, credited to the ledger when
/// it is dropped): in run fase2a3, 9 requests bigger than a slot made the
/// 128 MiB ring, which sat in `Critical` for the rest of the run.
pub(crate) fn ring_serves_overflow() -> bool {
    ring_allowed(on(), FAILED.load(Relaxed))
}

fn ring_allowed(slots_on: bool, failed: bool) -> bool {
    !slots_on || failed
}

/// The first buffer after `start` (counting round, [`SLOTS`] of them) that
/// the list whose bits are `mask` has not taken: its number.
pub(crate) fn pick(start: u32, mask: u8) -> Option<usize> {
    (0..SLOTS).map(|i| (start as usize + i) % SLOTS).find(|&s| mask >> s & 1 == 0)
}

/// A buffer for a chunk of `need` bytes of a list whose bits are `mask`
/// (the buffers it holds; this one is added), or `None`: not [`on`], too big,
/// or the list holds them all. Makes the buffer the first time.
pub(crate) fn take(mask: &mut u8, need: u64) -> Option<ID3D12Resource> {
    if !on() {
        return None;
    }
    if need > slot_bytes() {
        TOO_BIG.fetch_add(1, Relaxed);
        return None;
    }
    let Some(slot) = pick(ROTOR.load(Relaxed), *mask) else {
        ALL_HELD.fetch_add(1, Relaxed);
        return None;
    };
    let buffer = BUFFERS[slot].get_or_init(|| make(slot)).clone()?;
    // (Only a buffer that was given moves the rotor: a list that holds the
    // next one is offered the one after it.)
    ROTOR.store(slot as u32 + 1, Relaxed);
    *mask |= 1 << slot;
    GIVEN.fetch_add(1, Relaxed);
    Some(buffer)
}

fn make(slot: usize) -> Option<ID3D12Resource> {
    let host = crate::host::host()?;
    // Made once, not zeroed: the mesh programs write what they read.
    let size = slot_bytes();
    let made = host
        .committed_uav(size, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED)
        .or_else(|_| host.committed_uav(size, D3D12_HEAP_FLAG_NONE));
    match made {
        Ok(buffer) => {
            crate::host::name(&buffer, || format!("mesh data slot {slot}"));
            ledger::add(Ledger::Scratch, size);
            residency::set(&buffer, Priority::Normal);
            tracing::info!(slot, mib = size >> 20, "mesh data slot made");
            Some(buffer)
        }
        Err(e) => {
            tracing::warn!(error = %e, slot, "no mesh data slot; lists use the ring");
            FAILED.store(true, Relaxed);
            None
        }
    }
}

/// For the memory line: chunks given, requests too big for a buffer, and
/// requests of lists that held every buffer, since the start.
pub(crate) fn stats() -> (u64, u64, u64) {
    (GIVEN.load(Relaxed), TOO_BIG.load(Relaxed), ALL_HELD.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_offered_each_buffer_once_in_turn() {
        let mut mask = 0u8;
        let mut got = Vec::new();
        while let Some(s) = pick(2, mask) {
            got.push(s);
            mask |= 1 << s;
        }
        // From the rotor on, round, and never one twice: a fifth chunk
        // finds none.
        assert_eq!(got, [2, 3, 0, 1]);
        assert_eq!(pick(0, 0b1111), None);
    }

    /// The data ring is made for overflow only with the slots off or failed.
    #[test]
    fn the_ring_serves_overflow_only_without_working_slots() {
        assert!(!ring_allowed(true, false));
        assert!(ring_allowed(true, true));
        assert!(ring_allowed(false, false));
        assert!(ring_allowed(false, true));
    }

    #[test]
    fn a_buffer_the_list_holds_is_skipped() {
        assert_eq!(pick(1, 0b0010), Some(2));
        assert_eq!(pick(3, 0b1000), Some(0));
        assert_eq!(pick(0, 0b0111), Some(3));
    }

    #[test]
    fn what_an_indirect_batch_asks_for_fits_a_buffer() {
        assert!(slot_bytes() >= DEFAULT_SLOT_BYTES);
        assert!(crate::mesh_indirect::bytes() <= slot_bytes());
    }
}
