//! Módulo B's scoreboard from this side (B0, `VICTORY_PLACAR=1`; see
//! `victory_gpu`'s `vmem`): counting only.
//!
//! - The pages the title maps, as each is mapped: fresh (never mapped nor
//!   written: with late binding, B3, such a page could take any slot of a
//!   chunk), mapped before, or written by DirectStorage and never mapped
//!   (late binding cannot move those). And how many already lie where
//!   "VA-colour" would put them (slot = address mod 16 MiB).
//! - The sizes of the title's commits of virtual memory.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::{PAGE, Slice};

/// Pages mapped since the start: fresh, mapped before, written only; and
/// of them already at their VA-colour slot.
static MAPPED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Pages ever mapped, by section and slot.
static EVER: Mutex<Option<HashSet<(usize, usize)>>> = Mutex::new(None);

/// The chunk VA-colour is weighed for.
const CHUNK: usize = 16 << 20;

/// `page` (its section and slot) is about to be mapped at `at`.
pub(super) fn mapped(at: usize, page: &Slice) {
    if !crate::placar::on() {
        return;
    }
    let index = page.index;
    let written = page.section.committed[index / 64].load(std::sync::atomic::Ordering::Acquire) >> (index % 64) & 1 != 0;
    let before = !EVER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert((std::sync::Arc::as_ptr(&page.section) as usize, index));
    let kind = match (written, before) {
        (false, false) => 0,
        (_, true) => 1,
        (true, false) => 2,
    };
    MAPPED[kind].fetch_add(1, Relaxed);
    if (at % CHUNK) / PAGE == index % (CHUNK / PAGE) {
        MAPPED[3].fetch_add(1, Relaxed);
    }
}

/// Commits of virtual memory since the start by size: up to 64 KiB, 1, 4,
/// 16, 64 MiB, more; count and bytes.
static COMMITS: [[AtomicU64; 2]; 6] = [const { [const { AtomicU64::new(0) }; 2] }; 6];

/// The title committed `bytes` of virtual memory.
pub(super) fn committed(bytes: usize) {
    if !crate::placar::on() {
        return;
    }
    let bin = [64 << 10, 1 << 20, 4 << 20, 16 << 20, 64 << 20].iter().position(|&most| bytes <= most).unwrap_or(5);
    COMMITS[bin][0].fetch_add(1, Relaxed);
    COMMITS[bin][1].fetch_add(bytes as u64, Relaxed);
}

/// The scoreboard's line of this side's B0 numbers.
pub(super) fn line() {
    let m = MAPPED.each_ref().map(|n| n.load(Relaxed));
    let all = (m[0] + m[1] + m[2]).max(1);
    let c = COMMITS.each_ref().map(|b| (b[0].load(Relaxed), b[1].load(Relaxed) >> 20));
    tracing::info!(
        "placar vmem pages mapped since the start: {} fresh ({}%), {} mapped before ({}%), {} written by \
         DirectStorage and never mapped ({}%); {} ({}%) already at their 16 MiB VA-colour slot; commits of \
         virtual memory by size (count/MB) to 64 KiB {}/{}, 1 MiB {}/{}, 4 MiB {}/{}, 16 MiB {}/{}, 64 MiB {}/{}, \
         more {}/{}",
        m[0],
        m[0] * 100 / all,
        m[1],
        m[1] * 100 / all,
        m[2],
        m[2] * 100 / all,
        m[3],
        m[3] * 100 / all,
        c[0].0,
        c[0].1,
        c[1].0,
        c[1].1,
        c[2].0,
        c[2].1,
        c[3].0,
        c[3].1,
        c[4].0,
        c[4].1,
        c[5].0,
        c[5].1,
    );
}
