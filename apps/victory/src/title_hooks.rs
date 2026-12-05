//! Hooks on functions of the title's (`VICTORY_HOOKS_FILE=<file>`; none
//! without it). Where a function lies and what its first bytes are is the
//! title's, so the table of them stays beside the run, not in the repository
//! (`victory_loader::hooks`): this file names the functions and holds the
//! hooks that stand in for them. With no file nothing here runs.
//!
//! The functions, all of the title's streaming pager, and what each hook
//! tells `victory_gpu::finals` (`DESIGN-FASE3-0B-HOOKS` 0B.2):
//!
//! - `place` (`xmem_pager_writeback_ranges_if_unaliased_q(map)`): the end of
//!   every streamed resource's placement, on the map. The physical chunks of
//!   the map are final from here: the title wrote them before it called this
//!   and says it will not again until the chunk is released.
//! - `release` (`xmem_stream_free_single_chunk_q(address, size, is_physical)`):
//!   one chunk goes back to the pager.
//! - `release_map` (`xmem_resource_map_release_q(manager, map)`): a map's
//!   chunks go back, the small ones and a map with a page count through here
//!   and not through `release`.
//!
//! Each hook tells `finals` and then runs the function as it was, with its
//! own arguments, and returns what it returned: with the hooks and nothing
//! else the title runs as it did. The table's `global` lines name the pager's
//! windows (`window_a`, `window_size`, `window_b`), read at each call.
//!
//! The hooks run in the title's threads, inside its calls: they only touch
//! `finals`' registry and atomics. Ranges are kept only if all three are in
//! place ([`victory_hle::finals::hooks_installed`]): a placement without the
//! releases would leave ranges final after their release.
//!
//! What a hook reads of the title's memory (the map it is passed) is read so
//! as not to fault and refused if it is not the layout it was written for
//! ([`crate::title_map`]): then the hooks stop telling `finals` anything,
//! `finals` switches off ([`victory_hle::finals::hooks_failed`]) and the
//! hooks only run the title's functions as they were, for the rest of the
//! run. The pager's globals are in the title's image: their addresses are
//! checked to lie inside it, once, at install.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use victory_hle::finals::{self, Failure, Release, Windows};
use victory_loader::hooks::{Known, Report, apply_asked};

use crate::title_map::{self, Bad, Map};

/// The title's functions as they were, for the hooks below.
static PLACE: AtomicUsize = AtomicUsize::new(0);
static RELEASE: AtomicUsize = AtomicUsize::new(0);
static RELEASE_MAP: AtomicUsize = AtomicUsize::new(0);
/// The addresses of the pager's globals: window A's base, the windows' size,
/// window B's base (0: not known, the windows read as none).
static GLOBALS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// A hook found the title's memory not as it knows it: nothing is told to
/// `finals` from now on.
static OFF: AtomicBool = AtomicBool::new(false);

fn off() -> bool {
    OFF.load(Ordering::Relaxed)
}

/// Switches the hooks' part off (what they tell `finals`) and `finals` too.
fn give_up(why: Bad) {
    OFF.store(true, Ordering::Relaxed);
    finals::hooks_failed(match why {
        Bad::Unreadable => Failure::MapUnreadable,
        Bad::Layout => Failure::MapLayout,
    });
}

/// The map at `map` as the hooks know it; gives the hooks up if it is not.
fn read_map(map: *const u8) -> Option<Map> {
    let w = windows();
    match title_map::read(map as usize, (w.cpu, w.size), finals::read_title) {
        Ok(m) => Some(m),
        Err(why) => {
            give_up(why);
            None
        }
    }
}

/// The pager's windows as the title's globals hold them now.
fn windows() -> Windows {
    let read = |i: usize| {
        let at = GLOBALS[i].load(Ordering::Relaxed);
        // SAFETY: the title's globals, eight bytes each, in its mapped image
        // (their addresses were stored before any hook could run).
        if at == 0 { 0 } else { unsafe { (at as *const usize).read_volatile() } }
    };
    Windows { cpu: read(0), size: read(1), gpu: read(2) }
}

/// In place of `xmem_pager_writeback_ranges_if_unaliased_q(map)`: the map's
/// physical chunks are final (unless the map is not as the hooks know it),
/// then the function as it was (it has no result the title reads; what it
/// leaves in the register is passed back as it comes).
extern "system" fn placed(map: *const u8) -> u64 {
    if !off()
        && !map.is_null()
        && let Some(map) = read_map(map)
    {
        finals::placed(windows(), &map.chunks);
    }
    // SAFETY: the function as it was, one argument; the hook was put in place
    // by `detour`, which stored the way to it before the first call.
    let original: extern "system" fn(*const u8) -> u64 = unsafe { std::mem::transmute(PLACE.load(Ordering::Acquire)) };
    original(map)
}

/// In place of `xmem_stream_free_single_chunk_q(address, size,
/// is_physical)`: a physical chunk stops being final, then the function gives
/// it back (from then on it can be handed out again).
extern "system" fn chunk_released(address: u64, size: u64, is_physical: u64) -> u64 {
    // A byte, in the low byte of its register.
    if !off() && is_physical & 0xff != 0 {
        finals::released(windows(), address as usize, size as usize, Release::Chunk);
    }
    // SAFETY: as above, three arguments.
    let original: extern "system" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(RELEASE.load(Ordering::Acquire)) };
    original(address, size, is_physical)
}

/// In place of `xmem_resource_map_release_q(manager, map)`: the map's
/// physical chunks that go back other than through `release` (under 0x801
/// bytes, to the tiny slab; all of a map with a page count at +2) stop being
/// final, then the function releases the map.
extern "system" fn map_released(manager: usize, map: *const u8) -> u64 {
    if !off()
        && !map.is_null()
        && let Some(Map { whole, chunks }) = read_map(map)
    {
        let windows = windows();
        for (address, size) in chunks {
            if address != 0 && (whole || size < 0x801) {
                finals::released(windows, address, size, Release::InMap);
            }
        }
    }
    // SAFETY: as above, two arguments.
    let original: extern "system" fn(usize, *const u8) -> u64 = unsafe { std::mem::transmute(RELEASE_MAP.load(Ordering::Acquire)) };
    original(manager, map)
}

/// The functions we have a hook for, by the names of the table's lines.
fn known() -> Vec<Known> {
    vec![
        Known { name: "place", hook: placed as *const () as usize, original: &PLACE },
        Known { name: "release", hook: chunk_released as *const () as usize, original: &RELEASE },
        Known { name: "release_map", hook: map_released as *const () as usize, original: &RELEASE_MAP },
    ]
}

/// Installs the hooks the table at `VICTORY_HOOKS_FILE` names, in the image at
/// `base` (`size` bytes) of the build with the blake3 `build`; before the
/// title runs.
///
/// # Safety
/// The image stays mapped and nothing of it has run yet.
pub(crate) unsafe fn install(build: &str, base: usize, size: usize) -> Option<Report> {
    // SAFETY: by the caller; each hook of `known` has its function's signature.
    let report = unsafe { apply_asked(build, base, size, &known()) }?;
    let streamed = ["place", "release", "release_map"].iter().all(|n| report.installed(n));
    // A global is eight bytes in the image: an address outside it is not one.
    let in_image = |at: usize| at >= base && at - base <= size.saturating_sub(8);
    let globals = ["window_a", "window_size", "window_b"].map(|name| report.globals.iter().find(|g| g.0 == name).map(|g| g.1).filter(|&at| in_image(at)));
    if let [Some(a), Some(s), Some(b)] = globals {
        for (slot, at) in GLOBALS.iter().zip([a, s, b]) {
            slot.store(at, Ordering::Relaxed);
        }
    }
    let kept = streamed && globals.iter().all(Option::is_some);
    finals::hooks_installed(kept);
    println!(
        "title hooks    {} of {} installed (VICTORY_HOOKS_FILE){}; final ranges of streamed chunks {}",
        report.outcomes.iter().filter(|(_, o)| *o == victory_loader::hooks::Outcome::Installed).count(),
        report.outcomes.len(),
        if report.for_this_build { "" } else { "; the table is not for this build" },
        if kept { "kept (on with VICTORY_FINALS=1)" } else { "not kept: the three hooks and the pager's three globals are needed" }
    );
    Some(report)
}
