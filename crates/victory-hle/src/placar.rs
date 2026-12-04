//! The scoreboard's lines from this side (`VICTORY_PLACAR=1`, see
//! `victory_gpu`'s `placar`): the title's thread priorities and processor
//! masks as asked ([`crate::modules::kernel`]) and, every ten seconds, the
//! title's physical pages by 16 MiB chunk of their sections. Counting only.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the scoreboard is on (read once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PLACAR").is_some_and(|v| v != "0"))
}

/// Whether this is one of the first `most` events counted by `seen`.
pub(crate) fn first(seen: &AtomicU64, most: u64) -> bool {
    seen.fetch_add(1, Relaxed) < most
}

/// Starts the thread of the periodic lines, once, when the scoreboard is on.
pub(crate) fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if !on() {
        return;
    }
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("victory-placar".into()).spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(10));
                #[cfg(windows)]
                crate::modules::xmem::placar_line();
            }
        });
    });
}
