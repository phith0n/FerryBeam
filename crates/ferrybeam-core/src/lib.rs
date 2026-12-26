//! FerryBeam core library.
//!
//! Shares text and files between the devices of one person. This crate holds
//! everything except the user interface: device identity, the device roster
//! (who belongs to this person's group of devices, and its exchange), messages
//! sent from one device to the devices it names, file transfer with resume,
//! connection state and relay policy, and local storage.
//!
//! The entry point is [`Node`]. A user interface (or the command line client)
//! starts one node, calls its methods and listens to its [`Event`]s; it never
//! touches the network stack or the database directly. See
//! `docs/reference/core-api.md` for the full description of the facade.

#![warn(missing_docs)]
#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]
// Time, tasks and files go through `sys` (see `clippy.toml`); tests may use
// the system directly to set up and inspect their fixtures.
#![cfg_attr(test, allow(clippy::disallowed_methods, clippy::disallowed_types))]

mod ble_link;
mod ble_mgr;
mod disk;
mod net;
mod node;
mod pair;
mod server_link;
mod storage;
mod sync;
mod sys;
mod wifi_link_mgr;
mod wire;
mod xfer;

pub mod ble;
pub mod config;
pub mod envelope;
pub mod error;
pub mod hlc;
pub mod keystore;
pub mod logfile;
pub mod mailbox;
pub mod msg;
pub mod proto;
pub mod roster;
pub mod sanitize;
pub mod store;
pub mod ticket;
pub mod types;
pub mod wifi_link;

pub use ble::{BleCommand, BleDriver, BleEvent};
#[cfg(feature = "test-utils")]
pub use config::TestOptions;
pub use config::{NodeConfig, Tuning, OFFICIAL_RELAY, OFFICIAL_SERVER};
pub use error::{Error, ErrorCode, Result};
pub use ferrybeam_api::types::{PushProvider, PushRegistration};
pub use keystore::{KeyProtector, PlainKeyProtector};
pub use mailbox::{DeliveryError, MailboxMessage, NoDelivery, OfflineDelivery};
pub use node::{EventStream, Node, PairingRequestInfo, MAX_FILES_PER_SEND, MAX_TIMELINE_PAGE};
pub use ticket::TicketKind;
pub use types::{
    Circle, CleanupReport, CleanupRule, ConnState, Conversation, Delivery, DeliveryState, DeviceId,
    DeviceInfo, Event, FileItem, FileState, ItemContent, ItemId, Member, Platform, Recipient,
    RelayChoice, RelayPolicy, Scope, SendTo, ServerStatus, Settings, SlowFiles, StorageUsage,
    TimelineItem, Upload, UploadState,
};
pub use wifi_link::{WifiLinkCommand, WifiLinkDriver, WifiLinkEvent};
pub use wire::{ALPN_PAIR, ALPN_SYNC, ALPN_XFER};

/// Log filter directives (in `tracing_subscriber::EnvFilter` syntax) that
/// silence dependencies known to flood the log. The mDNS implementation
/// warns on every announcement it cannot send, i.e. several times per second
/// while a device has no network at all. The core does not install a log
/// subscriber, so the host application applies these, for example
/// `EnvFilter::new(format!("info,{}", ferrybeam_core::QUIET_LOG_DIRECTIVES))`.
pub const QUIET_LOG_DIRECTIVES: &str = "swarm_discovery=error";
pub use xfer::PART_EXTENSION;

/// For the host of a node in a browser (a dedicated Web Worker): setting up
/// the node's storage before it starts, and moving file bytes between the
/// page and the files the node keeps.
#[cfg(wasm_browser)]
pub mod web {
    pub use crate::sys::host::*;
}
