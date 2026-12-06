//! What the draw signature costs on the card: a frame of fallback passes
//! as `indirect_mesh_fallback` records them (convert, barrier, the program
//! as compute, barrier, the draw, barrier back), drawn through three draw
//! signatures of the same geometry:
//!
//! * `V1`: `t0` and an indexed draw a command (32 bytes), `t1`, `t2` and the
//!   index buffer bound once a pass (as before the convert's v2);
//! * `V2Ibv`: `t0`-`t2`, an index buffer view and an indexed draw a command
//!   (64 bytes), nothing bound by the pass (the first v2, measured 2026-12-02
//!   at about 0.4 us a draw more than the others);
//! * `V2`: `t0`-`t2` and an indexed draw from the record's first index a
//!   command (48 bytes, [`signatures`]), the index buffer bound once at the
//!   records' output ([`index_view`]).
//!
//! One by one (as the game records them) and in batches of `K` passes
//! (their converts, one barrier, their executions, one barrier, their
//! draws, one barrier). Ignored by default; run it with
//! `cargo test -p victory-gpu --release --lib mesh_indirect::tests::bench -- --ignored --nocapture --test-threads=1`.

use std::time::Instant;

use super::*;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;

const CS: &str = r#"
#define RS "UAV(u0), UAV(u1), UAV(u2)"
RWByteAddressBuffer o0 : register(u0);
RWByteAddressBuffer o1 : register(u1);
RWByteAddressBuffer o2 : register(u2);
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 g : SV_GroupID, uint t : SV_GroupIndex) {
    uint v = (g.x * 64 + t) * 32;
    [unroll] for (uint k = 0; k < 8; k++) o0.Store(v + k * 4, asuint(float(t + k) * 0.01));
    if (t < 32) {
        uint i = (g.x * 32 + t) * 12;
        uint b = g.x * 64;
        o1.Store3(i, uint3(b + t * 2, b + t * 2 + 1, b + ((t * 2 + 2) & 63)));
    }
}
"#;

const VS: &str = r#"
#define RS "SRV(t0), SRV(t1), SRV(t2)"
ByteAddressBuffer verts : register(t0);
ByteAddressBuffer indices : register(t1);
ByteAddressBuffer prims : register(t2);
[RootSignature(RS)]
float4 main(uint i : SV_VertexID) : SV_Position {
    float x = asfloat(verts.Load(i * 32));
    return float4(x - 0.5, float(i & 63) * 0.01 - 0.5, 0.5, 1);
}
"#;

const PS: &str = "float4 main() : SV_Target { return float4(1, 0.5, 0.25, 1); }";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Signature {
    V1,
    V2Ibv,
    V2,
}

const PASSES: usize = 2570;
/// Each pass's own output buffer (no pass shares one).
const SLOT: u64 = 256 << 10;
const MAX_K: usize = 32;
/// Groups a pass (one record each), about the game's average.
const GROUPS: u32 = 7;
/// Bytes of a pass's draw command, whatever the signature.
const DRAW_SLOT: u64 = 64;

fn signature(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    srvs: u32,
    index_view: bool,
    stride: u32,
) -> ID3D12CommandSignature {
    let srv = |index| D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE_SHADER_RESOURCE_VIEW,
        Anonymous: D3D12_INDIRECT_ARGUMENT_DESC_0 {
            ShaderResourceView: D3D12_INDIRECT_ARGUMENT_DESC_0_3 {
                RootParameterIndex: index,
            },
        },
    };
    let plain = |kind| D3D12_INDIRECT_ARGUMENT_DESC {
        Type: kind,
        ..Default::default()
    };
    let mut args: Vec<_> = (0..srvs).map(srv).collect();
    if index_view {
        args.push(plain(D3D12_INDIRECT_ARGUMENT_TYPE_INDEX_BUFFER_VIEW));
    }
    args.push(plain(D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED));
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: stride,
        NumArgumentDescs: args.len() as u32,
        pArgumentDescs: args.as_ptr(),
        NodeMask: 0,
    };
    let mut s: Option<ID3D12CommandSignature> = None;
    // SAFETY: the description points at live arguments.
    unsafe { device.CreateCommandSignature(&desc, root, &mut s).unwrap() };
    s.unwrap()
}

#[test]
#[ignore = "benchmark; see the module notes"]
fn bench_draw_signatures() {
    let Some(device) = device() else {
        eprintln!("no D3D12 device; skipped");
        return;
    };
    let layout = layout(0);
    let regions = regions_in(&layout, SLOT);
    assert!(regions.bytes <= SLOT && u64::from(regions.capacity) >= u64::from(GROUPS));
    let draws = u64::from(COMPUTE_STRIDE).next_multiple_of(256);
    let command_slot = (draws + DRAW_SLOT).next_multiple_of(512);
    let [vb, ib, _] = layout.bytes(GROUPS);
    let count = GROUPS * layout.max_primitives * 3;
    let convert = make(&device).unwrap();
    let cs = compile(CS, s!("cs_5_1"));
    let vs = compile(VS, s!("vs_5_1"));
    let ps = compile(PS, s!("ps_5_1"));
    // SAFETY: D3D12 calls on live objects; each frame's fence wait ends the
    // GPU's use of what it recorded before anything is reused or dropped.
    unsafe {
        let croot: ID3D12RootSignature = device.CreateRootSignature(0, &cs).unwrap();
        let groot: ID3D12RootSignature = device.CreateRootSignature(0, &vs).unwrap();
        let cpso: ID3D12PipelineState = device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&croot),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: cs.as_ptr().cast(),
                    BytecodeLength: cs.len(),
                },
                ..Default::default()
            })
            .unwrap();
        let mut gdesc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&groot),
            VS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: vs.as_ptr().cast(),
                BytecodeLength: vs.len(),
            },
            PS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: ps.as_ptr().cast(),
                BytecodeLength: ps.len(),
            },
            SampleMask: u32::MAX,
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        gdesc.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
        gdesc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
        gdesc.RasterizerState.DepthClipEnable = true.into();
        gdesc.BlendState.RenderTarget[0].RenderTargetWriteMask = 0xf;
        gdesc.RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        let gpso: ID3D12PipelineState = device.CreateGraphicsPipelineState(&gdesc).unwrap();
        let sigs = signatures(&device, (&croot, &groot), [0, 1, 2], [0, 1, 2], false).unwrap();
        let v1 = signature(&device, &groot, 1, false, 32);
        let v2_ibv = signature(&device, &groot, 3, true, 64);
        // The render target.
        let mut rt: Option<ID3D12Resource> = None;
        device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: 256,
                    Height: 256,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                None,
                &mut rt,
            )
            .unwrap();
        let rt = rt.unwrap();
        let heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 1,
                ..Default::default()
            })
            .unwrap();
        let rtv = heap.GetCPUDescriptorHandleForHeapStart();
        device.CreateRenderTargetView(&rt, None, rtv);
        // The title's records (one per pass), the passes' output buffers and
        // commands, the list's budget words, and each signature's draw
        // commands for every slot (written here, as the convert would).
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let none = D3D12_RESOURCE_FLAG_NONE;
        let default = D3D12_HEAP_TYPE_DEFAULT;
        let fixed_bytes = (MAX_K as u64) * DRAW_SLOT * 3;
        let upload_bytes = (PASSES * 16) as u64 + fixed_bytes;
        let upload = buffer(&device, D3D12_HEAP_TYPE_UPLOAD, upload_bytes, none, D3D12_RESOURCE_STATE_GENERIC_READ);
        let args = buffer(&device, default, (PASSES * 16) as u64, uav, D3D12_RESOURCE_STATE_COPY_DEST);
        let fixed = buffer(&device, default, fixed_bytes, none, D3D12_RESOURCE_STATE_COPY_DEST);
        let data = buffer(&device, default, SLOT * MAX_K as u64, uav, D3D12_RESOURCE_STATE_COMMON);
        let commands = buffer(&device, default, command_slot * MAX_K as u64, uav, D3D12_RESOURCE_STATE_COMMON);
        let notes = buffer(&device, default, 256, uav, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        let (args_gpu, data_gpu, commands_gpu, notes_gpu) = (
            args.GetGPUVirtualAddress(),
            data.GetGPUVirtualAddress(),
            commands.GetGPUVirtualAddress(),
            notes.GetGPUVirtualAddress(),
        );
        // A slot's stretch: vertices, indices, per-primitive records.
        let at = |s: usize| {
            let t0 = data_gpu + s as u64 * SLOT + HEADER;
            (t0, t0 + vb, t0 + vb + ib)
        };
        let mut p = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).unwrap();
        let w = p.cast::<u32>();
        for i in 0..PASSES {
            let rec = [GROUPS, 1, 1, 0u32];
            std::ptr::copy_nonoverlapping(rec.as_ptr(), w.add(i * 4), 4);
        }
        let split = |a: u64| [a as u32, (a >> 32) as u32];
        let fixed_words = w.add(PASSES * 4);
        for s in 0..MAX_K {
            let (t0, t1, t2) = at(s);
            let draw = [count, 1, 0, 0, 0];
            let mut cmds: [Vec<u32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
            cmds[0].extend(split(t0));
            cmds[0].extend(draw);
            for c in &mut cmds[1..] {
                c.extend(split(t0));
                c.extend(split(t1));
                c.extend(split(t2));
            }
            cmds[1].extend(split(t1));
            cmds[1].extend([ib as u32, DXGI_FORMAT_R32_UINT.0 as u32]);
            cmds[1].extend(draw);
            // From the record's first index in the buffer bound at `t0`.
            cmds[2].extend([count, 1, (vb / 4) as u32, 0, 0]);
            for (k, c) in cmds.iter().enumerate() {
                let to = fixed_words.add((k * MAX_K + s) * (DRAW_SLOT as usize / 4));
                std::ptr::copy_nonoverlapping(c.as_ptr(), to, c.len());
            }
        }
        upload.Unmap(0, None);
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
            .unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let mut signalled = 0u64;
        let mut wait = |list: &ID3D12GraphicsCommandList| -> f64 {
            let started = Instant::now();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            signalled += 1;
            queue.Signal(&fence, signalled).unwrap();
            while fence.GetCompletedValue() < signalled {
                device.GetDeviceRemovedReason().unwrap();
                std::thread::yield_now();
            }
            started.elapsed().as_secs_f64() * 1e3
        };
        let alloc: ID3D12CommandAllocator = device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
            .unwrap();
        let list: ID3D12GraphicsCommandList = device
            .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
            .unwrap();
        list.CopyBufferRegion(&args, 0, &upload, 0, (PASSES * 16) as u64);
        list.CopyBufferRegion(&fixed, 0, &upload, (PASSES * 16) as u64, fixed_bytes);
        list.ResourceBarrier(&[
            transition(&args, D3D12_RESOURCE_STATE_COPY_DEST, crate::indirect::ARGUMENTS),
            transition(&fixed, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
        ]);
        list.Close().unwrap();
        wait(&list);
        let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_INDEX_BUFFER;
        let (uavs, argument, common) = (
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
            D3D12_RESOURCE_STATE_COMMON,
        );
        let mut frame = |sig: Signature, batch: usize| -> f64 {
            alloc.Reset().unwrap();
            list.Reset(&alloc, None).unwrap();
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: 256.0,
                Height: 256.0,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 256,
                bottom: 256,
            }]);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.ResourceBarrier(&[transition(&data, common, uavs), transition(&commands, common, uavs)]);
            let mut done = 0;
            while done < PASSES {
                let n = batch.min(PASSES - done);
                for s in 0..n {
                    let d = data_gpu + s as u64 * SLOT;
                    let c = commands_gpu + s as u64 * command_slot;
                    let constants = plan((1, 16, false), &layout, &regions, false, d, draws as u32, true, false);
                    record(
                        &list,
                        &convert,
                        &constants,
                        args_gpu + ((done + s) * 16) as u64,
                        None,
                        c,
                        Some(notes_gpu),
                        d,
                    );
                }
                list.ResourceBarrier(&[transition(&commands, uavs, argument)]);
                list.SetComputeRootSignature(&croot);
                list.SetPipelineState(&cpso);
                for s in 0..n {
                    list.ExecuteIndirect(&sigs.compute, 1, &commands, s as u64 * command_slot, None, 0);
                }
                list.ResourceBarrier(&[transition(&data, uavs, read)]);
                list.SetGraphicsRootSignature(&groot);
                list.SetPipelineState(&gpso);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(4));
                for s in 0..n {
                    let (_, t1, t2) = at(s);
                    let index_view = D3D12_INDEX_BUFFER_VIEW {
                        BufferLocation: t1,
                        SizeInBytes: ib as u32,
                        Format: DXGI_FORMAT_R32_UINT,
                    };
                    let (signature, k) = match sig {
                        Signature::V1 => {
                            list.SetGraphicsRootShaderResourceView(1, t1);
                            list.SetGraphicsRootShaderResourceView(2, t2);
                            list.IASetIndexBuffer(Some(&index_view));
                            (&v1, 0)
                        }
                        Signature::V2Ibv => (&v2_ibv, 1),
                        Signature::V2 => {
                            let d = data_gpu + s as u64 * SLOT;
                            list.IASetIndexBuffer(Some(&super::index_view(d, &regions)));
                            (&sigs.draw, 2)
                        }
                    };
                    let offset = (k * MAX_K + s) as u64 * DRAW_SLOT;
                    list.ExecuteIndirect(signature, 1, &fixed, offset, None, 0);
                }
                list.ResourceBarrier(&[transition(&data, read, uavs), transition(&commands, argument, uavs)]);
                done += n;
            }
            list.ResourceBarrier(&[transition(&data, uavs, common), transition(&commands, uavs, common)]);
            list.Close().unwrap();
            wait(&list)
        };
        // Signatures interleaved frame by frame, so clocks and heat drift
        // alike for all three.
        let sigs_all = [Signature::V1, Signature::V2Ibv, Signature::V2];
        for batch in [1usize, 8, 32] {
            for &s in &sigs_all {
                frame(s, batch);
            }
            let mut times: [Vec<f64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
            for _ in 0..15 {
                for (k, &s) in sigs_all.iter().enumerate() {
                    times[k].push(frame(s, batch));
                }
            }
            for (k, &s) in sigs_all.iter().enumerate() {
                let t = &mut times[k];
                t.sort_by(f64::total_cmp);
                println!(
                    "K={batch:>2} {s:?}: {:.2} ms for {PASSES} passes ({:.2} us a pass; best {:.2}, worst {:.2})",
                    t[7],
                    t[7] * 1e3 / PASSES as f64,
                    t[0],
                    t[14]
                );
            }
        }
    }
}
