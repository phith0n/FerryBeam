//! The platform layer in a browser: the core runs in a dedicated Web
//! Worker, on that worker's one thread.
//!
//! Time and tasks come from the browser (`setTimeout`, promises). Files are
//! kept in the origin private file system and reached through a table in
//! memory ([`fs`]). Nothing here can block: a blocking section runs as an
//! ordinary task that gives way to the event loop at its "breathe" points.
//!
//! JavaScript values are not `Send`. They are wrapped so that the types and
//! futures of this module are, which keeps one set of bounds for every
//! platform; they never leave the worker's thread.

pub(crate) mod db;
pub(crate) mod disk;
pub(crate) mod fs;
pub(crate) mod host;
pub(crate) mod quarantine;
#[cfg(feature = "web-self-test")]
pub(crate) mod selftest;
pub(crate) mod task;
pub(crate) mod time;
