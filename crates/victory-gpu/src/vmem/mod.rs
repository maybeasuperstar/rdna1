//! Módulo B: one copy of the title's memory (`DESIGN-MODULO-B-VMEM.md`).
//!
//! Today the card never reads the title's memory: it reads copies (windows
//! of 4 MiB and copies of buffers) that the CPU keeps up to date. Módulo B
//! puts the title's memory in sections made per chunk and opens the chunks
//! the card reads as heaps, with the buffers placed in them.
//!
//! B0 (this): counting only, with the scoreboard (`VICTORY_PLACAR=1`): how
//! the windows lie over the title's memory (pool views, private memory,
//! other), whether what is read of each is one run of one chunk of 4, 16 or
//! 64 MiB, how many chunks the windows alive would open, how often the
//! title maps anew under a window, which private reservations it makes and
//! which of its buffers cross a chunk's edge, and the command allocators of
//! B1 (`crate::list::allocators`). Nothing behaves otherwise.

mod layout;
mod stats;

pub use stats::title_virtual_reserved;
pub(crate) use stats::{freed, line, remapped};

/// A window outside buffers and what was asked of it
/// (`crate::shadow::window_asks`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Asked {
    /// The title memory the window copies.
    pub(crate) start: u64,
    pub(crate) len: u64,
    /// The lowest address asked for, and the highest end (`u64::MAX`, 0:
    /// none yet).
    pub(crate) low: u64,
    pub(crate) high: u64,
    /// Whether an ask had no length (a root view: read to the window's end).
    pub(crate) no_length: bool,
    /// Whether the window is in place already (`crate::port`,
    /// `crate::inplace`): not a copy.
    pub(crate) placed: bool,
    /// Whether it was asked for within the last second (and two frames).
    pub(crate) recent: bool,
}
