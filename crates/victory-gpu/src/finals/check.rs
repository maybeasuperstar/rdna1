//! The check of the title's statement (`diagnostics` builds,
//! `VICTORY_FINALS_CHECK=1`): a checksum of each final range's title bytes at
//! its first copy and again each time a copy passes over it (once a frame
//! per range). A difference means the title wrote bytes it said it would not:
//! counted, and said once per range with its address. What passes the 0B.2
//! run is 0 differences in at least six minutes of scene.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::Final;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FINALS_CHECK").is_some_and(|v| v == "1"))
}

/// A range's generation, the frame it was last checked and its checksum;
/// whether it was found changed already.
struct State {
    generation: u64,
    frame: u64,
    sum: u64,
    changed: bool,
}

static STATES: Mutex<Option<HashMap<usize, State>>> = Mutex::new(None);

/// Checksums taken, ranges found changed, ranges whose bytes could not be
/// read; since the start for the last two.
static COUNT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static EVER: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The checksum of the title's bytes at `[start, end)`; `None` if some are
/// not readable. Eight bytes at a time.
fn checksum(start: usize, end: usize) -> Option<u64> {
    const PART: usize = 64 << 10;
    let mut buf = vec![0u8; PART];
    let mut sum = 0xcbf2_9ce4_8422_2325u64;
    let mut at = start;
    while at < end {
        let n = PART.min(end - at);
        if !crate::host::read_into(at as *const u8, &mut buf[..n]) {
            return None;
        }
        for chunk in buf[..n].chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            sum = (sum ^ u64::from_le_bytes(word)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        at += n;
    }
    Some(sum)
}

/// A copy takes bytes of `f` for the first time at its generation: its
/// checksum is the reference.
pub(crate) fn taken(f: &Final) {
    if !on() {
        return;
    }
    let known = {
        let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
        all.get_or_insert_with(HashMap::new).get(&f.start).is_some_and(|s| s.generation == f.generation)
    };
    if known {
        return;
    }
    let sum = checksum(f.start, f.end);
    COUNT[0].fetch_add(1, Relaxed);
    let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
    match sum {
        Some(sum) => {
            all.get_or_insert_with(HashMap::new).insert(f.start, State { generation: f.generation, frame: crate::frame::current(), sum, changed: false });
        }
        None => {
            COUNT[2].fetch_add(1, Relaxed);
            EVER[1].fetch_add(1, Relaxed);
        }
    }
}

/// A copy passed over `f`: once a frame, its checksum is taken again.
pub(crate) fn passed(f: &Final) {
    if !on() {
        return;
    }
    let frame = crate::frame::current();
    {
        let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
        match all.get_or_insert_with(HashMap::new).get_mut(&f.start) {
            Some(s) if s.generation == f.generation && s.frame != frame => s.frame = frame,
            _ => return,
        }
    }
    let Some(sum) = checksum(f.start, f.end) else {
        return;
    };
    COUNT[0].fetch_add(1, Relaxed);
    let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = all.get_or_insert_with(HashMap::new).get_mut(&f.start)
        && s.generation == f.generation
        && s.sum != sum
        && !s.changed
    {
        s.changed = true;
        COUNT[1].fetch_add(1, Relaxed);
        let n = EVER[0].fetch_add(1, Relaxed) + 1;
        tracing::warn!(
            said = n,
            start = format_args!("{:#x}", f.start),
            bytes = f.end - f.start,
            origin = format_args!("{:#x}", f.origin),
            "a final range's title bytes changed after the title said it would not write them (VICTORY_FINALS_CHECK)"
        );
    }
}

/// A range stopped being final.
pub(crate) fn ended(f: &Final) {
    if !on() {
        return;
    }
    if let Some(all) = STATES.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
        && all.get(&f.start).is_some_and(|s| s.generation == f.generation)
    {
        all.remove(&f.start);
    }
}

/// For the frame lines.
pub(crate) fn line() {
    if !on() {
        return;
    }
    let n = [0, 1, 2].map(|i| COUNT[i].swap(0, Relaxed));
    tracing::info!(
        "final ranges checked (VICTORY_FINALS_CHECK): {} checksums since the last line, {} ranges found changed (0 is what passes), {} not readable; \
         since the start {} changed, {} not readable",
        n[0],
        n[1],
        n[2],
        EVER[0].load(Relaxed),
        EVER[1].load(Relaxed),
    );
}
