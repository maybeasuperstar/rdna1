//! The budget buffers of the host lists, kept from one list to the next.
//!
//! A list that runs indirect executions has a budget in memory the CPU maps
//! (`HostList::budget`) and, with `VICTORY_INDIRECT_CARD_BUDGET` on, the same
//! words in the card's own memory (`HostList::make_card_budget`). Both are
//! 256 bytes, made with the list and let go with it, and a list goes after
//! `VICTORY_LIST_REUSE_MOST` uses or when the pool of idle lists is full: the
//! first run with the origins counted had 27,400 of each in ten minutes, each
//! a `MakeResident` and a mapping wait (about 20 seconds of them), and a
//! committed buffer takes 64 KiB of the card whatever its size.
//!
//! [`give`] takes the pair of a list that has run and is let go
//! (`crate::list::recycle`, never a list dropped while it may be running);
//! [`take`] gives it to the next list that wants one. The pool is a leaf
//! (its mutex guards a vector and nothing else is done under it), keeps at
//! most [`MOST`] pairs, and buffers are made and dropped outside it.

use std::ops::Deref;
use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::vram::ledger::{self, Class};

/// The most pairs kept.
pub(crate) const MOST: usize = 128;

/// A budget in the card's own memory, counted in the ledger as the bytes the
/// card gives it (a committed buffer is a multiple of 64 KiB) until it is
/// let go.
pub(crate) struct CardBudget {
    buffer: ID3D12Resource,
    bytes: u64,
}

impl CardBudget {
    /// `buffer`, whose allocation of `bytes` is now counted.
    pub(crate) fn new(buffer: ID3D12Resource, bytes: u64) -> Self {
        ledger::add(Class::Scratch, bytes);
        Self { buffer, bytes }
    }
}

impl Deref for CardBudget {
    type Target = ID3D12Resource;

    fn deref(&self) -> &ID3D12Resource {
        &self.buffer
    }
}

impl Drop for CardBudget {
    fn drop(&mut self) {
        ledger::sub(Class::Scratch, self.bytes);
    }
}

/// What a list's budget is made of: the words the CPU maps (the buffer and
/// its address) and the card's copy, if there is one.
pub(crate) struct Pair {
    pub(crate) shared: (ID3D12Resource, usize),
    pub(crate) card: Option<CardBudget>,
}

static POOL: Mutex<Vec<Pair>> = Mutex::new(Vec::new());

/// Pairs kept now, taken and given since the start (for the tests and the
/// memory line).
pub(crate) static STATS: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// A pair a list let go, for the next one to take; `None`: there is none.
/// Its words are zero: a list that took it finds no notes of the one before.
pub(crate) fn take() -> Option<Pair> {
    let pair = POOL.lock().unwrap_or_else(|e| e.into_inner()).pop()?;
    STATS[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: the buffer is mapped for good and no list names it: the one
    // that had it has run (it was given back after landing), and the next
    // is not recording yet.
    unsafe { zero(pair.shared.1 as *mut u32) };
    Some(pair)
}

/// Keeps the pair of a list that has run, unless [`MOST`] are kept.
pub(crate) fn give(pair: Pair) {
    let left_over = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        push_capped(&mut pool, pair, MOST)
    };
    match left_over {
        // (Dropped outside the lock.)
        Some(pair) => drop(pair),
        None => {
            STATS[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// How many pairs are kept now.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn kept() -> usize {
    POOL.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// Pushes `item` unless `most` are in `pool`; the item that did not fit.
fn push_capped<T>(pool: &mut Vec<T>, item: T, most: usize) -> Option<T> {
    if pool.len() < most {
        pool.push(item);
        None
    } else {
        Some(item)
    }
}

/// Zeroes the list's budget words at `words`.
///
/// # Safety
/// `words` must be `super::BUDGET_WORDS` words long, writable and not read
/// or written by anything else meanwhile.
pub(crate) unsafe fn zero(words: *mut u32) {
    for k in 0..super::BUDGET_WORDS {
        // SAFETY: the caller's.
        unsafe { words.add(k).write_volatile(0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_the_cap_is_kept_and_the_rest_comes_back() {
        let mut pool = vec![1, 2];
        assert_eq!(push_capped(&mut pool, 3, 3), None);
        assert_eq!(push_capped(&mut pool, 4, 3), Some(4));
        assert_eq!(pool, [1, 2, 3]);
    }

    #[test]
    fn every_budget_word_is_zeroed_and_no_other() {
        let mut words = [7u32; crate::host::BUDGET_WORDS + 2];
        // SAFETY: the array is longer than the budget and ours alone.
        unsafe { zero(words.as_mut_ptr()) };
        assert!(words[..crate::host::BUDGET_WORDS].iter().all(|&w| w == 0));
        assert_eq!(&words[crate::host::BUDGET_WORDS..], [7, 7]);
    }

    #[test]
    fn the_pool_gives_back_what_was_kept_and_counts_the_card_side() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU here
        };
        let Some((buffer, data)) = host.shared_buffer(256) else {
            return;
        };
        let card = host.committed_uav(256, windows::Win32::Graphics::Direct3D12::D3D12_HEAP_FLAG_NONE).unwrap();
        let before = ledger::snapshot().get(Class::Scratch);
        let card = CardBudget::new(card, 65536);
        assert_eq!(ledger::snapshot().get(Class::Scratch), before + 65536);
        let kept_before = kept();
        // SAFETY: a mapped buffer of ours with room for the words.
        unsafe { (data as *mut u32).write_volatile(5) };
        give(Pair { shared: (buffer, data as usize), card: Some(card) });
        assert_eq!(kept(), (kept_before + 1).min(MOST));
        let pair = take().expect("a pair was kept");
        // The words came back zero; the card side is still counted.
        // SAFETY: the buffer is mapped and ours.
        assert_eq!(unsafe { (pair.shared.1 as *const u32).read_volatile() }, 0);
        assert_eq!(ledger::snapshot().get(Class::Scratch), before + 65536);
        drop(pair);
        assert_eq!(ledger::snapshot().get(Class::Scratch), before);
    }
}
