//! The platform layer: everything the core asks of the system it runs on.
//!
//! The rest of the crate is the same code on every platform. Whatever
//! touches the operating system goes through this module:
//!
//! * [`time`]: clocks and timers;
//! * [`task`]: running background tasks and blocking sections;
//! * [`fs`]: files and directories;
//! * [`disk`], [`quarantine`], [`logfile`]: free space of a volume, the
//!   system's mark on received files, the host's log file.
//!
//! No other module calls `std::time::Instant::now`, `SystemTime::now`,
//! `tokio::time`, the Tokio runtime, `spawn_blocking`, `std::fs` or
//! `tokio::fs` itself; `clippy.toml` in the crate directory forbids those
//! calls outside this module.
//!
//! One implementation exists: `native` (desktop and phone systems, on
//! Tokio), a thin layer over the calls it replaces. The interface is the
//! one a browser implementation can also provide, which is why:
//!
//! * tasks are started through a [`task::Spawner`] instead of a runtime
//!   handle, and nothing but the node's own start-up asks for a runtime;
//! * opening a file for reading or writing bytes is awaited, also inside a
//!   blocking section ([`task::Spawner::spawn_blocking_io`]), while
//!   metadata, directory and rename calls are synchronous;
//! * a long blocking section is a future that reaches
//!   [`task::breathe`] between pieces of work, so a system with a single
//!   thread can run it in slices.

// The one place that may call what `clippy.toml` forbids elsewhere.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod native;

pub(crate) use native::{disk, fs, logfile, quarantine, task, time};
