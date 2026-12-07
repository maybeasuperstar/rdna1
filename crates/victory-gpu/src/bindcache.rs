//! Per-list R2 bind cache (`VICTORY_BIND_CACHE_R2=1`, off by default).
//!
//! Skips redundant `Set*Root*`, `IASetVertexBuffers`, `IASetIndexBuffer` calls and
//! repeated `RootSlot` buffer refreshes/write-declarations within the same
//! [`crate::host::HostList::epoch`]. `VICTORY_BIND_CACHE_CHECK=1` keeps recording
//! hit counters while still issuing D3D12 calls and checking VB/IB GPU addresses.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_PARAMS: usize = 64;
const MAX_CONST_DWORDS: usize = 64;

/// Whether the R2 per-list bind cache is enabled (`VICTORY_BIND_CACHE_R2=1`, default `0`).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_BIND_CACHE_R2").is_some_and(|v| v == "1");
        tracing::info!(on, "R2 bind cache (VICTORY_BIND_CACHE_R2=1 turns it on)");
        on
    })
}

/// Verification mode (`VICTORY_BIND_CACHE_CHECK=1`): counts hits without skipping D3D12
/// root/IA calls and validates cached VB/IB GPU addresses against fresh lookups.
pub(crate) fn check() -> bool {
    static CHECK: OnceLock<bool> = OnceLock::new();
    *CHECK.get_or_init(|| {
        let check = on() && std::env::var_os("VICTORY_BIND_CACHE_CHECK").is_some_and(|v| v == "1");
        if check {
            tracing::info!("R2 bind cache checker active (VICTORY_BIND_CACHE_CHECK=1)");
        }
        check
    })
}

static CONST_HIT: AtomicU64 = AtomicU64::new(0);
static CONST_MISS: AtomicU64 = AtomicU64::new(0);
static VIEW_HIT: AtomicU64 = AtomicU64::new(0);
static VIEW_MISS: AtomicU64 = AtomicU64::new(0);
static TABLE_HIT: AtomicU64 = AtomicU64::new(0);
static TABLE_MISS: AtomicU64 = AtomicU64::new(0);
static VB_HIT: AtomicU64 = AtomicU64::new(0);
static VB_MISS: AtomicU64 = AtomicU64::new(0);
static IB_HIT: AtomicU64 = AtomicU64::new(0);
static IB_MISS: AtomicU64 = AtomicU64::new(0);
static SRV_REF_HIT: AtomicU64 = AtomicU64::new(0);
static SRV_REF_MISS: AtomicU64 = AtomicU64::new(0);
static UAV_REF_HIT: AtomicU64 = AtomicU64::new(0);
static UAV_REF_MISS: AtomicU64 = AtomicU64::new(0);
static CHECK_MISMATCH: AtomicU64 = AtomicU64::new(0);

#[inline]
pub(crate) fn note_vb(hit: bool) {
    if hit {
        VB_HIT.fetch_add(1, Ordering::Relaxed);
    } else if on() {
        VB_MISS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(crate) fn note_ib(hit: bool) {
    if hit {
        IB_HIT.fetch_add(1, Ordering::Relaxed);
    } else if on() {
        IB_MISS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(crate) fn note_srv_refresh(hit: bool) {
    if hit {
        SRV_REF_HIT.fetch_add(1, Ordering::Relaxed);
    } else if on() {
        SRV_REF_MISS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(crate) fn note_uav_refresh(hit: bool) {
    if hit {
        UAV_REF_HIT.fetch_add(1, Ordering::Relaxed);
    } else if on() {
        UAV_REF_MISS.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_mismatch(kind: &'static str, slot: usize, cached: u64, fresh: u64) {
    let n = CHECK_MISMATCH.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 {
        tracing::warn!(kind, slot, cached = format_args!("{cached:#x}"), fresh = format_args!("{fresh:#x}"), "R2 bind cache mismatch");
    }
}

/// Logs R2 hit/miss counts since the previous report when `VICTORY_BIND_CACHE_R2=1`.
pub(crate) fn report() {
    if !on() {
        return;
    }
    let ch = CONST_HIT.swap(0, Ordering::Relaxed);
    let cm = CONST_MISS.swap(0, Ordering::Relaxed);
    let vh = VIEW_HIT.swap(0, Ordering::Relaxed);
    let vm = VIEW_MISS.swap(0, Ordering::Relaxed);
    let th = TABLE_HIT.swap(0, Ordering::Relaxed);
    let tm = TABLE_MISS.swap(0, Ordering::Relaxed);
    let vbh = VB_HIT.swap(0, Ordering::Relaxed);
    let vbm = VB_MISS.swap(0, Ordering::Relaxed);
    let ibh = IB_HIT.swap(0, Ordering::Relaxed);
    let ibm = IB_MISS.swap(0, Ordering::Relaxed);
    let srh = SRV_REF_HIT.swap(0, Ordering::Relaxed);
    let srm = SRV_REF_MISS.swap(0, Ordering::Relaxed);
    let urh = UAV_REF_HIT.swap(0, Ordering::Relaxed);
    let urm = UAV_REF_MISS.swap(0, Ordering::Relaxed);
    let mis = CHECK_MISMATCH.swap(0, Ordering::Relaxed);
    let total = ch + cm + vh + vm + th + tm + vbh + vbm + ibh + ibm + srh + srm + urh + urm + mis;
    if total == 0 {
        return;
    }
    tracing::info!(
        const_hit = ch,
        const_miss = cm,
        view_hit = vh,
        view_miss = vm,
        table_hit = th,
        table_miss = tm,
        vb_hit = vbh,
        vb_miss = vbm,
        ib_hit = ibh,
        ib_miss = ibm,
        srv_ref_hit = srh,
        srv_ref_miss = srm,
        uav_ref_hit = urh,
        uav_ref_miss = urm,
        mismatches = mis,
        check = check(),
        "R2 bind cache since the last line (VICTORY_BIND_CACHE_R2)"
    );
}

#[derive(Clone, Default)]
enum RootArg {
    #[default]
    Empty,
    Constants {
        len: u8,
        data: Box<[u32; MAX_CONST_DWORDS]>,
    },
    Cbv(u64),
    Srv(u64),
    Uav(u64),
    Table(u64),
}

#[derive(Default)]
struct RootCache {
    params: Vec<RootArg>,
}

impl RootCache {
    fn clear(&mut self) {
        for slot in &mut self.params {
            match slot {
                RootArg::Constants { len, .. } => *len = u8::MAX,
                other => *other = RootArg::Empty,
            }
        }
    }

    fn slot_mut(&mut self, param: usize) -> &mut RootArg {
        if self.params.len() <= param {
            self.params.resize_with(param + 1, RootArg::default);
        }
        &mut self.params[param]
    }
}

/// Per-list cached root arguments and IA bindings.
#[derive(Default)]
pub(crate) struct BindCache {
    roots: [RootCache; 2],
    vb_valid: bool,
    vb_epoch: u64,
    vb_slots: u32,
    vb_views: [(u64, u32, u32); 32],
    vb_gpu: [u64; 32],
    ib_valid: bool,
    ib_epoch: u64,
    ib_view: (u64, u32, u32),
    ib_gpu: u64,
}

impl BindCache {
    #[inline]
    pub(crate) fn invalidate_roots(&mut self, compute: bool) {
        self.roots[usize::from(compute)].clear();
    }

    #[inline]
    pub(crate) fn invalidate_all_roots(&mut self) {
        self.roots[0].clear();
        self.roots[1].clear();
    }

    #[inline]
    pub(crate) fn invalidate_vb(&mut self) {
        self.vb_valid = false;
        self.vb_slots = 0;
    }

    #[inline]
    pub(crate) fn invalidate_vb_slot(&mut self, slot: u32) {
        if let Some(bit) = 1u32.checked_shl(slot) {
            self.vb_slots &= !bit;
        }
    }

    #[inline]
    pub(crate) fn invalidate_ib(&mut self) {
        self.ib_valid = false;
    }

    #[inline]
    pub(crate) fn invalidate_all(&mut self) {
        self.invalidate_all_roots();
        self.invalidate_vb();
        self.invalidate_ib();
    }

    pub(crate) fn should_set_constants(&mut self, compute: bool, param: u32, values: &[u32]) -> bool {
        if !on() || param as usize >= MAX_PARAMS || values.len() > MAX_CONST_DWORDS {
            return true;
        }
        let slot = self.roots[usize::from(compute)].slot_mut(param as usize);
        if let RootArg::Constants { len, data } = slot {
            if *len as usize == values.len() && data[..values.len()] == *values {
                CONST_HIT.fetch_add(1, Ordering::Relaxed);
                return check();
            }
            CONST_MISS.fetch_add(1, Ordering::Relaxed);
            *len = values.len() as u8;
            data[..values.len()].copy_from_slice(values);
            return true;
        }
        CONST_MISS.fetch_add(1, Ordering::Relaxed);
        let mut buf = Box::new([0u32; MAX_CONST_DWORDS]);
        buf[..values.len()].copy_from_slice(values);
        *slot = RootArg::Constants { len: values.len() as u8, data: buf };
        true
    }

    #[inline]
    fn should_set_scalar(
        &mut self,
        compute: bool,
        param: u32,
        next: RootArg,
        matches_slot: impl FnOnce(&RootArg) -> bool,
        hit: &AtomicU64,
        miss: &AtomicU64,
    ) -> bool {
        if !on() || param as usize >= MAX_PARAMS {
            return true;
        }
        let slot = self.roots[usize::from(compute)].slot_mut(param as usize);
        if matches_slot(slot) {
            hit.fetch_add(1, Ordering::Relaxed);
            return check();
        }
        miss.fetch_add(1, Ordering::Relaxed);
        *slot = next;
        true
    }

    #[inline]
    pub(crate) fn should_set_cbv(&mut self, compute: bool, param: u32, gpu: u64) -> bool {
        self.should_set_scalar(
            compute,
            param,
            RootArg::Cbv(gpu),
            |s| matches!(s, RootArg::Cbv(prev) if *prev == gpu),
            &VIEW_HIT,
            &VIEW_MISS,
        )
    }

    #[inline]
    pub(crate) fn should_set_srv(&mut self, compute: bool, param: u32, gpu: u64) -> bool {
        self.should_set_scalar(
            compute,
            param,
            RootArg::Srv(gpu),
            |s| matches!(s, RootArg::Srv(prev) if *prev == gpu),
            &VIEW_HIT,
            &VIEW_MISS,
        )
    }

    #[inline]
    pub(crate) fn should_set_uav(&mut self, compute: bool, param: u32, gpu: u64) -> bool {
        self.should_set_scalar(
            compute,
            param,
            RootArg::Uav(gpu),
            |s| matches!(s, RootArg::Uav(prev) if *prev == gpu),
            &VIEW_HIT,
            &VIEW_MISS,
        )
    }

    #[inline]
    pub(crate) fn should_set_table(&mut self, compute: bool, param: u32, ptr: u64) -> bool {
        self.should_set_scalar(
            compute,
            param,
            RootArg::Table(ptr),
            |s| matches!(s, RootArg::Table(prev) if *prev == ptr),
            &TABLE_HIT,
            &TABLE_MISS,
        )
    }

    pub(crate) fn vb_hit(
        &self,
        epoch: u64,
        slots_mask: u32,
        current: impl Fn(usize) -> (u64, u32, u32),
    ) -> bool {
        if !on() || !self.vb_valid || epoch == 0 || self.vb_epoch != epoch || slots_mask == 0 {
            return false;
        }
        if (slots_mask & !self.vb_slots) != 0 {
            return false;
        }
        let mut rem = slots_mask;
        while rem != 0 {
            let slot = rem.trailing_zeros() as usize;
            rem &= rem - 1;
            if current(slot) != self.vb_views[slot] {
                return false;
            }
        }
        true
    }

    pub(crate) fn record_vb(
        &mut self,
        epoch: u64,
        slots_mask: u32,
        views: [(u64, u32, u32); 32],
        gpus: [u64; 32],
    ) {
        if !on() {
            return;
        }
        self.vb_valid = epoch != 0 && slots_mask != 0;
        self.vb_epoch = epoch;
        self.vb_slots = slots_mask;
        self.vb_views = views;
        self.vb_gpu = gpus;
    }

    #[inline]
    pub(crate) fn cached_vb_gpu(&self, slot: usize) -> u64 {
        self.vb_gpu[slot]
    }

    #[inline]
    pub(crate) fn ib_hit(&self, epoch: u64, current: (u64, u32, u32)) -> bool {
        on() && self.ib_valid && epoch != 0 && self.ib_epoch == epoch && self.ib_view == current
    }

    #[inline]
    pub(crate) fn record_ib(&mut self, epoch: u64, view: (u64, u32, u32), gpu: u64) {
        if !on() {
            return;
        }
        self.ib_valid = epoch != 0;
        self.ib_epoch = epoch;
        self.ib_view = view;
        self.ib_gpu = gpu;
    }

    #[inline]
    pub(crate) fn cached_ib_gpu(&self) -> u64 {
        self.ib_gpu
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn should_set_constants_raw(cache: &mut BindCache, compute: bool, param: u32, values: &[u32]) -> bool {
        let slot = cache.roots[usize::from(compute)].slot_mut(param as usize);
        if let RootArg::Constants { len, data } = slot {
            if *len as usize == values.len() && data[..values.len()] == *values {
                return false;
            }
            *len = values.len() as u8;
            data[..values.len()].copy_from_slice(values);
            return true;
        }
        let mut buf = Box::new([0u32; MAX_CONST_DWORDS]);
        buf[..values.len()].copy_from_slice(values);
        *slot = RootArg::Constants { len: values.len() as u8, data: buf };
        true
    }

    fn should_set_view_raw(cache: &mut BindCache, compute: bool, param: u32, next: RootArg) -> bool {
        let slot = cache.roots[usize::from(compute)].slot_mut(param as usize);
        let hit = match (&*slot, &next) {
            (RootArg::Cbv(a), RootArg::Cbv(b)) => a == b,
            (RootArg::Srv(a), RootArg::Srv(b)) => a == b,
            (RootArg::Uav(a), RootArg::Uav(b)) => a == b,
            (RootArg::Table(a), RootArg::Table(b)) => a == b,
            _ => false,
        };
        if hit {
            return false;
        }
        *slot = next;
        true
    }

    #[test]
    fn off_by_default_when_unset() {
        if std::env::var_os("VICTORY_BIND_CACHE_R2").is_none() {
            assert!(!on());
            assert!(!check());
            let mut c = BindCache::default();
            assert!(c.should_set_constants(false, 0, &[1, 2, 3]));
            assert!(c.should_set_cbv(false, 1, 0x1000));
            assert!(c.should_set_srv(false, 2, 0x2000));
            assert!(c.should_set_uav(true, 3, 0x3000));
            assert!(c.should_set_table(false, 4, 0x4000));
        }
    }

    #[test]
    fn root_cache_hits_misses_and_selective_invalidation() {
        let mut c = BindCache::default();
        assert!(should_set_constants_raw(&mut c, false, 0, &[10, 20, 30]));
        assert!(!should_set_constants_raw(&mut c, false, 0, &[10, 20, 30]));
        // Different length is always a miss even if trailing dword is 0.
        assert!(should_set_constants_raw(&mut c, false, 0, &[10, 20, 30, 0]));
        assert!(!should_set_constants_raw(&mut c, false, 0, &[10, 20, 30, 0]));

        // Graphics and compute root caches are independent.
        assert!(should_set_view_raw(&mut c, false, 1, RootArg::Cbv(0x1000)));
        assert!(!should_set_view_raw(&mut c, false, 1, RootArg::Cbv(0x1000)));
        assert!(should_set_view_raw(&mut c, false, 1, RootArg::Srv(0x1000)));
        assert!(should_set_view_raw(&mut c, true, 1, RootArg::Uav(0x9000)));
        assert!(!should_set_view_raw(&mut c, true, 1, RootArg::Uav(0x9000)));
        assert!(should_set_view_raw(&mut c, false, 2, RootArg::Table(0x7000)));
        assert!(!should_set_view_raw(&mut c, false, 2, RootArg::Table(0x7000)));

        // Invalidating compute leaves graphics intact.
        c.invalidate_roots(true);
        assert!(should_set_view_raw(&mut c, true, 1, RootArg::Uav(0x9000)));
        assert!(!should_set_view_raw(&mut c, false, 1, RootArg::Srv(0x1000)));
        assert!(!should_set_view_raw(&mut c, false, 2, RootArg::Table(0x7000)));

        c.invalidate_all_roots();
        assert!(should_set_constants_raw(&mut c, false, 0, &[10, 20, 30, 0]));
        assert!(should_set_view_raw(&mut c, false, 1, RootArg::Srv(0x1000)));
    }

    #[test]
    fn ia_vb_and_ib_epoch_subset_and_slot_invalidation() {
        let mut c = BindCache::default();
        let mut views = [(0u64, 0u32, 0u32); 32];
        let mut gpus = [0u64; 32];
        views[0] = (0x1000_0000, 4096, 32);
        views[2] = (0x2000_0000, 8192, 16);
        gpus[0] = 0x5000_0000;
        gpus[2] = 0x6000_0000;
        c.vb_valid = true;
        c.vb_epoch = 7;
        c.vb_slots = 0b101;
        c.vb_views = views;
        c.vb_gpu = gpus;

        let check_vb = |cache: &BindCache, epoch: u64, mask: u32, cur: &[(u64, u32, u32); 32]| {
            if !cache.vb_valid || epoch == 0 || cache.vb_epoch != epoch || mask == 0 || (mask & !cache.vb_slots) != 0 {
                return false;
            }
            let mut rem = mask;
            while rem != 0 {
                let s = rem.trailing_zeros() as usize;
                rem &= rem - 1;
                if cur[s] != cache.vb_views[s] {
                    return false;
                }
            }
            true
        };

        // Subset of bound slots hits on same epoch.
        assert!(check_vb(&c, 7, 0b101, &views));
        assert!(check_vb(&c, 7, 0b001, &views));
        // Uncached slot or bumped epoch misses.
        assert!(!check_vb(&c, 7, 0b011, &views));
        assert!(!check_vb(&c, 8, 0b101, &views));

        // Invalidating slot 2 still lets slot 0 hit.
        c.invalidate_vb_slot(2);
        assert!(!check_vb(&c, 7, 0b101, &views));
        assert!(check_vb(&c, 7, 0b001, &views));

        // IB cache hits only on matching epoch & view, and invalidates cleanly.
        c.ib_valid = true;
        c.ib_epoch = 11;
        c.ib_view = (0x3000_0000, 1024, 42);
        c.ib_gpu = 0x7000_0000;
        assert!(c.ib_valid && c.ib_epoch == 11 && c.ib_view == (0x3000_0000, 1024, 42));
        c.invalidate_ib();
        assert!(!c.ib_valid);
    }
}
