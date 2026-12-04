//! Plain functions of Módulo B's layout: what of a window is read, whether
//! a stretch of a section lies in one chunk, how views cover a range.

use super::Asked;

pub(crate) const MIB: u64 = 1 << 20;

/// The chunk sizes weighed (B0): 4, 16 (the design's default) and 64 MiB.
pub(crate) const CHUNKS: [u64; 3] = [4 * MIB, 16 * MIB, 64 * MIB];

/// What of a window shaders read: from the lowest address asked to the
/// highest end asked, or to the window's end if an ask had no length (a
/// root view reads on); `(start, bytes)`. `None` if nothing was asked.
pub(crate) fn read_range(a: &Asked) -> Option<(u64, u64)> {
    let end = a.start.saturating_add(a.len);
    if a.low == u64::MAX || a.low >= end {
        return None;
    }
    let low = a.low.max(a.start);
    let high = if a.no_length { end } else { a.high.min(end) };
    (high > low).then_some((low, high - low))
}

/// Whether `[offset, offset + len)` lies in one chunk of `chunk` bytes.
pub(crate) fn in_one_chunk(offset: u64, len: u64, chunk: u64) -> bool {
    len == 0 || offset / chunk == (offset + len - 1) / chunk
}

/// The chunks of `chunk` bytes that `[offset, offset + len)` touches.
pub(crate) fn chunks_of(offset: u64, len: u64, chunk: u64) -> std::ops::RangeInclusive<u64> {
    let first = offset / chunk;
    first..=(offset + len.max(1) - 1) / chunk
}

/// How views cover a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// No view shows any of it.
    Nothing,
    /// Views show a part of it only.
    Holes,
    /// All of it, from more than one place.
    Scattered,
    /// All of it, one run of one section.
    Run,
}

/// The shape of a range of `len` bytes that views show as `pieces`
/// (`(section, offset, bytes)`, as `crate::inplace::section_pieces`
/// gives them: joined where they follow one another).
pub(crate) fn shape(pieces: &[(usize, u64, usize)], len: u64) -> Shape {
    let shown: u64 = pieces.iter().map(|p| p.2 as u64).sum();
    if shown == 0 {
        Shape::Nothing
    } else if shown < len {
        Shape::Holes
    } else if pieces.len() == 1 {
        Shape::Run
    } else {
        Shape::Scattered
    }
}

/// The attributes of a private reservation the scoreboard counts by, from
/// the title's protection: write-combined (0x400), and any GPU access bit
/// (0x800 to 0x40000). An index of 0 to 3: write-combined is bit 0, the GPU
/// bits bit 1.
pub(crate) fn attributes(protect: u32) -> usize {
    usize::from(protect & 0x400 != 0) | usize::from(protect & 0x7_f800 != 0) << 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(start: u64, len: u64, low: u64, high: u64, no_length: bool) -> Asked {
        Asked { start, len, low, high, no_length, placed: false, recent: true }
    }

    #[test]
    fn what_a_window_reads_is_what_was_asked_or_to_its_end() {
        let w = 4 * MIB;
        assert_eq!(read_range(&asked(w, w, u64::MAX, 0, false)), None);
        assert_eq!(read_range(&asked(w, w, w + 100, w + 300, false)), Some((w + 100, 200)));
        // An ask without a length reads to the window's end.
        assert_eq!(read_range(&asked(w, w, w + 100, w + 300, true)), Some((w + 100, w - 100)));
        // Asks are clamped to the window.
        assert_eq!(read_range(&asked(w, w, w - 50, 3 * w, false)), Some((w, w)));
    }

    #[test]
    fn a_stretch_lies_in_one_chunk_or_not() {
        let c = 16 * MIB;
        assert!(in_one_chunk(0, c, c));
        assert!(!in_one_chunk(1, c, c));
        assert!(in_one_chunk(c - 4096, 4096, c));
        assert!(!in_one_chunk(c - 4096, 8192, c));
        assert!(in_one_chunk(5, 0, c));
        assert_eq!(chunks_of(c - 1, 2, c), 0..=1);
        assert_eq!(chunks_of(3 * c, c, c), 3..=3);
        assert_eq!(chunks_of(3 * c, 0, c), 3..=3);
    }

    #[test]
    fn views_make_a_run_scattered_pages_or_holes() {
        let k: usize = 64 << 10;
        let n = (4 * k) as u64;
        assert_eq!(shape(&[], n), Shape::Nothing);
        assert_eq!(shape(&[(1, 0, 4 * k)], n), Shape::Run);
        assert_eq!(shape(&[(1, 0, 2 * k), (1, (8 * k) as u64, 2 * k)], n), Shape::Scattered);
        assert_eq!(shape(&[(1, 0, 2 * k)], n), Shape::Holes);
    }

    #[test]
    fn attributes_tell_write_combined_and_gpu_access() {
        assert_eq!(attributes(0x04), 0);
        assert_eq!(attributes(0x404), 1);
        assert_eq!(attributes(0x2004), 2);
        assert_eq!(attributes(0x2404), 3);
    }
}
