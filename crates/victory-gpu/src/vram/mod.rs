//! The card's memory, accounted and admitted in one place (Fase 1 of
//! `DESIGN-FASE1-VRAM.md`).
//!
//! Before, eight regulators each decided for themselves how much of the
//! card's budget a kind of memory could take, and several of them *reserved*
//! room for things not made yet (`targets_room_kept`, `card_room_kept`): the
//! reservations counted as used, so the texture queue was refused while the
//! card was half empty. Now:
//!
//! - [`budget`] owns the system's number (`QueryVideoMemoryInfo`, refreshed
//!   when the system moves the budget) and the [`budget::VramState`] with
//!   hysteresis every other module reads;
//! - [`ledger`] counts the bytes this process really holds, by
//!   [`ledger::Class`], without counting any twice; nothing is reserved;
//! - [`residency`] sets residency priorities and holds the gate `Evict()`
//!   must pass;
//! - [`frame_ring`] is the persistent scratch a list takes regions from,
//!   instead of making and releasing buffers (each creation of one is a
//!   `MakeResident` and a mapping the system's paging queue waits for).
//!
//! Lock order: the modules here are leaves. Nothing in them calls a D3D12
//! creation function, [`crate::host::retire`] or takes a lock of the host
//! while holding their own.

pub(crate) mod budget;
pub(crate) mod data_slots;
pub(crate) mod frame_ring;
pub(crate) mod kept;
pub(crate) mod low;
pub(crate) mod ledger;
pub(crate) mod origins;
pub(crate) mod read_stage;
pub(crate) mod read_waits;
pub(crate) mod reads;
pub(crate) mod residency;
pub(crate) mod zombies;

/// Says, at most every ten seconds, what the card holds by class, the state
/// and quota the regulators read, and how the frame rings fare: the line a run
/// is judged by (the paging fence should be gone and no ring should overflow
/// for good). Called once a second by the sweep.
/// One look at the read detector (about once a second, before [`report`]): the window of the
/// simulation, the gate, the stage, the governor.
pub(crate) fn read_tick(now_ms: u64) {
    use read_stage::{GateInputs, config, gate, tick, tracking};
    if !tracking() {
        return;
    }
    let c = config();
    let mode = victory_shader::emit::read_track();
    let ready = reads::all_ready(now_ms, c.period_ms, c.cold_s * 1000);
    let total = reads::untracked_binds();
    read_stage::note_window(now_ms, total, total.saturating_sub(crate::pipeline::untracked_hole_safe_binds()), ready);
    let inputs = GateInputs { untracked_60s: read_stage::untracked_recent(now_ms, total), tracker_ready: ready, recall_table: None, recall_index: None };
    let g = gate(c, mode, &inputs);
    read_stage::set_gate(g);
    tick(now_ms, mode, reads::totals().0, g);
    let r = kept::report();
    read_stage::governor(now_ms, r.neutralized[0], r.reactivated.0);
    if let Some(w) = read_waits::tick(
        now_ms,
        crate::frame::current(),
        crate::draw::drawn(),
        crate::draw::HEAP_TEXTURES.load(std::sync::atomic::Ordering::Relaxed),
        crate::draw::HEAP_TEXTURES_RECHECKED[1].load(std::sync::atomic::Ordering::Relaxed),
    ) {
        report_window(&w);
    }
}

pub(crate) fn report(now_ms: u64) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let last = LAST.load(Relaxed);
    if last != 0 && now_ms.saturating_sub(last) < 10_000 {
        return;
    }
    if LAST.compare_exchange(last, now_ms.max(1), Relaxed, Relaxed).is_err() {
        return;
    }
    report_reads(now_ms);
    report_process(now_ms);
    let sample = budget::sample();
    if sample.budget == 0 {
        return;
    }
    let l = ledger::snapshot();
    let mb = |bytes: u64| bytes >> 20;
    let [data, commands, copies, batch] = frame_ring::stats();
    let pending = budget::pending_stats();
    tracing::info!(
        state = ?budget::state_now(),
        used_mb = mb(sample.used),
        budget_mb = mb(sample.budget),
        used_pct = format!("{:.1}", sample.used as f64 * 100.0 / sample.budget as f64),
        hard_cap_mb = mb(budget::hard_cap(sample.budget)),
        texture_quota_mb = mb(budget::tex_quota(sample)),
        targets_mb = mb(l.get(ledger::Class::Targets)),
        frame_buffers_mb = mb(l.get(ledger::Class::FrameBuffers)),
        scratch_mb = mb(l.get(ledger::Class::Scratch)),
        committed_textures_mb = mb(l.get(ledger::Class::CommittedTex)),
        texture_pool_mb = mb(l.get(ledger::Class::TexPoolHeaps)),
        tile_pool_mb = mb(l.get(ledger::Class::TilePoolHeaps)),
        driver_slack_mb = mb(budget::driver_slack(sample, &l)),
        unaccounted_mb = mb(sample.used.saturating_sub(l.total())),
        ring_data = ?data,
        ring_commands = ?commands,
        ring_copies = ?copies,
        ring_batch = ?batch,
        data_slots = data_slots::on(),
        quota_floors = ?budget::floors().map(|f| (f.targets >> 20, f.frame_buffers >> 20, f.slack >> 20)),
        admissions_refused_by_pending = pending.0,
        pending_mb_max = mb(pending.1),
        "card memory ledger (rings: regions given, requests refused, most bytes in use)"
    );
    report_rings();
    report_pools();
    // (Every thirty seconds: it is long.)
    static REPORTS: AtomicU64 = AtomicU64::new(0);
    if REPORTS.fetch_add(1, Relaxed).is_multiple_of(3) {
        report_origins();
    }
}

/// A window of 60 s, for stage 2 (`DESIGN-DETECTOR-LEITURA.md` §6.2): the waits of the slots the card
/// read lately (hot) against the control group kept out of the priority (holdout) and the rest,
/// as `slots served/p50/p90` in ms, uploads a minute, the `changed after its upload` warnings, and
/// how full the card was. Only a window rendering the world (over 1000 draws a frame) counts.
fn report_window(w: &read_waits::Closed) {
    let sample = budget::sample();
    tracing::info!(
        window_s = format!("{:.0}", w.seconds),
        draws_per_frame = format!("{:.0}", w.draws_per_frame),
        rendering = w.rendering,
        stage = ?read_stage::stage(),
        holdout = read_stage::config().hot_holdout,
        uploads_per_min = format!("{:.0}", w.uploads_per_min),
        warn_changed = w.warn_changed,
        ready_waits_ms = read_waits::describe(&w.ready),
        memory_waits_ms = read_waits::describe(&w.waited),
        stage2_hot_p50_at_most_half_holdout = ?w.verdict(),
        ready_waits_since_ms = read_waits::describe(&w.ready_since),
        memory_waits_since_ms = read_waits::describe(&w.waited_since),
        stage2_since_clock = ?w.verdict_since(),
        used_mb = sample.used >> 20,
        budget_mb = sample.budget >> 20,
        used_pct = format!("{:.1}", if sample.budget == 0 { 0.0 } else { sample.used as f64 * 100.0 / sample.budget as f64 }),
        "texture reads window (waits: served/p50/p90 ms from the last write; `since`: from the inherited start; ready: memory there at once)"
    );
}

/// The read detector's line (every ten seconds, with the ledger's; nothing with the mode
/// off): the stage and the gate, the read-backs, the stage-3 simulation with the gate
/// closed (`DESIGN-DETECTOR-LEITURA.md` §10: what would have been cleaned and in what share
/// of the 60 s windows the gate would have opened), and the shaders that picked textures
/// by index without flags, by hash with the binds of each. The hashes are the title's data:
/// only this log (`D:\victory-data\*.log`) carries them, never the sources (`AGENTS.md`
/// rule 5).
fn report_reads(now_ms: u64) {
    use read_stage::{config, gate_open, gate_why, governor_paused, sim, stage, tracking};
    if !tracking() {
        return;
    }
    let (landings, skipped, rearmed, flagged_last) = reads::totals();
    let (scan_mean_us, scan_max_us, scans) = reads::scan_us();
    let s = sim();
    let k = kept::report();
    let u = crate::pipeline::untracked_report(8);
    let low = low::report();
    let top: Vec<String> = u.top.iter().map(|(hash, stage, binds, safe)| format!("{hash}.{stage}={binds}/{safe}")).collect();
    let [unknown, variant, hole_safe, hole_unsafe, hole_other] = u.classes;
    tracing::info!(
        mode = victory_shader::emit::read_track(),
        stage = ?stage(),
        clean_allowed = config().clean != Some(false),
        gate_open = gate_open(),
        gate_why = gate_why(),
        landings,
        skipped,
        rearmed,
        flagged_last,
        scans,
        scan_mean_us,
        scan_max_us,
        untracked_binds = reads::untracked_binds(),
        untracked_shaders = u.shaders,
        untracked_top = ?top,
        untracked_binds_unknown = unknown,
        untracked_binds_variant = variant,
        untracked_binds_hole_pso_safe = hole_safe,
        untracked_binds_hole_pso_unsafe = hole_unsafe,
        untracked_binds_hole_other_stage = hole_other,
        untracked_holes_all_safe = u.holes_all_safe,
        untracked_holes_none_safe = u.holes_none_safe,
        untracked_holes_mixed = u.holes_mixed,
        sim_would_clean_mb = s.bytes >> 20,
        sim_would_clean_slots = s.slots,
        sim_would_clean_textures = s.textures,
        sim_would_clean_max_mb = s.max_bytes >> 20,
        sim_windows = s.windows,
        sim_windows_open = s.open,
        gate_projected_with_early_variant = format!("{}/{} windows ({:.0}%)", s.projected_open, s.windows, s.projected_open_pct()),
        sim_open_pct = format!("{:.0}", s.open_pct()),
        asked_back = kept::asked_back_total(),
        reactivated = k.reactivated.0,
        governor_paused = governor_paused(),
        root_headroom_min_dwords = crate::pipeline::host::ROOT_HEADROOM_MIN.load(std::sync::atomic::Ordering::Relaxed),
        variants_without_flags = crate::pipeline::compiled_without_flags(),
        hot_admit_on = config().hot_admit,
        hot_admitted = read_stage::HOT_ADMIT[read_stage::ADMITTED].load(std::sync::atomic::Ordering::Relaxed),
        hot_admitted_kib = read_stage::HOT_ADMIT[read_stage::ADMITTED_BYTES].load(std::sync::atomic::Ordering::Relaxed) >> 10,
        hot_admit_blocks_past_soft_cap = read_stage::HOT_ADMIT[read_stage::BLOCKS].load(std::sync::atomic::Ordering::Relaxed),
        hot_admit_used_max_mb = read_stage::HOT_ADMIT[read_stage::USED_MAX_MB].load(std::sync::atomic::Ordering::Relaxed),
        hot_admit_refused_by_hard_cap = read_stage::HOT_ADMIT[read_stage::REFUSED_HARD].load(std::sync::atomic::Ordering::Relaxed),
        low_on = low.on,
        low_resources = low.resources,
        low_mb = low.resource_bytes >> 20,
        low_blocks = low.blocks,
        low_blocks_mb = low.block_bytes >> 20,
        low_made = low.made,
        low_back_to_normal = low.back_to_normal,
        low_then_read = low.then_read,
        low_refused_by_ceiling = low.capped,
        set_priority_us = low.set_us,
        set_priority_max_us = low.set_max_us,
        set_priority_calls = low.set_calls,
        set_priority_objects = low.set_objects,
        non_local_used_mb = budget::sample().shared_used >> 20,
        process_private_mb = process_private_mb(),
        uptime_s = now_ms / 1000,
        "texture reads (flags by index; sim: what stage 3 would clean, gate closed; low_*: VICTORY_READ_LOW)"
    );
}

/// The process's private committed bytes, in MiB (the zone of `#126`: over 16 GB the maps and unmaps
/// slow down by a factor of 100).
fn process_private_mb() -> u64 {
    process_memory().private_bytes >> 20
}

/// What the system says of this process's memory.
#[derive(Default, Clone, Copy)]
struct ProcessMemory {
    /// Committed private bytes (`PagefileUsage`).
    private_bytes: u64,
    /// Resident bytes (`WorkingSetSize`).
    working_set: u64,
    /// Page faults since the process started, hard and soft.
    page_faults: u64,
}

fn process_memory() -> ProcessMemory {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
        // SAFETY: our own process and a sized structure.
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        ProcessMemory {
            private_bytes: c.PagefileUsage as u64,
            working_set: c.WorkingSetSize as u64,
            page_faults: u64::from(c.PageFaultCount),
        }
    }
    #[cfg(not(windows))]
    {
        ProcessMemory::default()
    }
}

/// The process's memory, every ten seconds with the ledger's and whatever the read tracking is
/// (`VICTORY_READ_TRACK=0` in a run): private commit, working set, page faults in the interval
/// (the soft ones too: a hard fault is a slice of them), and the card's shared (non-local) use.
/// Phase 2 reads its result off this line from the boot on.
fn report_process(now_ms: u64) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static FAULTS: AtomicU64 = AtomicU64::new(0);
    static AT_MS: AtomicU64 = AtomicU64::new(0);
    let m = process_memory();
    let before = FAULTS.swap(m.page_faults, Relaxed);
    let at = AT_MS.swap(now_ms, Relaxed);
    let (faults, seconds) = if at == 0 {
        (m.page_faults, now_ms as f64 / 1000.0)
    } else {
        (m.page_faults.saturating_sub(before), now_ms.saturating_sub(at) as f64 / 1000.0)
    };
    tracing::info!(
        process_private_mb = m.private_bytes >> 20,
        working_set_mb = m.working_set >> 20,
        page_faults_total = m.page_faults,
        page_faults_interval = faults,
        page_faults_per_s = format!("{:.0}", faults as f64 / seconds.max(0.001)),
        non_local_used_mb = budget::sample().shared_used >> 20,
        uptime_s = now_ms / 1000,
        "process memory (private commit, resident, page faults since the last line)"
    );
    // The Phase 3 switches (`host/defer.rs`): with one asked for, a line of
    // zeros says its path did not run (`VICTORY_WAIT_DEFER`: a wait left to the
    // next submission and made by it; `VICTORY_SWEEP_NO_SETTLE`: sweeps made
    // with the flights in the air).
    let ([owed, made, waited_us, sweeps], asked) = crate::host::defer_counts();
    if asked || owed + made + sweeps > 0 {
        tracing::info!(
            waits_left_to_the_next_submission = owed,
            waits_made_by_the_next_submission = made,
            ms_waited_by_them = format!("{:.1}", waited_us as f64 / 1000.0),
            sweeps_without_a_settle = sweeps,
            "phase 3 switches since the last line (VICTORY_WAIT_DEFER, VICTORY_SWEEP_NO_SETTLE)"
        );
    }
    #[cfg(windows)]
    crate::bindcache::report();
    #[cfg(windows)]
    crate::async_probe::report();
}

/// The pools of blocks of textures (the card's memory) and of their staging
/// buffers (the PC's): bytes in blocks, held and free in the textures', pieces
/// resting before they are used again, and the new blocks refused (for want
/// of the card's room, of the PC's memory, and of the staging cap).
fn report_pools() {
    let mb = |bytes: u64| bytes >> 20;
    let [textures, staging] = crate::pool::memory();
    let [resting_textures, resting_staging] = crate::pool::resting();
    let [no_room, no_ram, capped] = crate::pool::refused();
    let [(texture_blocks_made, texture_blocks_peak, texture_blocks_returned), (staging_blocks_made, staging_blocks_peak, staging_blocks_returned)] =
        crate::pool::churn();
    let released = crate::resource::KINDS[2].load(std::sync::atomic::Ordering::Relaxed);
    let released_mb = mb(crate::resource::KINDS[3].load(std::sync::atomic::Ordering::Relaxed));
    tracing::info!(
        textures_on = crate::pool::textures_on(),
        staging_on = crate::pool::staging_on(),
        texture_blocks_mb = textures,
        texture_held_mb = mb(crate::pool::held_bytes()),
        texture_free_mb = mb(crate::pool::texture_room()),
        staging_blocks_mb = staging,
        resting_textures,
        resting_staging,
        refused_for_card_room = no_room,
        refused_for_pc_memory = no_ram,
        refused_for_staging_cap = capped,
        texture_blocks_made,
        texture_blocks_peak,
        texture_blocks_returned,
        texture_blocks_draining = crate::pool::draining(),
        staging_blocks_made,
        staging_blocks_peak,
        staging_blocks_returned,
        textures_let_go = released,
        textures_let_go_mb = released_mb,
        pieces_recycled = crate::pool::recycled(),
        free_piece = crate::pool::has_free_piece(),
        "texture pools"
    );
    let sizes = crate::pool::size_stats();
    if sizes.live_pieces > 0 {
        let class_blocks = crate::pool::class_blocks();
        tracing::info!(
            live_pieces = sizes.live_pieces,
            alloc_mb = mb(sizes.alloc_bytes),
            footprint_mb = mb(sizes.footprint_bytes),
            small_alloc_mb = mb(sizes.small_alloc_bytes),
            savable_all_mb = mb(sizes.savable_all_bytes()),
            savable_mips_lt5_mb = mb(sizes.savable_mips_lt5_bytes),
            savable_mips_ge5_mb = mb(sizes.savable_mips_ge5_bytes),
            peak_savable_mb = mb(sizes.peak_savable_bytes),
            small_4k = sizes.small_buckets[0],
            small_8k = sizes.small_buckets[1],
            small_16k = sizes.small_buckets[2],
            small_32k = sizes.small_buckets[3],
            small_64k = sizes.small_buckets[4],
            medium_128k = sizes.medium_buckets[0],
            medium_384k = sizes.medium_buckets[1],
            mips_1 = sizes.mip_buckets[0],
            mips_2_4 = sizes.mip_buckets[1],
            mips_ge5 = sizes.mip_buckets[2],
            classes_on = crate::pool::pool_classes(),
            medium_on = crate::pool::pool_medium(),
            class_blocks = ?class_blocks,
            "texture pool sizes"
        );
    }
    report_zombies();
}

/// What the refusals of the frame rings were, by class: for each reason (too
/// big for the ring, the ring full, free room blocked at the head by an older
/// region) the requests by size (up to 256 KiB, 1, 4, 16, 32 MiB, more), the
/// longest a head region had been held when it blocked a request, and how
/// long regions were held (count, mean and longest in milliseconds); then
/// the data slots (`VICTORY_DATA_SLOTS`), and the twins by how long they
/// have gone unused. Says it with the ledger line.
fn report_rings() {
    let names = ["data", "commands", "copies", "batch"];
    let reasons = ["too_big", "full", "blocked"];
    let all = frame_ring::refusals();
    for (name, r) in names.iter().zip(all) {
        let refused: u64 = r.by_reason.iter().flatten().sum();
        if refused == 0 && r.held.0 == 0 {
            continue;
        }
        let by = reasons
            .iter()
            .zip(r.by_reason)
            .map(|(why, row)| format!("{why}={row:?}"))
            .collect::<Vec<_>>()
            .join(" ");
        tracing::info!(
            "frame ring {name}: refused {refused} by size [<=256K, 1M, 4M, 16M, 32M, more]: {by}; \
             longest head region held when it blocked {} ms; {} regions held {:.1} ms on average, {:.0} ms at most",
            r.head_block_ms,
            r.held.0,
            r.held.1,
            r.held.2
        );
    }
    let (given, too_big, all_held) = data_slots::stats();
    if given + too_big + all_held > 0 {
        tracing::info!(
            on = data_slots::on(),
            "data slots: {given} chunks given, {too_big} requests too big for a slot, {all_held} refused to lists that held every slot"
        );
    }
    #[cfg(windows)]
    {
        let ages = crate::resource::twin_ages();
        if ages.iter().any(|a| a.0 > 0) {
            let part = |i: usize| format!("{} ({} MB)", ages[i].0, ages[i].1 >> 20);
            tracing::info!(
                "depth twins by frames since a list used them: <=1 {}, <=10 {}, <=100 {}, <=1000 {}, more {}",
                part(0),
                part(1),
                part(2),
                part(3),
                part(4)
            );
        }
    }
}

/// Who asked for the card's memory, with the count and the time of each wait
/// (`MakeResident` and the mapping that follows), the places that waited most
/// since the start: the sum of the lines is the total of the waits the host
/// line counts ([`origins`]).
fn report_origins() {
    let lines = origins::lines(18);
    if lines.is_empty() {
        return;
    }
    let (mut r, mut m) = ((0u64, 0.0f64), (0u64, 0.0f64));
    let body = lines
        .iter()
        .map(|l| {
            r = (r.0 + l.resident.0, r.1 + l.resident.1);
            m = (m.0 + l.mapped.0, m.1 + l.mapped.1);
            format!("{} resident {}x {:.0}ms mapped {}x {:.0}ms", l.place, l.resident.0, l.resident.1, l.mapped.0, l.mapped.1)
        })
        .collect::<Vec<_>>()
        .join("; ");
    tracing::info!(
        "card memory waits by who asked: total resident {}x {:.0} ms, mapped {}x {:.0} ms: {body}",
        r.0,
        r.1,
        m.0,
        m.1
    );
}

/// The host copies let go of whose resource lives on ([`zombies`]), by kind
/// (alive now: megabytes and count, and how many were made in all), and what
/// the sweep found idle by time and still held: by a list, and by something
/// else that names the resource (a slot's `kept`).
fn report_zombies() {
    use zombies::Kind;
    let mb = |bytes: u64| bytes >> 20;
    let (committed, pooled, target) = (Kind::Committed, Kind::Pooled, Kind::Target);
    let [lists, lists_bytes, slots, slots_bytes] = zombies::idle_but_held();
    tracing::info!(
        committed_mb = mb(zombies::bytes(committed)),
        committed = zombies::counts(committed).0,
        committed_ever = zombies::counts(committed).1,
        pooled_mb = mb(zombies::bytes(pooled)),
        pooled = zombies::counts(pooled).0,
        pooled_ever = zombies::counts(pooled).1,
        target_mb = mb(zombies::bytes(target)),
        target = zombies::counts(target).0,
        target_ever = zombies::counts(target).1,
        idle_held_by_lists = lists,
        idle_held_by_lists_mb = mb(lists_bytes),
        idle_held_by_slots = slots,
        idle_held_by_slots_mb = mb(slots_bytes),
        "texture zombies (host copies dropped whose resource is not destroyed yet)"
    );
    report_kept();
}

/// The cleaning of the slots' `kept` ([`kept`]): what the last look of the
/// sweep found among the idle textures that only slots hold, by how a draw
/// reads them (`visible`: through a table lately; `blind`: a shader may pick
/// them by index, unseen; `pending`: visible but a slot waits; `unindexed`:
/// no placed-slot index names them), and what the cleaning did since the
/// start. `never_back_30s` is the detector of a grey texture on the screen.
fn report_kept() {
    let mb = |bytes: u64| bytes >> 20;
    let look = kept::last_look();
    let (visible, blind, pending, unindexed) = (look.visible, look.blind, look.pending, look.unindexed);
    let r = kept::report();
    // The indexed textures by how a draw read their slots through a table
    // (every slot / some / none but a table was made / no table ever), pieces
    // of the pool (p) and textures of their own (c): count (MB).
    let cell = |t: kept::Tally| format!("{} ({} MB)", t.count, t.bytes >> 20);
    let classes = ["all", "some", "made_only", "never"]
        .iter()
        .zip(look.read)
        .map(|(name, [committed, pooled])| format!("{name}: p {} c {}", cell(pooled), cell(committed)))
        .collect::<Vec<_>>()
        .join("; ");
    // Of those with a read: how long since the last one.
    let ages = ["<3s", "<10s", "<30s", "<60s", "<5min", "older"]
        .iter()
        .zip(look.age)
        .map(|(name, t)| format!("{name} {}", cell(t)))
        .collect::<Vec<_>>()
        .join(", ");
    let per = look.slots_per;
    tracing::info!(
        clean_on = kept::on(),
        looks = r.looks,
        idle_held_visible = visible.count,
        idle_held_visible_mb = mb(visible.bytes),
        idle_held_blind = blind.count,
        idle_held_blind_mb = mb(blind.bytes),
        idle_held_pending = pending.count,
        idle_held_pending_mb = mb(pending.bytes),
        idle_held_unindexed = unindexed.count,
        idle_held_unindexed_mb = mb(unindexed.bytes),
        read_classes = classes,
        last_read_age = ages,
        slots_per_texture = format!("1: {}, 2: {}, 3-4: {}, 5+: {}", per[0], per[1], per[2], per[3]),
        slots_neutralized = r.neutralized[0],
        textures_cleaned = r.neutralized[1],
        textures_cleaned_mb = mb(r.neutralized[2]),
        slots_reactivated = r.reactivated.0,
        neutral_ms_mean = r.reactivated.1 as u64,
        neutral_ms_max = r.reactivated.2,
        slots_neutral_now = r.waiting,
        never_back_30s = r.never_back.0,
        never_back_30s_mb = mb(r.never_back.1),
        host_copies_returned = r.returned[0],
        returned_mb = mb(r.returned[1]),
        returned_pieces = r.returned[2],
        returned_pieces_mb = mb(r.returned[3]),
        "texture kept cleanup (idle textures only slots hold; neutral slots; host copies returned)"
    );
}
