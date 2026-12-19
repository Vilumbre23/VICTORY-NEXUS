//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

pub mod mip_limits;

/// The same opt-in threshold for Thin, streaming and Subrender. Wall
/// intervals on different threads may overlap; never sum these into dt.
pub(crate) fn trace_us() -> u64 {
    static US: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *US.get_or_init(|| std::env::var("LARP_THIN_TRACE_MS").ok()
        .and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0).saturating_mul(1000))
}

#[derive(Clone, Copy, Debug)]
pub enum WorkPhase {
    StorageEnqueue,
    StorageReadDecode,
    StorageLanding,
    Subrender,
    ThinExternal,
}

#[must_use]
pub struct WorkTimer {
    phase: WorkPhase,
    frame: u64,
    started: Instant,
    threshold: u64,
}

impl WorkPhase {
    #[inline]
    pub fn start(self) -> Option<WorkTimer> {
        let threshold = trace_us();
        (threshold != 0).then(|| WorkTimer {
            phase: self, frame: current(), started: Instant::now(), threshold,
        })
    }
}

fn admit_slow_sample(us: u64, threshold: u64, budget: &AtomicU64) -> bool {
    threshold != 0 && us >= threshold && budget.fetch_add(1, Ordering::Relaxed) < 32
}

impl Drop for WorkTimer {
    fn drop(&mut self) {
        static SAMPLES: [AtomicU64; WorkPhase::ThinExternal as usize + 1] = [const { AtomicU64::new(0) }; _];
        let elapsed_us = self.started.elapsed().as_micros() as u64;
        if admit_slow_sample(elapsed_us, self.threshold, &SAMPLES[self.phase as usize]) {
            tracing::info!(phase = ?self.phase, start_frame = self.frame, frame = current(),
                elapsed_us, "NEXUS slow frame work");
        }
    }
}

#[test]
fn nexus_phase_sampling_spends_only_the_slow_phase_budget() {
    let counter = AtomicU64::new(0);
    assert!(!admit_slow_sample(100000, 0, &counter));
    assert!(!admit_slow_sample(39999, 40000, &counter));
    for i in 0..50 {
        assert_eq!(admit_slow_sample(40000, 40000, &counter), i < 32);
    }
}

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);
/// Final spin-wait margin before a frame-wait deadline (`1.5 ms`), absorbing
/// Windows `sleep()` timer overshoot (~0.5–1.5 ms) for smooth 30/40/60 FPS cap
/// frame pacing.
const SPIN_MARGIN: Duration = Duration::from_micros(1500);

/// Splits a wait duration into `(coarse_sleep, spin_tail)`: sleeps up to
/// [`SPIN_MARGIN`] before the deadline and spins the remaining tail.
fn sleep_spin_split(wait: Duration) -> (Duration, Duration) {
    if wait.is_zero() {
        return (Duration::ZERO, Duration::ZERO);
    }
    if wait > SPIN_MARGIN {
        (wait - SPIN_MARGIN, SPIN_MARGIN)
    } else {
        (Duration::ZERO, wait)
    }
}

/// Absolute deadline, adapted from VODKA 0.7.7. Do not sleep again
/// for time that elapsed between planning a frame wait and reaching it.
fn wait_until(deadline: Instant, mut now: impl FnMut() -> Instant, sleep: impl FnOnce(Duration)) -> Duration {
    let began = now();
    let (coarse, _) = sleep_spin_split(deadline.saturating_duration_since(began));
    if !coarse.is_zero() {
        sleep(coarse);
    }
    let mut end = began;
    if end < deadline {
        end = now();
        while end < deadline {
            std::hint::spin_loop();
            end = now();
        }
    }
    end.saturating_duration_since(began)
}

fn wait_from(observed: Instant, wait: Duration) -> Duration {
    if wait.is_zero() {
        return Duration::ZERO;
    }
    observed.checked_add(wait).map_or(Duration::ZERO, |deadline| {
        wait_until(deadline, Instant::now, std::thread::sleep)
    })
}

struct Clock {
    start: Instant,
    interval: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

// Change the cap and restart the clock under the same lock. A concurrent
// SetFrameIntervalX must not restore an interval chosen before an F10 edit.
#[derive(Default)]
struct FrameClock {
    timer: Option<Clock>,
    configured_fps: Option<u32>,
    live: Option<(Duration, u64)>,
    mip_sample: Option<mip_limits::Sample>,
}

static CLOCK: Mutex<FrameClock> = Mutex::new(FrameClock {
    timer: None,
    configured_fps: None,
    live: None,
    mip_sample: None,
});
static FRAME: AtomicU64 = AtomicU64::new(0);

/// Remember the effective setting at boot without starting the title's clock.
pub fn configure_fps(fps: Option<u32>) {
    clock().configured_fps = fps;
}

/// Apply a live F10 cap immediately, including the title's commit window.
pub fn apply_live_fps(fps: Option<u32>) {
    clock().apply(fps, None, current());
}

/// Returning to the title's own value still needs the brief commit
/// protection, but must not leave a configured cap behind.
pub fn restore_title_fps(fps: Option<u32>) {
    clock().apply(None, fps, current());
}

impl FrameClock {
    fn apply(&mut self, configured: Option<u32>, title: Option<u32>, frame: u64) {
        let had_override = self.configured_fps.is_some_and(|fps| fps > 0);
        self.configured_fps = configured;
        let Some(fps) = configured.or(title).filter(|&f| f > 0) else {
            self.live = None;
            // Returning to Auto with no known title rate must not leave
            // the previous user cap running until a display commit.
            if configured.is_none() && had_override {
                self.configure_interval(SIXTIETH);
            }
            return;
        };
        let us = (1_000_000u64 + u64::from(fps) / 2) / u64::from(fps);
        let interval = Duration::from_micros(us);
        // The title reads the previous value just before committing the
        // changed settings block. Absorb stale requests for four frames (#219).
        self.live = Some((interval, frame.saturating_add(4)));
        self.restart(interval);
        tracing::info!(fps, ?interval, "frame interval: applied live frame_rate setting");
    }

    fn restart(&mut self, interval: Duration) {
        // A new interval starts from now, after the last tick handed out.
        let first = LAST.iter().map(|t| t.load(Ordering::Relaxed)).max().unwrap_or(0);
        self.timer = Some(Clock { start: Instant::now(), interval, first });
    }

    // Repeated display commits often repeat the same interval. Restarting
    // the clock on each of them discards the current phase and can insert
    // an extra wait even though the cap has not changed.
    fn configure_interval(&mut self, interval: Duration) -> bool {
        if self.timer.as_ref().is_none_or(|clock| clock.interval != interval) {
            self.restart(interval);
            true
        } else {
            false
        }
    }

    fn effective_interval_us(&self, asked_us: u32, frame: u64) -> Duration {
        if let Some((interval, until)) = self.live && frame <= until {
            return interval;
        }
        // Adapted from @Anon0ne's #1073. Series S can request 60 Hz for a
        // configured 40 FPS at boot and on later display commits (#1023).
        match asked_us {
            16_667 if self.configured_fps == Some(40) => Duration::from_micros(25_000),
            0 => SIXTIETH,
            us => Duration::from_micros(u64::from(us)),
        }
    }
}

fn clock() -> std::sync::MutexGuard<'static, FrameClock> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let (interval, changed) = {
        let mut clock = clock();
        let interval = clock.effective_interval_us(length, current());
        (interval, clock.configure_interval(interval))
    };
    if changed {
        tracing::info!(?interval, asked_us = length, "frame interval: changed by the title");
    }
    S_OK
}

// The title can request 16,667 us even with a higher frame_rate override.
// Measure host headroom without changing its settings or simulation step.
// Only full waits are synthetic. Polls keep their original timeout and
// TOKEN_ON_TIMEOUT behavior, and a successful wait still consumes one tick.
#[cfg(feature = "replay")]
fn diagnostic_wait(unpaced: bool, blocking: bool, wait: Duration) -> Duration {
    if unpaced && blocking { Duration::ZERO } else { wait }
}

#[cfg(feature = "replay")]
fn unpaced() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| {
        let active = std::env::var("LARP_REPLAY_UNPACED").as_deref() == Ok("1");
        if active {
            tracing::warn!("CPU diagnostic: bypassing blocking frame-event waits, title simulation unchanged");
        }
        active
    })
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

/// The next tick after now and after the last one a wait for `kind` ended
/// on (an event happens once per tick: a wait woken a little early must not
/// let the next one end on the same tick), and how long until it.
fn next_tick(kind: u32) -> TickPlan {
    let mut clock = clock();
    let c = clock.timer.get_or_insert_with(|| Clock {
        start: Instant::now(),
        interval: SIXTIETH,
        first: 0,
    });
    let observed = Instant::now();
    let elapsed = observed.saturating_duration_since(c.start).as_nanos();
    let interval = c.interval.as_nanos().max(1);
    let previous = last(kind).load(Ordering::Relaxed);
    let tick = c.first.saturating_add(u64::try_from(elapsed / interval + 1).unwrap_or(u64::MAX))
        .max(previous.saturating_add(1));
    let at = u128::from(tick - c.first) * interval;
    (
        tick,
        Duration::from_nanos(u64::try_from(at.saturating_sub(elapsed)).unwrap_or(u64::MAX)),
        c.interval,
        previous,
        observed,
    )
}

// Only a blocking wait may consume a missed tick immediately. Polls
// retain their timeout contract and never borrow the blocking shortcut.
fn catch_up_tick(tick: u64, wait: Duration, limit: Duration, last: u64, poll: bool) -> (u64, Duration) {
    if !poll && limit >= wait && tick > last.saturating_add(1) {
        (tick - 1, Duration::ZERO)
    } else {
        (tick, wait)
    }
}

/// Claim a tick when it actually becomes available. Other waiters may
/// have predicted the same tick without holding the clock over a sleep.
fn claim_tick(last: &AtomicU64, tick: u64) -> bool {
    last.fetch_max(tick, Ordering::Relaxed) < tick
}

type TickPlan = (u64, Duration, Duration, u64, Instant);

fn finish_wait(
    first: TickPlan,
    limit: Duration,
    poll: bool,
    last: &AtomicU64,
    mut next: impl FnMut() -> TickPlan,
    mut sleep: impl FnMut(Instant, Duration) -> Duration,
    mut adjust: impl FnMut(Duration) -> Duration,
) -> (HRESULT, Duration, u64) {
    let started = first.4;
    let mut plan = first;
    let mut blocked = Duration::ZERO;
    loop {
        let (tick, wait, _, previous, observed) = plan;
        let elapsed = observed.saturating_duration_since(started);
        let remaining = limit.saturating_sub(elapsed);
        let (tick, wait) = catch_up_tick(tick, wait, remaining, previous, poll);
        let wait = adjust(wait);
        blocked += sleep(observed, wait.min(remaining));
        if wait > remaining {
            return (TIMEOUT, blocked, tick);
        }
        if claim_tick(last, tick) {
            return (S_OK, blocked, tick);
        }
        // Start the next plan from the current clock, but do not hand a
        // losing waiter a fresh timeout or turn a poll into a blocking wait.
        plan = next();
        if plan.4.saturating_duration_since(started) >= limit {
            return (TIMEOUT, blocked, tick);
        }
    }
}

/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    larp_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    // Use one clock snapshot for the tick, interval and last observed
    // event. A concurrent FPS setting must not classify this old tick
    // using a different interval.
    let first = next_tick(kind);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    let poll = limit < first.2;
    let _timed = crate::framewaits::call(if poll {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    // A blocking wait for an event that has happened since the last wait
    // for it ended (a frame took longer than a tick) ends at once, on the
    // tick that passed: sleeping on to the next one cost 17 ms of every
    // 730 ms frame (one run: "2.0 frame waits sleeping 16.8 ms"). Polls (a
    // time-out shorter than a tick) answer as before.
    #[cfg(feature = "replay")]
    let adjust = |wait| diagnostic_wait(unpaced(), !poll, wait);
    #[cfg(not(feature = "replay"))]
    let adjust = |wait| wait;
    let (hr, blocked, _tick) = finish_wait(first, limit, poll, last(kind), || next_tick(kind), wait_from, adjust);
    let wait_us = blocked.as_micros() as u64;
    crate::framewaits::slept(wait_us);
    crate::host::note_hitch_us(crate::host::HITCH_FRAME_WAIT, wait_us);
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait_us);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        larp_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::cardmem::pressure_tick(frame);
        mip_limits::frame();
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick = _tick,
        wait_us,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "replay")]
    #[test]
    fn unpaced_probe_leaves_poll_timeouts_and_normal_waits_alone() {
        for wait in [Duration::ZERO, Duration::from_nanos(100), SIXTIETH, Duration::from_secs(2)] {
            assert_eq!(diagnostic_wait(false, false, wait), wait);
            assert_eq!(diagnostic_wait(false, true, wait), wait);
            assert_eq!(diagnostic_wait(true, false, wait), wait);
            assert_eq!(diagnostic_wait(true, true, wait), Duration::ZERO);
        }
    }

    #[test]
    fn sleep_spin_split_keeps_zero_overhead_and_caps_spin_tail_at_1500us() {
        assert_eq!(sleep_spin_split(Duration::ZERO), (Duration::ZERO, Duration::ZERO));
        assert_eq!(
            sleep_spin_split(Duration::from_micros(500)),
            (Duration::ZERO, Duration::from_micros(500))
        );
        assert_eq!(
            sleep_spin_split(Duration::from_micros(1500)),
            (Duration::ZERO, Duration::from_micros(1500))
        );
        assert_eq!(
            sleep_spin_split(Duration::from_micros(1501)),
            (Duration::from_micros(1), Duration::from_micros(1500))
        );
        assert_eq!(
            sleep_spin_split(SIXTIETH),
            (Duration::from_micros(16_667 - 1500), Duration::from_micros(1500))
        );

        let t0 = Instant::now();
        assert_eq!(wait_from(t0, Duration::ZERO), Duration::ZERO);
        assert!(t0.elapsed() < Duration::from_millis(5));

        assert_eq!(wait_from(t0, Duration::MAX), Duration::ZERO);
    }

    #[test]
    fn nexus_absolute_deadline_does_not_repeat_sleep_after_preemption() {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(16);
        assert_eq!(wait_until(deadline, || start + Duration::from_millis(20), |_| panic!("late wait must not sleep")), Duration::ZERO);
        let time = std::cell::Cell::new(start + Duration::from_millis(10));
        let blocked = wait_until(deadline, || time.get(), |coarse| {
            assert_eq!(coarse, Duration::from_micros(4500));
            time.set(deadline + Duration::from_millis(1));
        });
        assert_eq!(blocked, Duration::from_millis(7));
    }

    #[test]
    fn nexus_missed_tick_catchup_never_changes_poll_or_short_timeout() {
        let wait = Duration::from_millis(5);
        assert_eq!(catch_up_tick(9, wait, SIXTIETH, 5, false), (8, Duration::ZERO));
        assert_eq!(catch_up_tick(9, wait, wait, 5, true), (9, wait));
        assert_eq!(catch_up_tick(9, wait, Duration::from_millis(1), 5, false), (9, wait));
        assert_eq!(catch_up_tick(9, wait, SIXTIETH, 8, false), (9, wait));
    }

    #[test]
    fn nexus_competing_frame_waits_cannot_consume_the_same_tick() {
        let m = Duration::from_millis;
        let start = Instant::now();
        let last = AtomicU64::new(6);
        let first = (7, m(2), m(5), 6, start);
        let (hr, slept, tick) = finish_wait(first, m(12), false, &last, || unreachable!(), |_, d| d, |d| d);
        assert_eq!((hr, slept, tick), (S_OK, m(2), 7));

        let (hr, slept, tick) = finish_wait(first, m(12), false, &last,
            || (8, m(4), m(5), 7, start + m(3)), |_, d| d, |d| d);
        assert_eq!((hr, slept, tick), (S_OK, m(6), 8));
        assert_eq!(last.load(Ordering::Relaxed), 8);
    }

    #[test]
    fn nexus_frame_wait_collision_spends_only_the_original_poll_timeout() {
        let m = Duration::from_millis;
        let start = Instant::now();
        let last = AtomicU64::new(7);
        let first = (7, m(2), m(16), 6, start);
        let (hr, slept, _) = finish_wait(first, m(5), true, &last,
            || (8, m(10), m(16), 7, start + m(3)), |_, d| d, |d| d);
        assert_eq!((hr, slept), (TIMEOUT, m(4)));
        assert_eq!(last.load(Ordering::Relaxed), 7);
        let (hr, slept, _) = finish_wait(first, m(5), true, &last,
            || (8, m(10), m(16), 7, start + m(6)), |_, d| d, |d| d);
        assert_eq!((hr, slept), (TIMEOUT, m(2)));
        assert_eq!(last.load(Ordering::Relaxed), 7);
    }

    #[test]
    fn nexus_repeated_interval_preserves_clock_phase() {
        let mut clock = FrameClock::default();
        let start = Instant::now() - Duration::from_millis(100);
        clock.timer = Some(Clock { start, interval: SIXTIETH, first: 7 });
        assert!(!clock.configure_interval(SIXTIETH));
        let unchanged = clock.timer.as_ref().unwrap();
        assert_eq!(unchanged.start, start);
        assert_eq!(unchanged.first, 7);
        assert!(clock.configure_interval(Duration::from_millis(25)));
        let changed = clock.timer.as_ref().unwrap();
        assert!(changed.start > start);
        assert_eq!(changed.interval, Duration::from_millis(25));
    }

    #[test]
    fn live_fps_override_absorbs_stale_title_set_interval_during_commit() {
        let mut clock = FrameClock::default();
        clock.apply(Some(60), None, 100);
        assert_eq!(clock.effective_interval_us(33_333, 100), SIXTIETH);
        clock.apply(Some(30), None, 100);
        assert_eq!(clock.effective_interval_us(16_667, 104), Duration::from_micros(33_333));
        assert_eq!(clock.effective_interval_us(25_000, 105), Duration::from_millis(25));
    }

    #[test]
    fn configured_40_corrects_only_the_reported_interval_at_boot_and_later() {
        let clock = FrameClock { configured_fps: Some(40), ..Default::default() };
        assert!(clock.timer.is_none());
        assert_eq!(clock.effective_interval_us(16_667, 0), Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(0, 1), SIXTIETH);
        for us in [8_333, 16_666, 20_000, 25_000, 33_333, 50_000] {
            assert_eq!(clock.effective_interval_us(us, 100), Duration::from_micros(u64::from(us)));
        }
        assert_eq!(clock.effective_interval_us(16_667, 200), Duration::from_millis(25));
        for configured_fps in [None, Some(0), Some(20), Some(30), Some(45), Some(60)] {
            let clock = FrameClock { configured_fps, ..Default::default() };
            assert_eq!(clock.effective_interval_us(16_667, 0), SIXTIETH);
        }
    }

    #[test]
    fn nexus_auto_releases_old_cap_without_waiting_for_display_commit() {
        let mut clock = FrameClock::default();
        clock.apply(Some(40), None, 301);
        assert_eq!(clock.timer.as_ref().unwrap().interval, Duration::from_millis(25));
        clock.apply(None, None, 302);
        assert!(clock.live.is_none());
        let timer = clock.timer.as_ref().unwrap();
        assert_eq!(timer.interval, SIXTIETH);
        let start = timer.start;
        clock.apply(None, None, 303);
        assert_eq!(clock.timer.as_ref().unwrap().start, start);

        clock.apply(Some(60), None, 304);
        clock.apply(None, Some(30), 305);
        assert_eq!(clock.timer.as_ref().unwrap().interval, Duration::from_micros(33_333));
        assert_eq!(clock.configured_fps, None);
    }

    #[test]
    fn live_40_survives_display_commits_until_changed_or_cleared() {
        let mut clock = FrameClock::default();
        clock.apply(Some(40), None, 100);
        assert_eq!(clock.timer.as_ref().unwrap().interval, Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(33_333, 104), Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(33_333, 105), Duration::from_micros(33_333));
        assert_eq!(clock.effective_interval_us(16_667, 200), Duration::from_millis(25));
        clock.apply(Some(60), None, 201);
        assert_eq!(clock.effective_interval_us(25_000, 201), SIXTIETH);
        assert_eq!(clock.effective_interval_us(16_667, 300), SIXTIETH);
        clock.apply(Some(40), None, 301);
        clock.apply(None, None, 302);
        assert_eq!(clock.effective_interval_us(16_667, 302), SIXTIETH);
        clock.apply(Some(40), None, 303);
        clock.apply(None, Some(40), 304);
        assert_eq!(clock.effective_interval_us(16_667, 304), Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(16_667, 309), SIXTIETH);
    }
}
