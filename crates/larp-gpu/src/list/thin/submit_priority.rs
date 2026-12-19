//! Temporary priority for the submitter only while it translates a required
//! recording inline. Adapted from NeoVI 8a7160c (GPL-3.0-or-later).
use std::marker::PhantomData;

pub(super) struct Boost {
    previous: Option<i32>,
    // A pseudo-handle refers to the current thread. Never restore on another.
    _same_thread: PhantomData<*mut ()>,
}

#[cfg(any(windows, test))]
fn prior_level(previous: i32, target: i32) -> Option<i32> {
    (previous != i32::MAX && previous < target).then_some(previous)
}

impl Boost {
    pub(super) fn begin(enabled: bool) -> Self {
        Self {
            previous: enabled.then(raise).flatten(),
            _same_thread: PhantomData,
        }
    }
}

impl Drop for Boost {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            restore(previous);
        }
    }
}

#[cfg(windows)]
fn raise() -> Option<i32> {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    // SAFETY: the pseudo-handle is valid on this thread; calls are synchronous.
    unsafe {
        let thread = GetCurrentThread();
        let previous = prior_level(GetThreadPriority(thread), THREAD_PRIORITY_ABOVE_NORMAL)?;
        (SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL) != 0).then_some(previous)
    }
}

#[cfg(windows)]
fn restore(previous: i32) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
    // SAFETY: Boost cannot be sent to another thread.
    unsafe { SetThreadPriority(GetCurrentThread(), previous) };
}

#[cfg(not(windows))]
fn raise() -> Option<i32> { None }

#[cfg(not(windows))]
fn restore(_previous: i32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nexus_inline_submitter_only_raises_lower_valid_priority() {
        assert_eq!(prior_level(-1, 1), Some(-1));
        assert_eq!(prior_level(0, 1), Some(0));
        assert_eq!(prior_level(1, 1), None);
        assert_eq!(prior_level(2, 1), None);
        assert_eq!(prior_level(i32::MAX, 1), None);
        assert!(Boost::begin(false).previous.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn nexus_inline_submitter_restores_priority_and_nested_boost_does_not_lower_it() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, SetThreadPriority};
        std::thread::spawn(|| {
            // SAFETY: all priority operations are on this test's own thread.
            unsafe {
                let thread = GetCurrentThread();
                assert_ne!(SetThreadPriority(thread, -1), 0);
                let outer = Boost::begin(true);
                assert_eq!(GetThreadPriority(thread), 1);
                let inner = Boost::begin(true);
                assert!(inner.previous.is_none());
                drop(inner);
                assert_eq!(GetThreadPriority(thread), 1);
                drop(outer);
                assert_eq!(GetThreadPriority(thread), -1);
            }
        }).join().unwrap();
    }
}
