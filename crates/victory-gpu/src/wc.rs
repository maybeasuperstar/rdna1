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

/// Since the last frame-rate line: bytes declared written by shaders that
/// were left on the card.
pub(crate) static LEFT: AtomicU64 = AtomicU64::new(0);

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
    let left = LEFT.swap(0, Ordering::Relaxed);
    if !on() || frames <= 0.0 {
        return;
    }
    tracing::info!(
        "write-combined title memory: {:.1} MB a frame declared written by shaders left on the card, not copied back \
         (VICTORY_WC_NO_BACK, copies of at least {} KiB)",
        left as f64 / 1e6 / frames,
        min_bytes() / 1024
    );
}

#[cfg(test)]
mod tests {
    use super::{forget, holds, note};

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
