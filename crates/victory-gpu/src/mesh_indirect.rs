//! Indirect mesh dispatches of pipelines drawn without mesh shaders (issue
//! #3). Each record's group count is on the GPU, so a pass of ours turns
//! the (clamped) records into two command lists for `ExecuteIndirect`:
//!
//! * for the mesh program run as compute: per record, the addresses of its
//!   `u0`-`u2` (root UAVs) in one buffer, then its dispatch;
//! * for the draw: per record, the address of its vertex records (`t0`),
//!   then an indexed draw of its triangles (or, for programs with
//!   per-primitive outputs, an unindexed draw of three vertices per
//!   primitive).
//!
//! Each record's output is one stretch of the buffer, its vertices, then
//! its indices, then its per-primitive records (`V|I|P`), and its draw
//! command names all three (`t0`-`t2`), so every draw starts at 0, but an
//! indexed one: it reads the index buffer bound at the start of the
//! records' output ([`index_view`]) from its record's first index. Where the stretches start is a counter in the
//! buffer's header ([`HEADER`]), on the GPU: a pass starts at 0 (`reset`)
//! or where the pass before it in the same buffer ended, so passes can
//! share a buffer without knowing each other's group counts.
//!
//! The pass is HLSL compiled by the system's compiler, like the argument
//! clamp ([`crate::indirect`]).
//!
//! Atomic mode (`VICTORY_MESH_ATOMIC=1`, [`atomic_on`], §4.2.1 of the phase
//! 3 design): in a batch ([`crate::draw`]'s `MeshBatch`) a pass does not read
//! the counter and store it back, which makes the passes of a batch run one
//! after another with a UAV barrier between each; it reserves its stretch
//! with one `InterlockedAdd` on `header[0]` (zeroed once, when the batch
//! opens), so the passes of a batch may overlap on the card with no barrier
//! between them. The order the stretches are given in is then the order the
//! passes reach the add, not the title's: nothing reads it (every record
//! names its own addresses).
//!
//! shortcut: the buffer holds [`bytes`] of output; records past it run
//! empty (counted: the list's budget words, see [`record`]). The pass runs
//! in one thread, so very long record lists cost.

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

/// The output one indirect mesh dispatch may write (vertex, index and
/// per-primitive records of all its records' groups, with their regions'
/// alignment): a power of two, so the list's buffer is no bigger.
/// `VICTORY_MESH_INDIRECT_MB`, default 16, 4 to 256 (rounded up to a power
/// of two). Each list drawing indirect mesh dispatches holds a chunk this
/// big; a smaller one fits fewer groups, and the groups past it are not
/// drawn (counted in the frame line). (16 since a run measured at most 299
/// groups in one dispatch, none dropped, where 16 MiB fits about 460 of
/// the heaviest layout seen, 68 dwords a vertex; 32 held twice the memory.)
pub(crate) fn bytes() -> u64 {
    static BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| {
        let mb = std::env::var("VICTORY_MESH_INDIRECT_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(16)
            .clamp(4, 256)
            .next_power_of_two();
        tracing::info!(mb, "indirect mesh dispatches: output buffer size (VICTORY_MESH_INDIRECT_MB)");
        mb << 20
    })
}
/// `VICTORY_MESH_ATOMIC=1`: the passes of a batch reserve their output with
/// an atomic add on the header's counter and no UAV barrier stands between
/// them (the counter is zeroed once, when the batch opens). 0 (default): as
/// before, one pass after another. Read once: a switch changed in the middle
/// of a run is not a measurement (alternating batching switches in a run
/// showed black vehicles, so this one is not part of `VICTORY_AB`).
pub(crate) fn atomic_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_MESH_ATOMIC").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("indirect mesh batches reserve their output atomically, no barrier between passes (VICTORY_MESH_ATOMIC=1)");
        }
        on
    })
}

/// Whether the counter of a batch of up to `passes` passes cannot wrap its
/// 32 bits: each pass adds at most [`bytes`] (a pass's `limit` is below it),
/// and one more is read past the last. (With 64 MiB or more and 64 passes it
/// can: the batch is then not atomic.)
pub(crate) fn atomic_fits(passes: u32) -> bool {
    bytes().saturating_mul(u64::from(passes) + 1) < 1 << 32
}

/// Bytes per compute command: three root UAV addresses, a dispatch, and
/// padding to keep addresses 8-byte aligned.
pub(crate) const COMPUTE_STRIDE: u32 = 40;
/// Bytes per draw command: the root SRV addresses of `t0`-`t2`, then an
/// unindexed draw or an indexed one (padded). Indexed draws read the index
/// buffer bound once at the start of the records' output ([`index_view`]):
/// an index buffer view in the command costs the card about 0.4 us a draw
/// (`tests::bench`), root views next to nothing.
pub(crate) const fn draw_stride(expanded: bool) -> u32 {
    if expanded { 40 } else { 48 }
}

/// The index buffer the indexed draws of a buffer at `data` read (each from
/// its record's first index): the records' output after the header.
pub(crate) fn index_view(data: u64, regions: &Regions) -> D3D12_INDEX_BUFFER_VIEW {
    D3D12_INDEX_BUFFER_VIEW {
        BufferLocation: data + HEADER,
        SizeInBytes: regions.limit as u32,
        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
    }
}
/// Bytes at the start of an output buffer before its records' output: the
/// counter of the bytes passes used after it (word 0) and where the last
/// pass started (word 1).
pub(crate) const HEADER: u64 = 256;

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=16, b0), SRV(t0), SRV(t1), UAV(u0), UAV(u1), UAV(u2)"
cbuffer Plan : register(b0) {
    uint records; uint stride; uint counted; uint limit;
    uint vertex_bytes; uint primitives; uint prim_bytes; uint expanded;
    uint2 area; uint reset; uint pad0; uint pad1; uint pad2; uint draws; uint noted;
};
// The title's records (clamped: x groups, then 1, 1) and their count.
ByteAddressBuffer args : register(t0);
ByteAddressBuffer count : register(t1);
RWByteAddressBuffer commands : register(u0);
// The list's budget words (if `noted`): at 20 (word 5) the most groups one
// dispatch asked for, at 24 (word 6) the groups past `limit`, not drawn; of
// those, at 36 (word 9) the groups the batch's other passes took the room of,
// at 40 (word 10) those of a record too big for an empty buffer, at 44
// (word 11) those that fit an empty buffer but not after the pass's own
// earlier records.
RWByteAddressBuffer notes : register(u1);
// The output buffer's header: at 0 the bytes of `area` used, at 4 where
// this pass started (not written in atomic mode: passes overlap, and only
// the counter at 0 is theirs).
RWByteAddressBuffer header : register(u2);
uint2 at(uint2 base, uint offset) {
    uint lo = base.x + offset;
    return uint2(lo, base.y + (lo < base.x ? 1u : 0u));
}
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void main() {
    uint n = counted != 0 ? min(count.Load(0), records) : records;
    uint per_group = max(vertex_bytes + primitives * 12 + prim_bytes, 1u);
    // Bytes of `area` so far: where the next record's output starts, and
    // where this pass's output ends at most (`limit`, or, in atomic mode,
    // what it reserved).
    uint used;
    uint start;
    uint stop = limit;
    if ((pad0 & 1u) != 0) {
        // Atomic mode (bit 0 of pad0): the bytes the records that fit one
        // by one ask for (at most `limit`), taken from the counter at once.
        uint cap = limit / per_group;
        uint want = 0;
        for (uint j = 0; j < records; j++) {
            uint h = j < n ? args.Load(j * stride) : 0u;
            if (h <= cap) {
                want = min(want + h * per_group, limit);
            }
        }
        uint taken;
        header.InterlockedAdd(0, want, taken);
        start = taken;
        // What of it lies below `limit` (passes that came before may have
        // taken the room): never past it, never into another pass's.
        uint avail = taken < limit ? min(want, limit - taken) : 0u;
        used = min(taken, limit);
        stop = used + avail;
    } else {
        used = reset != 0 ? 0u : header.Load(0);
        start = used;
    }
    uint asked = 0;
    uint dropped = 0;
    // Of what is dropped, by cause: `induced` fitted this pass's own records
    // in a buffer of its own (`used_solo` is where its records would end
    // there), the batch's other passes took the room; `solo_single` is a
    // record that does not fit even an empty buffer (`cap_solo` groups);
    // `solo_multi` fits an empty buffer but not after this pass's own earlier
    // records (it could go to a pass of its own).
    uint used_solo = 0;
    uint cap_solo = limit / per_group;
    uint induced = 0;
    uint solo_single = 0;
    uint solo_multi = 0;
    for (uint i = 0; i < records; i++) {
        uint g = i < n ? args.Load(i * stride) : 0u;
        asked += g;
        uint left = stop > used ? stop - used : 0u;
        uint solo_left = limit > used_solo ? limit - used_solo : 0u;
        bool fits_solo = g <= solo_left / per_group;
        if (fits_solo) {
            used_solo += g * per_group;
        }
        if (g > left / per_group) {
            dropped += g;
            if (fits_solo) {
                induced += g;
            } else if (g > cap_solo) {
                solo_single += g;
            } else {
                solo_multi += g;
            }
            g = 0;
        }
        uint2 v = at(area, used);
        uint2 ix = at(area, used + g * vertex_bytes);
        uint2 pr = at(area, used + g * (vertex_bytes + primitives * 12));
        uint c = i * 40;
        commands.Store2(c, v);
        commands.Store2(c + 8, ix);
        commands.Store2(c + 16, pr);
        commands.Store3(c + 24, uint3(g, 1, 1));
        if (expanded != 0) {
            uint d = draws + i * 40;
            commands.Store2(d, v);
            commands.Store2(d + 8, ix);
            commands.Store2(d + 16, pr);
            // Vertices, one instance, first vertex and instance 0.
            commands.Store4(d + 24, uint4(primitives * 3 * g, 1, 0, 0));
        } else {
            uint d = draws + i * 48;
            commands.Store2(d, v);
            commands.Store2(d + 8, ix);
            commands.Store2(d + 16, pr);
            // Indices, one instance, the record's first index in the index
            // buffer bound at `area` (32-bit), then a base vertex and first
            // instance of 0 (and padding).
            commands.Store4(d + 24, uint4(primitives * 3 * g, 1, (used + g * vertex_bytes) / 4, 0));
            commands.Store2(d + 40, uint2(0, 0));
        }
        used += g * per_group;
    }
    if ((pad0 & 1u) == 0) {
        header.Store2(0, uint2(used, start));
    }
    if (noted != 0) {
        uint was;
        notes.InterlockedMax(20, asked, was);
        notes.InterlockedAdd(24, dropped, was);
        if (induced != 0) {
            notes.InterlockedAdd(36, induced, was);
        }
        if (solo_single != 0) {
            notes.InterlockedAdd(40, solo_single, was);
        }
        if (solo_multi != 0) {
            notes.InterlockedAdd(44, solo_multi, was);
        }
    }
}
"#;

pub(crate) struct Convert {
    pub(crate) root: ID3D12RootSignature,
    pub(crate) pso: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Convert {}
// SAFETY: as above.
unsafe impl Sync for Convert {}

/// The conversion pass on the host device, made once.
pub(crate) fn convert() -> Option<&'static Convert> {
    static CONVERT: std::sync::OnceLock<Option<Convert>> = std::sync::OnceLock::new();
    CONVERT
        .get_or_init(|| {
            let device = &crate::host::host()?.device;
            match make(device) {
                Ok(c) => Some(c),
                Err(e) => {
                    tracing::warn!(error = %e, "no mesh fallback argument pass: indirect mesh dispatches dropped");
                    None
                }
            }
        })
        .as_ref()
}

fn make(device: &ID3D12Device) -> windows::core::Result<Convert> {
    make_from(device, SOURCE, s!("mesh_indirect"))
}

/// A pass of ours compiled from `source` (root signature inside), named
/// `name` in the compiler's messages.
fn make_from(device: &ID3D12Device, source: &str, name: windows::core::PCSTR) -> windows::core::Result<Convert> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; out pointers ours.
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            name,
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        if let Some(errors) = errors {
            // SAFETY: the blob's own bytes.
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            tracing::warn!(
                "mesh fallback argument pass: {}",
                String::from_utf8_lossy(text)
            );
        }
        return Err(e);
    }
    let code = code.ok_or_else(windows::core::Error::empty)?;
    // SAFETY: the blob's own bytes; the root signature is inside the shader.
    unsafe {
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
        let pso = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytes.as_ptr().cast(),
                BytecodeLength: bytes.len(),
            },
            ..Default::default()
        })?;
        Ok(Convert { root, pso })
    }
}

/// The command signatures a fallback pipeline's indirect mesh dispatches
/// execute, under its root signature `root` (`outputs`: the root
/// parameters of `u0`-`u2`; `inputs`: of `t0`-`t2`).
pub(crate) struct Signatures {
    pub(crate) compute: ID3D12CommandSignature,
    pub(crate) draw: ID3D12CommandSignature,
}

pub(crate) fn signatures(
    device: &ID3D12Device,
    (compute_root, draw_root): (&ID3D12RootSignature, &ID3D12RootSignature),
    outputs: [u32; 3],
    inputs: [u32; 3],
    expanded: bool,
) -> windows::core::Result<Signatures> {
    let uav = |index| D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE_UNORDERED_ACCESS_VIEW,
        Anonymous: D3D12_INDIRECT_ARGUMENT_DESC_0 {
            UnorderedAccessView: D3D12_INDIRECT_ARGUMENT_DESC_0_4 {
                RootParameterIndex: index,
            },
        },
    };
    let plain = |kind| D3D12_INDIRECT_ARGUMENT_DESC {
        Type: kind,
        ..Default::default()
    };
    let compute = [
        uav(outputs[0]),
        uav(outputs[1]),
        uav(outputs[2]),
        plain(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH),
    ];
    let srv = |index| D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE_SHADER_RESOURCE_VIEW,
        Anonymous: D3D12_INDIRECT_ARGUMENT_DESC_0 {
            ShaderResourceView: D3D12_INDIRECT_ARGUMENT_DESC_0_3 {
                RootParameterIndex: index,
            },
        },
    };
    // The layout `SOURCE` writes (see `draw_stride`).
    let mut draw = vec![srv(inputs[0]), srv(inputs[1]), srv(inputs[2])];
    draw.push(plain(if expanded {
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW
    } else {
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED
    }));
    let make = |args: &[D3D12_INDIRECT_ARGUMENT_DESC], stride, root: &ID3D12RootSignature| {
        let desc = D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: stride,
            NumArgumentDescs: args.len() as u32,
            pArgumentDescs: args.as_ptr(),
            NodeMask: 0,
        };
        let mut signature: Option<ID3D12CommandSignature> = None;
        // SAFETY: the description points at live arguments.
        unsafe { device.CreateCommandSignature(&desc, root, &mut signature)? };
        signature.ok_or_else(windows::core::Error::empty)
    };
    Ok(Signatures {
        compute: make(&compute, COMPUTE_STRIDE, compute_root)?,
        draw: make(&draw, draw_stride(expanded), draw_root)?,
    })
}

/// How much output an indirect mesh dispatch may write after its buffer's
/// [`HEADER`], and how many groups that is: `limit` bytes of records'
/// stretches (`capacity` groups of `per_group` bytes), `bytes` of buffer in
/// all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Regions {
    pub(crate) capacity: u32,
    pub(crate) per_group: u64,
    pub(crate) limit: u64,
    pub(crate) bytes: u64,
}

pub(crate) fn regions(layout: &victory_shader::emit::MeshLayout) -> Regions {
    regions_in(layout, bytes())
}

/// [`regions`] in `bytes` of output.
fn regions_in(layout: &victory_shader::emit::MeshLayout, bytes: u64) -> Regions {
    let per_group: u64 = layout.bytes(1).iter().sum::<u64>().max(1);
    // The header and the end's 16 fit in what was the old regions' slack.
    let room = bytes.saturating_sub(1024);
    let capacity = (room / per_group).clamp(1, u64::from(u32::MAX)) as u32;
    let limit = (u64::from(capacity) * per_group).min(u64::from(u32::MAX));
    Regions {
        capacity,
        per_group,
        limit,
        // At least a little past the last stretch's start (a record of no
        // groups names it).
        bytes: HEADER + limit + 16,
    }
}

/// The pass's root constants (see `SOURCE`'s `Plan`): its output's records
/// go after the header of the buffer at `data`, from the start (`reset`) or
/// after the passes before it in that buffer; with `atomic` (batches only,
/// [`atomic_on`]) its stretch is taken from the counter with one atomic add,
/// the counter having been zeroed before the batch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    (records, stride, counted): (u32, u32, bool),
    layout: &victory_shader::emit::MeshLayout,
    regions: &Regions,
    expanded: bool,
    data: u64,
    draws: u32,
    reset: bool,
    atomic: bool,
) -> [u32; 16] {
    let [v, _, p] = layout.bytes(1);
    let area = data + HEADER;
    [
        records,
        stride,
        u32::from(counted),
        regions.limit as u32,
        v as u32,
        layout.max_primitives,
        p as u32,
        u32::from(expanded),
        area as u32,
        (area >> 32) as u32,
        u32::from(reset),
        // pad0, bit 0: atomic mode (`reset` is then ignored: the counter
        // was zeroed before the batch's first pass).
        u32::from(atomic),
        0,
        0,
        draws,
        0,
    ]
}

/// Records the pass: `records` title records `stride` bytes apart at
/// `args` (and their count at `count`, if the title gives one), both in
/// NON_PIXEL_SHADER_RESOURCE; the commands go to `commands`, and the
/// counter to the header at `data` (the output buffer `plan` was made
/// with), both in UNORDERED_ACCESS. With `notes` (the list's budget words,
/// writable): the most groups the dispatch asked for goes to its word 5 (a
/// maximum), and the groups past the output buffer, not drawn, to word 6
/// (a sum), told apart in words 9 (induced by the batch), 10 (a record too big
/// for an empty buffer) and 11 (too big after the pass's own earlier
/// records). Replaces the list's compute root signature and pipeline.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record(
    list: &ID3D12GraphicsCommandList,
    c: &Convert,
    plan: &[u32; 16],
    args: u64,
    count: Option<u64>,
    commands: u64,
    notes: Option<u64>,
    data: u64,
) {
    let mut plan = *plan;
    plan[15] = u32::from(notes.is_some());
    // SAFETY: an open list; our root signature and pipeline, and buffers
    // the caller's list keeps alive (without notes, `u1` is bound to the
    // commands, and not written).
    unsafe {
        list.SetComputeRootSignature(&c.root);
        list.SetPipelineState(&c.pso);
        list.SetComputeRoot32BitConstants(0, 16, plan.as_ptr().cast(), 0);
        list.SetComputeRootShaderResourceView(1, args);
        list.SetComputeRootShaderResourceView(2, count.unwrap_or(args));
        list.SetComputeRootUnorderedAccessView(3, commands);
        list.SetComputeRootUnorderedAccessView(4, notes.unwrap_or(commands));
        list.SetComputeRootUnorderedAccessView(5, data);
        list.Dispatch(1, 1, 1);
    }
}

/// `VICTORY_MESH_STAGES=1` (diagnostics, with `VICTORY_GPU_TIMING`): every
/// stage of an indirect mesh pass gets a note of its own (`meshstage ...`:
/// the clamp, the argument pass, the barriers, the binds), so the timing
/// report says where a pass's time goes; the `as compute` and `drawn` notes
/// then hold their `ExecuteIndirect` alone.
#[cfg(feature = "diagnostics")]
pub(crate) fn stages_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_MESH_STAGES").is_ok_and(|v| v.trim() == "1"))
}

/// `VICTORY_MESH_LIVE=1` (diagnostics): after each indirect mesh program
/// run as compute, a pass of ours counts the primitives it left live (any
/// index not 0) of the slots the draw runs through the vertex stage
/// (`max_primitives` a group, the culled ones as 0, 0, 0): words 7 and 8 of
/// the list's budget, summed on the frame line. It costs a dispatch and a
/// barrier a pass (noted `meshstage live` with the stages).
#[cfg(feature = "diagnostics")]
pub(crate) fn live_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_MESH_LIVE").is_ok_and(|v| v.trim() == "1"))
}

/// The counting pass of [`live_on`]: the root signature and plan of the
/// argument pass (`SOURCE`), with `u0` the output buffer's records (after
/// its header) and `u2` its header.
#[cfg(feature = "diagnostics")]
const LIVE_SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=16, b0), SRV(t0), SRV(t1), UAV(u0), UAV(u1), UAV(u2)"
cbuffer Plan : register(b0) {
    uint records; uint stride; uint counted; uint limit;
    uint vertex_bytes; uint primitives; uint prim_bytes; uint expanded;
    uint2 area; uint reset; uint pad0; uint pad1; uint pad2; uint draws; uint noted;
};
ByteAddressBuffer args : register(t0);
ByteAddressBuffer count : register(t1);
// Each record's stretch as the argument pass placed it: vertices, then
// three indices a primitive slot, `primitives` slots a group.
RWByteAddressBuffer slots : register(u0);
// The list's budget words: at 28 (word 7) the live primitives, at 32
// (word 8) the slots drawn.
RWByteAddressBuffer notes : register(u1);
// At 4: where the argument pass started this dispatch's stretches.
RWByteAddressBuffer header : register(u2);
groupshared uint live_sum;
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint t : SV_GroupIndex) {
    uint n = counted != 0 ? min(count.Load(0), records) : records;
    uint per_group = max(vertex_bytes + primitives * 12 + prim_bytes, 1u);
    uint used = header.Load(4);
    if (t == 0) {
        live_sum = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    uint all = 0;
    uint mine = 0;
    // The records the argument pass gave output to (the others run empty).
    for (uint i = 0; i < n; i++) {
        uint g = args.Load(i * stride);
        uint left = limit > used ? limit - used : 0u;
        if (g > left / per_group) {
            continue;
        }
        uint first = used + g * vertex_bytes;
        uint drawn = g * primitives;
        for (uint j = t; j < drawn; j += 64) {
            uint3 v = slots.Load3(first + j * 12);
            if ((v.x | v.y | v.z) != 0) {
                mine++;
            }
        }
        all += drawn;
        used += g * per_group;
    }
    uint was;
    InterlockedAdd(live_sum, mine, was);
    GroupMemoryBarrierWithGroupSync();
    if (t == 0) {
        notes.InterlockedAdd(28, live_sum, was);
        notes.InterlockedAdd(32, all, was);
    }
}
"#;

/// The counting pass on the host device, made once ([`live_on`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn live() -> Option<&'static Convert> {
    static LIVE: std::sync::OnceLock<Option<Convert>> = std::sync::OnceLock::new();
    LIVE.get_or_init(|| {
        let device = &crate::host::host()?.device;
        make_from(device, LIVE_SOURCE, s!("mesh_live"))
            .inspect_err(|e| tracing::warn!(error = %e, "no indirect mesh live-primitive pass (VICTORY_MESH_LIVE)"))
            .ok()
    })
    .as_ref()
}

/// Records the counting pass for a dispatch recorded with `plan` (as
/// [`record`] was): `data` the GPU address of its output buffer (header
/// and records), in UNORDERED_ACCESS, with the program's writes done (a
/// UAV barrier before); `notes` the list's budget words. Replaces the
/// list's compute root signature and pipeline.
#[cfg(feature = "diagnostics")]
pub(crate) fn record_live(
    list: &ID3D12GraphicsCommandList,
    c: &Convert,
    plan: &[u32; 16],
    args: u64,
    count: Option<u64>,
    data: u64,
    notes: u64,
) {
    // SAFETY: an open list; our root signature and pipeline, and buffers
    // the caller's list keeps alive.
    unsafe {
        list.SetComputeRootSignature(&c.root);
        list.SetPipelineState(&c.pso);
        list.SetComputeRoot32BitConstants(0, 16, plan.as_ptr().cast(), 0);
        list.SetComputeRootShaderResourceView(1, args);
        list.SetComputeRootShaderResourceView(2, count.unwrap_or(args));
        list.SetComputeRootUnorderedAccessView(3, data + HEADER);
        list.SetComputeRootUnorderedAccessView(4, notes);
        list.SetComputeRootUnorderedAccessView(5, data);
        list.Dispatch(1, 1, 1);
    }
}

#[cfg(test)]
mod tests;
