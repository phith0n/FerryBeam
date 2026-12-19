//! Clocks and timers of the browser (`performance.now`, `Date.now`,
//! `setTimeout`), through `n0-future`.

use std::{future::IntoFuture, time::Duration};

use n0_future::time as web;

/// A point on the monotonic clock. The one timers take.
pub(crate) type Instant = web::Instant;

/// A point on the wall clock (file modification times, Unix time).
pub(crate) type SystemTime = web::SystemTime;

/// 1970-01-01 00:00:00 UTC.
pub(crate) const UNIX_EPOCH: SystemTime = SystemTime::UNIX_EPOCH;

/// The wall clock now.
pub(crate) fn wall_now() -> SystemTime {
    SystemTime::now()
}

/// Completes after `duration`.
pub(crate) fn sleep(duration: Duration) -> web::Sleep {
    web::sleep(duration)
}

/// Completes at `deadline`.
pub(crate) fn sleep_until(deadline: Instant) -> web::Sleep {
    web::sleep_until(deadline)
}

/// `future`, or an error once `duration` has passed.
pub(crate) fn timeout<F: IntoFuture>(duration: Duration, future: F) -> web::Timeout<F::IntoFuture> {
    web::timeout(duration, future)
}

/// `future`, or an error once `deadline` is reached.
pub(crate) fn timeout_at<F: IntoFuture>(
    deadline: Instant,
    future: F,
) -> web::Timeout<F::IntoFuture> {
    web::timeout(deadline.saturating_duration_since(Instant::now()), future)
}
