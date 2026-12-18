//! Asynchronous paging for committed, read-only textures.
//! Adapted from iPixzl/larp, a0267cf.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

// Committed read-only textures can be created before paging completes.
// Submitted lists wait on the GPU. A descriptor rewritten in place may
// already be visible to an earlier list, so its writer waits on the CPU.
// Placed resources stay under their heap's existing residency policy.

// Keep a bounded reusable pool. A loading burst can retire thousands of
// requests; retaining one native fence per peak request for the lifetime
// of the process is unnecessary. Live pending requests are never capped.
const FREE_FENCE_CAP: usize = 256;

fn reusable_fence(free: usize, value: u64) -> bool {
    free < FREE_FENCE_CAP && value < u64::MAX - 1
}

#[test]
fn nexus_residency_free_fences_are_bounded_and_never_wrap() {
    assert!(reusable_fence(FREE_FENCE_CAP - 1, 1));
    assert!(!reusable_fence(FREE_FENCE_CAP, 1));
    assert!(!reusable_fence(0, u64::MAX - 1));
    assert!(!reusable_fence(0, u64::MAX));
}

struct PagingFence {
    fence: ID3D12Fence,
    value: u64,
}

/// Keep the resource alive until its fence signals. Record a wait only
/// once per queue, even across concurrent command list submissions.
struct Pending {
    _resource: ID3D12Resource,
    fence: ID3D12Fence,
    value: u64,
    // Hold queue references until paging completes; a recycled COM address
    // must not make a new queue look as if it has already waited.
    // Graphics and compute ordinarily fit inline. Additional queues spill
    // without imposing a cap or losing the COM identity references.
    waited: smallvec::SmallVec<[ID3D12CommandQueue; 2]>,
}

struct Paging {
    /// Fences whose last signal came, for the next enqueue (one fence per
    /// enqueue in flight: the paging queue need not signal them in order).
    free: Vec<PagingFence>,
    pending: crate::host::FastMap<usize, Pending>,
}

// VODKA owns one device for the lifetime of the process.
static DEVICE: OnceLock<Option<ID3D12Device3>> = OnceLock::new();
static PAGING: LazyLock<Mutex<Paging>> = LazyLock::new(|| Mutex::new(Paging {
    free: Vec::new(),
    pending: crate::host::FastMap::default(),
}));

/// Entries in [`Paging::pending`]: 0 lets [`gate`] and [`settle`] go by
/// without the lock.
static PENDING: AtomicU64 = AtomicU64::new(0);

/// Textures made resident asynchronously, enqueues refused, CPU waits in
/// [`settle`], queue waits put by [`gate`].
static ASYNC_COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn paging() -> std::sync::MutexGuard<'static, Paging> {
    PAGING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A resource created with CREATE_NOT_RESIDENT must be enqueued before
/// publication. Older drivers keep the resident creation path.
pub(crate) fn texture_heap_flag(device: &ID3D12Device) -> D3D12_HEAP_FLAGS {
    let paging = DEVICE.get_or_init(|| {
        if !crate::perf_flags::async_resident() {
            return None;
        }
        device
            .cast::<ID3D12Device3>()
            .map_err(|err| {
                tracing::info!(%err, "ID3D12Device3 unavailable, using synchronous texture residency");
            })
            .ok()
    });
    if paging.is_some() {
        D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT
    } else {
        D3D12_HEAP_FLAG_NONE
    }
}

/// Hands `resource`, created not resident ([`texture_heap_flag`]), to the
/// paging queue. `false` where that was refused: the caller lets it go and
/// creates it resident, as before.
pub(crate) fn enqueue(device: &ID3D12Device, resource: &ID3D12Resource) -> bool {
    let Ok(pageable) = resource.cast::<ID3D12Pageable>() else {
        return false;
    };
    let Some(Some(paging_device)) = DEVICE.get() else {
        return false;
    };
    // Creation and enqueue can enter the driver. Keep them out of the lock
    // used by queue submission. The caller has yet to publish the texture.
    // Loading may enqueue thousands of textures before the next submission.
    // Reap completed paging work here too, instead of retaining all those
    // resources and allocating a fence for every enqueue.
    let mut retired = smallvec::SmallVec::new();
    let free = {
        let mut p = paging();
        // Scan periodically rather than polling the whole in-flight set
        // for every texture in a burst.
        static ENQUEUES: AtomicU64 = AtomicU64::new(0);
        if ENQUEUES.fetch_add(1, Ordering::Relaxed).is_multiple_of(32) && !prune(&mut p, &mut retired) {
            drop(p);
            crate::host::fail(format_args!("device removed while reaping texture residency"));
        }
        p.free.pop()
    };
    drop(retired);
    let mut f = match free {
        Some(f) => f,
        // SAFETY: a plain creation.
        None => match unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) } {
            Ok(fence) => PagingFence { fence, value: 0 },
            Err(_) => {
                ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
                return false;
            }
        },
    };
    let Some(value) = f.value.checked_add(1).filter(|&v| v != u64::MAX) else {
        ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
        return false;
    };
    // SAFETY: a live pageable of the device and a fence of ours, used by
    // this enqueue alone; the paging queue signals `value` once it is resident.
    let asked = unsafe { paging_device.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &[Some(pageable)], &f.fence, value) };
    let mut p = paging();
    if let Err(e) = asked {
        if reusable_fence(p.free.len(), f.value) {
            p.free.push(f);
            drop(p);
        } else {
            // Native fence destruction can enter the driver.
            drop(p);
            drop(f);
        }
        ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!(error = %e, "residency: EnqueueMakeResident refused; that texture made resident at its creation (said once)");
        }
        return false;
    }
    f.value = value;
    // Each newly created texture is enqueued once before publication.
    let key = resource.as_raw() as usize;
    let previous = p.pending.insert(key, Pending {
        _resource: resource.clone(),
        fence: f.fence,
        value,
        waited: smallvec::SmallVec::new(),
    });
    debug_assert!(previous.is_none(), "new texture enqueued twice");
    PENDING.store(p.pending.len() as u64, Ordering::Release);
    drop(p);
    drop(previous);
    ASYNC_COUNTS[0].fetch_add(1, Ordering::Relaxed);
    true
}

/// Takes the entries whose fence came out of the table, their fences back
/// for the next enqueues.
fn prune(p: &mut Paging, retired: &mut smallvec::SmallVec<[Pending; 4]>) -> bool {
    let Paging { free, pending } = p;
    let mut removed = false;
    for (_, done) in pending.extract_if(|_, e| {
        // SAFETY: a plain query (`u64::MAX` once the device is removed).
        let completed = unsafe { e.fence.GetCompletedValue() };
        if completed == u64::MAX {
            removed = true;
            return false;
        }
        if completed < e.value {
            return false;
        }
        if reusable_fence(free.len(), e.value) {
            free.push(PagingFence { fence: e.fence.clone(), value: e.value });
        }
        true
    }) {
        retired.push(done);
    }
    PENDING.store(p.pending.len() as u64, Ordering::Release);
    !removed
}

/// Submit a host command list batch behind pending texture paging work.
///
/// # Safety
/// The lists must be closed, valid for this queue, and their resources
/// kept alive until the GPU completes the batch.
pub(crate) unsafe fn execute(queue: &ID3D12CommandQueue, lists: &[Option<ID3D12CommandList>]) {
    gate(queue);
    // SAFETY: the caller meets ExecuteCommandLists' requirements.
    unsafe { queue.ExecuteCommandLists(lists) };
}

fn gate(queue: &ID3D12CommandQueue) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut retired = smallvec::SmallVec::new(); // Release COM references outside the paging lock.
    let key = queue.as_raw() as usize;
    let mut p = paging();
    // Another submitter may have drained the table while we acquired the lock.
    if p.pending.is_empty() {
        return;
    }
    if !prune(&mut p, &mut retired) {
        drop(p);
        crate::host::fail(format_args!("device removed before texture residency gate"));
    }
    if p.pending.is_empty() {
        drop(p);
        drop(retired);
        return;
    }
    let mut fallback = smallvec::SmallVec::<[(ID3D12Fence, u64); 4]>::new();
    for e in p.pending.values_mut() {
        if e.waited.iter().any(|q| q.as_raw() as usize == key) {
            continue;
        }
        // SAFETY: our queue and a fence of ours.
        match unsafe { queue.Wait(&e.fence, e.value) } {
            Ok(()) => {
                e.waited.push(queue.clone());
                ASYNC_COUNTS[3].fetch_add(1, Ordering::Relaxed);
            }
            Err(err) => {
                // Never submit a reference to memory that is still being paged in.
                fallback.push((e.fence.clone(), e.value));
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    tracing::warn!(error = %err, "residency: a queue could not be told to wait for a texture's residency (said once)");
                }
            }
        }
    }
    drop(p);
    // Completed paging requests must not retain their resources during a
    // potentially long CPU fallback for unrelated requests.
    drop(retired);
    for (fence, value) in fallback {
        wait_for(&fence, value);
    }
}

/// Before a view of `resource` is written where a list already sent may
/// read it: waits (on this thread) until the resource is resident, if its
/// residency is still pending.
pub(crate) fn settle(resource: &ID3D12Resource) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let key = resource.as_raw() as usize;
    let wait = {
        let p = paging();
        // A descriptor update cares only about its own texture. Do not
        // query every unrelated paging fence on this frequent path.
        // Enqueue and gate still reclaim completed requests.
        p.pending
            .get(&key)
            .map(|e| (e.fence.clone(), e.value))
    };
    if let Some((fence, value)) = wait {
        let completed = unsafe { fence.GetCompletedValue() };
        if completed == u64::MAX {
            crate::host::fail(format_args!("device removed before texture descriptor update"));
        }
        if completed >= value {
            retire_settled(key, &fence, value);
            return;
        }
        ASYNC_COUNTS[2].fetch_add(1, Ordering::Relaxed);
        let _zone = larp_tracy::zone!("residency: a view waits for its texture");
        wait_for(&fence, value);
        retire_settled(key, &fence, value);
    }
}

/// Reclaim the exact paging request observed by settle. A concurrent gate
/// may already have retired it and recycled its fence; never retire a new
/// request on the strength of an older completion observation.
fn retire_settled(key: usize, fence: &ID3D12Fence, value: u64) {
    let mut p = paging();
    if !p.pending.get(&key).is_some_and(|e| {
        e.value == value && e.fence.as_raw() == fence.as_raw()
    }) {
        return;
    }
    let Some(done) = p.pending.remove(&key) else { return; };
    if reusable_fence(p.free.len(), value) {
        p.free.push(PagingFence { fence: done.fence.clone(), value });
    }
    PENDING.store(p.pending.len() as u64, Ordering::Release);
    drop(p);
    drop(done);
}

// A null-event wait can block forever inside the driver. Poll only on
// the uncommon CPU fallback path, never pretend a timed-out fence completed.
fn wait_for(fence: &ID3D12Fence, value: u64) {
    let began = std::time::Instant::now();
    let mut polls = 0u32;
    let mut warned = false;
    loop {
        let completed = unsafe { fence.GetCompletedValue() };
        if completed == u64::MAX {
            crate::host::fail(format_args!("device removed during texture residency wait"));
        }
        if completed >= value {
            return;
        }
        let elapsed = began.elapsed();
        if elapsed >= std::time::Duration::from_secs(60) {
            crate::host::fail(format_args!("texture residency fence {value} stalled for 60 seconds (completed {completed})"));
        }
        if !warned && elapsed >= std::time::Duration::from_secs(2) {
            warned = true;
            tracing::warn!(value, completed, "residency: CPU wait exceeds two seconds");
        }
        if polls < 32 {
            polls += 1;
            std::thread::yield_now();
        } else {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// For the line of `crate::made`: textures made resident asynchronously,
/// enqueues refused, views that waited, queue waits.
pub(crate) fn async_counts() -> [u64; 4] {
    ASYNC_COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed))
}
