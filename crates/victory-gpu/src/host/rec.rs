//! A host list's D3D12 list, with barrier calls joined
//! (`VICTORY_JOIN_BARRIERS=1`; off by default; A/B-able with
//! `VICTORY_AB=<s>,VICTORY_JOIN_BARRIERS`).
//!
//! The state changes the host asks for (`crate::list::ensure_state`, the
//! aliasing before a texture's first upload) and the title's own barriers
//! wait here instead of going to the list at once; they go, in the order
//! they were asked for, in one call, at the next use of the list for
//! anything else. Every use goes through [`Rec`]'s `Deref`, so nothing is
//! recorded before a barrier asked for earlier. In a replay of capture
//! replay5 joining the calls that had no work between them saved 2.4 ms of
//! 79.5 (2,490 calls joined, 1,619 of them a texture's state change after
//! its upload followed by the next texture's aliasing).
//!
//! It also holds the list's command allocator (`crate::list::allocators`):
//! with the ring on (B1), a parked list has none and is *dormant*, and its
//! first use takes one and opens the list.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

use crate::list::allocators::{self, Class, Lease};

/// Whether barriers are held now (`VICTORY_JOIN_BARRIERS=1`, or its phase
/// of `VICTORY_AB`).
pub(crate) fn on() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_JOIN_BARRIERS") {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_JOIN_BARRIERS").is_some_and(|v| v == "1"))
}

/// Barriers held. Their resources are borrowed: the list's states hold the
/// textures (`HostList::transition`), and the title's barriers name what
/// the title keeps alive until the list has run.
struct Held(Vec<D3D12_RESOURCE_BARRIER>);

// SAFETY: borrowed interface pointers of free-threaded objects.
unsafe impl Send for Held {}

/// Since the last frame-rate line: barrier calls asked for while held, and
/// calls made of them.
pub(crate) static STATS: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

pub(crate) struct Rec {
    list: ID3D12GraphicsCommandList,
    any: AtomicBool,
    held: Mutex<Held>,
    /// The allocator the list records into; none while dormant.
    lease: Mutex<Option<Lease>>,
    /// [`DORMANT`], [`OPEN`] or [`CLOSED`].
    state: AtomicU8,
    /// Uses since the list was last opened: what its allocator holds
    /// (counted roughly: a use on another thread at the same moment may be
    /// lost).
    uses: AtomicU32,
    /// The class of allocator to take when the list is next opened: what
    /// the title's list it serves recorded last time ([`Rec::hint_from`]).
    hint: AtomicU8,
    /// A command other than a marked barrier was recorded since the last
    /// marked one ([`Rec::mark`]); read and cleared by it.
    work: AtomicBool,
    /// The list as `ID3D12GraphicsCommandList7`, asked once
    /// ([`Rec::enhanced`]).
    list7: std::sync::OnceLock<Option<ID3D12GraphicsCommandList7>>,
}

/// Closed, with no allocator (parked with the ring on): what the D3D12 list
/// holds is stale and must not run; its next use opens it.
const DORMANT: u8 = 0;
/// Open, recording, with its allocator.
const OPEN: u8 = 1;
/// Closed, with its allocator: what it recorded may run.
const CLOSED: u8 = 2;

impl Rec {
    /// A list as `CreateCommandList` leaves it: open, recording into
    /// `lease`'s allocator.
    pub(crate) fn new(list: ID3D12GraphicsCommandList, lease: Lease) -> Self {
        allocators::LISTS[OPEN as usize].fetch_add(1, Relaxed);
        Self {
            list,
            any: AtomicBool::new(false),
            held: Mutex::new(Held(Vec::new())),
            lease: Mutex::new(Some(lease)),
            state: AtomicU8::new(OPEN),
            uses: AtomicU32::new(0),
            hint: AtomicU8::new(Class::Small as u8),
            work: AtomicBool::new(true),
            list7: std::sync::OnceLock::new(),
        }
    }

    /// A barrier of `site` ([`crate::ebarrier::site`]) is about to be
    /// recorded here (by [`Rec::barriers`] or [`Rec::enhanced`], which do not
    /// count as work): counted, and dead if no other command was recorded
    /// since the last marked barrier.
    pub(crate) fn mark(&self, site: usize) {
        let work = self.work.swap(false, Relaxed);
        crate::ebarrier::note(site, !work);
    }

    /// The list as `ID3D12GraphicsCommandList7`, for enhanced barriers, with
    /// what is held recorded first, as every use does. `None` if the list
    /// has no such interface.
    pub(crate) fn enhanced(&self) -> Option<&ID3D12GraphicsCommandList7> {
        if self.dormant() {
            self.wake();
        }
        if self.any.load(Relaxed) {
            self.flush();
        }
        self.list7.get_or_init(|| windows::core::Interface::cast(&self.list).ok()).as_ref()
    }

    fn set_state(&self, to: u8) {
        let from = self.state.swap(to, Relaxed);
        if from != to {
            allocators::LISTS[from as usize].fetch_sub(1, Relaxed);
            allocators::LISTS[to as usize].fetch_add(1, Relaxed);
        }
    }

    /// Whether the list is dormant: parked, without an allocator.
    pub(crate) fn dormant(&self) -> bool {
        self.state.load(Relaxed) == DORMANT
    }

    /// A dormant list takes an allocator and is opened.
    fn wake(&self) {
        let mut lease = self.lease.lock().unwrap_or_else(|e| e.into_inner());
        if self.state.load(Relaxed) != DORMANT {
            return;
        }
        let taken = match lease.take() {
            Some(held) => Ok(held),
            None => match super::host() {
                Some(host) => allocators::lease(&host.device, Class::from_index(self.hint.load(Relaxed).into())),
                None => super::fail(format_args!("no device for a host list's command allocator")),
            },
        };
        let taken = match taken {
            Ok(taken) => taken,
            Err(e) => super::fail(format_args!("no command allocator for a host list ({e})")),
        };
        // SAFETY: a closed list; an allocator no open list records into and
        // nothing it recorded is executing from (`allocators::give_back`).
        if let Err(e) = unsafe { self.list.Reset(&taken.allocator, None) } {
            super::fail(format_args!("a host command list did not open ({e})"));
        }
        *lease = Some(taken);
        self.uses.store(0, Relaxed);
        self.set_state(OPEN);
    }

    /// The title's list this one serves next recorded `other` last time:
    /// the class of allocator it takes when it opens.
    pub(crate) fn hint_from(&self, other: &Rec) {
        self.hint.store(Class::of(other.uses.load(Relaxed)) as u8, Relaxed);
    }

    /// Closes the list, what is held first. A dormant list stays as it is:
    /// nothing was recorded into it, and it is opened and closed empty if
    /// it is submitted ([`Rec::runnable`]).
    pub(crate) fn close(&self) -> windows::core::Result<()> {
        if self.dormant() && !self.any.load(Relaxed) {
            return Ok(());
        }
        // SAFETY: an open list (`Deref` opens a dormant one).
        let closed = unsafe { (**self).Close() };
        self.set_state(CLOSED);
        closed
    }

    /// Opens the list again for a new recording, as `Reset` does, with the
    /// allocator it has (reset too); a dormant list takes one.
    ///
    /// # Safety
    /// Nothing the list recorded is executing.
    pub(crate) unsafe fn reset(&self) -> windows::core::Result<()> {
        let lease = self.lease.lock().unwrap_or_else(|e| e.into_inner());
        let Some(held) = lease.as_ref() else {
            drop(lease);
            self.wake();
            return Ok(());
        };
        // SAFETY: the caller's.
        unsafe {
            held.allocator.Reset()?;
            self.list.Reset(&held.allocator, None)?;
        }
        self.uses.store(0, Relaxed);
        self.set_state(OPEN);
        Ok(())
    }

    /// With the ring on: the allocator goes back to it and the list is
    /// dormant until its next use. Off: as [`Rec::reset`].
    ///
    /// # Safety
    /// Nothing the list recorded is executing, nor will be.
    pub(crate) unsafe fn park(&self) -> windows::core::Result<()> {
        if !allocators::on() {
            // SAFETY: the caller's.
            return unsafe { self.reset() };
        }
        let mut lease = self.lease.lock().unwrap_or_else(|e| e.into_inner());
        if self.state.load(Relaxed) == OPEN {
            // (A list reset without being closed.) What it holds goes with
            // the recording.
            self.held.lock().unwrap_or_else(|e| e.into_inner()).0.clear();
            self.any.store(false, Relaxed);
            // SAFETY: an open list.
            let _ = unsafe { self.list.Close() };
        }
        if let Some(held) = lease.take() {
            // SAFETY: the caller's.
            unsafe { allocators::give_back(held, self.uses.load(Relaxed)) };
        }
        self.set_state(DORMANT);
        Ok(())
    }

    /// The list to give a queue: a dormant one is opened and closed empty
    /// first (what it held before is stale).
    pub(crate) fn runnable(&self) -> Option<ID3D12CommandList> {
        if self.dormant() {
            self.wake();
            // SAFETY: the list just opened.
            if let Err(e) = unsafe { self.list.Close() } {
                super::fail(format_args!("an empty host command list did not close ({e})"));
            }
            self.set_state(CLOSED);
        }
        windows::core::Interface::cast(&self.list).ok()
    }

    /// Records `barriers` now, or holds them for the next use of the list.
    ///
    /// # Safety
    /// As `ResourceBarrier`'s: an open list, live resources.
    pub(crate) unsafe fn barriers(&self, barriers: &[D3D12_RESOURCE_BARRIER]) {
        if barriers.is_empty() {
            return;
        }
        if !on() {
            if self.dormant() {
                self.wake();
            }
            // (What was held while it was on goes first.)
            if self.any.load(Relaxed) {
                self.flush();
            }
            // SAFETY: the caller's.
            unsafe { self.list.ResourceBarrier(barriers) };
            return;
        }
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        // A resource whose state changes again: what is held goes first, so
        // that no call holds two changes of one resource.
        if barriers.iter().filter_map(named).any(|r| held.0.iter().filter_map(named).any(|h| h == r)) {
            if self.dormant() {
                drop(held);
                self.wake();
                held = self.held.lock().unwrap_or_else(|e| e.into_inner());
            }
            // SAFETY: as in `flush`.
            unsafe { self.list.ResourceBarrier(&held.0) };
            held.0.clear();
            STATS[1].fetch_add(1, Relaxed);
        }
        // SAFETY: a plain copy of the descriptions; nothing is released
        // through them (their pointers are borrowed, `ManuallyDrop`).
        held.0.extend(barriers.iter().map(|b| unsafe { std::ptr::read(b) }));
        STATS[0].fetch_add(1, Relaxed);
        self.any.store(true, Relaxed);
    }

    /// What is held goes to the list, in one call.
    fn flush(&self) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        self.any.store(false, Relaxed);
        if held.0.is_empty() {
            return;
        }
        // SAFETY: the barriers were asked for on this open list, in order;
        // their resources are alive (`Held`).
        unsafe { self.list.ResourceBarrier(&held.0) };
        held.0.clear();
        STATS[1].fetch_add(1, Relaxed);
    }
}

/// The resource a state change or aliasing names (its interface pointer).
fn named(b: &D3D12_RESOURCE_BARRIER) -> Option<usize> {
    // SAFETY: the union's member is the one `Type` says; a pointer read.
    unsafe {
        let p: Option<&ID3D12Resource> = match b.Type {
            D3D12_RESOURCE_BARRIER_TYPE_TRANSITION => b.Anonymous.Transition.pResource.as_ref(),
            D3D12_RESOURCE_BARRIER_TYPE_ALIASING => b.Anonymous.Aliasing.pResourceAfter.as_ref(),
            _ => None,
        };
        p.map(|r| windows::core::Interface::as_raw(r) as usize)
    }
}

impl std::ops::Deref for Rec {
    type Target = ID3D12GraphicsCommandList;

    /// The list, with what is held recorded first; a dormant list is opened
    /// first.
    fn deref(&self) -> &ID3D12GraphicsCommandList {
        if self.dormant() {
            self.wake();
        }
        if self.any.load(Relaxed) {
            self.flush();
        }
        let uses = self.uses.load(Relaxed);
        self.uses.store(uses.wrapping_add(1), Relaxed);
        if !self.work.load(Relaxed) {
            self.work.store(true, Relaxed);
        }
        &self.list
    }
}

impl Drop for Rec {
    fn drop(&mut self) {
        allocators::LISTS[self.state.load(Relaxed) as usize].fetch_sub(1, Relaxed);
    }
}

/// For the frame-rate line.
pub(crate) fn line(frames: f64) {
    let [asked, made] = [0, 1].map(|i| STATS[i].swap(0, Relaxed) as f64 / frames);
    if asked > 0.0 {
        tracing::info!(
            "barrier calls per frame (VICTORY_JOIN_BARRIERS): {asked:.0} asked for, {made:.0} made of them"
        );
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D12::*;

    use super::super::{Host, HostList, host};
    use crate::list::allocators::{self, Forced};

    /// Runs `lists` on `queue` and waits for them.
    fn run(queue: &ID3D12CommandQueue, fence: &ID3D12Fence, value: u64, lists: &[&HostList]) {
        let lists: Vec<Option<ID3D12CommandList>> = lists.iter().map(|l| l.list.runnable()).collect();
        // SAFETY: closed lists of ours, live buffers; our queue and fence.
        unsafe {
            queue.ExecuteCommandLists(&lists);
            queue.Signal(fence, value).unwrap();
            while fence.GetCompletedValue() < value {
                std::thread::yield_now();
            }
        }
    }

    fn queue(host: &Host) -> (ID3D12CommandQueue, ID3D12Fence) {
        // SAFETY: plain object creation.
        unsafe {
            (
                host.device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                    .unwrap(),
                host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(),
            )
        }
    }

    /// B1: three host lists record, run, are parked (their allocators back
    /// to the ring) and record again into allocators lent by the ring, round
    /// after round; what each copied is there every round, and a list
    /// parked and run without a command runs empty.
    #[test]
    fn host_lists_borrow_allocators_from_the_ring_and_give_them_back_after_their_run() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(host) = host() else {
            return;
        };
        let _ring = Forced::new(true);
        let (queue, fence) = queue(host);
        let (from, from_data) = host.shared_buffer(1 << 16).unwrap();
        let (to, to_data) = host.shared_buffer(1 << 16).unwrap();
        let lists: Vec<HostList> = (0..3).map(|_| host.new_list().unwrap()).collect();
        let (lent_before, _) = allocators::lent_and_made();
        for round in 0..4u8 {
            // SAFETY: mapped buffers of 64 KiB, idle.
            unsafe {
                std::ptr::write_bytes(from_data, round + 1, 1 << 16);
                std::ptr::write_bytes(to_data, 0, 1 << 16);
            }
            for (i, l) in lists.iter().enumerate() {
                // SAFETY: an open list (a parked one opens here); live buffers.
                unsafe { l.list.CopyBufferRegion(&to, i as u64 * 256, &from, i as u64 * 256, 256) };
                l.list.close().unwrap();
                assert!(!l.list.dormant());
            }
            let all: Vec<&HostList> = lists.iter().collect();
            run(&queue, &fence, u64::from(round) + 1, &all);
            for i in 0..3 {
                // SAFETY: the mapped buffer, after the run.
                let got = unsafe { std::slice::from_raw_parts(to_data.add(i * 256), 256) };
                assert!(got.iter().all(|&b| b == round + 1), "round {round}, list {i}");
            }
            for l in &lists {
                // SAFETY: what it recorded ran.
                unsafe { l.list.park() }.unwrap();
                assert!(l.list.dormant());
            }
        }
        // Parked, then submitted without a command: opened and closed empty.
        run(&queue, &fence, 5, &[&lists[0]]);
        // SAFETY: it ran.
        unsafe { lists[0].list.park() }.unwrap();
        let (lent_after, made) = allocators::lent_and_made();
        eprintln!("allocators lent by the ring {}, made {made}", lent_after - lent_before);
        assert!(lent_after - lent_before >= 9, "rounds 1-3 record into allocators the ring lends: {lent_before} -> {lent_after}");
        // SAFETY: a plain query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }

    /// With the ring off, parking is a reset: the list keeps its allocator
    /// and is open at once.
    #[test]
    fn with_the_ring_off_a_parked_list_keeps_its_allocator() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(host) = host() else {
            return;
        };
        let _ring = Forced::new(false);
        let (queue, fence) = queue(host);
        let list = host.new_list().unwrap();
        list.list.close().unwrap();
        run(&queue, &fence, 1, &[&list]);
        // SAFETY: it ran.
        unsafe { list.list.park() }.unwrap();
        assert!(!list.list.dormant());
        list.list.close().unwrap();
        run(&queue, &fence, 2, &[&list]);
    }
}

