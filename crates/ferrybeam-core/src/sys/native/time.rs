//! Clocks and timers: Tokio's timers, the system's clocks.
//!
//! The types are aliases, so `Instant::now()` and the arithmetic on
//! instants read as usual. The wall clock is read with [`wall_now`].

use std::{future::IntoFuture, time::Duration};

/// A point on the monotonic clock. The one timers take.
pub(crate) type Instant = tokio::time::Instant;

/// A point on the wall clock (file modification times, Unix time).
pub(crate) type SystemTime = std::time::SystemTime;

/// 1970-01-01 00:00:00 UTC.
pub(crate) const UNIX_EPOCH: SystemTime = SystemTime::UNIX_EPOCH;

/// The wall clock now.
pub(crate) fn wall_now() -> SystemTime {
    SystemTime::now()
}

/// Completes after `duration`.
#[track_caller]
pub(crate) fn sleep(duration: Duration) -> tokio::time::Sleep {
    tokio::time::sleep(duration)
}

/// Completes at `deadline`.
#[track_caller]
pub(crate) fn sleep_until(deadline: Instant) -> tokio::time::Sleep {
    tokio::time::sleep_until(deadline)
}

/// `future`, or an error once `duration` has passed.
#[track_caller]
pub(crate) fn timeout<F: IntoFuture>(
    duration: Duration,
    future: F,
) -> tokio::time::Timeout<F::IntoFuture> {
    tokio::time::timeout(duration, future)
}

/// `future`, or an error once `deadline` is reached.
#[track_caller]
pub(crate) fn timeout_at<F: IntoFuture>(
    deadline: Instant,
    future: F,
) -> tokio::time::Timeout<F::IntoFuture> {
    tokio::time::timeout_at(deadline, future)
}
