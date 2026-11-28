//! `VICTORY_NAN_SCRUB=1` (off by default): the colours a pixel shader writes
//! and the floats an image store writes become 0 where they are NaN or an
//! infinity.
//!
//! Not what the console does. One NaN that reaches the title's bloom, blur or
//! temporal upscaler spreads into black blocks that stay in its history
//! (black patches on faces and hands); an infinity through bloom or the
//! exposure turns a spot white or orange. Without the ray-tracing structures
//! the title's lighting reads values it never wrote, which is where such
//! numbers come from.
//!
//! After trustno1-coder/VIctory-NVIDIA PR #82 (from rorodev6's
//! victory-nvidia-megafork). Part of the translation: the shader cache keys on
//! the switch, only when it is on (`victory-gpu`'s `shader_cache.rs`).

use super::{Lower, V, pred};

#[cfg(test)]
thread_local! {
    /// For a test's thread alone: [`nan_scrub`].
    pub(crate) static NAN_SCRUB_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the switch is on (`VICTORY_NAN_SCRUB=1`).
pub fn nan_scrub() -> bool {
    #[cfg(test)]
    if let Some(on) = NAN_SCRUB_HERE.get() {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_NAN_SCRUB").is_ok_and(|v| v.trim() == "1"))
}

impl Lower<'_> {
    /// With the switch on, `f` or 0 where it is NaN or an infinity; else `f`.
    pub(super) fn scrub_nan(&mut self, f: V) -> V {
        if !nan_scrub() {
            return f;
        }
        // |f| >= inf, unordered: true for NaN too. (DXIL `FAbs` is unary 6.)
        let c = self.cur;
        let a = self.unary(6, f);
        let inf = self.s.m.f32(0x7f80_0000);
        let bad = self.s.m.cmp(c, pred::UGE, a, inf);
        let zero = self.s.m.f32(0);
        self.s.m.select(c, bad, zero, f)
    }
}
