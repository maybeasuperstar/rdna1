//! Host copies that were let go of and whose resource lives on.
//!
//! A [`crate::resource::HostTexture`] is counted while it lives (`KINDS`,
//! `HOST_TEXTURES`), but the card's memory is freed only when the
//! `ID3D12Resource` it holds is destroyed, and the slots of a descriptor
//! heap hold the resource they view (`HostHeap::kept`: a slot the title has
//! not rewritten since it released the resource may still be read). Between
//! the drop of the host copy and the destruction of the resource the bytes
//! are in the card's use and in no counter: the "unaccounted" part of the
//! card's use. This module counts them: when a host copy is dropped and
//! something else still names its resource, a small object of ours is given
//! to the resource as private data; the resource releases it when it is
//! destroyed, and that is when the bytes are no longer a zombie's. (The
//! same way the pool's piece comes back: `pool::give_back_with`.)
//!
//! Leaf: atomics only, no lock, no D3D12 creation.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// What a zombie was: a texture the title fills made on its own, a piece of a
/// block of the pool (the bytes stay in the block's heap, which the ledger
/// counts whole), or a target (a render target, a depth or an unordered
/// access texture).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Committed = 0,
    Pooled = 1,
    Target = 2,
}

/// Zombies alive now: bytes and count by [`Kind`], and how many were made in
/// all.
static BYTES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static COUNT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static EVER: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// What the last look of the sweep found idle by time and not let go: held
/// by a list (count, bytes), or by something else that names the resource
/// (the slots' `kept`; count, bytes).
static IDLE_BUT_HELD: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The bytes of zombies of `kind` alive now.
pub(crate) fn bytes(kind: Kind) -> u64 {
    BYTES[kind as usize].load(Relaxed)
}

/// `(alive, made in all)` zombies of `kind`.
pub(crate) fn counts(kind: Kind) -> (u64, u64) {
    (COUNT[kind as usize].load(Relaxed), EVER[kind as usize].load(Relaxed))
}

/// Notes the sweep's last look: idle host copies held by a list, and held by
/// something else.
pub(crate) fn note_idle_but_held(lists: (u64, u64), named: (u64, u64)) {
    IDLE_BUT_HELD[0].store(lists.0, Relaxed);
    IDLE_BUT_HELD[1].store(lists.1, Relaxed);
    IDLE_BUT_HELD[2].store(named.0, Relaxed);
    IDLE_BUT_HELD[3].store(named.1, Relaxed);
}

/// `[lists count, lists bytes, named count, named bytes]` of the last look.
pub(crate) fn idle_but_held() -> [u64; 4] {
    [0, 1, 2, 3].map(|i| IDLE_BUT_HELD[i].load(Relaxed))
}

/// A host copy of `bytes` bytes that was just dropped: if something else
/// still names its `texture`, it is a zombie until that is gone. Call it with
/// the texture still alive (from the drop of the copy that holds it).
pub(crate) fn dropped(texture: &ID3D12Resource, bytes: u64, kind: Kind) {
    if bytes == 0 || crate::host::references(texture) <= 1 {
        return;
    }
    const KEY: GUID = GUID::from_u128(0x3b8d2a41_7c15_4e6f_a0d9_5e21c8f4b7a6);
    BYTES[kind as usize].fetch_add(bytes, Relaxed);
    COUNT[kind as usize].fetch_add(1, Relaxed);
    EVER[kind as usize].fetch_add(1, Relaxed);
    let made = Box::into_raw(Box::new(Zombie { methods: &METHODS.0, references: AtomicU32::new(1), bytes, kind }));
    // SAFETY: a COM object of ours with one reference, which this takes and
    // drops at the end; the texture takes its own. If it refuses, ours is the
    // only one and dropping it counts the zombie out again.
    unsafe {
        let object = IUnknown::from_raw(made.cast());
        let _ = texture.SetPrivateDataInterface(&KEY, &object);
    }
}

#[repr(C)]
struct Zombie {
    methods: &'static [*const (); 3],
    references: AtomicU32,
    bytes: u64,
    kind: Kind,
}

struct Methods([*const (); 3]);
// SAFETY: function addresses only.
unsafe impl Sync for Methods {}

static METHODS: Methods = Methods([query as *const (), add_ref as *const (), release as *const ()]);

unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    const E_NOINTERFACE: HRESULT = HRESULT(0x8000_4002_u32 as i32);
    // SAFETY: COM's arguments.
    unsafe {
        if out.is_null() {
            return HRESULT(0x8000_4003_u32 as i32);
        }
        if iid.as_ref().is_some_and(|iid| *iid == IUnknown::IID) {
            add_ref(this);
            *out = this;
            return HRESULT(0);
        }
        *out = std::ptr::null_mut();
    }
    E_NOINTERFACE
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: one of ours, alive while a reference to it is.
    unsafe { (*this.cast::<Zombie>()).references.fetch_add(1, Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // SAFETY: as above; the last reference frees the box it was made as.
    unsafe {
        let left = (*this.cast::<Zombie>()).references.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) - 1;
        if left == 0 {
            let gone = Box::from_raw(this.cast::<Zombie>());
            BYTES[gone.kind as usize].fetch_sub(gone.bytes, Relaxed);
            COUNT[gone.kind as usize].fetch_sub(1, Relaxed);
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

    fn texture(host: &crate::host::Host) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 16,
            Height: 16,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe {
            host.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
        }
        .unwrap();
        made.unwrap()
    }

    /// A dropped host copy whose resource something else still holds is a
    /// zombie, by its kind, until that is gone; one nothing else holds is
    /// none.
    #[test]
    fn a_resource_that_lives_on_is_a_zombie_until_it_is_destroyed() {
        let Some(host) = crate::host::host() else { return };
        let before = (bytes(Kind::Committed), counts(Kind::Committed));
        // Nothing else names it: no zombie.
        let alone = texture(host);
        dropped(&alone, 1000, Kind::Committed);
        assert_eq!(bytes(Kind::Committed), before.0);
        // Another reference names it (a slot's `kept`): a zombie of 4096.
        let texture = texture(host);
        let kept = texture.clone();
        dropped(&texture, 4096, Kind::Committed);
        assert_eq!(bytes(Kind::Committed), before.0 + 4096);
        assert_eq!(counts(Kind::Committed).0, (before.1).0 + 1);
        drop(texture);
        assert_eq!(bytes(Kind::Committed), before.0 + 4096, "the slot still holds it");
        drop(kept);
        assert_eq!(bytes(Kind::Committed), before.0, "destroyed: no longer a zombie");
        assert_eq!(counts(Kind::Committed).0, (before.1).0);
        assert_eq!(counts(Kind::Committed).1, (before.1).1 + 1);
    }
}
