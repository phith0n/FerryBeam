//! Hybrid logical clock.
//!
//! A timestamp is a `u64`: the upper 48 bits are Unix milliseconds, the lower
//! 16 bits a counter that orders events inside one millisecond. Timestamps of
//! one device are strictly increasing, and a device that has seen a remote
//! timestamp never produces a smaller one afterwards (within the allowed
//! drift), so "happened after" is preserved without synchronized clocks.

use crate::sys::time::{self, UNIX_EPOCH};

const COUNTER_BITS: u32 = 16;

/// Remote timestamps further in the future than this are not adopted by the
/// local clock, so one device with a broken clock cannot drag everyone along.
pub const MAX_DRIFT_MS: u64 = 10 * 60 * 1000;

/// Current wall clock in Unix milliseconds.
pub fn wall_ms() -> u64 {
    time::wall_now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Wall clock part (Unix milliseconds) of a timestamp.
pub fn physical_ms(ts: u64) -> u64 {
    ts >> COUNTER_BITS
}

/// Builds a timestamp from its parts.
pub fn compose(ms: u64, counter: u16) -> u64 {
    (ms << COUNTER_BITS) | counter as u64
}

/// The clock state: the last timestamp issued or adopted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hlc {
    last: u64,
}

impl Hlc {
    /// Restores a clock from its persisted last value.
    pub fn new(last: u64) -> Self {
        Self { last }
    }

    /// Last value, for persistence.
    pub fn last(&self) -> u64 {
        self.last
    }

    /// Issues a timestamp for a local event at wall clock `now_ms`.
    pub fn tick(&mut self, now_ms: u64) -> u64 {
        let wall = compose(now_ms, 0);
        self.last = if wall > self.last {
            wall
        } else {
            // Same millisecond or the wall clock went backwards: keep
            // counting. Overflowing the counter carries into the millisecond
            // part, which is still monotonic.
            self.last + 1
        };
        self.last
    }

    /// Adopts a remote timestamp so later local events sort after it.
    pub fn observe(&mut self, remote: u64, now_ms: u64) {
        if physical_ms(remote) > now_ms.saturating_add(MAX_DRIFT_MS) {
            return;
        }
        if remote > self.last {
            self.last = remote;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_is_strictly_monotonic() {
        let mut c = Hlc::default();
        let a = c.tick(1000);
        let b = c.tick(1000);
        let d = c.tick(999); // wall clock went backwards
        let e = c.tick(2000);
        assert!(a < b && b < d && d < e);
        assert_eq!(physical_ms(a), 1000);
        assert_eq!(physical_ms(e), 2000);
    }

    #[test]
    fn observe_moves_clock_forward() {
        let mut c = Hlc::default();
        c.tick(1000);
        let remote = compose(5000, 7);
        c.observe(remote, 1000);
        let next = c.tick(1001);
        assert!(next > remote);
    }

    #[test]
    fn observe_ignores_far_future() {
        let mut c = Hlc::default();
        let before = c.tick(1000);
        c.observe(compose(1000 + MAX_DRIFT_MS + 1, 0), 1000);
        assert_eq!(c.last(), before);
        // An old remote timestamp never moves the clock backwards.
        c.observe(compose(10, 0), 1000);
        assert_eq!(c.last(), before);
    }

    #[test]
    fn counter_overflow_stays_monotonic() {
        let mut c = Hlc::new(compose(1000, u16::MAX));
        let next = c.tick(1000);
        assert!(next > compose(1000, u16::MAX));
        assert_eq!(physical_ms(next), 1001);
    }
}
