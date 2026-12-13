//! Keeping emulated time in step with the wall clock.

use std::time::{Duration, Instant};

pub struct Pace {
    start: Instant,
    /// Emulated clocks per real second; 0 means no limit.
    rate: f64,
}

impl Pace {
    /// `hz` is the CPU clock, `speed` a multiple of real time (0 = no limit).
    pub fn new(hz: f64, speed: f64) -> Self {
        Pace {
            start: Instant::now(),
            rate: if speed > 0.0 { hz * speed } else { 0.0 },
        }
    }

    /// Sleep until the wall clock has caught up with `clocks` emulated clocks.
    pub fn wait(&self, clocks: u64) {
        if self.rate == 0.0 {
            return;
        }
        let due = Duration::from_secs_f64(clocks as f64 / self.rate);
        let now = self.start.elapsed();
        if due > now {
            std::thread::sleep(due - now);
        }
    }
}
