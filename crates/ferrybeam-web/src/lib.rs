//! FerryBeam in a browser.
//!
//! The core (`ferrybeam-core`) built for `wasm32-unknown-unknown`, with what
//! a browser needs around it and the interface the page's backend calls. It
//! runs in a **dedicated Web Worker**: the storage it uses (synchronous
//! access handles of the origin private file system) exists nowhere else,
//! and a node must not share a thread with a page.
//!
//! The worker's script (`web/src/backend/worker.ts`) loads this module and
//! calls, in this order:
//!
//! 1. `boot(profile)`: takes the device's Web Lock, finishes a reset that
//!    was begun, mounts the file system and SQLite's store;
//! 2. `start(options)`: gets the key that protects the identity key, starts
//!    the node;
//! 3. `call(method, args)` for everything a page asks of the node, with
//!    JSON in and JSON out (the JSON of the core's types, unchanged),
//!    `send_files` and `open_file` for what carries a browser `File`, and
//!    `next_event` in a loop;
//! 4. `reset()` to give the device up: the worker is then ended, and the
//!    next one's `boot` removes everything.
//!
//! A failed call rejects with an `Error` that has the core's error code as
//! `code`.
//!
//! Outside a browser only [`protector`] and [`wire`] exist (and are tested).

#![warn(missing_docs)]

pub mod protector;
pub mod wire;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod api;
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod boot;
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod kek;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub use boot::{DATA_DIR, INBOX_DIR};
