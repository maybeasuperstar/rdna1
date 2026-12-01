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
//! Records follow each other in the buffer, so `t1` (indices) and `t2`
//! (per-primitive records) stay bound at the start of their regions: a
//! record's draw starts at its first index (`StartIndexLocation`) or its
//! first primitive's first vertex (`StartVertexLocation`, which
//! `SV_VertexID` includes).
//!
//! The pass is HLSL compiled by the system's compiler, like the argument
//! clamp ([`crate::indirect`]).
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
/// Bytes per compute command: three root UAV addresses, a dispatch, and
/// padding to keep addresses 8-byte aligned.
pub(crate) const COMPUTE_STRIDE: u32 = 40;
/// Bytes per draw command: a root SRV address and an indexed draw (padded)
/// or an unindexed one.
pub(crate) const fn draw_stride(expanded: bool) -> u32 {
    if expanded { 24 } else { 32 }
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=16, b0), SRV(t0), SRV(t1), UAV(u0), UAV(u1)"
cbuffer Plan : register(b0) {
    uint records; uint stride; uint counted; uint capacity;
    uint vertex_bytes; uint primitives; uint prim_bytes; uint expanded;
    uint2 vertices; uint2 indices; uint2 prims; uint draws; uint noted;
};
// The title's records (clamped: x groups, then 1, 1) and their count.
ByteAddressBuffer args : register(t0);
ByteAddressBuffer count : register(t1);
RWByteAddressBuffer commands : register(u0);
// The list's budget words (if `noted`): at 20 (word 5) the most groups one
// dispatch asked for, at 24 (word 6) the groups past `capacity`, not drawn.
RWByteAddressBuffer notes : register(u1);
uint2 at(uint2 base, uint offset) {
    uint lo = base.x + offset;
    return uint2(lo, base.y + (lo < base.x ? 1u : 0u));
}
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void main() {
    uint n = counted != 0 ? min(count.Load(0), records) : records;
    // Groups of the records so far: where the next record's output starts.
    uint used = 0;
    uint asked = 0;
    uint dropped = 0;
    for (uint i = 0; i < records; i++) {
        uint g = i < n ? args.Load(i * stride) : 0u;
        asked += g;
        if (g > capacity - used) {
            dropped += g;
            g = 0;
        }
        uint c = i * 40;
        commands.Store2(c, at(vertices, used * vertex_bytes));
        commands.Store2(c + 8, at(indices, used * primitives * 12));
        commands.Store2(c + 16, at(prims, used * prim_bytes));
        commands.Store3(c + 24, uint3(g, 1, 1));
        uint first = used * primitives * 3;
        uint d = draws + i * (expanded != 0 ? 24 : 32);
        commands.Store2(d, at(vertices, used * vertex_bytes));
        // Count, one instance, first index or vertex, then a base vertex
        // and first instance of 0 (indexed) or a first instance of 0.
        commands.Store4(d + 8, uint4(primitives * 3 * g, 1, first, 0));
        if (expanded == 0) {
            commands.Store(d + 24, 0);
        }
        used += g;
    }
    if (noted != 0) {
        uint was;
        notes.InterlockedMax(20, asked, was);
        notes.InterlockedAdd(24, dropped, was);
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
/// parameters of `u0`-`u2`; `vertices`: of `t0`).
pub(crate) struct Signatures {
    pub(crate) compute: ID3D12CommandSignature,
    pub(crate) draw: ID3D12CommandSignature,
}

pub(crate) fn signatures(
    device: &ID3D12Device,
    (compute_root, draw_root): (&ID3D12RootSignature, &ID3D12RootSignature),
    outputs: [u32; 3],
    vertices: u32,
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
    let draw = [
        D3D12_INDIRECT_ARGUMENT_DESC {
            Type: D3D12_INDIRECT_ARGUMENT_TYPE_SHADER_RESOURCE_VIEW,
            Anonymous: D3D12_INDIRECT_ARGUMENT_DESC_0 {
                ShaderResourceView: D3D12_INDIRECT_ARGUMENT_DESC_0_3 {
                    RootParameterIndex: vertices,
                },
            },
        },
        plain(if expanded {
            D3D12_INDIRECT_ARGUMENT_TYPE_DRAW
        } else {
            D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED
        }),
    ];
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

/// Where an indirect mesh dispatch's output goes in its buffer, and how
/// many groups fit: vertex records at 0, indices at `indices`, per-primitive
/// records at `prims`; `bytes` in all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Regions {
    pub(crate) capacity: u32,
    pub(crate) indices: u64,
    pub(crate) prims: u64,
    pub(crate) index_bytes: u64,
    pub(crate) bytes: u64,
}

pub(crate) fn regions(layout: &victory_shader::emit::MeshLayout) -> Regions {
    regions_in(layout, bytes())
}

/// [`regions`] in `bytes` of output.
fn regions_in(layout: &victory_shader::emit::MeshLayout, bytes: u64) -> Regions {
    let per_group: u64 = layout.bytes(1).iter().sum();
    // Alignment adds at most 2 * 255 bytes, the end 16.
    let room = bytes.saturating_sub(1024);
    let capacity = (room / per_group.max(1)).clamp(1, u64::from(u32::MAX)) as u32;
    let [v, i, p] = layout.bytes(capacity);
    let aligned = |n: u64| n.next_multiple_of(256);
    Regions {
        capacity,
        indices: aligned(v),
        prims: aligned(v) + aligned(i),
        index_bytes: i,
        // At least a little past `u2`'s start (see `draw`).
        bytes: aligned(v) + aligned(i) + p.max(16),
    }
}

/// The pass's root constants (see `SOURCE`'s `Plan`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    (records, stride, counted): (u32, u32, bool),
    layout: &victory_shader::emit::MeshLayout,
    regions: &Regions,
    expanded: bool,
    data: u64,
    draws: u32,
) -> [u32; 16] {
    let split = |a: u64| [a as u32, (a >> 32) as u32];
    let [v, _, p] = layout.bytes(1);
    let [vl, vh] = split(data);
    let [il, ih] = split(data + regions.indices);
    let [pl, ph] = split(data + regions.prims);
    [
        records,
        stride,
        u32::from(counted),
        regions.capacity,
        v as u32,
        layout.max_primitives,
        p as u32,
        u32::from(expanded),
        vl,
        vh,
        il,
        ih,
        pl,
        ph,
        draws,
        0,
    ]
}

/// Records the pass: `records` title records `stride` bytes apart at
/// `args` (and their count at `count`, if the title gives one), both in
/// NON_PIXEL_SHADER_RESOURCE; the commands go to `commands`, in
/// UNORDERED_ACCESS. With `notes` (the list's budget words, writable): the
/// most groups the dispatch asked for goes to its word 5 (a maximum), and
/// the groups past the output buffer, not drawn, to word 6 (a sum).
/// Replaces the list's compute root signature and pipeline.
pub(crate) fn record(
    list: &ID3D12GraphicsCommandList,
    c: &Convert,
    plan: &[u32; 16],
    args: u64,
    count: Option<u64>,
    commands: u64,
    notes: Option<u64>,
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
/// argument pass (`SOURCE`), with `u0` the dispatch's index region.
#[cfg(feature = "diagnostics")]
const LIVE_SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=16, b0), SRV(t0), SRV(t1), UAV(u0), UAV(u1)"
cbuffer Plan : register(b0) {
    uint records; uint stride; uint counted; uint capacity;
    uint vertex_bytes; uint primitives; uint prim_bytes; uint expanded;
    uint2 vertices; uint2 indices; uint2 prims; uint draws; uint noted;
};
ByteAddressBuffer args : register(t0);
ByteAddressBuffer count : register(t1);
// Three indices a primitive slot, `primitives` slots a group, the groups of
// the records one after the other (as the argument pass placed them).
RWByteAddressBuffer slots : register(u0);
// The list's budget words: at 28 (word 7) the live primitives, at 32
// (word 8) the slots drawn.
RWByteAddressBuffer notes : register(u1);
groupshared uint live_sum;
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint t : SV_GroupIndex) {
    uint n = counted != 0 ? min(count.Load(0), records) : records;
    // The groups the argument pass gave output to (the others run empty).
    uint used = 0;
    for (uint i = 0; i < n; i++) {
        uint g = args.Load(i * stride);
        if (g <= capacity - used) {
            used += g;
        }
    }
    if (t == 0) {
        live_sum = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    uint all = used * primitives;
    uint mine = 0;
    for (uint j = t; j < all; j += 64) {
        uint3 v = slots.Load3(j * 12);
        if ((v.x | v.y | v.z) != 0) {
            mine++;
        }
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
/// [`record`] was): `slots` the GPU address of its index region, in
/// UNORDERED_ACCESS, with the program's writes done (a UAV barrier before);
/// `notes` the list's budget words. Replaces the list's compute root
/// signature and pipeline.
#[cfg(feature = "diagnostics")]
pub(crate) fn record_live(
    list: &ID3D12GraphicsCommandList,
    c: &Convert,
    plan: &[u32; 16],
    args: u64,
    count: Option<u64>,
    slots: u64,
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
        list.SetComputeRootUnorderedAccessView(3, slots);
        list.SetComputeRootUnorderedAccessView(4, notes);
        list.Dispatch(1, 1, 1);
    }
}

#[cfg(test)]
mod tests;
