//! Time for code that must be testable without waiting.
#![expect(
    clippy::unwrap_used,
    reason = "only in `FakeClock`, which is for tests"
)]
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Time since an arbitrary start. Only differences mean something. It never goes back.
pub type Time = Duration;

pub trait Clock: Send + Sync {
    fn now(&self) -> Time;
}

pub struct SystemClock(Instant);

impl SystemClock {
    pub fn start() -> Self {
        SystemClock(Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Time {
        self.0.elapsed()
    }
}

/// Stands still until told otherwise. Clones share the same time.
///
/// Rule for every fake that waits until a deadline: instead of waiting, move this clock to the
/// deadline (or to the moment something arrives) and return. Then a loop written for the real
/// clock runs in tests unchanged and at once.
#[derive(Clone, Default)]
pub struct FakeClock(Arc<Mutex<Time>>);

impl FakeClock {
    pub fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }

    /// Does nothing when `to` is already in the past.
    pub fn advance_to(&self, to: Time) {
        let mut now = self.0.lock().unwrap();
        *now = to.max(*now);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Time {
        *self.0.lock().unwrap()
    }
}
