//! Write-combined title memory: what shaders write in it stays on the card
//! (`VICTORY_WC_NO_BACK=1`; off by default).
//!
//! The title asks for some of its memory as write-combined (protection bit
//! 0x400): memory its CPU writes and does not read (about 3 GB of pools in
//! the boat runs: 0x2404 kinds 0x42000 and 0x203000). Shaders' writes into
//! copies of it were snapshotted, compared, fetched and merged back into
//! title memory after every submission all the same. With the switch on, a
//! copy with a side in the card's memory ([`crate::shadow`]'s `card`) lying
//! wholly in such memory has no write-back of what shaders write in it: no
//! snapshot, compare, fetch or merge. Refreshes still send up the pages the
//! title's CPU writes.
//!
//! Risks: the title's CPU reading such memory sees older bytes; a page the
//! CPU writes goes up whole and takes back shader writes in the same page.
//! Copies under `VICTORY_WC_NO_BACK_MIN_KB` (KiB, 0 by default) are copied
//! back as before: with every copy left, small results the title does read
//! back (exposure) came back stale and cutscenes went near black on another
//! tree; 1024 kept the picture there.
//!
//! Ported from Draesia/victory-drae 23adcf6 (itself from
//! trustno1-coder/VIctory-NVIDIA 50c15a1 and 2f81d0c, GPL-3.0), without the
//! mapped-buffer variant. Measured there (RTX 4070 Ti SUPER, MIN_KB=1024):
//! the copy-back step 16.2 -> 5.5 ms a frame.

use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The write-combined regions the title holds now, `[from, to)`.
static REGIONS: RwLock<Vec<(u64, u64)>> = RwLock::new(Vec::new());

/// Since the last frame-rate line, bytes declared written by shaders into
/// write-combined copies of at least the minimum size: left on the card (a
/// copy with a side in the card's memory), left in a copy in the PC's memory
/// ([`host`]), copied back because the copy is in the PC's memory and
/// [`host`] is off, copied back because that copy's memory is not known to
/// be write-watched. Declared bytes, which overlap: for comparing the four.
pub(crate) static LEFT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// What [`decide`] did with a write-combined copy's declared range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Fate {
    /// Left on the card: a side of the copy is in the card's memory.
    Card = 0,
    /// Left in the copy, in the PC's memory ([`host`]).
    Host = 1,
    /// Copied back: in the PC's memory, [`host`] off.
    HostOff = 2,
    /// Copied back: in the PC's memory, not known to be write-watched.
    Unwatched = 3,
}

/// `VICTORY_WC_NO_BACK_HOST=1` (with `VICTORY_WC_NO_BACK=1`; off by
/// default): a copy of write-combined title memory with no side in the
/// card's memory keeps what shaders write in it too, when its memory is
/// write-watched. A refresh of a watched copy takes only the pages the
/// title's CPU wrote (the same risk as for copies on the card: such a page
/// goes over shader writes in it). One not watched is copied whole at every
/// refresh, which would put the title's older bytes over every shader
/// write: those are copied back as before (victory-amd's `skip_back` keeps
/// all of these back; this goes further for the watched ones).
pub(crate) fn host() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var_os("VICTORY_WC_NO_BACK_HOST").is_some_and(|v| v == "1"))
}

/// Whether shaders' writes of `len` declared bytes into a write-combined copy
/// (already known to be at least the minimum size) stay where they are
/// (true) or are copied back (false), counted by [`Fate`].
pub(crate) fn decide(carded: bool, watched: bool, len: u64) -> bool {
    let fate = match (carded, host(), watched) {
        (true, _, _) => Fate::Card,
        (false, false, _) => Fate::HostOff,
        (false, true, true) => Fate::Host,
        (false, true, false) => Fate::Unwatched,
    };
    LEFT[fate as usize].fetch_add(len, Ordering::Relaxed);
    matches!(fate, Fate::Card | Fate::Host)
}

/// `VICTORY_WC_NO_BACK=1`: shaders' writes into copies of write-combined
/// title memory are not copied back.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_WC_NO_BACK").is_some_and(|v| v == "1"))
}

/// `VICTORY_WC_NO_BACK_MIN_KB`: the smallest copy left on the card, in bytes.
pub(crate) fn min_bytes() -> u64 {
    static MIN: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MIN.get_or_init(|| {
        std::env::var("VICTORY_WC_NO_BACK_MIN_KB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0) * 1024
    })
}

/// The title got `[at, at + len)` from `XMemVirtualAlloc`, write-combined or
/// not. Memory that is not write-combined takes every region it overlaps out
/// of the registry (a part of a write-combined reservation asked for as
/// something else leaves the whole of it out: less is left on the card,
/// never more). Nothing is noted while the switch is off.
pub fn title_memory_kind(at: usize, len: usize, write_combined: bool) {
    if !on() || len == 0 {
        return;
    }
    if write_combined {
        note(at, len);
        tracing::info!(at = format_args!("{at:#x}"), len = format_args!("{len:#x}"), "write-combined title memory noted (VICTORY_WC_NO_BACK)");
    } else {
        let gone = forget(at, len);
        if gone > 0 {
            tracing::info!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                gone,
                "write-combined title memory taken back: other memory asked for inside it (VICTORY_WC_NO_BACK)"
            );
        }
    }
}

/// The title freed or decommitted `[at, at + len)` (`len` 0: the whole
/// allocation at `at`).
pub(crate) fn freed(at: usize, len: usize) {
    if on() {
        let _ = forget(at, len);
    }
}

fn note(at: usize, len: usize) {
    let mut all = REGIONS.write().unwrap_or_else(|e| e.into_inner());
    all.push((at as u64, at.saturating_add(len) as u64));
}

/// How many regions went.
fn forget(at: usize, len: usize) -> usize {
    let (at, end) = (at as u64, at.saturating_add(len) as u64);
    let mut all = REGIONS.write().unwrap_or_else(|e| e.into_inner());
    let before = all.len();
    all.retain(|&(from, to)| if len == 0 { from != at } else { to <= at || from >= end });
    before - all.len()
}

/// Whether `[start, start + len)` lies wholly inside one write-combined region.
pub(crate) fn holds(start: u64, len: u64) -> bool {
    let all = REGIONS.read().unwrap_or_else(|e| e.into_inner());
    all.iter().any(|&(from, to)| from <= start && start.saturating_add(len) <= to)
}

/// With the frame line: MB a frame declared written and left on the card.
/// Nothing while the switch is off.
pub(crate) fn line(frames: f64) {
    let [card, host_left, host_off, unwatched] = [0, 1, 2, 3].map(|i| LEFT[i].swap(0, Ordering::Relaxed) as f64 / 1e6);
    if !on() || frames <= 0.0 {
        return;
    }
    tracing::info!(
        "write-combined title memory, MB a frame declared written by shaders (declared ranges overlap; copies of at least {} KiB): \
         {:.1} left on the card, {:.1} left in copies in the PC's memory (VICTORY_WC_NO_BACK_HOST={}), copied back as before: \
         {:.1} in the PC's memory with the switch off, {:.1} in the PC's memory not write-watched",
        min_bytes() / 1024,
        card / frames,
        host_left / frames,
        if host() { "on" } else { "off" },
        host_off / frames,
        unwatched / frames
    );
}

#[cfg(test)]
mod tests {
    use super::{decide, forget, holds, note};

    /// With `VICTORY_WC_NO_BACK_HOST` unset (as in tests), only copies on the
    /// card keep their writes; copies in the PC's memory are copied back.
    #[test]
    fn host_copies_go_back_with_the_switch_off() {
        assert!(decide(true, false, 1));
        assert!(decide(true, true, 1));
        assert!(!decide(false, true, 1));
        assert!(!decide(false, false, 1));
    }

    /// A copy counts as write-combined only inside one region, and not after
    /// the region is let go (part of it or the whole allocation).
    #[test]
    fn regions() {
        // Addresses of their own: other tests share the registry.
        let base = 0x7f00_0000_0000usize;
        note(base, 0x100_0000);
        assert!(holds(base as u64, 0x1000));
        assert!(holds(base as u64 + 0xff_f000, 0x1000));
        assert!(!holds(base as u64 + 0xff_f000, 0x2000), "past its end");
        assert!(!holds(base as u64 - 0x1000, 0x2000), "before its start");
        assert_eq!(forget(base + 0x10_0000, 0x1000), 1);
        assert!(!holds(base as u64, 0x1000), "part of it decommitted");
        let other = base + 0x1000_0000;
        note(other, 0x10_0000);
        assert_eq!(forget(other, 0), 1);
        assert!(!holds(other as u64, 0x1000), "the allocation released");
    }
}
