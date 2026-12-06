//! Barrier counters of the release build, and the scoped ("enhanced")
//! barriers of the mesh fallback (DESIGN-FASE3 §4.2.2-§4.2.5, §7.17).
//!
//! # Counters (always on, `< 0.05 ms` a frame)
//!
//! Every barrier site of the host says so here ([`note`], [`Rec::mark`]):
//! one relaxed add per barrier, no clock. A barrier is *dead* when it arrives
//! with no recorded command (draw, dispatch, copy, ...) since the last
//! barrier that was marked: the release stand-in for the RGP's "13.2 ms of
//! dead barriers". It is a lower bound: a barrier a site does not mark counts
//! as work for the next one. [`line`] says them once a second.
//!
//! # Keys (read once, fixed for the run, never in `VICTORY_AB`)
//!
//! * `VICTORY_MESH_ENHANCED_BARRIER=1` (§4.2.2): every barrier of the mesh
//!   fallback's scratch buffers (`commands`, `data`) is an
//!   `ID3D12GraphicsCommandList7::Barrier` buffer barrier with the sync scope
//!   the data flow needs, none a legacy transition. Off if the device does
//!   not support enhanced barriers (said at boot). Turns `VICTORY_MESH_ATOMIC`
//!   off (its `WriteBufferImmediate` is a legacy transition of the same
//!   buffer; the mode was refused in §7.10).
//! * `VICTORY_PLACE_ENHANCED_BARRIER=1` (§4.2.3): the waits of a copy at its
//!   place (`host/place.rs`) are buffer barriers on the buffers it names,
//!   not a global `ALL -> ALL`. Not part of the runs 3A/3B (gate: the count of
//!   `wait_for_all` in the 3A log).
//! * `VICTORY_BARRIER_GROUPS_SCAN=1` (§4.2.4): reads the title's barrier
//!   groups only to count the sync pairs they ask for (a histogram in the
//!   log); nothing is changed. It says whether the title's own sync scopes
//!   are narrow enough to be passed on.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// The barrier sites, for [`note`] and [`line`].
pub(crate) mod site {
    pub(crate) const TITLE_BARRIER: usize = 0;
    pub(crate) const TITLE_BARRIER_UAV: usize = 1;
    pub(crate) const TITLE_GROUPS: usize = 2;
    pub(crate) const ENSURE_STATE: usize = 3;
    pub(crate) const MESH_FIRST: usize = 4;
    pub(crate) const MESH_BETWEEN: usize = 5;
    pub(crate) const MESH_TO_ARGS: usize = 6;
    pub(crate) const MESH_DATA_READ: usize = 7;
    pub(crate) const MESH_BACK: usize = 8;
    pub(crate) const MESH_RINGS: usize = 9;
    pub(crate) const CLAMP: usize = 10;
    pub(crate) const PLACE_PRE: usize = 11;
    pub(crate) const PLACE_MID: usize = 12;
    pub(crate) const PLACE_POST: usize = 13;
    pub(crate) const SOURCE_PRE: usize = 14;
    pub(crate) const SOURCE_POST: usize = 15;
    pub(crate) const COUNT: usize = 16;
}

const NAMES: [&str; site::COUNT] = [
    "title barrier()",
    "  of them a global UAV barrier for a buffer",
    "title barrier_groups()",
    "ensure_state (texture)",
    "mesh: scratch first use",
    "mesh: between two converts",
    "mesh: converts -> execute (commands)",
    "mesh: data -> draw reads",
    "mesh: back to unordered access",
    "mesh: rings back to common",
    "clamp of indirect args (2 a clamp, 1 a batch opened)",
    "place_copy: wait before",
    "place_copy: wait between",
    "place_copy: wait after",
    "place_source: wait before",
    "place_source: wait after",
];

/// Barriers asked for, per site, since the last line.
static TOTAL: [AtomicU64; site::COUNT] = [const { AtomicU64::new(0) }; site::COUNT];
/// Of them, those that found no command recorded since the last marked one.
static DEAD: [AtomicU64; site::COUNT] = [const { AtomicU64::new(0) }; site::COUNT];
/// Of them, those made as enhanced barriers (a key on).
static ENHANCED: [AtomicU64; site::COUNT] = [const { AtomicU64::new(0) }; site::COUNT];

/// A barrier of `site` that is not marked on a list (`n` of them).
#[inline]
pub(crate) fn count(site: usize, n: u64) {
    TOTAL[site].fetch_add(n, Relaxed);
}

/// A barrier of `site`, `dead` if no command came before it (see the module).
#[inline]
pub(crate) fn note(site: usize, dead: bool) {
    TOTAL[site].fetch_add(1, Relaxed);
    if dead {
        DEAD[site].fetch_add(1, Relaxed);
    }
}

/// A barrier of `site` made as an enhanced barrier.
#[inline]
pub(crate) fn made_enhanced(site: usize) {
    ENHANCED[site].fetch_add(1, Relaxed);
}

// ---------------------------------------------------------------------------
// Support and keys

/// 0: not asked yet (no device), 1: no, 2: yes.
static SUPPORT: AtomicU8 = AtomicU8::new(0);

/// Whether the device supports enhanced barriers (`D3D12_OPTIONS12`): known
/// once [`boot`] has asked, false before (it never asks for the host itself:
/// it is called while the host is being made, where `host()` would wait for
/// itself).
pub(crate) fn supported() -> bool {
    SUPPORT.load(Relaxed) == 2
}

/// Asks `device` (once, as the host is made).
fn probe(device: &ID3D12Device) -> bool {
    let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
    // SAFETY: a feature structure of its size.
    let known = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS12,
            (&raw mut o).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS12>() as u32,
        )
    };
    let yes = known.is_ok() && o.EnhancedBarriersSupported.as_bool();
    SUPPORT.store(if yes { 2 } else { 1 }, Relaxed);
    yes
}

fn key(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| v == "1")
}

/// `VICTORY_MESH_ENHANCED_BARRIER=1` and the device can.
pub(crate) fn mesh_on() -> bool {
    static KEY: OnceLock<bool> = OnceLock::new();
    *KEY.get_or_init(|| key("VICTORY_MESH_ENHANCED_BARRIER")) && supported()
}

/// The mesh sites that make enhanced barriers (`VICTORY_MESH_ENHANCED_SITES`,
/// hex, a bit per [`site`] number: 0x10 first use, 0x20 between converts,
/// 0x40 converts -> execute, 0x80 data -> draw, 0x100 back; default 0x1f0,
/// all). An experiment to find the barrier a device refuses: a site off
/// records its legacy barrier instead (both kinds then touch a buffer).
fn mesh_mask() -> u32 {
    static MASK: OnceLock<u32> = OnceLock::new();
    *MASK.get_or_init(|| {
        std::env::var("VICTORY_MESH_ENHANCED_SITES")
            .ok()
            .and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok())
            .unwrap_or(0x1f0)
    })
}

/// [`mesh_on`] and `site` is one of the mesh sites in [`mesh_mask`].
pub(crate) fn mesh_site(site: usize) -> bool {
    mesh_on() && mesh_mask() >> site & 1 == 1
}

/// `VICTORY_PLACE_ENHANCED_BARRIER=1` and the device can.
pub(crate) fn place_on() -> bool {
    static KEY: OnceLock<bool> = OnceLock::new();
    *KEY.get_or_init(|| key("VICTORY_PLACE_ENHANCED_BARRIER")) && supported()
}

/// `VICTORY_BARRIER_GROUPS_SCAN=1`.
pub(crate) fn scan_on() -> bool {
    static KEY: OnceLock<bool> = OnceLock::new();
    *KEY.get_or_init(|| key("VICTORY_BARRIER_GROUPS_SCAN"))
}

/// Said once, when the host device is ready (called by `host::create`, with
/// the device: `host()` is not made yet): what the device offers and which
/// keys are on.
pub(crate) fn boot(device: &ID3D12Device) {
    let yes = probe(device);
    // Whether a list can be asked for the interface (a device with the
    // feature but a runtime without the interface would say no here).
    let list7 = {
        // SAFETY: an allocator and a list made, used for the cast and dropped here.
        unsafe {
            let allocator: Option<ID3D12CommandAllocator> =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).ok();
            allocator
                .and_then(|a| {
                    let list: Option<ID3D12GraphicsCommandList> = device
                        .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &a, None)
                        .ok();
                    list
                })
                .is_some_and(|l| l.cast::<ID3D12GraphicsCommandList7>().is_ok())
        }
    };
    let want = |name: &str| key(name);
    tracing::info!(
        "enhanced barriers (§4.2.2): EnhancedBarriersSupported {yes}, a list casts to ID3D12GraphicsCommandList7 {list7}; \
         VICTORY_MESH_ENHANCED_BARRIER asked {} (on {}), VICTORY_PLACE_ENHANCED_BARRIER asked {} (on {}), VICTORY_BARRIER_GROUPS_SCAN {}",
        want("VICTORY_MESH_ENHANCED_BARRIER"),
        mesh_on(),
        want("VICTORY_PLACE_ENHANCED_BARRIER"),
        place_on(),
        scan_on(),
    );
    if (want("VICTORY_MESH_ENHANCED_BARRIER") || want("VICTORY_PLACE_ENHANCED_BARRIER")) && !yes {
        tracing::warn!("an enhanced-barrier key is on but the device does not support enhanced barriers: both stay off");
    }
    if mesh_on() {
        tracing::info!("VICTORY_MESH_ENHANCED_SITES mask {:#x} (default 0x1f0: first use, between, to args, data read, back)", mesh_mask());
    }
    if mesh_on() && crate::mesh_indirect::atomic_on() {
        tracing::warn!("VICTORY_MESH_ENHANCED_BARRIER=1 turns VICTORY_MESH_ATOMIC off (a legacy transition of the same buffers)");
    }
}

// ---------------------------------------------------------------------------
// Barriers

/// A buffer barrier on the whole of `buffer`.
pub(crate) fn buffer(
    buffer: &ID3D12Resource,
    sync: (D3D12_BARRIER_SYNC, D3D12_BARRIER_SYNC),
    access: (D3D12_BARRIER_ACCESS, D3D12_BARRIER_ACCESS),
) -> D3D12_BUFFER_BARRIER {
    D3D12_BUFFER_BARRIER {
        SyncBefore: sync.0,
        SyncAfter: sync.1,
        AccessBefore: access.0,
        AccessAfter: access.1,
        // SAFETY: a borrowed pointer; the barrier never releases it.
        pResource: unsafe { std::mem::transmute_copy(buffer) },
        Offset: 0,
        Size: u64::MAX,
    }
}

/// Records `items` in `list` as one group of buffer barriers.
///
/// # Safety
/// An open list; live buffers.
pub(crate) unsafe fn buffers(list: &ID3D12GraphicsCommandList7, items: &[D3D12_BUFFER_BARRIER]) {
    if items.is_empty() {
        return;
    }
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_BUFFER,
        NumBarriers: items.len() as u32,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pBufferBarriers: items.as_ptr(),
        },
    };
    // SAFETY: the caller's.
    unsafe { list.Barrier(&[group]) };
}

const UAV: D3D12_BARRIER_ACCESS = D3D12_BARRIER_ACCESS_UNORDERED_ACCESS;
const CS: D3D12_BARRIER_SYNC = D3D12_BARRIER_SYNC_COMPUTE_SHADING;

/// The first use of a scratch buffer in a list: out of the common state, for
/// shaders. Waits for everything before it (an earlier list's draws read
/// these buffers: nothing else orders them) and lets the compute stage go.
pub(crate) fn mesh_first(buffer_: &ID3D12Resource) -> D3D12_BUFFER_BARRIER {
    buffer(
        buffer_,
        (D3D12_BARRIER_SYNC_ALL, CS),
        (D3D12_BARRIER_ACCESS_COMMON, UAV),
    )
}

/// Between two converts of a batch: the first one's writes (the header
/// counter) before the second one's.
pub(crate) fn mesh_between(data: &ID3D12Resource) -> D3D12_BUFFER_BARRIER {
    buffer(data, (CS, CS), (UAV, UAV))
}

/// The converts' writes before the executions: the commands, read as
/// arguments by the CP (the dispatches they launch read none of them: only
/// the converts bind `commands`). The sync after is EXECUTE_INDIRECT alone:
/// the Debug Layer refuses (id 1331) a sync bit no access bit goes with, and
/// COMPUTE_SHADING has none with INDIRECT_ARGUMENT. The header of `data`,
/// which the dispatches write after it, is [`mesh_between`]'s.
pub(crate) fn mesh_to_arguments(commands: &ID3D12Resource) -> D3D12_BUFFER_BARRIER {
    buffer(
        commands,
        (CS, D3D12_BARRIER_SYNC_EXECUTE_INDIRECT),
        (UAV, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT),
    )
}

/// The dispatches' writes to `data` before the draws that read them: the
/// vertex stage (as shader resources `t0`-`t2`) and the index input (indexed
/// draws), not the pixel stage.
pub(crate) fn mesh_data_to_draw(data: &ID3D12Resource) -> D3D12_BUFFER_BARRIER {
    buffer(
        data,
        (CS, D3D12_BARRIER_SYNC_VERTEX_SHADING | D3D12_BARRIER_SYNC_INDEX_INPUT),
        (UAV, D3D12_BARRIER_ACCESS_SHADER_RESOURCE | D3D12_BARRIER_ACCESS_INDEX_BUFFER),
    )
}

/// Back to unordered access, for the next batch's converts: after the draws'
/// vertex stage and index input have read `data`, and after the executions
/// have read `commands`. What comes next is a pass of ours (compute): the sync
/// after is COMPUTE_SHADING alone (COPY with UNORDERED_ACCESS is refused, id
/// 1331; the scratch buffers get no copy in a list). The pixel stage of the
/// draws is not waited for.
pub(crate) fn mesh_back_data(data: &ID3D12Resource) -> D3D12_BUFFER_BARRIER {
    buffer(
        data,
        (
            D3D12_BARRIER_SYNC_VERTEX_SHADING | D3D12_BARRIER_SYNC_INDEX_INPUT,
            CS,
        ),
        (D3D12_BARRIER_ACCESS_SHADER_RESOURCE | D3D12_BARRIER_ACCESS_INDEX_BUFFER, UAV),
    )
}

/// [`mesh_back_data`] for the commands.
pub(crate) fn mesh_back_commands(commands: &ID3D12Resource) -> D3D12_BUFFER_BARRIER {
    buffer(
        commands,
        (D3D12_BARRIER_SYNC_EXECUTE_INDIRECT, CS),
        (D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT, UAV),
    )
}

/// Returns a shared scratch buffer (`frame_ring`, `data_slots`) from
/// `UNORDERED_ACCESS` back to `COMMON` at list close so a following list in
/// the same `ExecuteCommandLists` enters [`mesh_first`] in `COMMON`.
pub(crate) fn mesh_to_common(buffer_: &ID3D12Resource) -> D3D12_BUFFER_BARRIER {
    buffer(
        buffer_,
        (CS, D3D12_BARRIER_SYNC_ALL),
        (UAV, D3D12_BARRIER_ACCESS_COMMON),
    )
}

/// The title's barrier groups, scanned (`VICTORY_BARRIER_GROUPS_SCAN=1`): the
/// `(SyncBefore, SyncAfter)` pairs asked for since the last line, how many
/// groups of each type, and how many could not be read.
struct Scan {
    pairs: std::collections::HashMap<(u32, u32), u64>,
    types: [u64; 3],
    unreadable: u64,
}

static SCAN: std::sync::Mutex<Option<Scan>> = std::sync::Mutex::new(None);

/// Reads the `count` groups at `groups` (a `D3D12_BARRIER_GROUP` array, the
/// layout the title's runtime has) and counts what they ask for. Reads only;
/// a group that does not look right is counted as unreadable and left.
///
/// # Safety
/// `groups` is what the title passed to `Barrier`: `count` groups and what
/// they point at, alive for the call.
pub(crate) unsafe fn scan_groups(count: u32, groups: *const u8) {
    if groups.is_null() || count == 0 || count > 256 {
        return;
    }
    let mut seen: Vec<(u32, u32, usize)> = Vec::new();
    let mut unreadable = 0u64;
    let mut types = [0u64; 3];
    let groups = groups.cast::<D3D12_BARRIER_GROUP>();
    for i in 0..count as usize {
        // SAFETY: the caller's.
        let group = unsafe { groups.add(i).read() };
        let (n, ty) = (group.NumBarriers as usize, group.Type.0);
        // SAFETY: the union's pointer member; only read as an address.
        let at = unsafe { group.Anonymous.pGlobalBarriers };
        if !(0..=2).contains(&ty) || n == 0 || n > 4096 || at.is_null() || !(at as usize).is_multiple_of(8) {
            unreadable += 1;
            continue;
        }
        types[ty as usize] += 1;
        let stride = match ty {
            0 => size_of::<D3D12_GLOBAL_BARRIER>(),
            1 => size_of::<D3D12_TEXTURE_BARRIER>(),
            _ => size_of::<D3D12_BUFFER_BARRIER>(),
        };
        for j in 0..n {
            // SAFETY: the first four words of every barrier type are the sync
            // and access fields (`stride` bytes apart); the title's own array.
            let words = unsafe { at.cast::<u8>().add(j * stride).cast::<u32>().read_unaligned() };
            let after = unsafe { at.cast::<u8>().add(j * stride + 4).cast::<u32>().read_unaligned() };
            seen.push((words, after, ty as usize));
        }
    }
    let mut scan = SCAN.lock().unwrap_or_else(|e| e.into_inner());
    let scan = scan.get_or_insert_with(|| Scan {
        pairs: std::collections::HashMap::new(),
        types: [0; 3],
        unreadable: 0,
    });
    scan.unreadable += unreadable;
    for t in 0..3 {
        scan.types[t] += types[t];
    }
    for (before, after, _) in seen {
        *scan.pairs.entry((before, after)).or_insert(0) += 1;
    }
}

fn sync_names(bits: u32) -> String {
    const NAMES: [(u32, &str); 14] = [
        (1, "ALL"),
        (2, "DRAW"),
        (4, "INDEX"),
        (8, "VERTEX"),
        (0x10, "PIXEL"),
        (0x20, "DEPTH"),
        (0x40, "RT"),
        (0x80, "COMPUTE"),
        (0x200, "COPY"),
        (0x400, "RESOLVE"),
        (0x800, "INDIRECT"),
        (0x1000, "ALL_SHADING"),
        (0x2000, "NON_PIXEL"),
        (0x8000, "CLEAR_UAV"),
    ];
    if bits == 0 {
        return "NONE".into();
    }
    let mut out: Vec<&str> = NAMES.iter().filter(|(b, _)| bits & b != 0).map(|&(_, n)| n).collect();
    if bits & 0x8000_0000 != 0 {
        out.push("SPLIT");
    }
    if out.is_empty() {
        return format!("{bits:#x}");
    }
    out.join("|")
}

/// The frame line: barriers per site per frame, dead and enhanced ones, and
/// the scan of the title's groups.
pub(crate) fn line(frames: f64) {
    let mut parts = Vec::new();
    let mut total = 0.0;
    let mut dead = 0.0;
    for (i, name) in NAMES.iter().enumerate() {
        let t = TOTAL[i].swap(0, Relaxed) as f64 / frames;
        let d = DEAD[i].swap(0, Relaxed) as f64 / frames;
        let e = ENHANCED[i].swap(0, Relaxed) as f64 / frames;
        if t + e <= 0.0 {
            continue;
        }
        if !name.starts_with("  ") {
            total += t;
        }
        dead += d;
        let mut s = format!("{}: {t:.1}", name.trim_start());
        if d > 0.0 {
            s += &format!(" ({d:.1} dead)");
        }
        if e > 0.0 {
            s += &format!(" [{e:.1} enhanced]");
        }
        parts.push(s);
    }
    if !parts.is_empty() {
        tracing::info!(
            "barriers per frame by site (§4.2; dead = no command since the last marked barrier, a lower bound): \
             {total:.0} counted, {dead:.0} dead; {}",
            parts.join("; ")
        );
    }
    let scan = SCAN.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(scan) = scan {
        let mut pairs: Vec<_> = scan.pairs.into_iter().collect();
        pairs.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        let all: u64 = pairs.iter().map(|&(_, n)| n).sum();
        let top: Vec<String> = pairs
            .iter()
            .take(8)
            .map(|&((b, a), n)| format!("{} -> {} x{:.1}", sync_names(b), sync_names(a), n as f64 / frames))
            .collect();
        tracing::info!(
            "the title's barrier groups per frame (VICTORY_BARRIER_GROUPS_SCAN; {:.1} barriers in {:.1} global, {:.1} texture, {:.1} buffer groups, {:.1} groups unreadable): {}",
            all as f64 / frames,
            scan.types[0] as f64 / frames,
            scan.types[1] as f64 / frames,
            scan.types[2] as f64 / frames,
            scan.unreadable as f64 / frames,
            top.join("; ")
        );
    }
}
