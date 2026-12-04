//! List-private scratch buffers made without waiting for residency
//! (`VICTORY_SCRATCH_LOCAL=1`; off by default, and a switch of `VICTORY_AB`).
//!
//! [`Host::uav_buffer`] makes every buffer not resident, makes it resident
//! and waits on a queue of its own until the system has mapped it
//! ([`super::mapped`]): a slot of our descriptor heaps may show new memory
//! to lists already sent. The buffers made here are never in a descriptor
//! heap: a list's mesh fallback chunks ([`crate::mesh_scratch`]), its
//! clamped indirect arguments and its budget words in the card's memory.
//! Only lists recorded after the buffer is made name it (root views,
//! indirect arguments, an index buffer view), and the system maps new
//! memory before the lists sent after it run. In the boat (run #100's WPR)
//! the queue waited 12.9 ms a frame on the system's paging fence, the log
//! counting 227k waits for residency and 155k for mappings, at about 130
//! new mesh chunks a second.
//!
//! They are also made without being zeroed (`D3D12_HEAP_FLAG_CREATE_NOT_ZEROED`;
//! the system fills new memory with zeros on its paging queue, 16 MiB a
//! mesh chunk): nothing reads them before it writes them. The mesh programs
//! cull every primitive they declare before they export any, the conversion
//! pass writes every command and the header it reads, the clamp writes the
//! records it hands on, and the budget words are written before each
//! recording's first clamp. A chunk reused across draws already holds
//! whatever the previous draw left.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

use super::{Host, MADE};

/// Buffers made by [`Host::uav_buffer_local`] the local way, and their bytes.
pub(crate) static LOCAL: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether list-private scratch buffers skip the residency waits.
pub(crate) fn on() -> bool {
    #[cfg(any(feature = "diagnostics", feature = "ab"))]
    if let Some(on) = crate::ab::pick("VICTORY_SCRATCH_LOCAL") {
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_SCRATCH_LOCAL").is_some_and(|v| v == "1");
        if on {
            tracing::info!(
                "list-private scratch buffers are made without residency waits and not zeroed (VICTORY_SCRATCH_LOCAL=1)"
            );
        }
        on
    })
}

impl Host {
    /// A device-local buffer of a list's own, as [`Host::uav_buffer`] makes
    /// one, made without residency waits and not zeroed when [`on`].
    #[track_caller]
    pub(crate) fn uav_buffer_local(&self, size: u64) -> Option<ID3D12Resource> {
        if !on() {
            return self.uav_buffer(size);
        }
        MADE[4].fetch_add(1, Ordering::Relaxed);
        MADE[5].fetch_add(size, Ordering::Relaxed);
        let made = self
            .committed_uav(size, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED)
            .or_else(|_| self.committed_uav(size, D3D12_HEAP_FLAG_NONE));
        match made {
            Ok(buffer) => {
                LOCAL[0].fetch_add(1, Ordering::Relaxed);
                LOCAL[1].fetch_add(size, Ordering::Relaxed);
                #[cfg(feature = "diagnostics")]
                crate::book::made(&buffer, || "a list's unordered access buffer".into());
                Some(buffer)
            }
            Err(e) => {
                tracing::warn!(error = %e, size, "no list-private unordered-access buffer");
                None
            }
        }
    }

    pub(crate) fn committed_uav(&self, size: u64, flags: D3D12_HEAP_FLAGS) -> windows::core::Result<ID3D12Resource> {
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a device-local buffer.
        unsafe {
            self.device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                },
                flags,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size.max(1),
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut buffer,
            )?;
        }
        buffer.ok_or_else(windows::core::Error::empty)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_buffers_are_made_not_zeroed_and_counted() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU here
        };
        let before = super::LOCAL[0].load(std::sync::atomic::Ordering::Relaxed);
        let buffer = host.committed_uav(1 << 20, windows::Win32::Graphics::Direct3D12::D3D12_HEAP_FLAG_CREATE_NOT_ZEROED);
        assert!(buffer.is_ok(), "{buffer:?}");
        // Off unless asked: the usual path, not counted here.
        if std::env::var_os("VICTORY_SCRATCH_LOCAL").is_none() && std::env::var_os("VICTORY_AB").is_none() {
            assert!(!super::on());
            assert!(host.uav_buffer_local(4096).is_some());
            assert_eq!(super::LOCAL[0].load(std::sync::atomic::Ordering::Relaxed), before);
        }
    }
}
