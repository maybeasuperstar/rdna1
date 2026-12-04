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
pub(crate) mod ledger;
pub(crate) mod origins;
pub(crate) mod residency;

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
        ring_data = ?data,
        ring_commands = ?commands,
        ring_copies = ?copies,
        ring_batch = ?batch,
        data_slots = data_slots::on(),
        "card memory ledger (rings: regions given, requests refused, most bytes in use)"
    );
    report_rings();
    // (Every thirty seconds: it is long.)
    static REPORTS: AtomicU64 = AtomicU64::new(0);
    if REPORTS.fetch_add(1, Relaxed).is_multiple_of(3) {
        report_origins();
    }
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
