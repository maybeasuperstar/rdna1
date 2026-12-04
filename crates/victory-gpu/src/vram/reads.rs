//! What the card read, by view heap slot: the flags the shaders store
//! (`victory_shader::emit::SLOT_READS`) as the host reads them back
//! (`DESIGN-DETECTOR-LEITURA.md` §3). Leaf: atomics and mutexes of its own only;
//! the buffers and the commands that fill them are `crate::readgpu`'s.
//!
//! A [`Tracker`] belongs to one view heap. Every period (`VICTORY_READ_PERIOD_MS`,
//! 2 s) a list takes the request ([`Tracker::due`]): the flags are copied to a
//! read-back buffer and zeroed in the same list; when the list has run the host
//! scans the copy ([`Tracker::scan`]) and stamps each slot that was flagged. A slot
//! with no stamp for the cold time, in a heap that has been watched that long, is
//! cold: nothing that stores flags read it.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// A slot flagged this recently (tenths of a second) is hot: the queue serves it first.
pub(crate) const HOT_TENTHS: u32 = 100;

/// A tracker with no landing for this many periods is not delivering.
const STALE_PERIODS: u64 = 6;

/// A request taken and not landed for this many periods is given up and made again
/// (its list never ran).
const REARM_PERIODS: u64 = 3;

pub(crate) struct Tracker {
    /// Per title slot: when the card last read it (tenths of a second as
    /// `kept::coarse_tenths`; 0: never since the start).
    gpu_read_at: Vec<AtomicU32>,
    /// The request in flight (ms it was taken; 0: none) and the last one taken.
    in_flight_ms: AtomicU64,
    last_request_ms: AtomicU64,
    first_landing_ms: AtomicU64,
    last_landing_ms: AtomicU64,
    landings: AtomicU64,
    skipped: AtomicU64,
    rearmed: AtomicU64,
    /// Slots flagged by the last landing.
    flagged_last: AtomicU64,
    /// The buffers and commands (made on the first bind; `None`: no card memory).
    pub(crate) gpu: OnceLock<Option<Arc<crate::readgpu::ReadsGpu>>>,
}

/// The trackers of the heaps made, for the gate and the report.
static TRACKERS: Mutex<Vec<Weak<Tracker>>> = Mutex::new(Vec::new());

/// Since the start, over all heaps.
static SCAN_US: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3]; // sum, max, count
static UNTRACKED_BINDS: AtomicU64 = AtomicU64::new(0);

impl Tracker {
    /// A tracker for a heap of `count` title slots, registered for the report.
    pub(crate) fn new(count: u32) -> Arc<Tracker> {
        let t = Arc::new(Tracker {
            gpu_read_at: (0..count).map(|_| AtomicU32::new(0)).collect(),
            in_flight_ms: AtomicU64::new(0),
            last_request_ms: AtomicU64::new(0),
            first_landing_ms: AtomicU64::new(0),
            last_landing_ms: AtomicU64::new(0),
            landings: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            rearmed: AtomicU64::new(0),
            flagged_last: AtomicU64::new(0),
            gpu: OnceLock::new(),
        });
        let mut all = TRACKERS.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&t));
        t
    }

    pub(crate) fn count(&self) -> u32 {
        self.gpu_read_at.len() as u32
    }

    /// Whether the caller should record a request now, and if so the request is
    /// taken (no other caller gets it until it lands or is given up).
    pub(crate) fn due(&self, now_ms: u64, period_ms: u64) -> bool {
        let flying = self.in_flight_ms.load(Relaxed);
        if flying != 0 {
            if now_ms.saturating_sub(flying) < period_ms * REARM_PERIODS {
                if now_ms.saturating_sub(self.last_request_ms.load(Relaxed)) >= period_ms {
                    self.skipped.fetch_add(1, Relaxed);
                }
                return false;
            }
            if self.in_flight_ms.compare_exchange(flying, now_ms.max(1), Relaxed, Relaxed).is_ok() {
                self.rearmed.fetch_add(1, Relaxed);
                self.last_request_ms.store(now_ms, Relaxed);
                return true;
            }
            return false;
        }
        if now_ms.saturating_sub(self.last_request_ms.load(Relaxed)) < period_ms {
            return false;
        }
        if self.in_flight_ms.compare_exchange(0, now_ms.max(1), Relaxed, Relaxed).is_ok() {
            self.last_request_ms.store(now_ms, Relaxed);
            return true;
        }
        false
    }

    /// The copy of the flags is on the host: stamps every slot of it that was
    /// flagged with `now_tenths` and returns them. `data`: the dwords copied
    /// (the title's slots first; the rest, with the sink, is ignored).
    pub(crate) fn scan(&self, data: &[u32], now_ms: u64, now_tenths: u32) -> Vec<u32> {
        let began = std::time::Instant::now();
        let n = data.len().min(self.gpu_read_at.len());
        let mut flagged = Vec::new();
        for (block, words) in data[..n].chunks(8).enumerate() {
            // (Nearly all of them are 0: one test for eight.)
            if words.iter().fold(0, |a, &w| a | w) == 0 {
                continue;
            }
            for (i, &w) in words.iter().enumerate() {
                if w != 0 {
                    let slot = block * 8 + i;
                    self.gpu_read_at[slot].store(now_tenths, Relaxed);
                    flagged.push(slot as u32);
                }
            }
        }
        self.flagged_last.store(flagged.len() as u64, Relaxed);
        self.first_landing_ms.compare_exchange(0, now_ms.max(1), Relaxed, Relaxed).ok();
        self.last_landing_ms.store(now_ms, Relaxed);
        self.landings.fetch_add(1, Relaxed);
        self.in_flight_ms.store(0, Relaxed);
        let us = began.elapsed().as_micros() as u64;
        SCAN_US[0].fetch_add(us, Relaxed);
        SCAN_US[1].fetch_max(us, Relaxed);
        SCAN_US[2].fetch_add(1, Relaxed);
        flagged
    }

    /// When the card last read slot `slot` (tenths; 0: not since the start).
    pub(crate) fn read_at(&self, slot: u32) -> u32 {
        self.gpu_read_at.get(slot as usize).map_or(0, |a| a.load(Relaxed))
    }

    /// Flagged within [`HOT_TENTHS`].
    pub(crate) fn hot(&self, slot: u32, now_tenths: u32) -> bool {
        let at = self.read_at(slot);
        at != 0 && now_tenths.saturating_sub(at) < HOT_TENTHS
    }

    /// Nothing flagged slot `slot` for `cold_tenths`, in a heap whose flags are
    /// arriving ([`Tracker::ready`]).
    pub(crate) fn cold(&self, slot: u32, now_tenths: u32, cold_tenths: u32) -> bool {
        let at = self.read_at(slot);
        at == 0 || now_tenths.saturating_sub(at) >= cold_tenths
    }

    /// Watched for `cold_ms` and landing lately: a slot with no flag is cold only
    /// then.
    pub(crate) fn ready(&self, now_ms: u64, period_ms: u64, cold_ms: u64) -> bool {
        let first = self.first_landing_ms.load(Relaxed);
        first != 0
            && now_ms.saturating_sub(first) >= cold_ms
            && now_ms.saturating_sub(self.last_landing_ms.load(Relaxed)) < period_ms * STALE_PERIODS
    }

}

/// Over the live trackers: landings, requests skipped because one was in flight,
/// requests given up, slots flagged by the last landing of each.
pub(crate) fn totals() -> (u64, u64, u64, u64) {
    let all = TRACKERS.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = (0, 0, 0, 0);
    for tracker in all.iter().filter_map(Weak::upgrade) {
        t.0 += tracker.landings.load(Relaxed);
        t.1 += tracker.skipped.load(Relaxed);
        t.2 += tracker.rearmed.load(Relaxed);
        t.3 += tracker.flagged_last.load(Relaxed);
    }
    t
}

/// Every live tracker has landed lately and has been watched for `cold_ms` (and
/// there is one).
pub(crate) fn all_ready(now_ms: u64, period_ms: u64, cold_ms: u64) -> bool {
    let all = TRACKERS.lock().unwrap_or_else(|e| e.into_inner());
    let mut any = false;
    for tracker in all.iter().filter_map(Weak::upgrade) {
        // (A heap that was never bound with the flags has no say.)
        if tracker.last_request_ms.load(Relaxed) == 0 {
            continue;
        }
        any = true;
        if !tracker.ready(now_ms, period_ms, cold_ms) {
            return false;
        }
    }
    any
}

/// (Mean and greatest microseconds of a scan, scans.)
pub(crate) fn scan_us() -> (u64, u64, u64) {
    let n = SCAN_US[2].load(Relaxed);
    (SCAN_US[0].load(Relaxed).checked_div(n).unwrap_or(0), SCAN_US[1].load(Relaxed), n)
}

/// A draw bound a shader that picks textures by index without storing flags.
pub(crate) fn note_untracked_bind() {
    UNTRACKED_BINDS.fetch_add(1, Relaxed);
}

/// Binds of such shaders since the start.
pub(crate) fn untracked_binds() -> u64 {
    UNTRACKED_BINDS.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_taken_once_and_given_up_after_three_periods() {
        let t = Tracker::new(64);
        assert!(!t.due(1_000, 2_000), "not before a period has passed");
        assert!(t.due(2_500, 2_000));
        assert!(!t.due(3_000, 2_000), "one in flight");
        assert!(!t.due(8_000, 2_000), "still within three periods of it");
        assert!(t.due(8_600, 2_000), "its list never ran: made again");
        assert!(totals().2 >= 1);
        // It lands: the next after a period.
        t.scan(&[0; 64], 9_000, 90);
        assert!(!t.due(9_500, 2_000));
        assert!(t.due(10_700, 2_000));
    }

    /// Flags are stamped; a slot past the title's, and the zero ones, are not.
    #[test]
    fn a_landing_stamps_the_flagged_slots() {
        let t = Tracker::new(20);
        let mut data = vec![0u32; 40];
        data[3] = 1;
        data[19] = 1;
        data[25] = 1; // past the title's slots: ignored
        let flagged = t.scan(&data, 5_000, 50);
        assert_eq!(flagged, [3, 19]);
        assert_eq!((t.read_at(3), t.read_at(19), t.read_at(4), t.read_at(25)), (50, 50, 0, 0));
        // Hot for a second, cold after the cold time.
        assert!(t.hot(3, 50 + HOT_TENTHS - 1) && !t.hot(3, 50 + HOT_TENTHS));
        assert!(!t.cold(3, 100, 300) && t.cold(3, 350, 300));
        assert!(t.cold(4, 51, 300), "never flagged");
    }

    #[test]
    fn a_tracker_is_ready_after_the_cold_time_while_it_lands() {
        let t = Tracker::new(8);
        assert!(!t.ready(0, 2_000, 30_000));
        t.scan(&[0; 8], 1_000, 10);
        assert!(!t.ready(20_000, 2_000, 30_000), "not watched long enough");
        t.scan(&[0; 8], 31_000, 310);
        assert!(t.ready(32_000, 2_000, 30_000));
        assert!(!t.ready(31_000 + 2_000 * STALE_PERIODS, 2_000, 30_000), "stopped landing");
    }
}
