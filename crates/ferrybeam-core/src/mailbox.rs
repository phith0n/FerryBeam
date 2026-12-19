//! Seam for offline delivery (server mailbox + wake-up push).
//!
//! The built-in server client (`server_link`) is what normally delivers
//! offline. This trait is the seam for replacing it
//! ([`NodeConfig::offline_delivery`](crate::NodeConfig::offline_delivery),
//! used by tests): when one is configured, the built-in client is off and a
//! new message (or a roster change) for a member that is not connected is
//! sealed into an envelope ([`crate::envelope`]) and handed to
//! [`OfflineDelivery::deliver`]. Envelopes read elsewhere are fed back
//! through `Node::ingest_envelope`. [`NoDelivery`] delivers nothing; it
//! stands in when no custom implementation is configured.

use std::{fmt, future::Future, pin::Pin};

use crate::types::DeviceId;

/// Boxed future returned by [`OfflineDelivery`] methods.
pub type DeliveryFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, DeliveryError>> + Send + 'a>>;

/// Why an offline delivery attempt failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeliveryError {
    /// No server is configured or the feature is disabled.
    #[error("offline delivery is not available")]
    Unavailable,
    /// The recipient is not registered with the server.
    #[error("recipient is not registered")]
    UnknownRecipient,
    /// The recipient has not allowed this device to deliver.
    #[error("delivery is not permitted by the recipient")]
    Forbidden,
    /// The recipient's mailbox is full.
    #[error("recipient mailbox is full")]
    MailboxFull,
    /// The server rate limited the request.
    #[error("rate limited")]
    RateLimited,
    /// Network or server failure; may succeed later.
    #[error("delivery failed: {0}")]
    Transient(String),
}

/// One envelope read from this device's mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailboxMessage {
    /// Server assigned id, ascending. Pass the highest processed id to
    /// [`OfflineDelivery::ack`].
    pub id: u64,
    /// Device that deposited the envelope (as authenticated by the server).
    pub sender: DeviceId,
    /// The sealed envelope.
    pub envelope: Vec<u8>,
}

/// Delivery of sealed envelopes to devices that are not connected.
///
/// Implementations must be cheap to call concurrently and must never block
/// for long: the node calls them from background tasks and applies its own
/// timeout.
pub trait OfflineDelivery: Send + Sync + fmt::Debug + 'static {
    /// Deposits `envelope` (at most 16 KB, already encrypted for `recipient`)
    /// in the recipient's mailbox.
    fn deliver<'a>(&'a self, recipient: DeviceId, envelope: Vec<u8>) -> DeliveryFuture<'a, ()>;

    /// Asks the server to wake `recipient` so it comes online and syncs.
    fn wake<'a>(&'a self, recipient: DeviceId) -> DeliveryFuture<'a, ()>;

    /// Reads up to `limit` envelopes from this device's own mailbox, oldest
    /// first. The boolean tells whether more are waiting.
    fn fetch<'a>(&'a self, limit: u32) -> DeliveryFuture<'a, (Vec<MailboxMessage>, bool)>;

    /// Confirms that every envelope with an id up to `up_to_id` was processed.
    fn ack<'a>(&'a self, up_to_id: u64) -> DeliveryFuture<'a, ()>;

    /// Tells the server which devices may deliver to this one (the other
    /// members of the circle) and which push token to use.
    fn register<'a>(
        &'a self,
        allow: Vec<DeviceId>,
        push_token: Option<String>,
    ) -> DeliveryFuture<'a, ()>;
}

/// Delivers nothing; the node's placeholder when no custom implementation
/// is configured.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoDelivery;

impl OfflineDelivery for NoDelivery {
    fn deliver<'a>(&'a self, _recipient: DeviceId, _envelope: Vec<u8>) -> DeliveryFuture<'a, ()> {
        Box::pin(async { Err(DeliveryError::Unavailable) })
    }

    fn wake<'a>(&'a self, _recipient: DeviceId) -> DeliveryFuture<'a, ()> {
        Box::pin(async { Err(DeliveryError::Unavailable) })
    }

    fn fetch<'a>(&'a self, _limit: u32) -> DeliveryFuture<'a, (Vec<MailboxMessage>, bool)> {
        Box::pin(async { Ok((Vec::new(), false)) })
    }

    fn ack<'a>(&'a self, _up_to_id: u64) -> DeliveryFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn register<'a>(
        &'a self,
        _allow: Vec<DeviceId>,
        _push_token: Option<String>,
    ) -> DeliveryFuture<'a, ()> {
        Box::pin(async { Err(DeliveryError::Unavailable) })
    }
}
