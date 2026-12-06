//! Packed record layout for mesh shader outputs run as compute (`u0`/`u2`).
//!
//! Each signature element takes `el.cols` consecutive dwords (`1..=4`) in
//! signature order instead of a fixed 4-dword slot, reducing scratch bytes per
//! group while keeping 4-byte alignment for `rawBufferLoad`/`rawBufferStore`.

use super::container::SigElement;

/// Total dwords per record for `elements`.
pub(crate) fn packed_dwords(elements: &[SigElement]) -> u32 {
    elements.iter().map(|e| u32::from(e.cols)).sum()
}

/// Dword offset of `elements[id]` within a packed record.
pub(crate) fn elem_dword_offset(elements: &[SigElement], id: usize) -> u32 {
    elements[..id].iter().map(|e| u32::from(e.cols)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(col: u8, cols: u8) -> SigElement {
        SigElement {
            name: "TEXCOORD".into(),
            index: 0,
            kind: 0,
            comp: 9,
            interp: 2,
            row: Some(0),
            col,
            cols,
            usage: 0,
            half: false,
        }
    }

    #[test]
    fn packed_offsets_follow_cols() {
        let els = [el(0, 4), el(0, 2), el(2, 1), el(0, 3)];
        assert_eq!(packed_dwords(&els), 10);
        assert_eq!(elem_dword_offset(&els, 0), 0);
        assert_eq!(elem_dword_offset(&els, 1), 4);
        assert_eq!(elem_dword_offset(&els, 2), 6);
        assert_eq!(elem_dword_offset(&els, 3), 7);
    }

    #[test]
    fn packed_empty_is_zero() {
        assert_eq!(packed_dwords(&[]), 0);
    }
}
