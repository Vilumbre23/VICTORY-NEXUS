use std::time::Duration;

/// One successful fallback request per swap chain. A failed Win32 post can
/// be retried on one later long return, never in the current Present.
#[derive(Default)]
pub(super) struct PresentFallback {
    attempts: u8,
    posted: bool,
}

impl PresentFallback {
    pub(super) fn after_present(
        &mut self,
        duration: Duration,
        eligible: impl FnOnce() -> bool,
        enqueue: impl FnOnce() -> bool,
    ) -> bool {
        const STALL: Duration = Duration::from_secs(1);
        const MAX_ATTEMPTS: u8 = 2;
        if duration < STALL || self.posted || self.attempts >= MAX_ATTEMPTS || !eligible() {
            return false;
        }
        self.attempts += 1;
        self.posted = enqueue();
        self.posted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nexus_present_fallback_ignores_ordinary_and_ineligible_returns() {
        let mut fallback = PresentFallback::default();
        assert!(!fallback.after_present(Duration::from_millis(999), || panic!(), || panic!()));
        assert!(!fallback.after_present(Duration::from_secs(3), || false, || panic!()));
        assert!(fallback.after_present(Duration::from_secs(1), || true, || true));
    }

    #[test]
    fn nexus_present_fallback_queues_once_even_if_stalls_continue() {
        let mut fallback = PresentFallback::default();
        assert!(fallback.after_present(Duration::from_secs(3), || true, || true));
        assert!(!fallback.after_present(Duration::from_secs(3), || panic!(), || panic!()));
    }

    #[test]
    fn nexus_present_fallback_retries_a_rejected_post_only_once() {
        let long = Duration::from_secs(2);
        let mut fallback = PresentFallback::default();
        assert!(!fallback.after_present(long, || true, || false));
        assert!(fallback.after_present(long, || true, || true));
        assert!(!fallback.after_present(long, || true, || panic!()));

        let mut failed = PresentFallback::default();
        assert!(!failed.after_present(long, || true, || false));
        assert!(!failed.after_present(long, || true, || false));
        assert!(!failed.after_present(long, || panic!(), || panic!()));
    }
}
