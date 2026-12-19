//! Optional early preparation for large heap-view passes (VODKA #3595).
//! The ordinary ordered pass still rechecks every slot and publishes the
//! result. Keep this pool separate from refresh and translation workers.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

pub(crate) const MIN_SLOTS: usize = 512;
const CHUNK: usize = 8;
const HELPERS: usize = 2;
type Panic = Box<dyn std::any::Any + Send>;

struct Job {
    slots: Vec<(u32, u64)>,
    mirror: Box<dyn Fn(u32, u64) + Send + Sync>,
    next: AtomicUsize,
    done: Mutex<(usize, Option<Panic>)>,
    finished: Condvar,
}

impl Job {
    fn new(slots: Vec<(u32, u64)>, mirror: impl Fn(u32, u64) + Send + Sync + 'static) -> Self {
        Self {
            slots, mirror: Box::new(mirror), next: AtomicUsize::new(0),
            done: Mutex::new((0, None)), finished: Condvar::new(),
        }
    }

    fn work(&self) {
        // Publish once per participant, not once every eight slots.
        let mut completed = 0;
        let mut first_panic = None;
        loop {
            let start = self.next.fetch_add(CHUNK, Relaxed);
            if start >= self.slots.len() {
                break;
            }
            let end = (start + CHUNK).min(self.slots.len());
            // Optional work must not strand the pass if a mirror unwinds.
            // Finish other claimed chunks and propagate the panic only after joining.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for &(index, handle) in &self.slots[start..end] {
                    (self.mirror)(index, handle);
                }
            }));
            if let Err(panic) = result && first_panic.is_none() {
                first_panic = Some(panic);
            }
            completed += end - start;
        }
        if completed != 0 {
            // Publish only completed claims, including a panicking chunk.
            let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
            if done.1.is_none() {
                done.1 = first_panic;
            }
            done.0 += completed;
            if done.0 == self.slots.len() {
                self.finished.notify_all();
            }
        }
    }

    fn wait(&self) -> Option<Panic> {
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        let mut done = self.finished.wait_while(done, |done| done.0 < self.slots.len())
            .unwrap_or_else(|e| e.into_inner());
        done.1.take()
    }
}

#[derive(Default)]
struct Pool {
    posted: Condvar,
    job: Mutex<Option<Arc<Job>>>,
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(Pool::default)
}

fn start_helpers() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        for n in 0..HELPERS {
            if let Err(error) = std::thread::Builder::new().name(format!("larp-heap-pass-{n}")).spawn(|| {
                crate::host::disable_thread_power_throttling();
                let pool = pool();
                loop {
                    let guard = pool.job.lock().unwrap_or_else(|e| e.into_inner());
                    let guard = pool.posted.wait_while(guard, |job| {
                        job.as_ref().is_none_or(|job| job.next.load(Relaxed) >= job.slots.len())
                    }).unwrap_or_else(|e| e.into_inner());
                    let job = guard.as_ref().expect("published job").clone();
                    drop(guard);
                    job.work();
                }
            }) {
                tracing::warn!(%error, "heap pass helper unavailable; caller can process its chunks");
            }
        }
    });
}

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| crate::draw::opt_flag("LARP_HEAP_PASS_HELPERS"))
}

/// Caller holds the one heap-pass gate until this returns. The closure
/// owns its host heap, and the caller keeps the title heap live until all
/// workers that claimed a slot have finished their chunks.
pub(crate) fn premake(slots: Vec<(u32, u64)>, mirror: impl Fn(u32, u64) + Send + Sync + 'static) {
    if slots.len() < MIN_SLOTS {
        return;
    }
    start_helpers();
    let job = Arc::new(Job::new(slots, mirror));
    {
        let mut at = pool().job.lock().unwrap_or_else(|e| e.into_inner());
        debug_assert!(at.is_none());
        *at = Some(job.clone());
        pool().posted.notify_all();
    }
    job.work();
    let panic = job.wait();
    *pool().job.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if let Some(panic) = panic {
        std::panic::resume_unwind(panic);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nexus_heap_helpers_pool_can_publish_again_after_a_panic() {
        let slots = || (0..MIN_SLOTS as u32).map(|i| (i, u64::from(i))).collect();
        assert!(std::panic::catch_unwind(|| {
            premake(slots(), |i, _| assert_ne!(i, 21));
        }).is_err());
        let seen = Arc::new(AtomicUsize::new(0));
        let tally = seen.clone();
        premake(slots(), move |_, _| { tally.fetch_add(1, Relaxed); });
        assert_eq!(seen.load(Relaxed), MIN_SLOTS);
    }

    #[test]
    fn nexus_heap_helpers_claim_every_slot_exactly_once() {
        let seen = Arc::new((0..(MIN_SLOTS + 7)).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>());
        let counts = seen.clone();
        let job = Job::new(
            (0..seen.len() as u32).map(|i| (i, u64::from(i) + 1)).collect(),
            move |i, handle| {
                assert_eq!(handle, u64::from(i) + 1);
                counts[i as usize].fetch_add(1, Relaxed);
            },
        );
        std::thread::scope(|s| {
            for _ in 0..HELPERS {
                s.spawn(|| job.work());
            }
            job.work();
            assert!(job.wait().is_none());
        });
        assert!(seen.iter().all(|n| n.load(Relaxed) == 1));
    }

    #[test]
    fn nexus_heap_helpers_join_other_chunks_before_propagating_panic() {
        let finished = Arc::new(AtomicUsize::new(0));
        let count = finished.clone();
        let job = Job::new(
            (0..(4 * CHUNK) as u32).map(|i| (i, u64::from(i))).collect(),
            move |i, _| {
                assert_ne!(i, 0, "mirror failed");
                count.fetch_add(1, Relaxed);
            },
        );
        std::thread::scope(|s| {
            s.spawn(|| job.work());
            job.work();
            assert!(job.wait().is_some());
            assert_eq!(finished.load(Relaxed), 3 * CHUNK);
        });
    }
}
