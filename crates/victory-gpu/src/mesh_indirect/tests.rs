//! The argument pass on a device of its own (hardware or WARP): synthetic
//! records in, the commands it writes read back.

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::*;

mod bench;

fn device() -> Option<ID3D12Device> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a plain device creation with a valid out pointer.
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.ok()?;
    device
}

fn buffer(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    size: u64,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
) -> ID3D12Resource {
    let mut r: Option<ID3D12Resource> = None;
    // SAFETY: a plain buffer creation.
    unsafe {
        device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: heap,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_UNKNOWN,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    Flags: flags,
                    ..Default::default()
                },
                state,
                None,
                &mut r,
            )
            .unwrap();
    }
    r.unwrap()
}

fn transition(
    r: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer; the barrier never releases it.
                pResource: unsafe { std::mem::transmute_copy(r) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn uav_barrier(r: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                // SAFETY: a borrowed pointer; the barrier never releases it.
                pResource: unsafe { std::mem::transmute_copy(r) },
            }),
        },
    }
}

/// Executes `list` on a queue of its own and waits for it.
///
/// # Safety
/// A closed list of `device`'s.
unsafe fn execute(device: &ID3D12Device, list: &ID3D12GraphicsCommandList) {
    // SAFETY: as the caller promises; the fence wait ends the GPU's use of
    // the list's objects before they drop.
    unsafe {
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
            .unwrap();
        queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        queue.Signal(&fence, 1).unwrap();
        while fence.GetCompletedValue() < 1 {
            device.GetDeviceRemovedReason().unwrap();
            std::thread::yield_now();
        }
    }
}

/// What [`run`] read back.
struct Out {
    /// The commands of every pass.
    words: Vec<u32>,
    /// The budget words 0-11 (zeroed before).
    notes: Vec<u32>,
    /// The output buffer's header: bytes used, where the last pass started.
    header: [u32; 2],
}

/// Runs the pass over `args` (dwords) with `count`, once per plan in
/// `passes` (each with its commands at its byte offset), all with one
/// header (zeroed before), and returns what they wrote.
fn run(
    device: &ID3D12Device,
    args: &[u32],
    count: Option<u32>,
    passes: &[(u64, [u32; 16])],
    out_dwords: usize,
) -> Out {
    run_with(device, args, count, passes, out_dwords, true)
}

/// [`run`], with a UAV barrier between two passes only if `barriers` (the
/// atomic mode needs none).
fn run_with(
    device: &ID3D12Device,
    args: &[u32],
    count: Option<u32>,
    passes: &[(u64, [u32; 16])],
    out_dwords: usize,
    barriers: bool,
) -> Out {
    let c = make(device).expect("the pass compiles and the device takes it");
    let mut input = args.to_vec();
    let count_at = input.len() * 4;
    input.push(count.unwrap_or(0));
    let in_bytes = (input.len() * 4) as u64;
    // The budget words and then the header after the commands, 256-byte
    // aligned (the buffer starts zeroed).
    let notes_at = ((out_dwords * 4) as u64).next_multiple_of(256);
    let header_at = notes_at + 256;
    let out_bytes = header_at + HEADER;
    let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let upload = buffer(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        in_bytes,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    );
    let data = buffer(device, D3D12_HEAP_TYPE_DEFAULT, in_bytes, uav, D3D12_RESOURCE_STATE_COPY_DEST);
    let out = buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        out_bytes,
        uav,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    );
    let readback = buffer(
        device,
        D3D12_HEAP_TYPE_READBACK,
        out_bytes,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COPY_DEST,
    );
    // SAFETY: D3D12 calls on live objects; `execute` waits for the GPU.
    unsafe {
        let mut p = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).unwrap();
        std::ptr::copy_nonoverlapping(input.as_ptr(), p.cast::<u32>(), input.len());
        upload.Unmap(0, None);
        let alloc: ID3D12CommandAllocator = device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
            .unwrap();
        let list: ID3D12GraphicsCommandList = device
            .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
            .unwrap();
        list.CopyBufferRegion(&data, 0, &upload, 0, in_bytes);
        list.ResourceBarrier(&[transition(
            &data,
            D3D12_RESOURCE_STATE_COPY_DEST,
            crate::indirect::ARGUMENTS, // where a clamp leaves its records
        )]);
        let base = data.GetGPUVirtualAddress();
        let at = out.GetGPUVirtualAddress();
        for (k, (offset, constants)) in passes.iter().enumerate() {
            if k > 0 && barriers {
                // The next pass reads the counter this one wrote.
                list.ResourceBarrier(&[uav_barrier(&out)]);
            }
            record(
                &list,
                &c,
                constants,
                base,
                count.map(|_| base + count_at as u64),
                at + offset,
                Some(at + notes_at),
                at + header_at,
            );
        }
        list.ResourceBarrier(&[transition(
            &out,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        )]);
        list.CopyResource(&readback, &out);
        list.Close().unwrap();
        execute(device, &list);
        let mut p = std::ptr::null_mut();
        readback.Map(0, None, Some(&mut p)).unwrap();
        let all = std::slice::from_raw_parts(p.cast::<u32>(), (out_bytes / 4) as usize);
        let header = &all[header_at as usize / 4..];
        let v = Out {
            words: all[..out_dwords].to_vec(),
            notes: all[notes_at as usize / 4..][..12].to_vec(),
            header: [header[0], header[1]],
        };
        readback.Unmap(0, None);
        v
    }
}

/// A mesh program of 64 lanes, 64 vertices of 8 dwords, 32 triangles.
fn layout(primitive_dwords: u32) -> victory_shader::emit::MeshLayout {
    victory_shader::emit::MeshLayout {
        threads: 64,
        max_vertices: 64,
        max_primitives: 32,
        vertex_dwords: 8,
        primitive_dwords,
    }
}

/// Where the reference places a record's stretch (bytes after the header).
#[derive(Debug, Clone, Copy)]
struct Placed {
    groups: u64,
    vertices: u64,
    indices: u64,
    prims: u64,
}

/// The pass's placement, written again on the CPU: records of `groups`
/// (the first `n` counted), from `start`; with the bytes used after them,
/// the groups asked for and the groups dropped.
fn place(
    groups: &[u64],
    n: usize,
    layout: &victory_shader::emit::MeshLayout,
    regions: &Regions,
    start: u64,
) -> (Vec<Placed>, u64, u64, u64) {
    let [vb, ib, _] = layout.bytes(1);
    let (mut used, mut asked, mut dropped) = (start, 0, 0);
    let mut placed = Vec::new();
    for (i, &groups) in groups.iter().enumerate() {
        let mut g = if i < n { groups } else { 0 };
        asked += g;
        if g > regions.limit.saturating_sub(used) / regions.per_group {
            dropped += g;
            g = 0;
        }
        placed.push(Placed {
            groups: g,
            vertices: used,
            indices: used + g * vb,
            prims: used + g * (vb + ib),
        });
        used += g * regions.per_group;
    }
    (placed, used, asked, dropped)
}

/// The dropped groups of [`place`] told apart as the shader's words 9-11 do:
/// those a pass of its own (a buffer from 0) would have drawn (induced by the
/// batch), those of a record past an empty buffer, and those of a record that
/// fits an empty buffer but not after the pass's own earlier records.
fn classify(
    groups: &[u64],
    n: usize,
    regions: &Regions,
    start: u64,
) -> [u64; 3] {
    let cap_solo = regions.limit / regions.per_group;
    let (mut used, mut solo, mut out) = (start, 0, [0; 3]);
    for (i, &groups) in groups.iter().enumerate() {
        let g = if i < n { groups } else { 0 };
        let fits_solo = g <= regions.limit.saturating_sub(solo) / regions.per_group;
        if fits_solo {
            solo += g * regions.per_group;
        }
        if g > regions.limit.saturating_sub(used) / regions.per_group {
            out[if fits_solo {
                0
            } else if g > cap_solo {
                1
            } else {
                2
            }] += g;
        } else {
            used += g * regions.per_group;
        }
    }
    out
}

/// Checks the commands of one pass at dword `at` of `words` against
/// `placed`, with the output's records at `area`.
fn check_commands(words: &[u32], at: usize, draws: u32, expanded: bool, area: u64, placed: &[Placed]) {
    let address = |w: &[u32]| u64::from(w[0]) | u64::from(w[1]) << 32;
    let stride = (draw_stride(expanded) / 4) as usize;
    for (i, pl) in placed.iter().enumerate() {
        let g = pl.groups as u32;
        let c = &words[at + i * 10..at + i * 10 + 10];
        assert_eq!(address(&c[0..2]), area + pl.vertices, "record {i}: u0");
        assert_eq!(address(&c[2..4]), area + pl.indices, "record {i}: u1");
        assert_eq!(address(&c[4..6]), area + pl.prims, "record {i}: u2");
        assert_eq!(c[6..9], [g, 1, 1], "record {i}: dispatch");
        let d0 = at + (draws / 4) as usize + i * stride;
        let d = &words[d0..d0 + stride];
        assert_eq!(address(&d[0..2]), area + pl.vertices, "record {i}: t0");
        assert_eq!(address(&d[2..4]), area + pl.indices, "record {i}: t1");
        assert_eq!(address(&d[4..6]), area + pl.prims, "record {i}: t2");
        // 32 triangles a group, every draw from 0.
        if expanded {
            assert_eq!(d[6..10], [32 * 3 * g, 1, 0, 0], "record {i}: draw");
        } else {
            // From the record's first index in the buffer bound at `area`.
            let first = (pl.indices / 4) as u32;
            assert_eq!(d[6..12], [32 * 3 * g, 1, first, 0, 0, 0], "record {i}: draw");
        }
    }
}

/// The regions of `layout` with room for `capacity` groups only if given.
fn regions_for(layout: &victory_shader::emit::MeshLayout, capacity: Option<u64>) -> Regions {
    let regions = match capacity {
        Some(groups) => regions_in(layout, 1024 + groups * layout.bytes(1).iter().sum::<u64>()),
        None => regions(layout),
    };
    if let Some(groups) = capacity {
        assert_eq!(u64::from(regions.capacity), groups);
    }
    regions
}

/// Three records of 2, 0 and 5 groups (12-byte records, 16 bytes apart).
const ARGS: [u32; 12] = [2, 1, 1, 0, 0, 1, 1, 0, 5, 1, 1, 0];
const GROUPS: [u64; 3] = [2, 0, 5];

/// The records of [`ARGS`]; the count says the first two only, or all of
/// them without a count.
fn check(expanded: bool, count: Option<u32>) {
    check_in(expanded, count, None);
}

/// [`check`], with room for `capacity` groups only if given.
fn check_in(expanded: bool, count: Option<u32>, capacity: Option<u64>) {
    let Some(device) = device() else {
        eprintln!("no D3D12 device; skipped");
        return;
    };
    let layout = layout(if expanded { 4 } else { 0 });
    let regions = regions_for(&layout, capacity);
    let data = 0x1_0000_0000u64;
    let records = 3;
    let draws = records * COMPUTE_STRIDE;
    let out_dwords = ((draws + records * draw_stride(expanded)) / 4) as usize;
    let constants = plan(
        (records, 16, count.is_some()),
        &layout,
        &regions,
        expanded,
        data,
        draws,
        true,
        false,
    );
    let out = run(&device, &ARGS, count, &[(0, constants)], out_dwords);
    let n = count.unwrap_or(records) as usize;
    let (placed, used, asked, dropped) = place(&GROUPS, n, &layout, &regions, 0);
    check_commands(&out.words, 0, draws, expanded, data + HEADER, &placed);
    assert_eq!(out.header, [used as u32, 0], "header");
    // Words 5 and 6 of the budget: what the dispatch asked for, and the
    // groups it did not draw; and words 9-11, those told apart by cause
    // (alone in its buffer, none is the batch's doing); the others are not
    // the pass's.
    let [induced, single, multi] = classify(&GROUPS, n, &regions, 0).map(|g| g as u32);
    assert_eq!(induced, 0, "a pass alone loses nothing a pass of its own would draw");
    assert_eq!(
        out.notes,
        [0, 0, 0, 0, 0, asked as u32, dropped as u32, 0, 0, induced, single, multi],
        "notes"
    );
    assert_eq!(induced + single + multi, dropped as u32, "every dropped group has a cause");
}

#[test]
fn indexed_records_get_their_own_output() {
    check(false, None);
}

#[test]
fn expanded_records_get_their_own_output() {
    check(true, None);
}

#[test]
fn records_past_the_count_run_empty() {
    check(false, Some(2));
}

#[test]
fn groups_past_the_buffer_run_empty_and_are_counted() {
    // Room for 4: the third record's 5 groups do not fit after the first's 2.
    check_in(false, None, Some(4));
    check_in(true, None, Some(4));
}

/// Room for 6: the third record's 5 groups fit an empty buffer but not after
/// the first's 2 (a pass split at records would draw it), and with room for 4
/// they do not fit an empty one (only a split record would).
#[test]
fn dropped_groups_are_told_apart_by_cause() {
    let layout = layout(0);
    for (room, expected) in [(6, [0, 0, 5]), (4, [0, 5, 0])] {
        let regions = regions_for(&layout, Some(room));
        assert_eq!(classify(&GROUPS, 3, &regions, 0), expected, "room for {room}");
    }
    check_in(false, None, Some(6));
    check_in(true, None, Some(6));
}

/// Three passes in one buffer, the first from the start (`reset`): each
/// starts where the one before ended, and in room for 16 groups (7 + 7 + 2)
/// the third's last record (5 more) no longer fits.
#[test]
fn passes_share_a_buffer_by_the_counter() {
    let Some(device) = device() else {
        eprintln!("no D3D12 device; skipped");
        return;
    };
    for expanded in [false, true] {
        let layout = layout(if expanded { 4 } else { 0 });
        let regions = regions_for(&layout, Some(16));
        let data = 0x2_0000_0000u64;
        let records = 3;
        let draws = records * COMPUTE_STRIDE;
        let per_pass = u64::from(draws + records * draw_stride(expanded)).next_multiple_of(256);
        let passes: Vec<_> = (0..3u64)
            .map(|k| {
                let constants = plan((records, 16, false), &layout, &regions, expanded, data, draws, k == 0, false);
                (k * per_pass, constants)
            })
            .collect();
        let out = run(&device, &ARGS, None, &passes, (3 * per_pass / 4) as usize);
        let (mut start, mut last, mut drops) = (0, 0, 0);
        for (k, (offset, _)) in passes.iter().enumerate() {
            let (placed, used, _, dropped) = place(&GROUPS, 3, &layout, &regions, start);
            check_commands(&out.words, (offset / 4) as usize, draws, expanded, data + HEADER, &placed);
            // Stretches never overlap the ones of the passes before.
            assert!(placed.iter().all(|p| p.groups == 0 || p.vertices >= start), "pass {k}");
            (last, start) = (start, used);
            drops += dropped;
        }
        assert_eq!(drops, 5, "the third pass's last record");
        // The third pass's record would fit a buffer of its own: the batch
        // made it miss (word 9), none is too big alone (words 10, 11).
        assert_eq!(out.notes[6..], [5, 0, 0, 5, 0, 0], "notes of the batch");
        assert_eq!(out.header, [start as u32, last as u32], "header");
        assert!(start <= regions.limit);
        // Written of the drop rule's own words: what fits is the room left
        // in whole groups, as when each pass had a buffer of its own.
        assert_eq!(start, 16 * regions.per_group);
    }
}

/// Atomic mode (`VICTORY_MESH_ATOMIC`): the three passes of
/// [`passes_share_a_buffer_by_the_counter`], with no barrier between them and
/// no `reset` (the buffer starts zeroed, as the batch's counter is by
/// `WriteBufferImmediate`). On WARP the passes run in the order recorded, so
/// the stretches come out as before; on a card they may overlap, so what is
/// asserted of the stretches is only what holds in any order: none overlaps
/// another's, none starts past the room, and the counter holds the bytes
/// the passes reserved. Passes of records that fit never lose a group.
#[test]
fn atomic_passes_share_a_buffer_without_barriers() {
    let Some(device) = device() else {
        eprintln!("no D3D12 device; skipped");
        return;
    };
    for expanded in [false, true] {
        let layout = layout(if expanded { 4 } else { 0 });
        let regions = regions_for(&layout, Some(16));
        let data = 0x3_0000_0000u64;
        let records = 3;
        let draws = records * COMPUTE_STRIDE;
        let per_pass = u64::from(draws + records * draw_stride(expanded)).next_multiple_of(256);
        let passes: Vec<_> = (0..3u64)
            .map(|k| {
                let constants = plan((records, 16, false), &layout, &regions, expanded, data, draws, false, true);
                (k * per_pass, constants)
            })
            .collect();
        let out = run_with(&device, &ARGS, None, &passes, (3 * per_pass / 4) as usize, false);
        let address = |w: &[u32]| u64::from(w[0]) | u64::from(w[1]) << 32;
        let mut spans: Vec<(u64, u64)> = Vec::new();
        let mut drops = 0;
        let mut drawn = 0;
        for (k, (offset, _)) in passes.iter().enumerate() {
            let at = (offset / 4) as usize;
            for (i, &asked) in GROUPS.iter().enumerate() {
                let c = &out.words[at + i * 10..at + i * 10 + 10];
                let g = u64::from(c[6]);
                assert!(g == asked || g == 0, "pass {k} record {i}: {g} groups of {asked}");
                if g == 0 && asked > 0 {
                    drops += asked;
                }
                if g > 0 {
                    let first = address(&c[0..2]) - (data + HEADER);
                    assert!(first + g * regions.per_group <= regions.limit, "pass {k} record {i} past the room");
                    spans.push((first, first + g * regions.per_group));
                    drawn += g;
                }
            }
        }
        spans.sort_unstable();
        assert!(spans.windows(2).all(|w| w[0].1 <= w[1].0), "stretches overlap: {spans:?}");
        // Room for 16 groups; three passes ask 7 each.
        assert_eq!(drawn + drops, 21);
        assert!(drawn <= 16);
        // The counter holds what the passes reserved (the whole of each
        // pass's records that fit one by one: 7 groups, bytes).
        assert_eq!(u64::from(out.header[0]), 21 * regions.per_group);
        // Word 1 is not written in atomic mode.
        assert_eq!(out.header[1], 0);
        // On WARP, in order: the first two passes fit (14 groups), the third
        // gets 2 of its 7 (the 5-group record is past the room).
        assert_eq!(drops, 5, "the third pass's last record");
        assert_eq!(out.notes[9..], [5, 0, 0], "the batch made it miss");
    }
}

/// The counting pass (`VICTORY_MESH_LIVE`) over the records of [`ARGS`],
/// 32 primitive slots a group, with `count` as for [`check`] and room for
/// `capacity` groups: the live slots (any index not 0) and the slots drawn,
/// in budget words 7 and 8.
#[cfg(feature = "diagnostics")]
fn check_live(count: Option<u32>, capacity: Option<u64>) {
    let Some(device) = device() else {
        eprintln!("no D3D12 device; skipped");
        return;
    };
    let c = make_from(&device, LIVE_SOURCE, s!("mesh_live")).expect("the counting pass compiles");
    let layout = layout(0);
    let regions = regions_for(&layout, capacity);
    let records = 3u32;
    let n = count.unwrap_or(records) as usize;
    let (placed, used, _, _) = place(&GROUPS, n, &layout, &regions, 0);
    // The output buffer: the header (0: the pass started at 0), then every
    // placed record's stretch with its slots: every 3rd culled (0, 0, 0),
    // the others with one index not 0 (as the first triangle of group 0
    // may be 0, 0, 1); and live slots past the ones drawn, to be left out.
    let area_bytes = used + 7 * regions.per_group;
    let mut area = vec![0u32; (HEADER + area_bytes) as usize / 4];
    let (mut j, mut live, mut all) = (0u32, 0u32, 0u32);
    for p in &placed {
        for k in 0..(p.groups * 32) as usize {
            let at = (HEADER + p.indices) as usize / 4 + k * 3;
            if j % 3 != 0 {
                area[at + 2] = j + 1;
                live += 1;
            }
            j += 1;
            all += 1;
        }
    }
    for w in &mut area[(HEADER + used) as usize / 4..] {
        *w = 7;
    }
    let mut input = ARGS.to_vec();
    let count_at = input.len() * 4;
    input.push(count.unwrap_or(0));
    let in_bytes = (input.len() * 4) as u64;
    let notes_at = ((area.len() * 4) as u64).next_multiple_of(256);
    let out_bytes = notes_at + 64;
    let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let upload = buffer(&device, D3D12_HEAP_TYPE_UPLOAD, in_bytes + out_bytes, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_GENERIC_READ);
    let data = buffer(&device, D3D12_HEAP_TYPE_DEFAULT, in_bytes, uav, D3D12_RESOURCE_STATE_COPY_DEST);
    let out = buffer(&device, D3D12_HEAP_TYPE_DEFAULT, out_bytes, uav, D3D12_RESOURCE_STATE_COPY_DEST);
    let readback = buffer(&device, D3D12_HEAP_TYPE_READBACK, out_bytes, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
    // SAFETY: D3D12 calls on live objects; `execute` waits for the GPU.
    let words = unsafe {
        let mut p = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).unwrap();
        let p = p.cast::<u32>();
        std::ptr::copy_nonoverlapping(input.as_ptr(), p, input.len());
        std::ptr::write_bytes(p.add(input.len()), 0, (out_bytes / 4) as usize);
        std::ptr::copy_nonoverlapping(area.as_ptr(), p.add(input.len()), area.len());
        upload.Unmap(0, None);
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
        list.CopyBufferRegion(&data, 0, &upload, 0, in_bytes);
        list.CopyBufferRegion(&out, 0, &upload, in_bytes, out_bytes);
        list.ResourceBarrier(&[
            transition(&data, D3D12_RESOURCE_STATE_COPY_DEST, crate::indirect::ARGUMENTS),
            transition(&out, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
        ]);
        let base = data.GetGPUVirtualAddress();
        let at = out.GetGPUVirtualAddress();
        let constants = plan((records, 16, count.is_some()), &layout, &regions, false, at, records * COMPUTE_STRIDE, true, false);
        record_live(&list, &c, &constants, base, count.map(|_| base + count_at as u64), at, at + notes_at);
        list.ResourceBarrier(&[transition(&out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        list.CopyResource(&readback, &out);
        list.Close().unwrap();
        execute(&device, &list);
        let mut p = std::ptr::null_mut();
        readback.Map(0, None, Some(&mut p)).unwrap();
        let w = std::slice::from_raw_parts(p.cast::<u32>().add(notes_at as usize / 4), 9).to_vec();
        readback.Unmap(0, None);
        w
    };
    assert_eq!(words, [0, 0, 0, 0, 0, 0, 0, live, all], "budget words");
}

#[cfg(feature = "diagnostics")]
#[test]
fn live_primitives_are_counted_of_the_slots_drawn() {
    check_live(None, None);
    check_live(Some(2), None);
    // Room for 4: the third record's 5 groups run empty.
    check_live(None, Some(4));
}

#[test]
fn the_buffer_fits_its_regions() {
    let mut fewer = 0;
    for mb in [8u64, 16, 32] {
        let bytes = mb << 20;
        for prims in [0, 4] {
            let l = layout(prims);
            let r = regions_in(&l, bytes);
            assert_eq!(r.per_group, l.bytes(1).iter().sum::<u64>());
            assert_eq!(r.limit, u64::from(r.capacity) * r.per_group);
            assert_eq!(r.bytes, HEADER + r.limit + 16);
            assert!(r.bytes <= bytes, "{r:?}");
            // A full buffer's stretches are its groups' records, no more.
            let [v, i, p] = l.bytes(r.capacity);
            assert_eq!(v + i + p, r.limit);
            if prims == 0 {
                // A bigger buffer fits more groups.
                assert!(r.capacity > fewer, "{mb} MiB: {r:?}");
                fewer = r.capacity;
            }
        }
    }
    assert!(regions(&layout(0)).bytes <= bytes());
}

/// Compiles `source`'s `main` for `target`.
fn compile(source: &str, target: windows::core::PCSTR) -> Vec<u8> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; out pointers ours.
    let done = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            None,
            None,
            None,
            s!("main"),
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if done.is_err() {
        let text = errors.map(|e| {
            // SAFETY: the blob's own bytes.
            let b = unsafe { std::slice::from_raw_parts(e.GetBufferPointer().cast::<u8>(), e.GetBufferSize()) };
            String::from_utf8_lossy(b).into_owned()
        });
        panic!("{text:?}");
    }
    let code = code.unwrap();
    // SAFETY: the blob's own bytes.
    unsafe { std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize()) }.to_vec()
}

/// An 8x8 target, drawn by the pass's draw commands through the draw
/// signature of [`signatures`]: records of 1, 0 and 1 groups of one
/// triangle each (as a program run as compute would leave them, written
/// here at the stretches the pass gives them), the first in the lower
/// left corner, the third in the lower right one. With room for 1 group
/// the third runs empty. Whether these pixels are lit: lower left, lower
/// right, and top middle (neither triangle's).
fn draw_through_signature(device: &ID3D12Device, expanded: bool, capacity: u64) -> [bool; 3] {
    const SIZE: u32 = 8;
    let c = make(device).expect("the pass compiles");
    // A program's output: 3 vertices of a float4 position, 1 triangle, and
    // (expanded) a per-primitive record the vertex shader leaves alone.
    let layout = victory_shader::emit::MeshLayout {
        threads: 1,
        max_vertices: 3,
        max_primitives: 1,
        vertex_dwords: 4,
        primitive_dwords: if expanded { 4 } else { 0 },
    };
    let regions = regions_for(&layout, Some(capacity));
    let args: [u32; 12] = [1, 1, 1, 0, 0, 1, 1, 0, 1, 1, 1, 0];
    let (placed, _, _, _) = place(&[1, 0, 1], 3, &layout, &regions, 0);
    let mut out = vec![0u32; regions.bytes as usize / 4];
    let corners: [[[f32; 2]; 3]; 3] = [
        [[-1.0, -1.0], [-1.0, 1.0], [0.0, -1.0]],
        [[0.0; 2]; 3],
        [[1.0, -1.0], [1.0, 1.0], [0.0, -1.0]],
    ];
    for (p, corners) in placed.iter().zip(corners) {
        if p.groups == 0 {
            continue;
        }
        for (k, [x, y]) in corners.into_iter().enumerate() {
            let at = (HEADER + p.vertices) as usize / 4 + k * 4;
            out[at..at + 4].copy_from_slice(&[x.to_bits(), y.to_bits(), 0.5f32.to_bits(), 1.0f32.to_bits()]);
        }
        let at = (HEADER + p.indices) as usize / 4;
        out[at..at + 3].copy_from_slice(&[0, 1, 2]);
    }
    let vs = compile(
        &format!(
            r#"
#define RS "SRV(t0), SRV(t1), SRV(t2)"
ByteAddressBuffer vertices : register(t0);
ByteAddressBuffer indices : register(t1);
ByteAddressBuffer prims : register(t2);
[RootSignature(RS)]
float4 main(uint id : SV_VertexID) : SV_Position {{
    uint v = {} ? indices.Load(id * 4) : id;
    return asfloat(vertices.Load4(v * 16));
}}"#,
            u32::from(expanded)
        ),
        s!("vs_5_1"),
    );
    let ps = compile("float4 main() : SV_Target { return 1; }", s!("ps_5_1"));
    let cs = compile(
        "#define RS \"UAV(u0), UAV(u1), UAV(u2)\"\n[RootSignature(RS)] [numthreads(1, 1, 1)] void main() {}",
        s!("cs_5_1"),
    );
    let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let in_bytes = (args.len() * 4) as u64;
    let out_bytes = regions.bytes;
    let records = 3u32;
    let draws = (records * COMPUTE_STRIDE).next_multiple_of(256);
    let commands_bytes = u64::from(draws + records * draw_stride(expanded));
    let pitch = 256u32;
    // SAFETY: D3D12 calls on live objects; `execute` waits for the GPU.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &vs).unwrap();
        let compute_root: ID3D12RootSignature = device.CreateRootSignature(0, &cs).unwrap();
        let sigs = signatures(device, (&compute_root, &root), [0, 1, 2], [0, 1, 2], expanded)
            .expect("the device takes the command signatures");
        let mut blend = D3D12_BLEND_DESC::default();
        blend.RenderTarget[0].RenderTargetWriteMask = 0xf;
        let mut formats = [DXGI_FORMAT(0); 8];
        formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        let code = |b: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: b.as_ptr().cast(),
            BytecodeLength: b.len(),
        };
        let pso: ID3D12PipelineState = device
            .CreateGraphicsPipelineState(&D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                VS: code(&vs),
                PS: code(&ps),
                BlendState: blend,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: formats,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            })
            .unwrap();
        let upload = buffer(
            device,
            D3D12_HEAP_TYPE_UPLOAD,
            in_bytes + out_bytes,
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        );
        let input = buffer(device, D3D12_HEAP_TYPE_DEFAULT, in_bytes, uav, D3D12_RESOURCE_STATE_COPY_DEST);
        let data = buffer(device, D3D12_HEAP_TYPE_DEFAULT, out_bytes, uav, D3D12_RESOURCE_STATE_COPY_DEST);
        let commands = buffer(
            device,
            D3D12_HEAP_TYPE_DEFAULT,
            commands_bytes,
            uav,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
        let readback = buffer(
            device,
            D3D12_HEAP_TYPE_READBACK,
            u64::from(pitch * SIZE),
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        let mut target: Option<ID3D12Resource> = None;
        device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: u64::from(SIZE),
                    Height: SIZE,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                None,
                &mut target,
            )
            .unwrap();
        let target = target.unwrap();
        let rtvs: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            })
            .unwrap();
        let rtv = rtvs.GetCPUDescriptorHandleForHeapStart();
        device.CreateRenderTargetView(&target, None, rtv);

        let mut p = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).unwrap();
        let p = p.cast::<u32>();
        std::ptr::copy_nonoverlapping(args.as_ptr(), p, args.len());
        std::ptr::copy_nonoverlapping(out.as_ptr(), p.add(args.len()), out.len());
        upload.Unmap(0, None);
        let alloc: ID3D12CommandAllocator = device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
            .unwrap();
        let list: ID3D12GraphicsCommandList = device
            .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
            .unwrap();
        list.CopyBufferRegion(&input, 0, &upload, 0, in_bytes);
        list.CopyBufferRegion(&data, 0, &upload, in_bytes, out_bytes);
        list.ResourceBarrier(&[
            transition(&input, D3D12_RESOURCE_STATE_COPY_DEST, crate::indirect::ARGUMENTS),
            transition(&data, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
        ]);
        // The pass, as `draw.rs` records it: its own buffer, from the start.
        let base = data.GetGPUVirtualAddress();
        let constants = plan((records, 16, false), &layout, &regions, expanded, base, draws, true, false);
        let commands_gpu = commands.GetGPUVirtualAddress();
        record(&list, &c, &constants, input.GetGPUVirtualAddress(), None, commands_gpu, None, base);
        list.ResourceBarrier(&[
            transition(
                &commands,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
            ),
            transition(
                &data,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_INDEX_BUFFER,
            ),
        ]);
        list.ClearRenderTargetView(rtv, &[0.0; 4], None);
        list.OMSetRenderTargets(1, Some(&rtv), false, None);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: SIZE as f32,
            Height: SIZE as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: SIZE as i32,
            bottom: SIZE as i32,
        }]);
        list.SetGraphicsRootSignature(&root);
        list.SetPipelineState(&pso);
        list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4));
        // Nothing bound to t0-t2 (the commands set them), the index buffer
        // at the records' output, as `draw.rs` binds it.
        if !expanded {
            list.IASetIndexBuffer(Some(&index_view(base, &regions)));
        }
        list.ExecuteIndirect(&sigs.draw, records, &commands, u64::from(draws), None, 0);
        list.ResourceBarrier(&[transition(
            &target,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        )]);
        let dst = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&readback),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        Width: SIZE,
                        Height: SIZE,
                        Depth: 1,
                        RowPitch: pitch,
                    },
                },
            },
        };
        let src = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&target),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
        list.Close().unwrap();
        execute(device, &list);
        let mut p = std::ptr::null_mut();
        readback.Map(0, None, Some(&mut p)).unwrap();
        let pixels = std::slice::from_raw_parts(p.cast::<u32>(), (pitch * SIZE / 4) as usize);
        let lit = |x: u32, y: u32| pixels[(y * pitch / 4 + x) as usize] != 0;
        let v = [lit(0, SIZE - 1), lit(SIZE - 1, SIZE - 1), lit(SIZE / 2 - 1, 0)];
        readback.Unmap(0, None);
        v
    }
}

/// Executes `lists` in one submission on a queue of their own and waits.
///
/// # Safety
/// Closed lists of `device`'s.
unsafe fn execute_all(device: &ID3D12Device, lists: &[&ID3D12GraphicsCommandList]) {
    // SAFETY: as the caller promises; the fence wait ends the GPU's use of
    // the lists' objects before they drop.
    unsafe {
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
            .unwrap();
        let lists: Vec<_> = lists.iter().map(|l| Some(l.cast::<ID3D12CommandList>().unwrap())).collect();
        queue.ExecuteCommandLists(&lists);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        queue.Signal(&fence, 1).unwrap();
        while fence.GetCompletedValue() < 1 {
            device.GetDeviceRemovedReason().unwrap();
            std::thread::yield_now();
        }
    }
}

/// Two indirect mesh passes of one record of one group each, batched as
/// `draw.rs` batches them (`MeshBatch`), in one list: both argument passes,
/// writing one output buffer through its header (the first resets it), then
/// the programs run as compute (one program a pass: the first writes a
/// triangle in the lower left corner of an 8x8 target, the second one in
/// the lower right), one barrier, then the draws. Whether these pixels are
/// lit: lower left, lower right, top middle (neither triangle's). A second
/// pass that wrote over the first's stretch would leave the first draw
/// drawing its triangle: the lower left unlit.
fn batch_in_one_list(device: &ID3D12Device, expanded: bool) -> [bool; 3] {
    const SIZE: u32 = 8;
    const PASS: u64 = 512;
    let c = make(device).expect("the pass compiles");
    let layout = victory_shader::emit::MeshLayout {
        threads: 1,
        max_vertices: 3,
        max_primitives: 1,
        vertex_dwords: 4,
        primitive_dwords: if expanded { 4 } else { 0 },
    };
    let regions = regions_for(&layout, Some(8));
    let args: [u32; 8] = [1, 1, 1, 0, 1, 1, 1, 0];
    let vs = compile(
        &format!(
            r#"
#define RS "SRV(t0), SRV(t1), SRV(t2)"
ByteAddressBuffer vertices : register(t0);
ByteAddressBuffer indices : register(t1);
ByteAddressBuffer prims : register(t2);
[RootSignature(RS)]
float4 main(uint id : SV_VertexID) : SV_Position {{
    uint v = {} ? indices.Load(id * 4) : id;
    return asfloat(vertices.Load4(v * 16));
}}"#,
            u32::from(expanded)
        ),
        s!("vs_5_1"),
    );
    let ps = compile("float4 main() : SV_Target { return 1; }", s!("ps_5_1"));
    let program = |x: f32| {
        compile(
            &format!(
                r#"
#define RS "UAV(u0), UAV(u1), UAV(u2)"
RWByteAddressBuffer vertices : register(u0);
RWByteAddressBuffer indices : register(u1);
RWByteAddressBuffer prims : register(u2);
[RootSignature(RS)] [numthreads(1, 1, 1)]
void main() {{
    vertices.Store4(0, asuint(float4({x:.1}, -1.0, 0.5, 1.0)));
    vertices.Store4(16, asuint(float4({x:.1}, 1.0, 0.5, 1.0)));
    vertices.Store4(32, asuint(float4(0.0, -1.0, 0.5, 1.0)));
    indices.Store3(0, uint3(0, 1, 2));
}}"#
            ),
            s!("cs_5_1"),
        )
    };
    let programs = [program(-1.0), program(1.0)];
    let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let in_bytes = (args.len() * 4) as u64;
    let draws = COMPUTE_STRIDE.next_multiple_of(256);
    let pitch = 256u32;
    let (common, uav_state, argument, read) = (
        D3D12_RESOURCE_STATE_COMMON,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_INDEX_BUFFER,
    );
    // SAFETY: D3D12 calls on live objects; `execute_all` waits for the GPU.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &vs).unwrap();
        let compute_root: ID3D12RootSignature = device.CreateRootSignature(0, &programs[0]).unwrap();
        let sigs = signatures(device, (&compute_root, &root), [0, 1, 2], [0, 1, 2], expanded)
            .expect("the device takes the command signatures");
        let code = |b: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: b.as_ptr().cast(),
            BytecodeLength: b.len(),
        };
        let compute_psos: Vec<ID3D12PipelineState> = programs
            .iter()
            .map(|cs| {
                device
                    .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                        pRootSignature: std::mem::transmute_copy(&compute_root),
                        CS: code(cs),
                        ..Default::default()
                    })
                    .unwrap()
            })
            .collect();
        let mut blend = D3D12_BLEND_DESC::default();
        blend.RenderTarget[0].RenderTargetWriteMask = 0xf;
        let mut formats = [DXGI_FORMAT(0); 8];
        formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        let pso: ID3D12PipelineState = device
            .CreateGraphicsPipelineState(&D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                VS: code(&vs),
                PS: code(&ps),
                BlendState: blend,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: formats,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            })
            .unwrap();
        let upload = buffer(
            device,
            D3D12_HEAP_TYPE_UPLOAD,
            in_bytes,
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        );
        let input = buffer(device, D3D12_HEAP_TYPE_DEFAULT, in_bytes, uav, D3D12_RESOURCE_STATE_COPY_DEST);
        // Both rest in COMMON, as the scratch chunks between lists.
        let data = buffer(device, D3D12_HEAP_TYPE_DEFAULT, regions.bytes, uav, common);
        let commands = buffer(device, D3D12_HEAP_TYPE_DEFAULT, 2 * PASS, uav, common);
        let readback = buffer(
            device,
            D3D12_HEAP_TYPE_READBACK,
            u64::from(pitch * SIZE),
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        let mut target: Option<ID3D12Resource> = None;
        device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: u64::from(SIZE),
                    Height: SIZE,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                None,
                &mut target,
            )
            .unwrap();
        let target = target.unwrap();
        let rtvs: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            })
            .unwrap();
        let rtv = rtvs.GetCPUDescriptorHandleForHeapStart();
        device.CreateRenderTargetView(&target, None, rtv);
        let mut p = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).unwrap();
        std::ptr::copy_nonoverlapping(args.as_ptr(), p.cast::<u32>(), args.len());
        upload.Unmap(0, None);
        let new_list = || {
            let alloc: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .unwrap();
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .unwrap();
            (alloc, list)
        };
        // One list, as `draw.rs` records a batch.
        let (_a0, a) = new_list();
        let (compute, draw) = (&a, &a);
        let base = data.GetGPUVirtualAddress();
        let commands_gpu = commands.GetGPUVirtualAddress();

        // The title's list: the argument passes, one after another.
        a.CopyBufferRegion(&input, 0, &upload, 0, in_bytes);
        a.ResourceBarrier(&[
            transition(&input, D3D12_RESOURCE_STATE_COPY_DEST, crate::indirect::ARGUMENTS),
            transition(&data, common, uav_state),
            transition(&commands, common, uav_state),
        ]);
        for k in 0..2u64 {
            if k > 0 {
                a.ResourceBarrier(&[uav_barrier(&data)]);
            }
            let constants = plan((1, 16, false), &layout, &regions, expanded, base, draws, k == 0, false);
            record(
                &a,
                &c,
                &constants,
                input.GetGPUVirtualAddress() + 16 * k,
                None,
                commands_gpu + PASS * k,
                None,
                base,
            );
        }
        a.ResourceBarrier(&[transition(&commands, uav_state, argument)]);

        // The programs, as compute.
        compute.SetComputeRootSignature(&compute_root);
        for (k, pso) in compute_psos.iter().enumerate() {
            compute.SetPipelineState(pso);
            compute.ExecuteIndirect(&sigs.compute, 1, &commands, PASS * k as u64, None, 0);
        }
        compute.ResourceBarrier(&[transition(&data, uav_state, read)]);

        // The draws.
        draw.ClearRenderTargetView(rtv, &[0.0; 4], None);
        draw.OMSetRenderTargets(1, Some(&rtv), false, None);
        draw.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: SIZE as f32,
            Height: SIZE as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        draw.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: SIZE as i32,
            bottom: SIZE as i32,
        }]);
        draw.SetGraphicsRootSignature(&root);
        draw.SetPipelineState(&pso);
        for k in 0..2u64 {
            draw.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4));
            if !expanded {
                draw.IASetIndexBuffer(Some(&index_view(base, &regions)));
            }
            draw.ExecuteIndirect(&sigs.draw, 1, &commands, PASS * k + u64::from(draws), None, 0);
        }
        draw.ResourceBarrier(&[
            transition(&data, read, common),
            transition(&commands, argument, common),
            transition(&target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE),
        ]);
        let dst = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&readback),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        Width: SIZE,
                        Height: SIZE,
                        Depth: 1,
                        RowPitch: pitch,
                    },
                },
            },
        };
        let src = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&target),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        draw.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
        a.Close().unwrap();
        execute_all(device, &[&a]);
        let mut p = std::ptr::null_mut();
        readback.Map(0, None, Some(&mut p)).unwrap();
        let pixels = std::slice::from_raw_parts(p.cast::<u32>(), (pitch * SIZE / 4) as usize);
        let lit = |x: u32, y: u32| pixels[(y * pitch / 4 + x) as usize] != 0;
        let v = [lit(0, SIZE - 1), lit(SIZE - 1, SIZE - 1), lit(SIZE / 2 - 1, 0)];
        readback.Unmap(0, None);
        v
    }
}

/// Batched passes (`draw.rs` `MeshBatch`): each draw reads its own pass's
/// stretch of the shared output buffer, their programs and draws recorded
/// after all of the argument passes.
#[test]
fn batched_passes_draw_their_own_output() {
    let Some(device) = device() else {
        eprintln!("no D3D12 device; skipped");
        return;
    };
    for expanded in [false, true] {
        assert_eq!(batch_in_one_list(&device, expanded), [true, true, false], "expanded={expanded}");
    }
}

/// The draw signature sets each record's `t0`-`t2` (and an indexed draw's
/// first index): both records' triangles land where their own vertices
/// say, and a record past the room is not drawn.
#[test]
fn draws_read_each_records_own_stretch() {
    let Some(device) = device() else {
        eprintln!("no D3D12 device; skipped");
        return;
    };
    for expanded in [false, true] {
        assert_eq!(
            draw_through_signature(&device, expanded, 8),
            [true, true, false],
            "expanded={expanded}"
        );
        assert_eq!(
            draw_through_signature(&device, expanded, 1),
            [true, false, false],
            "expanded={expanded}, room for 1"
        );
    }
}
