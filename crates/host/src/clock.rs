//! The clock the reconnect loop waits on. Production sleeps for real; a test that drops a connection and expects it back would
//! otherwise wait through the backoff (1, 2, 4, 8, 15 s ...) and, when the first attempts fail, for tens of seconds more than it
//! does on a quiet run. `SkippingClock` returns from `sleep` at once and counts the time as passed, so the backoff and the
//! give-up deadline behave as they would but no test waits for them.

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
#[cfg(any(test, not(unix)))]
use std::time::Instant;

use crate::Locked as _;

pub trait Clock: Send + Sync {
    /// Time since some fixed moment, the time the machine slept included.
    fn now(&self) -> Duration;
    /// Returns once `duration` has passed, so right after the machine wakes when it slept through the rest.
    fn sleep(&self, duration: Duration);
}

/// Real time.
pub struct SystemClock;

/// `Instant` stops while a Mac or a Linux machine sleeps.
#[cfg(unix)]
fn since_boot() -> Duration {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const SLEEP_COUNTS: libc::clockid_t = libc::CLOCK_BOOTTIME;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const SLEEP_COUNTS: libc::clockid_t = libc::CLOCK_MONOTONIC;
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `now` is a valid timespec to write to; the clock exists on every system the app runs on.
    unsafe { libc::clock_gettime(SLEEP_COUNTS, &mut now) };
    Duration::new(now.tv_sec.unsigned_abs(), u32::try_from(now.tv_nsec).unwrap_or(0))
}

/// The performance counter behind `Instant` goes on while Windows sleeps.
#[cfg(not(unix))]
fn since_boot() -> Duration {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    START.elapsed()
}

/// How often a sleeping thread looks at the clock: a thread's own sleep does not count the time the machine slept.
const LOOK_EVERY: Duration = Duration::from_millis(500);

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        since_boot()
    }

    fn sleep(&self, duration: Duration) {
        let until = self.now() + duration;
        while let Some(left) = until.checked_sub(self.now()).filter(|left| !left.is_zero()) {
            std::thread::sleep(left.min(LOOK_EVERY));
        }
    }
}

/// Time that moves forward by what was slept instead of waiting for it.
#[derive(Default)]
pub struct SkippingClock {
    skipped: Mutex<Duration>,
}

impl Clock for SkippingClock {
    fn now(&self) -> Duration {
        since_boot() + *self.skipped.locked()
    }

    fn sleep(&self, duration: Duration) {
        *self.skipped.locked() += duration;
        std::thread::yield_now();
    }
}

static ACTIVE: RwLock<Option<Arc<dyn Clock>>> = RwLock::new(None);

/// The clock reconnecting uses: real time unless [`use_skipping_clock`] was called.
pub(crate) fn current() -> Arc<dyn Clock> {
    ACTIVE.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or_else(|| Arc::new(SystemClock))
}

/// For tests of the whole application: every reconnecting connection of this process stops waiting for its backoff.
pub fn use_skipping_clock() {
    *ACTIVE.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(SkippingClock::default()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skipping_clock_counts_a_sleep_as_passed_without_waiting() {
        let clock = SkippingClock::default();
        let (before, started) = (clock.now(), Instant::now());
        clock.sleep(Duration::from_secs(3600));
        assert!(clock.now() - before >= Duration::from_secs(3600));
        assert!(started.elapsed() < Duration::from_secs(3600), "it returned at once");
    }

    #[test]
    fn the_system_clock_moves_with_real_time() {
        let (clock, started) = (SystemClock, Instant::now());
        let before = clock.now();
        clock.sleep(Duration::from_millis(30));
        assert!(clock.now() - before >= Duration::from_millis(30) && started.elapsed() >= Duration::from_millis(30));
    }
}
