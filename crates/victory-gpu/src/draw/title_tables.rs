//! R3-1 (`VICTORY_TABLES_IN_PLACE=1`, off by default): a table whose
//! constant buffers are all read by the card in place (renderer port 5,
//! `crate::port_cbv`) is read through the title's own slots, mirrored in the
//! host heap, instead of being made afresh for the list in dynamic slots.
//!
//! Why: with port 5 the card reads 83 % of the slots of such tables in
//! place already (run #134: 15,100 of 15,900 fresh tables a frame, 94,700 of
//! 113,900 slots), yet every one was copied, slot by slot, into dynamic
//! slots once per list (~163,000 `CopyDescriptorsSimple` a frame). A
//! constant buffer was the only reason those tables were made afresh: the
//! host wants 256 bytes, the console 16; through the raw twin of a slot
//! (`HostHeap::mirror` → `constant_twinned`) 16 is enough.
//!
//! What it assumes, as the tables without constant buffers already do: the
//! title does not rewrite a table's record between recording the draw and
//! the card running it (on the console the card reads the heap then).
//!
//! The slots are made by [`HostHeap::mirror`], whose quick path leaves a
//! slot made from the same record as it is: a table bound by many lists is
//! made once, not once per list.

use super::{TableGroup, readable, view_kind};
use crate::descriptor::View;
use crate::descriptor::host::HostHeap;
use crate::host::HostList;

/// Whether R3-1 is on: `VICTORY_TABLES_IN_PLACE=1` with port 5 giving
/// tables' constant buffers in place. With `VICTORY_AB=<s>,VICTORY_TABLES_IN_PLACE`
/// (`ab` or diagnostics builds) on and off while the title runs: both sides
/// in one run. (A draw either way is whole: the tables of the draws before a
/// change stay as they were made.)
pub(super) fn on() -> bool {
    if !crate::port_cbv::in_place_on() {
        return false;
    }
    #[cfg(any(feature = "diagnostics", feature = "ab"))]
    {
        static BIT: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
        if let Some(bit) = *BIT.get_or_init(|| crate::ab::bit("VICTORY_TABLES_IN_PLACE")) {
            return crate::ab::on(bit);
        }
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TABLES_IN_PLACE").is_some_and(|v| v == "1"))
}

/// Whether the `n` slots of the table at `table` hold at least one constant
/// buffer and every one of them is in title memory the card reads in place,
/// on 16 bytes: the title's slots can serve the draw.
pub(super) fn every_constant_in_place(table: u64, n: u32) -> bool {
    constants_in_place((0..n).map(|k| crate::descriptor::view(table + u64::from(k) * 32)), |address, size| {
        crate::shadow::find(address, u64::from(size))
            .filter(|s| s.in_place())
            .map(|s| s.gpu(address))
    })
}

/// [`every_constant_in_place`] over the views of a table; `place`: the
/// card's address of a constant buffer read in place, `None` if it is not.
fn constants_in_place(views: impl IntoIterator<Item = Option<View>>, place: impl Fn(u64, u32) -> Option<u64>) -> bool {
    let mut any = false;
    for view in views {
        if let Some(View::Constant(address, size)) = view {
            match place(address, size) {
                Some(gpu) if crate::port_cbv::raw_ok(gpu) => any = true,
                _ => return false,
            }
        }
    }
    any
}

/// The draw reads the table at `table` (title slots `title..title + n`)
/// where it is: each slot the shader names, picks by index (`selected`), or
/// that holds a constant buffer, made from the title's record if it changed
/// (with the raw twin of a constant buffer), and what it shows made ready
/// for the draw, as the direct path does for tables without constant
/// buffers. A small table (≤ 64) is made whole: a shader may index past the
/// entries it names, as the fresh tables were.
pub(super) fn from_title(list: &HostList, group: &TableGroup, selected: &[u32], host: &HostHeap, table: u64, title: u32, n: u32) {
    for k in 0..n {
        let handle = table + u64::from(k) * 32;
        let used = group.entry(k);
        let picked = selected.binary_search(&k).is_ok();
        let constant = matches!(crate::descriptor::view(handle), Some(View::Constant(..)));
        if !(n <= 64 || used.is_some() || picked || constant) {
            // Left to the heap's own passes, as a big table's unnamed
            // slots on the direct path.
            continue;
        }
        let index = title + k;
        let Some(view) = host.mirror(index, handle, true) else {
            // Nothing there (made null by `mirror`): still the draw's.
            host.slot_tabled(index);
            continue;
        };
        let kind = used.map(|u| u.kind).or_else(|| if picked { view_kind(&view) } else { None });
        if let Some(kind) = kind {
            readable(list, kind, &view);
        }
        // Up to date by this draw: not the texture pass's to make (a
        // texture it reads), and the heap's sync leaves it to the draws.
        if crate::descriptor::host::is_texture_view(&view) {
            host.texture_slot_tabled(index, kind.is_some());
        } else {
            host.slot_tabled(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::constants_in_place;
    use crate::descriptor::View;

    /// Title memory in place at `0x1000_0000..`, on the card at `0x9000_0000`
    /// plus the same offset; anything else is not in place.
    fn place(address: u64, _size: u32) -> Option<u64> {
        (0x1000_0000..0x2000_0000).contains(&address).then(|| address - 0x1000_0000 + 0x9000_0000)
    }

    #[test]
    fn a_table_is_the_titles_only_if_every_constant_buffer_is_in_place_on_16_bytes() {
        let cbv = |a| Some(View::Constant(a, 256));
        // Two constant buffers in place, a null slot between them.
        assert!(constants_in_place([cbv(0x1000_0100), None, cbv(0x1000_0410)], place));
        // One not in place: made afresh (its bytes copied).
        assert!(!constants_in_place([cbv(0x1000_0100), cbv(0x3000_0000)], place));
        // In place but on 8 bytes: no raw view begins there.
        assert!(!constants_in_place([cbv(0x1000_0108)], place));
        // No constant buffer at all: not a table this is about.
        assert!(!constants_in_place([None, None], place));
        assert!(!constants_in_place(std::iter::empty(), place));
    }
}
