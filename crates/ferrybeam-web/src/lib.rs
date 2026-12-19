//! FerryBeam in a browser.
//!
//! The core (`ferrybeam-core`) built for `wasm32-unknown-unknown`, with what
//! a browser needs around it. It runs in a **dedicated Web Worker**: the
//! storage it uses (synchronous access handles of the origin private file
//! system) exists nowhere else, and a node must not share a thread with a
//! page.
//!
//! [`boot`] prepares the worker; after it a node can be started with
//! `ferrybeam_core::Node::start` on a data directory below `/`.
//!
//! On every other target this crate is empty.

#![cfg(all(target_family = "wasm", target_os = "unknown"))]
#![warn(missing_docs)]

mod boot;
#[cfg(feature = "test-page")]
mod test_page;

pub use boot::{boot, DATA_DIR, INBOX_DIR};
