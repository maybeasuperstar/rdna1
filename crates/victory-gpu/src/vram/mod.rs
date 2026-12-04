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
pub(crate) mod ledger;
pub(crate) mod origins;
pub(crate) mod residency;
pub(crate) mod zombies;

/// Says, at most every ten seconds, what the card holds by class, the state
/// and quota the regulators read, and how the frame rings fare: the line a run
/// is judged by (the paging fence should be gone and no ring should overflow
/// for good). Called once a second by the sweep.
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
    let sample = budget::sample();
    if sample.budget == 0 {
        return;
    }
    let l = ledger::snapshot();
    let mb = |bytes: u64| bytes >> 20;
    let [data, commands, copies, batch] = frame_ring::stats();
    tracing::info!(
        state = ?budget::state_now(),
        used_mb = mb(sample.used),
        budget_mb = mb(sample.budget),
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
