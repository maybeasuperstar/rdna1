//! The title's resource map as `title_hooks` reads it, from memory the title
//! owns and our layer has not looked at: read in a way that fails instead of
//! faulting, and refused when what is read does not look like what the hooks
//! were written for. A fault here would end the title's thread with
//! `0xC0000005`; a refusal switches the hooks off (`finals::hooks_failed`)
//! and the title runs as it did.
//!
//! Layout: counts of virtual and physical chunks at +0 and +1 (a byte each),
//! a page count at +2 (16 bits; not 0: the map is released whole), chunks of
//! 24 bytes `{source, destination, size}` from +16, the physical ones after
//! the virtual ones. What the checks can tell is limited to what any chunk
//! of a pager must be (an address of user mode, a size that does not run
//! past it nor past the pager's window if it begins in it): garbage that
//! passes them is what `VICTORY_FINALS_CHECK` is for.

/// Bytes before the first chunk, and of a chunk.
const HEADER: usize = 16;
const CHUNK: usize = 24;
/// The end of user-mode addresses; the largest chunk believed (4 GiB).
const USER_END: usize = 1 << 47;
const LARGEST: usize = 1 << 32;

/// Why a map was not taken as the hooks know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bad {
    /// A page of it could not be read.
    Unreadable,
    /// Read, and not the layout above.
    Layout,
}

/// What a hook needs of a map: whether it is released whole, and the
/// (destination, size) of its physical chunks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Map {
    pub whole: bool,
    pub chunks: Vec<(usize, usize)>,
}

/// Reads the map at `at`. `window`: window A's base and size (size 0: not
/// known); `read(address, buffer)`: false if a page of it is not readable.
pub(crate) fn read(at: usize, window: (usize, usize), mut read: impl FnMut(usize, &mut [u8]) -> bool) -> Result<Map, Bad> {
    if at == 0 {
        return Err(Bad::Layout);
    }
    let mut header = [0u8; HEADER];
    if !read(at, &mut header) {
        return Err(Bad::Unreadable);
    }
    let (virtuals, physicals) = (usize::from(header[0]), usize::from(header[1]));
    let whole = u16::from_le_bytes([header[2], header[3]]) != 0;
    let mut body = vec![0u8; CHUNK * physicals];
    if physicals != 0 && !read(at + HEADER + CHUNK * virtuals, &mut body) {
        return Err(Bad::Unreadable);
    }
    let (base, size) = window;
    let mut chunks = Vec::with_capacity(physicals);
    for raw in body.chunks_exact(CHUNK) {
        let word = |i: usize| u64::from_le_bytes(raw[8 * i..8 * i + 8].try_into().expect("eight bytes")) as usize;
        let (destination, bytes) = (word(1), word(2));
        // Empty slots (the hooks leave them out) need nothing of a layout.
        if destination != 0 && bytes != 0 {
            let end = destination.checked_add(bytes).filter(|&e| e <= USER_END);
            let in_window = size != 0 && destination >= base && destination - base < size;
            let past_window = in_window && bytes > size - (destination - base);
            if bytes > LARGEST || end.is_none() || past_window {
                return Err(Bad::Layout);
            }
        }
        chunks.push((destination, bytes));
    }
    Ok(Map { whole, chunks })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(virtuals: u8, whole: u16, physical: &[(u64, u64)]) -> Vec<u8> {
        let mut m = vec![0u8; HEADER + CHUNK * (virtuals as usize + physical.len())];
        m[0] = virtuals;
        m[1] = physical.len() as u8;
        m[2..4].copy_from_slice(&whole.to_le_bytes());
        for (i, &(d, s)) in physical.iter().enumerate() {
            let at = HEADER + CHUNK * (virtuals as usize + i);
            m[at + 8..at + 16].copy_from_slice(&d.to_le_bytes());
            m[at + 16..at + 24].copy_from_slice(&s.to_le_bytes());
        }
        m
    }

    /// A reader over `bytes` that lies at address 0x1000.
    fn over(bytes: &[u8]) -> impl FnMut(usize, &mut [u8]) -> bool + '_ {
        move |at, out| {
            let Some(from) = at.checked_sub(0x1000) else { return false };
            match bytes.get(from..from + out.len()) {
                Some(src) => {
                    out.copy_from_slice(src);
                    true
                }
                None => false,
            }
        }
    }

    #[test]
    fn reads_the_physical_chunks_after_the_virtual_ones() {
        let m = map(2, 0, &[(0x7000_0000, 0x10000), (0, 0), (0x7001_0000, 0x400)]);
        let got = read(0x1000, (0x7000_0000, 0x100_0000), over(&m)).unwrap();
        assert!(!got.whole);
        assert_eq!(got.chunks, vec![(0x7000_0000, 0x10000), (0, 0), (0x7001_0000, 0x400)]);
        assert!(read(0x1000, (0, 0), over(&map(0, 3, &[]))).unwrap().whole);
    }

    #[test]
    fn what_cannot_be_read_is_unreadable_and_not_a_fault() {
        let m = map(0, 0, &[(0x7000_0000, 0x10000)]);
        // A map that is not there, and one whose chunks run past what is.
        assert_eq!(read(0x9000_0000, (0, 0), over(&m)), Err(Bad::Unreadable));
        assert_eq!(read(0x1000, (0, 0), over(&m[..HEADER + 8])), Err(Bad::Unreadable));
        assert_eq!(read(0, (0, 0), over(&m)), Err(Bad::Layout));
    }

    #[test]
    fn a_layout_that_is_not_one_is_refused() {
        let at = |chunk: (u64, u64)| read(0x1000, (0x7000_0000, 0x100_0000), over(&map(0, 0, &[chunk])));
        // Past user mode, past the largest chunk, wrapping, past the window.
        assert_eq!(at((0xffff_8000_0000_0000, 0x1000)), Err(Bad::Layout));
        assert_eq!(at((0x7000_0000, 5 << 30)), Err(Bad::Layout));
        assert_eq!(at((u64::MAX - 8, 0x1000)), Err(Bad::Layout));
        assert_eq!(at((0x70ff_f000, 0x2000)), Err(Bad::Layout));
        // Inside, at the window's end, and outside the window.
        assert!(at((0x70ff_f000, 0x1000)).is_ok());
        assert!(at((0x1_0000_0000, 0x1000)).is_ok());
    }
}
