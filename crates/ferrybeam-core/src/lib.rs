//! FerryBeam core library.
//!
//! Shares text and files between the devices of one person. This crate holds
//! everything except the user interface: device identity, the device circle
//! (a signed ledger of membership changes and its sync protocol), messages
//! sent from one device to the devices it names, file transfer with resume,
//! connection state and relay policy, and local storage.
//!
//! The entry point is [`Node`]. A user interface (or the command line client)
//! starts one node, calls its methods and listens to its [`Event`]s; it never
//! touches the network stack or the database directly. See `docs/core-api.md`
//! for the full description of the facade.

#![warn(missing_docs)]
#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

mod ble_link;
mod ble_mgr;
mod disk;
mod net;
mod node;
mod pair;
mod quarantine;
mod server_link;
mod storage;
mod sync;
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
pub mod membership;
pub mod msg;
pub mod op;
pub mod proto;
pub mod roster;
pub mod sanitize;
pub mod store;
pub mod ticket;
pub mod types;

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
    Circle, CircleId, CleanupReport, CleanupRule, ConnState, Conversation, Delivery, DeliveryState,
    DeviceId, DeviceInfo, Event, FileItem, FileState, ItemContent, ItemId, Member, Platform,
    Recipient, RelayChoice, RelayPolicy, Scope, SendTo, ServerStatus, Settings, SlowFiles,
    StorageUsage, TimelineItem, Upload, UploadState,
};
pub use wire::{ALPN_PAIR, ALPN_SYNC, ALPN_XFER};

/// Log filter directives (in `tracing_subscriber::EnvFilter` syntax) that
/// silence dependencies known to flood the log. The mDNS implementation
/// warns on every announcement it cannot send, i.e. several times per second
/// while a device has no network at all. The core does not install a log
/// subscriber, so the host application applies these, for example
/// `EnvFilter::new(format!("info,{}", ferrybeam_core::QUIET_LOG_DIRECTIVES))`.
pub const QUIET_LOG_DIRECTIVES: &str = "swarm_discovery=error";
pub use xfer::PART_EXTENSION;
