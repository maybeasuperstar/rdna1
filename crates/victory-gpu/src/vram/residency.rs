//! Which of this process's memory the system pages out first, and the gate
//! `Evict()` must pass.
//!
//! The system chooses what to demote when the card is over its budget
//! (`PagingFence`: ~227k `MakeResident` and ~155k mappings in the boat, run
//! #100's WPR). Without a hint it picks blindly; with priorities it takes
//! cold textures before frame buffers before render targets.
//! `SetResidencyPriority` is safe for any resource at any time: it unmaps no
//! address.
//!
//! `ID3D12Device::Evict` is not. D3D12 does not track residency per slot of
//! a descriptor heap, and `VICTORY_RELAY=2` keeps up to 48 lists in the air:
//! a resource evicted while a list still names it is a page fault
//! (`0x887A0006`). [`may_evict`] is the whole gate; nothing evicts without it
//! (and nothing evicts yet: the priorities do the work).

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESIDENCY_PRIORITY, D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_LOW,
    D3D12_RESIDENCY_PRIORITY_NORMAL, ID3D12Device1, ID3D12Pageable,
};
use windows::core::Interface;

/// How much the system should avoid paging a resource out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Priority {
    /// Textures nothing has used lately (nothing tracks which yet: the
    /// system's own default, normal, serves until something does).
    #[cfg_attr(not(test), allow(dead_code))]
    Cold,
    /// Frame buffers, scratch, textures in use.
    Normal,
    /// Render targets and depth textures: a frame cannot run without them.
    High,
}

impl Priority {
    pub(crate) fn value(self) -> D3D12_RESIDENCY_PRIORITY {
        match self {
            Self::Cold => D3D12_RESIDENCY_PRIORITY_LOW,
            Self::Normal => D3D12_RESIDENCY_PRIORITY_NORMAL,
            Self::High => D3D12_RESIDENCY_PRIORITY_HIGH,
        }
    }
}

/// Whether priorities are set (`VICTORY_VRAM_PRIORITY=0`: not).
fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_VRAM_PRIORITY").is_none_or(|v| v != "0"))
}

/// Sets the residency priority of `object` (a resource or a heap). Nothing
/// happens without `ID3D12Device1` or with the switch off.
pub(crate) fn set(object: &impl Interface, priority: Priority) {
    if !on() {
        return;
    }
    static DEVICE: std::sync::OnceLock<Option<ID3D12Device1>> = std::sync::OnceLock::new();
    let Some(device) = DEVICE
        .get_or_init(|| crate::host::host().and_then(|h| h.device.cast::<ID3D12Device1>().ok()))
        .as_ref()
    else {
        return;
    };
    let Ok(pageable) = object.cast::<ID3D12Pageable>() else {
        return;
    };
    let pageable = Some(pageable);
    let value = priority.value();
    // SAFETY: one live object and one priority, both ours for the call.
    let set = unsafe { device.SetResidencyPriority(1, &raw const pageable, &raw const value) };
    if let Err(e) = set {
        // (Said once: a driver that refuses refuses every time.)
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::warn!(error = %e, "residency priorities are refused; the system pages blindly"));
    }
}

/// The three steps before a resource may be evicted: no host list's
/// `kept` or descriptor slot holds it any more (`holders`: the `Arc` count
/// of the host copy, which a list, a slot and a table each hold one of),
/// nothing else of ours names it (`references`: the COM count), and every
/// submission begun when it was let go of has finished (`sub <= finished`,
/// [`crate::host::submissions`]'s numbers).
///
/// On the way back it needs `EnqueueMakeResident` and a wait on the queue
/// before a list or a slot names it again; this gate says nothing of that.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn may_evict(holders: usize, references: u32, sub: u64, finished: u64) -> bool {
    holders == 1 && references == 1 && sub <= finished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priorities_order_cold_below_normal_below_high() {
        // (The API's type is signed; the values are unsigned.)
        let v = |p: Priority| p.value().0 as u32;
        assert!(v(Priority::Cold) < v(Priority::Normal));
        assert!(v(Priority::Normal) < v(Priority::High));
        // The API's values (the design says 0xA000_0000 for high; the
        // constant is 0xA001_0000).
        assert_eq!(v(Priority::High), 0xA001_0000);
        assert_eq!(v(Priority::Normal), 0x7800_0000);
        assert_eq!(v(Priority::Cold), 0x5000_0000);
    }

    #[test]
    fn nothing_is_evicted_while_anything_still_names_it() {
        // Only the host copy holds it, one reference, its fence has retired.
        assert!(may_evict(1, 1, 10, 10));
        // A list's `kept` or a slot holds it too.
        assert!(!may_evict(2, 1, 10, 10));
        // Something else of ours holds a reference.
        assert!(!may_evict(1, 2, 10, 10));
        // A submission that may use it is still running.
        assert!(!may_evict(1, 1, 11, 10));
    }
}
