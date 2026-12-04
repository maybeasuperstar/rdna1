//! B0's lines (`VICTORY_PLACAR=1`), every 5 s with the scoreboard's, on a
//! thread of their own: the windows by kind and layout, the chunks they
//! would open, the title's mapping under them, its private reservations and
//! buffers across chunk edges, and the command allocators (B1).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::layout::{self, CHUNKS, MIB, Shape};

/// The window grid (`crate::shadow`'s `WINDOW`).
const CELL: u64 = 4 * MIB;

/// The title's reservations from `XMemVirtualAlloc`, by address: bytes and
/// [`layout::attributes`]. Kept only with the scoreboard on.
static RESERVED: Mutex<BTreeMap<usize, (usize, usize)>> = Mutex::new(BTreeMap::new());

/// Reservations made since the start, by attributes: count and bytes.
static RESERVATIONS: Mutex<[(u64, u64); 4]> = Mutex::new([(0, 0); 4]);

/// The title's mappings and unmappings since the last line, by 4 MiB cell.
static REMAPS: Mutex<Option<HashMap<u64, u32>>> = Mutex::new(None);

/// The title reserved `[at, at + len)` with `XMemVirtualAlloc` (XMem
/// `flags`, the console's protection `protect`).
pub fn title_virtual_reserved(at: usize, len: usize, flags: u64, protect: u32) {
    if !crate::placar::on() || len == 0 {
        return;
    }
    let _ = flags;
    let kind = layout::attributes(protect);
    RESERVED.lock().unwrap_or_else(|e| e.into_inner()).insert(at, (len, kind));
    let mut all = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
    all[kind].0 += 1;
    all[kind].1 += len as u64;
}

/// The title freed `[at, at + len)` (no length: the allocation at `at`).
pub(crate) fn freed(at: usize, len: usize) {
    if crate::placar::on() && len == 0 {
        RESERVED.lock().unwrap_or_else(|e| e.into_inner()).remove(&at);
    }
}

/// The title maps or unmaps `[at, at + len)`.
pub(crate) fn remapped(at: usize, len: usize) {
    if !crate::placar::on() || len == 0 {
        return;
    }
    let (first, last) = (at as u64 / CELL, (at as u64 + len as u64 - 1) / CELL);
    let mut remaps = REMAPS.lock().unwrap_or_else(|e| e.into_inner());
    let remaps = remaps.get_or_insert_with(HashMap::new);
    for cell in first..=last {
        *remaps.entry(cell).or_default() += 1;
    }
}

/// The reservation `[at, at + len)` lies in, and its attributes.
fn reserved_kind(reserved: &BTreeMap<usize, (usize, usize)>, at: u64, len: u64) -> Option<usize> {
    let (&base, &(bytes, kind)) = reserved.range(..=at as usize).next_back()?;
    (base as u64 + bytes as u64 >= at + len).then_some(kind)
}

#[derive(Default, Clone, Copy)]
struct Tally {
    n: u64,
    bytes: u64,
}

impl Tally {
    fn add(&mut self, bytes: u64) {
        self.n += 1;
        self.bytes += bytes;
    }
}

impl std::fmt::Display for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} of {} MB", self.n, self.bytes / MIB)
    }
}

/// The pool windows asked for within the last second (#132's open
/// question: do the holes lie in windows nothing reads any more, or in what
/// root views read?), by how they were asked: with a length (what is read
/// is known) or without (a root view: read from the lowest ask on, to the
/// window's end at most).
#[derive(Default)]
struct Recent {
    all: Tally,
    /// With a length / without: one run, scattered, holes.
    sized: [Tally; 3],
    rooted: [Tally; 3],
    /// Without a length: the first 64 KiB from the lowest ask one run of
    /// one 16 MiB chunk (if a root view reads that little).
    rooted_head: Tally,
    /// One run of one 16 MiB chunk (as read), and the 16 MiB chunks they
    /// touch.
    one_chunk: u64,
    chunks: HashSet<(usize, u64)>,
}

impl Recent {
    fn count(&mut self, w: &super::Asked, pieces: &[(usize, u64, usize)], len: u64) {
        const C16: u64 = 16 * MIB;
        self.all.add(w.len);
        let shape = match layout::shape(pieces, len) {
            Shape::Run => 0,
            Shape::Scattered => 1,
            Shape::Holes | Shape::Nothing => 2,
        };
        if w.no_length {
            self.rooted[shape].add(w.len);
            let head = (len).min(64 << 10);
            if let Some((at, _)) = layout::read_range(w)
                && let [(_, offset, bytes)] = crate::inplace::section_pieces(at as usize, head as usize)[..]
                && bytes as u64 == head
                && layout::in_one_chunk(offset, head, C16)
            {
                self.rooted_head.add(w.len);
            }
        } else {
            self.sized[shape].add(w.len);
        }
        if let [(_, offset, bytes)] = pieces[..]
            && bytes as u64 == len
            && layout::in_one_chunk(offset, len, C16)
        {
            self.one_chunk += w.len;
        }
        for &(section, offset, bytes) in pieces {
            self.chunks.extend(layout::chunks_of(offset, bytes as u64, C16).map(|i| (section, i)));
        }
    }

    fn line(&self) {
        tracing::info!(
            "placar vmem recent pool windows (asked within 1 s): {}; asked with a length: one run {}, scattered {}, \
             holes {}; without: one run {}, scattered {}, holes {}, their first 64 KiB one run of one 16 MiB chunk {}; \
             one run of one 16 MiB chunk {} MB ({}%), 16 MiB chunks they touch {} ({} MB)",
            self.all,
            self.sized[0],
            self.sized[1],
            self.sized[2],
            self.rooted[0],
            self.rooted[1],
            self.rooted[2],
            self.rooted_head,
            self.one_chunk / MIB,
            pct(self.one_chunk, self.all.bytes),
            self.chunks.len(),
            self.chunks.len() as u64 * 16,
        );
    }
}

fn pct(part: u64, all: u64) -> u64 {
    (part * 100).checked_div(all).unwrap_or(0)
}

/// The lines, on a thread of their own (one at a time).
pub(crate) fn line() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if !crate::placar::on() || BUSY.swap(true, Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("victory-placar-vmem".into()).spawn(|| {
        lines();
        BUSY.store(false, Relaxed);
    });
}

fn lines() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let minutes = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        let minutes = last.map_or(1.0 / 12.0, |l| now.duration_since(l).as_secs_f64() / 60.0);
        *last = Some(now);
        minutes.max(1e-3)
    };
    let windows = crate::shadow::window_asks();
    let remaps = REMAPS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let reserved = RESERVED.lock().unwrap_or_else(|e| e.into_inner()).clone();

    // The windows.
    let (mut all, mut placed, mut other) = (Tally::default(), Tally::default(), Tally::default());
    let (mut pool, mut run, mut scattered, mut holes_in, mut holes_out, mut no_length) =
        (Tally::default(), Tally::default(), Tally::default(), Tally::default(), Tally::default(), 0u64);
    let mut read_bytes = 0u64;
    let mut pool_one_chunk = [0u64; 3];
    let mut pool_chunks: [HashSet<(usize, u64)>; 3] = Default::default();
    let mut private = [Tally::default(); 4];
    let mut private_chunks: [HashSet<u64>; 3] = Default::default();
    let mut live_cells = HashSet::new();
    let mut recent = Recent::default();
    for w in &windows {
        all.add(w.len);
        live_cells.extend(w.start / CELL..w.start.saturating_add(w.len.max(1) - 1) / CELL + 1);
        if w.placed {
            placed.add(w.len);
            continue;
        }
        let whole = crate::inplace::section_pieces(w.start as usize, w.len as usize);
        if !whole.is_empty() {
            pool.add(w.len);
            no_length += u64::from(w.no_length);
            let (at, len) = layout::read_range(w).unwrap_or((w.start, w.len));
            read_bytes += len;
            let pieces = crate::inplace::section_pieces(at as usize, len as usize);
            match layout::shape(&pieces, len) {
                Shape::Run => run.add(w.len),
                Shape::Scattered => scattered.add(w.len),
                Shape::Holes | Shape::Nothing => holes_in.add(w.len),
            }
            if layout::shape(&pieces, len) != Shape::Holes && layout::shape(&whole, w.len) == Shape::Holes {
                holes_out.add(w.len);
            }
            for (c, &chunk) in CHUNKS.iter().enumerate() {
                if let [(_, offset, bytes)] = pieces[..]
                    && bytes as u64 == len
                    && layout::in_one_chunk(offset, len, chunk)
                {
                    pool_one_chunk[c] += w.len;
                }
                for &(section, offset, bytes) in &pieces {
                    pool_chunks[c].extend(layout::chunks_of(offset, bytes as u64, chunk).map(|i| (section, i)));
                }
            }
            if w.recent {
                recent.count(w, &pieces, len);
            }
            continue;
        }
        match reserved_kind(&reserved, w.start, w.len) {
            Some(kind) => {
                private[kind].add(w.len);
                let (at, len) = layout::read_range(w).unwrap_or((w.start, w.len));
                for (c, &chunk) in CHUNKS.iter().enumerate() {
                    private_chunks[c].extend(layout::chunks_of(at, len, chunk));
                }
            }
            None => other.add(w.len),
        }
    }
    let private_all = private.iter().fold(Tally::default(), |a, t| Tally { n: a.n + t.n, bytes: a.bytes + t.bytes });
    tracing::info!(
        "placar vmem windows: {all}; in place already {placed}; pool views {pool} (read {} MB; asked without a length {no_length}): \
         what is read one run {run}, scattered pages {scattered}, holes in what is read {holes_in}, holes only beside it \
         {holes_out}; private {private_all} (plain {}, write-combined {}, GPU bits {}, both {}); other {other}",
        read_bytes / MIB,
        private[0],
        private[1],
        private[2],
        private[3],
    );
    recent.line();
    let opened = |c: usize| (pool_chunks[c].len() as u64 * CHUNKS[c] + private_chunks[c].len() as u64 * CHUNKS[c]) / MIB;
    tracing::info!(
        "placar vmem chunks of 4/16/64 MiB: pool windows whose read part is one run of one chunk {}/{}/{} MB \
         ({}/{}/{}% of pool windows); chunks the windows would open: pool {}/{}/{}, private {}/{}/{}, \
         {}/{}/{} MB in all",
        pool_one_chunk[0] / MIB,
        pool_one_chunk[1] / MIB,
        pool_one_chunk[2] / MIB,
        pct(pool_one_chunk[0], pool.bytes),
        pct(pool_one_chunk[1], pool.bytes),
        pct(pool_one_chunk[2], pool.bytes),
        pool_chunks[0].len(),
        pool_chunks[1].len(),
        pool_chunks[2].len(),
        private_chunks[0].len(),
        private_chunks[1].len(),
        private_chunks[2].len(),
        opened(0),
        opened(1),
        opened(2),
    );

    // The title's mapping under the windows.
    let events: u64 = remaps.values().map(|&n| u64::from(n)).sum();
    let (under, cells_hit) = remaps
        .iter()
        .filter(|(cell, _)| live_cells.contains(*cell))
        .fold((0u64, 0u64), |(e, c), (_, &n)| (e + u64::from(n), c + 1));
    tracing::info!(
        "placar vmem remaps: {:.0} maps and unmaps a minute, {:.0} of them under a live window ({} of {} window \
         cells hit; {:.2} a cell a minute)",
        events as f64 / minutes,
        under as f64 / minutes,
        cells_hit,
        live_cells.len(),
        under as f64 / minutes / live_cells.len().max(1) as f64,
    );

    // The title's buffers.
    let mut private_buffers = Tally::default();
    let mut crossing = [Tally::default(); 3];
    let (mut pool_buffers, mut pool_buffer_one_chunk) = (Tally::default(), [Tally::default(); 3]);
    for (start, len, window) in crate::shadow::spans() {
        if window || len == 0 {
            continue;
        }
        if reserved_kind(&reserved, start, len).is_some() && crate::inplace::section_pieces(start as usize, 1).is_empty() {
            private_buffers.add(len);
            for (c, &chunk) in CHUNKS.iter().enumerate() {
                if !layout::in_one_chunk(start, len, chunk) {
                    crossing[c].add(len);
                }
            }
            continue;
        }
        let pieces = crate::inplace::section_pieces(start as usize, len as usize);
        if pieces.is_empty() {
            continue;
        }
        pool_buffers.add(len);
        if let [(_, offset, bytes)] = pieces[..]
            && bytes as u64 == len
        {
            for (c, &chunk) in CHUNKS.iter().enumerate() {
                if layout::in_one_chunk(offset, len, chunk) {
                    pool_buffer_one_chunk[c].add(len);
                }
            }
        }
    }
    let made = *RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
    tracing::info!(
        "placar vmem title buffers: private {private_buffers}, crossing a 4/16/64 MiB edge {} / {} / {} ({}/{}/{}% of \
         the bytes); pool {pool_buffers}, one run of one chunk {} / {} / {}; reservations so far: plain {}/{} MB, \
         write-combined {}/{} MB, GPU bits {}/{} MB, both {}/{} MB",
        crossing[0],
        crossing[1],
        crossing[2],
        pct(crossing[0].bytes, private_buffers.bytes),
        pct(crossing[1].bytes, private_buffers.bytes),
        pct(crossing[2].bytes, private_buffers.bytes),
        pool_buffer_one_chunk[0],
        pool_buffer_one_chunk[1],
        pool_buffer_one_chunk[2],
        made[0].0,
        made[0].1 / MIB,
        made[1].0,
        made[1].1 / MIB,
        made[2].0,
        made[2].1 / MIB,
        made[3].0,
        made[3].1 / MIB,
    );

    // B1.
    tracing::info!(
        "placar vmem lists: the title's lists alive {}; {}",
        crate::list::TITLE_LISTS.load(Relaxed),
        crate::list::allocators::numbers()
    );
}

#[cfg(test)]
mod tests {
    use super::{BTreeMap, reserved_kind};

    #[test]
    fn a_range_is_private_if_a_reservation_holds_it_whole() {
        let mut reserved = BTreeMap::new();
        reserved.insert(0x1000_0000usize, (0x100_0000usize, 1usize));
        assert_eq!(reserved_kind(&reserved, 0x1000_0000, 0x1000), Some(1));
        assert_eq!(reserved_kind(&reserved, 0x10ff_f000, 0x1000), Some(1));
        assert_eq!(reserved_kind(&reserved, 0x10ff_f000, 0x2000), None);
        assert_eq!(reserved_kind(&reserved, 0x0fff_f000, 0x1000), None);
    }
}
