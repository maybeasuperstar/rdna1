//! The scoreboard (`VICTORY_PLACAR=1`, Fase 0 of the structural plan): a
//! few lines with the frame-rate lines, in release builds too, that say
//! where the card's memory and the PC's memory the card sees go by class,
//! how much the render targets' title memory overlaps, how many textures
//! were made smaller for want of room, what the paging does, how the
//! title's work splits between list kinds, and how many descriptors are
//! copied one by one. Counting only: with it off nothing is counted, and
//! with it on nothing behaves otherwise.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the scoreboard is on (read once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_PLACAR"))
}

/// What a list records, for [`list_op`].
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Draw = 0,
    Dispatch = 1,
    /// A wait for a memory value.
    Wait = 2,
    /// A write of a memory value.
    Write = 3,
}

/// List kinds counted (D3D12 numbering: 0 direct, 1 bundle, 2 compute,
/// 3 copy; the rest folded into the last).
const KINDS: usize = 8;

/// Per list kind: draws, dispatches, value waits, value writes recorded
/// since the last line.
static BY_LIST_KIND: [[AtomicU64; 4]; KINDS] = [const { [const { AtomicU64::new(0) }; 4] }; KINDS];

/// Per queue kind: submissions and lists submitted since the last line.
static BY_QUEUE_KIND: [[AtomicU64; 2]; KINDS] = [const { [const { AtomicU64::new(0) }; 2] }; KINDS];

/// A list of `kind` recorded `op`.
pub(crate) fn list_op(kind: u32, op: Op) {
    if on() {
        BY_LIST_KIND[(kind as usize).min(KINDS - 1)][op as usize].fetch_add(1, Relaxed);
    }
}

/// A queue of `kind` was given `lists` lists in one submission.
pub(crate) fn submitted(kind: u32, lists: usize) {
    if on() {
        let k = (kind as usize).min(KINDS - 1);
        BY_QUEUE_KIND[k][0].fetch_add(1, Relaxed);
        BY_QUEUE_KIND[k][1].fetch_add(lists as u64, Relaxed);
    }
}

/// Descriptor work since the last line: single slots copied into the
/// shader-visible heap from a view made for them (`copy_from`), single
/// slots copied from the view table (`copy_to`), dynamic table requests and
/// the slots they asked for.
static DESCRIPTORS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// What descriptor work was done, for [`DESCRIPTORS`].
#[derive(Clone, Copy)]
pub(crate) enum Desc {
    CopyFrom = 0,
    CopyTo = 1,
}

pub(crate) fn descriptor(what: Desc) {
    if on() {
        DESCRIPTORS[what as usize].fetch_add(1, Relaxed);
    }
}

/// Why a table was made afresh in dynamic slots (R3's scoreboard).
#[derive(Clone, Copy)]
pub(crate) enum Fresh {
    /// It reaches past the title's heap (no constant buffer).
    Span = 0,
    /// It has constant buffers, every one read by the card in place
    /// (`crate::port_cbv`): the title's own slots could have served.
    InPlace = 1,
    /// It has a constant buffer copied for the draw.
    Copied = 2,
    /// Not made afresh: every constant buffer in place, the title's own
    /// slots serve it (R3-1, `VICTORY_TABLES_IN_PLACE=1`).
    Title = 3,
}

/// Tables made afresh since the last line, and their slots, by [`Fresh`].
static FRESH: [[AtomicU64; 2]; 4] = [const { [const { AtomicU64::new(0) }; 2] }; 4];

/// A table of `slots` slots was made afresh, for `why`.
pub(crate) fn fresh_table(why: Fresh, slots: u32) {
    if on() {
        FRESH[why as usize][0].fetch_add(1, Relaxed);
        FRESH[why as usize][1].fetch_add(u64::from(slots), Relaxed);
    }
}

/// A dynamic table of `slots` slots was asked for.
pub(crate) fn dynamic(slots: u32) {
    if on() {
        DESCRIPTORS[2].fetch_add(1, Relaxed);
        DESCRIPTORS[3].fetch_add(u64::from(slots), Relaxed);
    }
}

/// Host copies of textures the title fills, made through the levels-viewed
/// path, by levels skipped for the size cap (`resource::over_cap`: 0, 1, 2,
/// 3 or more), then by levels skipped in all (the cap or the first level
/// viewed), since the start.
static OVER_CAP: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static BASE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// A host copy was made with `capped` levels skipped for the size cap and
/// `base` levels skipped in all.
pub(crate) fn texture_made(capped: u32, base: u32) {
    if on() {
        OVER_CAP[(capped as usize).min(3)].fetch_add(1, Relaxed);
        BASE[(base as usize).min(3)].fetch_add(1, Relaxed);
    }
}

/// Of title memory ranges `(start, length, host bytes)`: their count, the
/// host bytes, the title bytes summed, the title bytes of their union, and
/// the host bytes beyond the largest copy of each group of overlapping
/// ranges (what one host texture per group would not need).
pub(crate) fn overlap(mut ranges: Vec<(u64, u64, u64)>) -> [u64; 5] {
    ranges.retain(|r| r.1 > 0);
    ranges.sort_unstable_by_key(|r| r.0);
    let host: u64 = ranges.iter().map(|r| r.2).sum();
    let sum: u64 = ranges.iter().map(|r| r.1).sum();
    let mut union = 0u64;
    let mut beyond = 0u64;
    let mut group: Option<(u64, u64, u64, u64)> = None; // start, end, host sum, host largest
    let close = |g: (u64, u64, u64, u64), union: &mut u64, beyond: &mut u64| {
        *union += g.1 - g.0;
        *beyond += g.2 - g.3;
    };
    for &(start, len, bytes) in &ranges {
        let end = start.saturating_add(len);
        group = match group {
            Some((s, e, h, most)) if start < e => Some((s, e.max(end), h + bytes, most.max(bytes))),
            Some(g) => {
                close(g, &mut union, &mut beyond);
                Some((start, end, bytes, bytes))
            }
            None => Some((start, end, bytes, bytes)),
        };
    }
    if let Some(g) = group {
        close(g, &mut union, &mut beyond);
    }
    [ranges.len() as u64, host, sum, union, beyond]
}

/// Rates of the system's paging counters: hard-fault page reads per
/// second, pages read in per second, and pages written to the page file
/// per second (`\Memory\...`, averaged since the last call).
#[cfg(windows)]
fn paging() -> Option<[f64; 3]> {
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PdhAddEnglishCounterW, PdhCollectQueryData, PdhGetFormattedCounterValue,
        PdhOpenQueryW,
    };
    struct Query {
        query: usize,
        counters: [usize; 3],
    }
    static QUERY: std::sync::Mutex<Option<Option<Query>>> = std::sync::Mutex::new(None);
    let mut q = QUERY.lock().unwrap_or_else(|e| e.into_inner());
    let q = q.get_or_insert_with(|| {
        let mut query = std::ptr::null_mut();
        // SAFETY: an out pointer for a new query.
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut counters = [0usize; 3];
        for (i, path) in ["\\Memory\\Page Reads/sec", "\\Memory\\Pages Input/sec", "\\Memory\\Pages Output/sec"]
            .iter()
            .enumerate()
        {
            let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
            let mut counter = std::ptr::null_mut();
            // SAFETY: the open query, a terminated path, an out pointer.
            if unsafe { PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut counter) } != 0 {
                return None;
            }
            counters[i] = counter as usize;
        }
        // The first sample: rates need two.
        // SAFETY: the open query.
        unsafe { PdhCollectQueryData(query) };
        Some(Query { query: query as usize, counters })
    });
    let q = q.as_ref()?;
    // SAFETY: the open query.
    if unsafe { PdhCollectQueryData(q.query as _) } != 0 {
        return None;
    }
    let mut out = [0f64; 3];
    for (i, &counter) in q.counters.iter().enumerate() {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: a counter of the open query and a value to fill in.
        if unsafe { PdhGetFormattedCounterValue(counter as _, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut value) } == 0 {
            // SAFETY: asked as a double.
            out[i] = unsafe { value.Anonymous.doubleValue };
        }
    }
    Some(out)
}

/// The process's memory in bytes: in physical memory, and committed.
#[cfg(windows)]
fn process_memory() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (c.WorkingSetSize as u64, c.PagefileUsage as u64)
}

/// The PC's physical memory free and the commit left, in bytes.
#[cfg(windows)]
fn system_memory() -> (u64, u64, u64) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data the call fills in.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a sized structure.
    unsafe { GlobalMemoryStatusEx(&mut m) };
    (m.ullAvailPhys, m.ullAvailPageFile, m.ullTotalPageFile)
}

/// Once: what the card can do with reserved (tiled) resources and heaps.
#[cfg(windows)]
fn capabilities(host: &crate::host::Host) {
    use windows::Win32::Graphics::Direct3D12::{D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS};
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        // SAFETY: a sized structure for its feature.
        let ok = unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                std::ptr::from_mut(&mut o).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
            )
        };
        tracing::info!(
            ok = ok.is_ok(),
            tiled_resources_tier = o.TiledResourcesTier.0,
            resource_heap_tier = o.ResourceHeapTier.0,
            resource_binding_tier = o.ResourceBindingTier.0,
            "placar: the card's resource tiers"
        );
    });
}

/// The scoreboard's lines, with the frame-rate lines every 5 s (rates per
/// frame presented since the last).
#[cfg(windows)]
pub(crate) fn lines() {
    if !on() {
        return;
    }
    static LAST_FRAME: AtomicU64 = AtomicU64::new(0);
    let now = crate::frame::current();
    let frames = now.saturating_sub(LAST_FRAME.swap(now, Relaxed)) as f64;
    let mb = |b: u64| b as f64 / (1 << 20) as f64;
    let frames = frames.max(1.0);
    let Some(host) = crate::host::host() else { return };
    capabilities(host);
    let [budget, used, shared_budget, shared_used] = host.video_memory().unwrap_or_default();

    // The card's memory by class.
    let targets = crate::resource::placar_targets();
    let all_textures = crate::resource::HOST_TEXTURES[1].load(Relaxed);
    let target_bytes = targets[1];
    let mesh = crate::mesh_scratch::chunk_bytes();
    let card = crate::shadow::card_side_bytes();
    let blocks = crate::pool::memory();
    let local = crate::host::local::LOCAL[1].load(Relaxed);
    let named = all_textures + mesh.total + card[0] + card[1] + card[2] + (blocks[0] << 20);
    tracing::info!(
        "placar vram: in use {:.0} of {:.0} MB; render targets and written textures {} {:.0} MB (twins in), \
         textures the title fills {:.0} MB, mesh chunks {:.0} MB (live {:.0}, free {:.0}, retiring {:.0}), \
         buffer copies on the card {:.0} MB + before twins {:.0} MB + window card sides {:.0} MB, texture blocks {} MB; \
         named {:.0} MB, not named {:.0} MB (indirect arguments, list-private scratch {:.0} MB made so far, \
         descriptor heaps, driver)",
        mb(used),
        mb(budget),
        targets[0],
        mb(target_bytes),
        mb(all_textures.saturating_sub(target_bytes)),
        mb(mesh.total),
        mb(mesh.live),
        mb(mesh.free),
        mb(mesh.retiring),
        mb(card[0]),
        mb(card[1]),
        mb(card[2]),
        blocks[0],
        mb(named),
        mb(used.saturating_sub(named)),
        mb(local),
    );
    tracing::info!(
        "placar targets: {} textures the host writes, {:.0} MB on the card; their title memory {:.0} MB summed, \
         {:.0} MB as a union ({:.0}%); card bytes beyond the largest of each overlapping group {:.0} MB",
        targets[2],
        mb(targets[3]),
        mb(targets[4]),
        mb(targets[5]),
        if targets[4] > 0 { targets[5] as f64 * 100.0 / targets[4] as f64 } else { 100.0 },
        mb(targets[6]),
    );
    let capped = OVER_CAP.each_ref().map(|c| c.load(Relaxed));
    let based = BASE.each_ref().map(|c| c.load(Relaxed));
    tracing::info!(
        "placar texture sizes since the start: host copies made by levels skipped for the size cap 0/1/2/3+: \
         {}/{}/{}/{}; by levels skipped in all: {}/{}/{}/{}; the card at {}% of its budget now",
        capped[0],
        capped[1],
        capped[2],
        capped[3],
        based[0],
        based[1],
        based[2],
        based[3],
        used * 100 / budget.max(1),
    );

    // The PC's memory the card sees, and paging.
    let (working, private) = process_memory();
    let (free, commit_left, commit_limit) = system_memory();
    let ours = crate::host::sysmem::alive();
    let copies = crate::shadow::memory();
    let staging = crate::texture::live_staging_bytes();
    let alive = |i: usize| crate::host::ALIVE[i].load(Relaxed);
    let ours_sum: u64 = ours.iter().map(|k| k[1]).sum();
    let paging = paging().unwrap_or_default();
    tracing::info!(
        "placar ram: private {:.0} MB, in memory {:.0} MB; the PC: {:.0} MB free, commit {:.0} of {:.0} MB; \
         paging: {:.0} hard-fault reads/s, {:.0} pages in/s, {:.0} pages out/s; shared with the card in use \
         {:.0} of {:.0} MB, of it ours {:.0} MB (upload {:.0}: list scratch {:.0} + spare {:.0} + other list uploads \
         {:.0} + texture staging {:.0}; shared {:.0}: host copies of title memory {} {:.0} MB, of them windows {} \
         {:.0} MB; read-back {:.0}), not ours {:.0} MB (command allocators, descriptor heaps, card memory moved out); \
         snapshot buffers kept {} {:.0} MB",
        mb(private),
        mb(working),
        mb(free),
        mb(commit_limit.saturating_sub(commit_left)),
        mb(commit_limit),
        paging[0],
        paging[1],
        paging[2],
        mb(shared_used),
        mb(shared_budget),
        mb(ours_sum),
        mb(ours[0][1]),
        mb(alive(2)),
        mb(alive(4)),
        mb(alive(7)),
        mb(staging),
        mb(ours[1][1]),
        copies[0],
        mb(copies[1]),
        copies[2],
        mb(copies[3]),
        mb(ours[2][1]),
        mb(shared_used.saturating_sub(ours_sum)),
        copies[4],
        mb(copies[5]),
    );

    // The title's work by list kind and queue kind.
    let mut kinds = Vec::new();
    for (k, c) in BY_LIST_KIND.iter().enumerate() {
        let c = c.each_ref().map(|v| v.swap(0, Relaxed));
        let q = BY_QUEUE_KIND[k].each_ref().map(|v| v.swap(0, Relaxed));
        if c.iter().chain(&q).any(|&v| v > 0) {
            kinds.push(format!(
                "kind {k}: lists record {:.0} draws, {:.0} dispatches, {:.1} value waits, {:.1} value writes; \
                 queues get {:.1} submissions of {:.1} lists",
                c[0] as f64 / frames,
                c[1] as f64 / frames,
                c[2] as f64 / frames,
                c[3] as f64 / frames,
                q[0] as f64 / frames,
                q[1] as f64 / frames,
            ));
        }
    }
    tracing::info!("placar queues per frame (0 direct, 2 compute, 3 copy): {}", kinds.join("; "));
    let d = DESCRIPTORS.each_ref().map(|v| v.swap(0, Relaxed));
    tracing::info!(
        "placar descriptors per frame: {:.0} slots copied from views made for them, {:.0} from the view table, \
         {:.0} dynamic tables of {:.0} slots",
        d[0] as f64 / frames,
        d[1] as f64 / frames,
        d[2] as f64 / frames,
        d[3] as f64 / frames,
    );
    let f = FRESH.each_ref().map(|r| r.each_ref().map(|v| v.swap(0, Relaxed) as f64 / frames));
    tracing::info!(
        "placar fresh tables per frame (R3): {:.0} of {:.0} slots with every constant buffer in place (the title's \
         slots could serve), {:.0} of {:.0} slots with a constant buffer copied, {:.0} of {:.0} slots past the \
         title's heap; {:.0} of {:.0} slots read through the title's own slots (R3-1)",
        f[1][0],
        f[1][1],
        f[2][0],
        f[2][1],
        f[0][0],
        f[0][1],
        f[3][0],
        f[3][1],
    );

    // Módulo B's layout (B0), on a thread of its own.
    crate::vmem::line();
}

#[cfg(test)]
mod tests {
    use super::overlap;

    #[test]
    fn overlapping_ranges_count_once_in_the_union() {
        // Two targets over the same memory (one bigger on the card), one apart.
        let [count, host, sum, union, beyond] = overlap(vec![(0x1000, 0x1000, 10), (0x1800, 0x1000, 30), (0x8000, 0x100, 5)]);
        assert_eq!((count, host, sum), (3, 45, 0x2100));
        assert_eq!(union, 0x1800 + 0x100);
        assert_eq!(beyond, 10);
    }

    #[test]
    fn ranges_side_by_side_do_not_overlap() {
        let [_, _, sum, union, beyond] = overlap(vec![(0, 0x100, 1), (0x100, 0x100, 1)]);
        assert_eq!((sum, union, beyond), (0x200, 0x200, 0));
    }
}
