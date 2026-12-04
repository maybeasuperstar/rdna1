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
pub(crate) mod frame_ring;
pub(crate) mod ledger;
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
        "card memory ledger (rings: regions given, requests refused, most bytes in use)"
    );
}
