//! What of ours lies in the PC's memory the card sees (diagnostics, Fase
//! B3-M, M4c).
//!
//! The system's count of that memory in use (DXGI, "shared") ran 2 GB above
//! what the memory lines name (run m4b: 7,557 MB in use, of it 5,351 MB of
//! host copies of title memory and some 200 MB of staging, scratch and
//! spare buffers). Here every upload, shared and read-back buffer of ours is
//! counted while it lives: a private-data object on the buffer takes its
//! bytes off again when the buffer goes. What the system counts beyond them
//! is the driver's own (command allocators, descriptor heaps) or the card's
//! memory moved out to the PC's.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// The kinds of buffer counted.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// `Host::upload_buffer`: staging, list scratch, sends.
    Upload = 0,
    /// `Host::shared_buffer`: windows, title buffer copies, fetches.
    Shared = 1,
    /// `Host::read_back_buffer`.
    ReadBack = 2,
}

pub(crate) const KINDS: usize = 3;

/// Per kind: buffers alive and their bytes.
static ALIVE: [[AtomicU64; 2]; KINDS] = [const { [const { AtomicU64::new(0) }; 2] }; KINDS];

/// Buffers alive and their bytes, per [`Kind`].
pub(crate) fn alive() -> [[u64; 2]; KINDS] {
    ALIVE.each_ref().map(|k| [k[0].load(Ordering::Relaxed), k[1].load(Ordering::Relaxed)])
}

/// The bytes a committed buffer of `width` bytes takes: whole 64 KiB pages.
fn taken(width: u64) -> u64 {
    width.max(1).next_multiple_of(64 << 10)
}

/// `buffer` was made, of `kind`: it counts until it goes.
pub(crate) fn made(buffer: &ID3D12Resource, kind: Kind) {
    const KEY: GUID = GUID::from_u128(0x6b1f_3c02_7d4e_4a91_9f38_c2e5_a017_b4d6);
    let Ok(object) = buffer.cast::<ID3D12Object>() else { return };
    // SAFETY: a live resource.
    let bytes = taken(unsafe { buffer.GetDesc() }.Width);
    let k = kind as usize;
    ALIVE[k][0].fetch_add(1, Ordering::Relaxed);
    ALIVE[k][1].fetch_add(bytes, Ordering::Relaxed);
    let notice = Box::into_raw(Box::new(Notice { methods: &NOTICE.0, references: AtomicU32::new(1), kind: k, bytes }));
    // SAFETY: a COM object of ours with one reference, which this drops (the
    // buffer takes its own); if the buffer refuses it, dropping it takes the
    // bytes off again at once.
    unsafe {
        let notice = IUnknown::from_raw(notice.cast());
        let _ = object.SetPrivateDataInterface(&KEY, &notice);
    }
}

#[repr(C)]
struct Notice {
    methods: &'static [*const (); 3],
    references: AtomicU32,
    kind: usize,
    bytes: u64,
}

struct Methods([*const (); 3]);
// SAFETY: function addresses only.
unsafe impl Sync for Methods {}
static NOTICE: Methods = Methods([query as *const (), add_ref as *const (), release as *const ()]);

unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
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
    HRESULT(0x8000_4002_u32 as i32)
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: one of ours, alive while a reference to it is.
    unsafe { (*this.cast::<Notice>()).references.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // SAFETY: as above; the last reference frees the box it was made as.
    unsafe {
        let left = (*this.cast::<Notice>()).references.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            let gone = Box::from_raw(this.cast::<Notice>());
            ALIVE[gone.kind][0].fetch_sub(1, Ordering::Relaxed);
            ALIVE[gone.kind][1].fetch_sub(gone.bytes, Ordering::Relaxed);
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::taken;

    #[test]
    fn buffers_take_whole_64_kib_pages() {
        assert_eq!(taken(0), 64 << 10);
        assert_eq!(taken(1), 64 << 10);
        assert_eq!(taken(64 << 10), 64 << 10);
        assert_eq!(taken((64 << 10) + 1), 128 << 10);
        assert_eq!(taken(4 << 20), 4 << 20);
    }
}
