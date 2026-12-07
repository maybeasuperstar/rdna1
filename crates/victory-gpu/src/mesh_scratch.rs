//! Device-local scratch chunks for mesh-as-compute fallback draws.
//!
//! Each `HostList` holds a [`MeshScratch`] with two [`ScratchPool`]s
//! (`Data` for vertex/index/primitive outputs and `Commands` for indirect
//! dispatch/draw records). Chunks are reused across draws in a list via
//! [`MeshScratch::recycle`], returned to [`FREE_CHUNKS`] on list reset up to
//! `VICTORY_MESH_FREE_MB`, and retired via [`crate::host::retire`] when past
//! the cap or when a list drops.
//!
//! With the frame ring on (`crate::vram::frame_ring`, on by default) a
//! chunk is first cut from the ring that serves its pool ([`ScratchPool::ring`]):
//! no buffer is made, no residency waited for. Its region goes back to the ring
//! when the list's last submission has finished ([`MeshScratch::reset`]) and
//! the ring buffer goes back to COMMON when the list closes
//! ([`MeshScratch::ring_to_common`]); a ring that is full or too small for
//! the chunk leaves it to the old path below.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::{host, name, retire};
use crate::vram::data_slots;
use crate::vram::frame_ring::{self, Leases};

/// Default-heap memory a list's mesh fallback draws write and read: per
/// [`ScratchPool`], chunks handed out in order, each draw getting a region
/// of its own ([`MeshScratch::alloc`]).
#[derive(Default)]
pub(crate) struct MeshScratch {
    pools: [Pool; 2],
}

impl Drop for MeshScratch {
    /// A list dropped with chunks: retired, not released at once (its last
    /// submission may still be running).
    fn drop(&mut self) {
        for pool in &mut self.pools {
            for (buffer, size) in pool.release() {
                RetiredMeshChunk::retire(buffer, size);
            }
        }
    }
}

impl MeshScratch {
    /// Allocates a region of at least `len` bytes from `pool`.
    pub(crate) fn alloc(&mut self, len: u64, pool: ScratchPool) -> Option<ScratchRegion> {
        self.pools[pool as usize].region(len, pool.floor(), |size, slots| {
            // A shared buffer of the data slots (`VICTORY_DATA_SLOTS`): no region
            // is held, the whole buffer is the chunk, and the list puts it back
            // in COMMON when it closes.
            if pool == ScratchPool::Data
                && let Some(buffer) = data_slots::take(slots, size)
            {
                return Some(Made { buffer, base: 0, lease: None, size: data_slots::slot_bytes(), shared: true });
            }
            // A region of the ring that serves the pool, if it has one. (Not
            // the data ring while the data slots work: what no slot serves
            // goes to a buffer of its own below, and the ring is never made.)
            if (pool != ScratchPool::Data || data_slots::ring_serves_overflow())
                && let Some(slab) = frame_ring::alloc(pool.ring(), size)
            {
                return Some(Made { buffer: slab.buffer, base: slab.offset, lease: Some(slab.lease), size, shared: false });
            }
            // A free chunk of that size (chunk sizes are powers of two from
            // the pools' floors up), else a new one.
            {
                let mut free = FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(i) = free.iter().position(|&(_, s)| s == size) {
                    MESH_FREE_BYTES.fetch_sub(size, Ordering::Relaxed);
                    return Some(Made::own(free.swap_remove(i).0, size));
                }
            }
            let buffer = host()?.uav_buffer_local(size)?;
            MESH_CHUNKS_MADE.fetch_add(1, Ordering::Relaxed);
            let total = MESH_CHUNK_BYTES.fetch_add(size, Ordering::Relaxed) + size;
            // (Credited to the ledger as long as it lives, even free or
            // retiring: `RetiredMeshChunk`'s drop debits it.)
            crate::vram::ledger::add(crate::vram::ledger::Class::Scratch, size);
            tracing::debug!(size, total_mib = total >> 20, "mesh fallback chunk made");
            name(&buffer, || format!("mesh fallback {pool:?} {size:#x}"));
            Some(Made::own(buffer, size))
        })
    }

    /// The ring buffers this list moved out of COMMON, for the barriers that
    /// return them there before the list closes (a ring buffer is one
    /// resource, and the next list expects to find it in COMMON). They rest
    /// in UNORDERED_ACCESS between draws. Each is named once.
    pub(crate) fn ring_to_common(&mut self) -> Vec<ID3D12Resource> {
        let mut out = Vec::new();
        for pool in &mut self.pools {
            if std::mem::take(&mut pool.ring_touched)
                && let Some(ring) = pool.ring_buffer.clone()
            {
                out.push(ring);
            }
            // A shared buffer of the data slots the list used: one resource
            // for every list, so it goes back as the ring does (and a draw
            // recorded after the close, if any, finds it in COMMON again).
            for chunk in &mut pool.chunks {
                // (A slot is a whole buffer at 0: the list moved it out of COMMON
                // at its first use, `touched`, and it rests in UNORDERED_ACCESS.)
                debug_assert!(!chunk.shared || (chunk.base == 0 && chunk.size == data_slots::slot_bytes()));
                if chunk.shared && std::mem::take(&mut chunk.touched) {
                    out.push(chunk.buffer.clone());
                }
            }
        }
        out
    }

    /// Reuses already-transitioned chunks for subsequent draws on the same list.
    pub(crate) fn recycle(&mut self) {
        self.pools.iter_mut().for_each(Pool::recycle);
    }

    /// Returns all chunks to [`FREE_CHUNKS`] up to `VICTORY_MESH_FREE_MB`, and
    /// retires excess chunks past the cap. Call only after the list's last
    /// submission has finished (chunks have decayed to COMMON).
    pub(crate) fn reset(&mut self) {
        // The regions of the ring are free: nothing of the list's runs.
        for pool in &mut self.pools {
            pool.leases.release_done();
        }
        let mut excess = Vec::new();
        {
            let mut free = FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner());
            for pool in &mut self.pools {
                for (buffer, size) in pool.release() {
                    let held: u64 = free.iter().map(|(_, s)| s).sum();
                    if held + size <= free_chunks_max() {
                        free.push((buffer, size));
                        MESH_FREE_BYTES.fetch_add(size, Ordering::Relaxed);
                    } else {
                        excess.push((buffer, size));
                    }
                }
            }
        }
        // Chunks past `free_chunks_max()` are released once active submissions
        // finish (outside `FREE_CHUNKS`).
        for (buffer, size) in excess {
            RetiredMeshChunk::retire(buffer, size);
        }
    }
}

/// Which memory a mesh fallback draw asks for: what the mesh program writes,
/// or the commands an indirect draw executes. Kept apart because a draw
/// moves the chunks it uses between states, and an indirect draw reads its
/// commands (indirect arguments) while it writes its data (UAV).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ScratchPool {
    Data = 0,
    Commands = 1,
}

impl ScratchPool {
    /// The ring that serves the pool.
    fn ring(self) -> frame_ring::Class {
        match self {
            Self::Data => frame_ring::Class::Data,
            Self::Commands => frame_ring::Class::Commands,
        }
    }

    /// The pool's smallest chunk; bigger regions get a chunk of their own
    /// (a power of two, kept for later draws). A list's draws reuse one
    /// chunk ([`MeshScratch::recycle`]), so each list holds about a chunk per
    /// pool: with 16 MiB for both, dozens of lists in flight held gigabytes,
    /// the commands' chunk nearly empty (an indirect draw's commands are 72
    /// bytes a record).
    fn floor(self) -> u64 {
        match self {
            Self::Data => data_chunk(),
            Self::Commands => COMMANDS_CHUNK,
        }
    }
}

/// [`ScratchPool::Commands`]' smallest chunk.
const COMMANDS_CHUNK: u64 = 256 << 10;

/// [`ScratchPool::Data`]'s smallest chunk (`VICTORY_MESH_DATA_CHUNK_MB`,
/// default 4, 1 to 64, rounded up to a power of two). An indirect draw's
/// data takes about [`crate::mesh_indirect::bytes`] whatever this is.
fn data_chunk() -> u64 {
    static CHUNK: OnceLock<u64> = OnceLock::new();
    *CHUNK.get_or_init(|| {
        std::env::var("VICTORY_MESH_DATA_CHUNK_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(4)
            .clamp(1, 64)
            .next_power_of_two()
            << 20
    })
}

/// A chunk a pool takes: made for it or taken from the free ones (`base` 0,
/// no lease), or cut from a ring.
struct Made {
    buffer: ID3D12Resource,
    /// Byte offset of the chunk in `buffer` (a ring's buffer holds many).
    base: u64,
    lease: Option<frame_ring::RingLease>,
    /// The chunk's bytes: what was asked for, or a shared buffer's.
    size: u64,
    /// The buffer is one of the data slots every list shares.
    shared: bool,
}

impl Made {
    fn own(buffer: ID3D12Resource, size: u64) -> Self {
        Self { buffer, base: 0, lease: None, size, shared: false }
    }
}

/// A chunk of a pool: its buffer, its size, the bytes used since the reset,
/// whether it was used as a UAV since the reset, where it starts in the
/// buffer and whether the buffer is a ring's, or a data slot's (shared by
/// lists: the list moves it out of COMMON at its first use and back when it
/// closes).
struct Chunk {
    buffer: ID3D12Resource,
    size: u64,
    used: u64,
    touched: bool,
    base: u64,
    ring: bool,
    shared: bool,
}

/// Chunks and the chunk being filled. The chunks cut from a ring share its
/// buffer, so that buffer's first use since the reset is the pool's
/// (`ring_touched`), not the chunk's.
#[derive(Default)]
struct Pool {
    chunks: Vec<Chunk>,
    current: usize,
    /// The ring's regions the chunks hold.
    leases: Leases,
    /// The list used the ring's buffer since the reset, and which.
    ring_touched: bool,
    ring_buffer: Option<ID3D12Resource>,
    /// The data slots the list's chunks are (a bit each): a list takes each
    /// at most once ([`data_slots::take`]).
    slots: u8,
}

/// Mesh fallback chunks no list holds, in COMMON, by size. A list takes
/// its chunks from here and gives them back when it is reset, so the
/// title's many lists share a few chunks instead of each keeping its own
/// (dozens of lists × 64 MiB ran an 8 GB GPU out of memory).
static FREE_CHUNKS: Mutex<Vec<(ID3D12Resource, u64)>> = Mutex::new(Vec::new());

/// What [`FREE_CHUNKS`] keeps at most (`VICTORY_MESH_FREE_MB`, default
/// 128 MiB to spare VRAM on 6–8 GB cards); chunks past it are released
/// as [`RetiredMeshChunk`]s.
fn free_chunks_max() -> u64 {
    static MAX: OnceLock<u64> = OnceLock::new();
    *MAX.get_or_init(|| {
        std::env::var("VICTORY_MESH_FREE_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(128)
            << 20
    })
}

/// Retires idle chunks held in [`FREE_CHUNKS`] when VRAM or shared memory is
/// tight, freeing up to `VICTORY_MESH_FREE_MB` through [`RetiredMeshChunk`].
pub(crate) fn trim_free() {
    trim_free_to(0);
}

/// [`trim_free`] keeping `keep` bytes of free chunks (the biggest ones go
/// first): a floor, so that lists drawing indirect mesh find chunks to take
/// while the card's budget is full, where none left every list making its
/// own (35,780 chunks made in a run against 5,905).
pub(crate) fn trim_free_to(keep: u64) {
    let drained: Vec<(ID3D12Resource, u64)> = {
        let mut free = FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner());
        if free.is_empty() {
            return;
        }
        if keep == 0 {
            std::mem::take(&mut *free)
        } else {
            // Biggest last, so that popping them takes those first.
            free.sort_by_key(|&(_, size)| size);
            let mut held: u64 = free.iter().map(|(_, s)| s).sum();
            let mut out = Vec::new();
            while held > keep
                && let Some((buffer, size)) = free.pop()
            {
                held -= size;
                out.push((buffer, size));
            }
            out
        }
    };
    let freed_bytes: u64 = drained.iter().map(|(_, s)| *s).sum();
    MESH_FREE_BYTES.fetch_sub(freed_bytes, Ordering::Relaxed);
    for (buffer, size) in drained {
        RetiredMeshChunk::retire(buffer, size);
    }
}

/// Card budget full without shared-memory pressure: the free chunks past
/// half of `VICTORY_MESH_FREE_MB` go back, the rest stay ([`trim_free_to`]).
pub(crate) fn trim_free_floor() {
    trim_free_to(free_chunks_max() / 2);
}

/// A mesh fallback chunk let go of: [`retire`]d, so that it is released
/// only once every submission running when it was let go of has finished.
/// It counts as retiring until then.
struct RetiredMeshChunk(#[allow(dead_code)] ID3D12Resource, u64);

impl RetiredMeshChunk {
    fn retire(buffer: ID3D12Resource, size: u64) {
        MESH_RETIRING_BYTES.fetch_add(size, Ordering::Relaxed);
        retire(Self(buffer, size));
    }
}

impl Drop for RetiredMeshChunk {
    fn drop(&mut self) {
        MESH_RETIRING_BYTES.fetch_sub(self.1, Ordering::Relaxed);
        MESH_CHUNK_BYTES.fetch_sub(self.1, Ordering::Relaxed);
        crate::vram::ledger::sub(crate::vram::ledger::Class::Scratch, self.1);
    }
}

/// Bytes of mesh fallback chunks alive (held, free or waiting).
static MESH_CHUNK_BYTES: AtomicU64 = AtomicU64::new(0);
/// Of them, bytes in [`FREE_CHUNKS`] and [`RetiredMeshChunk`]s; and how many
/// chunks were made so far. Kept apart so that telemetry reads them without
/// taking either lock.
static MESH_FREE_BYTES: AtomicU64 = AtomicU64::new(0);
static MESH_RETIRING_BYTES: AtomicU64 = AtomicU64::new(0);
static MESH_CHUNKS_MADE: AtomicU64 = AtomicU64::new(0);

/// Bytes of mesh fallback device-local chunks: all alive, held by lists,
/// free ([`FREE_CHUNKS`]) and waiting to be released ([`RetiredMeshChunk`]); and
/// the chunks made so far.
pub(crate) struct MeshChunkBytes {
    pub(crate) total: u64,
    pub(crate) live: u64,
    pub(crate) free: u64,
    pub(crate) retiring: u64,
    pub(crate) made: u64,
}

pub(crate) fn chunk_bytes() -> MeshChunkBytes {
    let total = MESH_CHUNK_BYTES.load(Ordering::Relaxed);
    let free = MESH_FREE_BYTES.load(Ordering::Relaxed);
    let retiring = MESH_RETIRING_BYTES.load(Ordering::Relaxed);
    MeshChunkBytes {
        total,
        // The counters are read one by one, so a chunk moving meanwhile may
        // be counted twice.
        live: total.saturating_sub(free + retiring),
        free,
        retiring,
        made: MESH_CHUNKS_MADE.load(Ordering::Relaxed),
    }
}

/// A region of a list's mesh fallback memory.
pub(crate) struct ScratchRegion {
    pub(crate) buffer: ID3D12Resource,
    /// Byte offset of the region in `buffer`.
    pub(crate) offset: u64,
    /// The list uses `buffer` for the first time since its reset: it is in
    /// COMMON (new, or decayed after the list last ran) and must move to
    /// UNORDERED_ACCESS first. Otherwise it is in UNORDERED_ACCESS.
    pub(crate) first: bool,
}

impl Pool {
    /// A region of at least `len` bytes; `make` makes a chunk of a size,
    /// `floor` at least.
    fn region(
        &mut self,
        len: u64,
        floor: u64,
        make: impl FnOnce(u64, &mut u8) -> Option<Made>,
    ) -> Option<ScratchRegion> {
        let len = len.max(16).next_multiple_of(256);
        // The chunk being filled, else the next one big enough (chunks past
        // the current one are unused since the reset), else a new one.
        let mut at = self.current;
        while at < self.chunks.len() {
            let chunk = &self.chunks[at];
            if chunk.used + len <= chunk.size {
                break;
            }
            at += 1;
        }
        if at == self.chunks.len() {
            let size = floor.max(len.next_power_of_two());
            let made = make(size, &mut self.slots)?;
            let ring = made.lease.is_some();
            if let Some(lease) = made.lease {
                self.leases.push(lease);
                self.ring_buffer = Some(made.buffer.clone());
            }
            self.chunks.push(Chunk {
                buffer: made.buffer,
                size: made.size,
                used: 0,
                touched: false,
                base: made.base,
                ring,
                shared: made.shared,
            });
        }
        self.current = at;
        let chunk = &mut self.chunks[at];
        // A ring's buffer is one resource for all its chunks: it is out of
        // COMMON for the whole list after its first use. A shared data slot
        // is a buffer of its own in the list (a list takes each once), so
        // its first use is the chunk's.
        let first = if chunk.ring { !self.ring_touched } else { !chunk.touched };
        let region = ScratchRegion { buffer: chunk.buffer.clone(), offset: chunk.base + chunk.used, first };
        chunk.used += len;
        chunk.touched = true;
        self.ring_touched |= chunk.ring;
        Some(region)
    }

    #[cfg(test)]
    fn reset(&mut self) {
        for chunk in &mut self.chunks {
            (chunk.used, chunk.touched) = (0, false);
        }
        self.ring_touched = false;
        self.slots = 0;
        self.current = 0;
    }

    /// Hands every chunk made for the pool back (after the list's last
    /// submission finished: they have decayed to COMMON), for any list to
    /// take ([`FREE_CHUNKS`]). The ring's chunks hold nothing of their own:
    /// their regions go back with [`Leases::release_done`], or when the
    /// pool is dropped.
    fn release(&mut self) -> impl Iterator<Item = (ID3D12Resource, u64)> + '_ {
        self.current = 0;
        self.ring_buffer = None;
        self.ring_touched = false;
        self.slots = 0;
        // (A ring's chunk holds a lease, a data slot's buffer belongs to
        // every list: neither is let go with the list.)
        self.chunks.drain(..).filter(|chunk| !chunk.ring && !chunk.shared).map(|chunk| (chunk.buffer, chunk.size))
    }

    /// Every region free again within the list: the draw that used them
    /// moved their chunks back to UNORDERED_ACCESS, a transition that
    /// waits for its reads, so later draws may write the same bytes.
    /// Chunks keep their state (`touched`).
    fn recycle(&mut self) {
        for chunk in &mut self.chunks {
            chunk.used = 0;
        }
        self.current = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        COMMANDS_CHUNK, MESH_CHUNK_BYTES, MESH_RETIRING_BYTES, Pool, RetiredMeshChunk,
        ScratchPool, ScratchRegion,
    };
    use std::sync::atomic::Ordering::SeqCst;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::core::Interface;

    /// A small buffer standing for a chunk (the pool only keeps it).
    fn buffer(device: &ID3D12Device) -> ID3D12Resource {
        let mut r: Option<ID3D12Resource> = None;
        // SAFETY: a plain buffer creation.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_DEFAULT,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: 256,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut r,
                )
                .unwrap();
        }
        r.unwrap()
    }

    #[test]
    fn draws_get_their_own_regions_and_chunks_come_back_after_a_reset() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain device creation with a valid out pointer.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("no D3D12 device; skipped");
            return;
        }
        let device = device.unwrap();
        const FLOOR: u64 = 4 << 20;
        let mut made = Vec::new();
        let mut pool = Pool::default();
        let mut region = |pool: &mut Pool, len| {
            pool.region(len, FLOOR, |size, _| {
                made.push(size);
                Some(super::Made::own(buffer(&device), size))
            })
            .unwrap()
        };
        let same = |a: &ScratchRegion, b: &ScratchRegion| a.buffer.as_raw() == b.buffer.as_raw();
        let a = region(&mut pool, 1000);
        let b = region(&mut pool, 300);
        assert_eq!((a.offset, a.first), (0, true));
        // 256-byte aligned after the first; the chunk is already a UAV.
        assert_eq!((b.offset, b.first), (1024, false));
        assert!(same(&a, &b));
        // Bigger than a chunk: one of its own, a power of two.
        let big = region(&mut pool, 100 << 20);
        assert_eq!((big.offset, big.first), (0, true));
        assert!(!same(&a, &big));
        let after = region(&mut pool, 10);
        assert_eq!((after.offset, after.first), (100 << 20, false));
        // After a reset the first chunk serves again, from COMMON.
        pool.reset();
        let again = region(&mut pool, 10);
        assert_eq!((again.offset, again.first), (0, true));
        assert!(same(&a, &again));
        assert_eq!(made, [FLOOR, 128 << 20]);
    }

    #[test]
    fn retired_chunk_tracks_retiring_until_dropped() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain device creation with a valid out pointer.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("no D3D12 device; skipped");
            return;
        }
        let device = device.unwrap();
        const SIZE: u64 = 1 << 20;
        let counts = || (MESH_CHUNK_BYTES.load(SeqCst), MESH_RETIRING_BYTES.load(SeqCst));
        let before = counts();
        MESH_CHUNK_BYTES.fetch_add(SIZE, SeqCst);
        MESH_RETIRING_BYTES.fetch_add(SIZE, SeqCst);
        let chunk = RetiredMeshChunk(buffer(&device), SIZE);
        assert_eq!(counts(), (before.0 + SIZE, before.1 + SIZE));
        drop(chunk);
        assert_eq!(counts(), before);
    }

    #[test]
    fn commands_get_small_chunks_and_data_keeps_its_floor() {
        assert_eq!(ScratchPool::Commands.floor(), 256 << 10);
        if std::env::var_os("VICTORY_MESH_DATA_CHUNK_MB").is_none() {
            assert_eq!(ScratchPool::Data.floor(), 4 << 20);
        }
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain device creation with a valid out pointer.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("no D3D12 device; skipped");
            return;
        }
        let device = device.unwrap();
        let mut made = Vec::new();
        let mut pool = Pool::default();
        let mut region = |pool: &mut Pool, len| {
            pool.region(len, COMMANDS_CHUNK, |size, _| {
                made.push(size);
                Some(super::Made::own(buffer(&device), size))
            })
            .unwrap()
        };
        // A few records' commands fit the floor; more get a power of two.
        let a = region(&mut pool, 72 * 100);
        assert_eq!((a.offset, a.first), (0, true));
        pool.recycle();
        let b = region(&mut pool, 300 << 10);
        assert_eq!((b.offset, b.first), (0, true));
        pool.recycle();
        // After a recycle the small chunk serves small commands again.
        let c = region(&mut pool, 72 * 100);
        assert_eq!((c.offset, c.first), (0, false));
        assert_eq!(made, [256 << 10, 512 << 10]);
    }


    #[test]
    fn shared_slot_chunks_are_not_let_go_with_the_list_and_go_back_to_common_once() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain device creation with a valid out pointer.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("no D3D12 device; skipped");
            return;
        }
        let device = device.unwrap();
        let mut scratch = super::MeshScratch::default();
        let slot = buffer(&device);
        let own = buffer(&device);
        // A first chunk from a shared slot (16 MiB, whatever was asked for).
        let a = scratch.pools[0]
            .region(1000, 4 << 20, |size, mask| {
                *mask |= 1;
                assert_eq!(size, 4 << 20);
                Some(super::Made { buffer: slot.clone(), base: 0, lease: None, size: 16 << 20, shared: true })
            })
            .unwrap();
        assert!(a.first);
        // 16 MiB fit after recycling: the same chunk serves the big request.
        scratch.recycle();
        let b = scratch.pools[0].region(16 << 20, 4 << 20, |_, _| panic!("the slot fits it")).unwrap();
        assert_eq!((b.offset, b.first), (0, false));
        // A chunk of its own beside it.
        let c = scratch.pools[0]
            .region(20 << 20, 4 << 20, |size, _| Some(super::Made::own(own.clone(), size)))
            .unwrap();
        assert!(c.first);
        // At the close the shared buffer goes back to COMMON, once; the
        // chunk of its own is not the ring's to return.
        let back = scratch.ring_to_common();
        assert_eq!(back.len(), 1);
        assert!(back[0].as_raw() == slot.as_raw());
        assert!(scratch.ring_to_common().is_empty());
        // The reset lets go of the own chunk only, and forgets the slots.
        let left: Vec<_> = scratch.pools[0].release().collect();
        assert_eq!(left.len(), 1);
        assert_eq!(scratch.pools[0].slots, 0);
    }

    #[test]
    fn trim_free_to_keeps_a_floor_of_the_smallest_chunks() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain device creation with a valid out pointer.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("no D3D12 device; skipped");
            return;
        }
        let device = device.unwrap();
        super::trim_free();
        const MIB: u64 = 1 << 20;
        let free_before = super::MESH_FREE_BYTES.load(SeqCst);
        {
            let mut free = super::FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner());
            for size in [8 * MIB, MIB, 4 * MIB, 2 * MIB] {
                free.push((buffer(&device), size));
                super::MESH_FREE_BYTES.fetch_add(size, SeqCst);
                MESH_CHUNK_BYTES.fetch_add(size, SeqCst);
            }
        }
        // 15 MiB held; keeping 4 MiB drops the 8, then the 4 (3 left: 1 + 2).
        super::trim_free_to(4 * MIB);
        let mut left: Vec<u64> =
            super::FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|c| c.1).collect();
        left.sort_unstable();
        assert_eq!(left, [MIB, 2 * MIB]);
        assert_eq!(super::MESH_FREE_BYTES.load(SeqCst), free_before + 3 * MIB);
        // A floor above what is held changes nothing.
        super::trim_free_to(64 * MIB);
        assert_eq!(super::FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner()).len(), 2);
        super::trim_free();
        assert!(super::FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
    }
    #[test]
    fn trim_free_retires_all_idle_chunks_and_clears_free_bytes() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain device creation with a valid out pointer.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("no D3D12 device; skipped");
            return;
        }
        let device = device.unwrap();
        super::trim_free();
        const SIZE: u64 = 1 << 20;
        let retiring_before = MESH_RETIRING_BYTES.load(SeqCst);
        let total_before = MESH_CHUNK_BYTES.load(SeqCst);
        {
            let mut free = super::FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner());
            free.push((buffer(&device), SIZE));
            super::MESH_FREE_BYTES.fetch_add(SIZE, SeqCst);
            MESH_CHUNK_BYTES.fetch_add(SIZE, SeqCst);
        }
        assert_eq!(super::MESH_FREE_BYTES.load(SeqCst), SIZE);
        super::trim_free();
        assert_eq!(super::MESH_FREE_BYTES.load(SeqCst), 0);
        assert!(super::FREE_CHUNKS.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
        assert_eq!(MESH_RETIRING_BYTES.load(SeqCst), retiring_before + SIZE);
        assert_eq!(MESH_CHUNK_BYTES.load(SeqCst), total_before + SIZE);
    }
}
