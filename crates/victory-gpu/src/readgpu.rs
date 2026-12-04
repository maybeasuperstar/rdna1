//! The card's side of the read detector (`DESIGN-DETECTOR-LEITURA.md` §3): per view
//! heap, a buffer of `READS_COUNT` dwords the shaders flag (root UAV
//! `victory_shader::emit::SLOT_READS`), a read-back buffer, and the commands that
//! copy the flags out and zero them.
//!
//! **The flags buffer stays in `UNORDERED_ACCESS`.** Every list of the heap's draws
//! writes it with no barrier of ours, and the list that takes the request moves it
//! out and back (`UAV -> COPY_SOURCE -> COPY_DEST -> UAV`) before any draw that uses
//! it. No list assumes another state, so the order lists were recorded in, or whether
//! they share an `ExecuteCommandLists`, changes nothing: the one transition waits
//! for the writes of every earlier list of the queue, and the writes of the later
//! ones start after the zeroing. (The design's first draft had it return to `COMMON`
//! after every submission; whether a list that follows a promoted one in the same
//! submission may start from `COMMON` is what the debug layer's test below decides,
//! and the permanent state needs no answer.)
//!
//! Lists are recorded on many threads but run in submission order on one queue; the
//! request is taken by exactly one of them ([`crate::vram::reads::Tracker::due`]).

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::transition;

/// The buffers of one view heap.
pub(crate) struct ReadsGpu {
    /// `READS_COUNT` dwords, always `UNORDERED_ACCESS`.
    pub(crate) bitmap: ID3D12Resource,
    /// The title's slots' dwords, in the state a read-back buffer must have.
    pub(crate) readback: ID3D12Resource,
    /// Zeros to copy into the flags.
    zeros: ID3D12Resource,
    /// Bytes copied each way: the title's slots.
    bytes: u64,
    /// The flags' GPU address.
    gpu: u64,
}

fn buffer(
    device: &ID3D12Device,
    kind: D3D12_HEAP_TYPE,
    size: u64,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a buffer.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.ok()?;
    made
}

impl ReadsGpu {
    /// The buffers for a heap of `count` title slots, on `device`; `None` if the card
    /// has no memory for them (the shaders then flag a sink buffer, `sink`).
    pub(crate) fn new(device: &ID3D12Device, count: u32) -> Option<ReadsGpu> {
        let bytes = u64::from(count.min(victory_shader::emit::READS_COUNT - 1)) * 4;
        let flags_bytes = u64::from(victory_shader::emit::READS_COUNT) * 4;
        let bitmap = buffer(
            device,
            D3D12_HEAP_TYPE_DEFAULT,
            flags_bytes,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        )?;
        let readback = buffer(device, D3D12_HEAP_TYPE_READBACK, bytes, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_FLAG_NONE)?;
        let zeros = buffer(device, D3D12_HEAP_TYPE_UPLOAD, bytes, D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_FLAG_NONE)?;
        let mut data = std::ptr::null_mut();
        // SAFETY: the whole buffer is mapped, zeroed, unmapped.
        unsafe {
            zeros.Map(0, None, Some(&mut data)).ok()?;
            std::ptr::write_bytes(data.cast::<u8>(), 0, bytes as usize);
            zeros.Unmap(0, None);
        }
        crate::vram::ledger::add(crate::vram::ledger::Class::Scratch, flags_bytes);
        crate::host::name(&bitmap, || "read flags by view heap slot".to_owned());
        crate::host::name(&readback, || "read flags, read back".to_owned());
        // SAFETY: a live buffer.
        let gpu = unsafe { bitmap.GetGPUVirtualAddress() };
        Some(ReadsGpu { bitmap, readback, zeros, bytes, gpu })
    }

    /// Where the shaders flag.
    pub(crate) fn gpu(&self) -> u64 {
        self.gpu
    }

    /// Makes `list` hold the buffers until it is reset (the heap may go before the card
    /// has run it).
    pub(crate) fn hold(&self, list: &crate::host::HostList) {
        list.keep(&self.bitmap);
        list.keep(&self.readback);
        list.keep(&self.zeros);
    }

    /// Records the request: the flags to the read-back buffer and then zeroed, with
    /// the buffer back in `UNORDERED_ACCESS` for the draws that follow. Before any
    /// draw of the list that flags this heap.
    pub(crate) fn record_request(&self, list: &ID3D12GraphicsCommandList) {
        let (uav, from, to) = (
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        // SAFETY: an open list; the buffers live as long as `self`, which the list
        // holds until it is reset.
        unsafe {
            list.ResourceBarrier(&[transition(&self.bitmap, uav, from)]);
            list.CopyBufferRegion(&self.readback, 0, &self.bitmap, 0, self.bytes);
            list.ResourceBarrier(&[transition(&self.bitmap, from, to)]);
            list.CopyBufferRegion(&self.bitmap, 0, &self.zeros, 0, self.bytes);
            list.ResourceBarrier(&[transition(&self.bitmap, to, uav)]);
        }
    }

    /// Calls `f` with the dwords the request copied (the card has run the list).
    pub(crate) fn with_copy<T>(&self, f: impl FnOnce(&[u32]) -> T) -> Option<T> {
        let mut data = std::ptr::null_mut();
        // SAFETY: a read-back buffer of ours that the list wrote; mapped for the
        // call and unmapped after it; the slice covers `bytes` of it.
        unsafe {
            self.readback.Map(0, None, Some(&mut data)).ok()?;
            let out = (!data.is_null()).then(|| f(std::slice::from_raw_parts(data.cast::<u32>(), (self.bytes / 4) as usize)));
            self.readback.Unmap(0, Some(&D3D12_RANGE::default()));
            out
        }
    }
}

/// A buffer of the same size no heap owns, for a shader that is bound where no view
/// heap is set: the flags it stores go nowhere that matters, and its root
/// descriptor is never left unset (an unset one is a page fault).
pub(crate) fn sink() -> Option<u64> {
    static SINK: std::sync::OnceLock<Option<(ID3D12Resource, u64)>> = std::sync::OnceLock::new();
    SINK.get_or_init(|| {
        let device = &crate::host::host()?.device;
        let bytes = u64::from(victory_shader::emit::READS_COUNT) * 4;
        let b = buffer(device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)?;
        crate::vram::ledger::add(crate::vram::ledger::Class::Scratch, bytes);
        crate::host::name(&b, || "read flags sink (no view heap set)".to_owned());
        // SAFETY: a live buffer.
        let gpu = unsafe { b.GetGPUVirtualAddress() };
        Some((b, gpu))
    })
    .as_ref()
    .map(|s| s.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    use windows::core::Interface;

    const SLOTS: u32 = 1000;

    /// Runs `list` to the end on `queue` and waits for it.
    fn run(device: &ID3D12Device, queue: &ID3D12CommandQueue, lists: &[ID3D12GraphicsCommandList]) {
        // SAFETY: plain submission of closed lists of our own, waited for.
        unsafe {
            for l in lists {
                l.Close().unwrap();
            }
            let submit: Vec<Option<ID3D12CommandList>> = lists.iter().map(|l| l.cast().ok()).collect();
            queue.ExecuteCommandLists(&submit);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let event: HANDLE = CreateEventW(None, false, false, None).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, event).unwrap();
            WaitForSingleObject(event, INFINITE);
        }
    }

    /// The protocol of the flags buffer, under the debug layer when it is installed: the
    /// buffer is `UNORDERED_ACCESS` at the start of every list; a list that writes it, then
    /// takes the request (copy out, zero, back to `UNORDERED_ACCESS`) and a list after it in the
    /// same submission that takes another request read back what was written and then nothing;
    /// the layer reports no error. (A card without a D3D12 device skips it.)
    #[test]
    #[ignore = "turns the debug layer on for the whole process: run it alone (cargo test -p victory-gpu --lib readgpu -- --ignored)"]
    fn the_flags_are_copied_out_zeroed_and_back_in_unordered_access_with_no_layer_error() {
        // SAFETY: plain object creation on a device of our own, used by this thread only.
        unsafe {
            let mut debug: Option<ID3D12Debug> = None;
            let layer = D3D12GetDebugInterface(&mut debug).is_ok() && debug.is_some();
            if let Some(d) = &debug {
                d.EnableDebugLayer();
            }
            let mut device: Option<ID3D12Device> = None;
            if D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).is_err() {
                eprintln!("no D3D12 device; skipped");
                return;
            }
            let device = device.unwrap();
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            // (An allocator per list: one allocator records one open list at a time.)
            let allocators = std::cell::RefCell::new(Vec::<ID3D12CommandAllocator>::new());
            let new_list = || -> ID3D12GraphicsCommandList {
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                let list = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                allocators.borrow_mut().push(allocator);
                list
            };
            let gpu = ReadsGpu::new(&device, SLOTS).expect("the buffers");
            // A raw view of the flags to write them with, as a clear.
            let mut views = [None, None];
            for (i, shader_visible) in [false, true].into_iter().enumerate() {
                let heap: ID3D12DescriptorHeap = device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: 1,
                        Flags: if shader_visible { D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE } else { D3D12_DESCRIPTOR_HEAP_FLAG_NONE },
                        NodeMask: 0,
                    })
                    .unwrap();
                views[i] = Some(heap);
            }
            let [cpu_heap, gpu_heap] = [views[0].take().unwrap(), views[1].take().unwrap()];
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: victory_shader::emit::READS_COUNT,
                        StructureByteStride: 0,
                        CounterOffsetInBytes: 0,
                        Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                    },
                },
            };
            device.CreateUnorderedAccessView(&gpu.bitmap, None, Some(&desc), cpu_heap.GetCPUDescriptorHandleForHeapStart());
            device.CopyDescriptorsSimple(
                1,
                gpu_heap.GetCPUDescriptorHandleForHeapStart(),
                cpu_heap.GetCPUDescriptorHandleForHeapStart(),
                D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            );
            let write = |l: &ID3D12GraphicsCommandList, value: u32| {
                l.SetDescriptorHeaps(&[Some(gpu_heap.clone())]);
                l.ClearUnorderedAccessViewUint(
                    gpu_heap.GetGPUDescriptorHandleForHeapStart(),
                    cpu_heap.GetCPUDescriptorHandleForHeapStart(),
                    &gpu.bitmap,
                    &[value; 4],
                    &[],
                );
            };
            let read = || gpu.with_copy(|d| (d.len(), d.iter().all(|&w| w == d[0]), d[0])).expect("the copy");

            // One submission, two lists: the writes, the request; the writes again, the request.
            let (a, b) = (new_list(), new_list());
            write(&a, 1);
            gpu.record_request(&a);
            run(&device, &queue, &[a]);
            assert_eq!(read(), (SLOTS as usize, true, 1), "what the card flagged, as the first request found it");
            let (c, d) = (new_list(), new_list());
            gpu.record_request(&c);
            write(&d, 3);
            gpu.record_request(&d);
            run(&device, &queue, &[c, d]);
            // (The request of `c` zeroed; `d` wrote 3 and its request copied it.)
            assert_eq!(read(), (SLOTS as usize, true, 3), "a request after another in one submission");
            let e = new_list();
            gpu.record_request(&e);
            run(&device, &queue, &[e]);
            assert_eq!(read(), (SLOTS as usize, true, 0), "zeroed by the request before");
            drop(b);

            if layer {
                let queue: ID3D12InfoQueue = device.cast().expect("the layer's queue");
                let mut errors = Vec::new();
                for i in 0..queue.GetNumStoredMessages() {
                    let mut size = 0;
                    queue.GetMessage(i, None, &mut size).ok();
                    let mut raw = vec![0u8; size];
                    let message = raw.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    queue.GetMessage(i, Some(message), &mut size).unwrap();
                    if (*message).Severity.0 <= D3D12_MESSAGE_SEVERITY_ERROR.0 {
                        errors.push(std::ffi::CStr::from_ptr((*message).pDescription.cast()).to_string_lossy().into_owned());
                    }
                }
                assert!(errors.is_empty(), "the debug layer: {errors:?}");
            } else {
                eprintln!("no debug layer; the protocol was checked by the values only");
            }
        }
    }
}
