//! Bluetooth Low Energy as one more way to carry packets between devices.
//!
//! The platform (Kotlin, Swift, C++/WinRT, reached through the Flutter app)
//! only moves opaque chunks over GATT links and knows nothing about who is
//! on the other end. Everything else lives here: recognizing the device
//! behind a link, cutting QUIC packets into chunks and putting them back
//! together, flow control, and the iroh custom transport that makes a link
//! look like one more network path. See `docs/architecture/bluetooth.md`.
//!
//! This file fixes the contract between the core and the platform
//! ([`BleDriver`], [`BleCommand`], [`BleEvent`]); the constants are part of
//! the protocol on the air and are mirrored in the native code.

/// GATT service every FerryBeam device advertises and offers.
pub const BLE_SERVICE_UUID: &str = "1271f6b1-9285-47cf-ad1e-f5071bd2fa4b";
/// Characteristic the central writes to (write without response).
pub const BLE_RX_CHAR_UUID: &str = "d78143b4-326f-4bda-abe9-0c05a408d080";
/// Characteristic the peripheral notifies on.
pub const BLE_TX_CHAR_UUID: &str = "71c1dcb9-ae6e-4734-bc2a-9b78960bdea9";

/// Largest chunk the core ever hands to a link, whatever the link reports
/// (ATT caps attribute values at 512 bytes).
pub const BLE_MAX_CHUNK: u16 = 509;
/// Smallest `max_chunk` a usable link may report (ATT MTU 23, minus the
/// 3-byte header). Links below this are refused.
pub const BLE_MIN_CHUNK: u16 = 20;

/// What the core asks the platform to do. Delivered in order; none of them
/// has a result — the platform reports what happened with [`BleEvent`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BleCommand {
    /// Advertise the service and, with `scan`, scan for it and connect to
    /// every advertiser found that is not banned and not already linked.
    /// `scan: false` advertises only: scanning stops, advertising and the
    /// existing links stay (the core scans in windows while it only looks
    /// for members that are away; see "When Bluetooth runs" in
    /// `docs/architecture/bluetooth.md`).
    /// Idempotent; a second `Start` with another `scan` only switches
    /// scanning on or off. When Bluetooth is off or not permitted the
    /// platform answers with `BleEvent::Adapter { on: false }` and starts
    /// by itself (with the last `scan`) once it becomes available.
    Start {
        /// Scan and connect as well as advertise.
        scan: bool,
    },
    /// Stop advertising and scanning. Existing links stay. Idempotent.
    Stop,
    /// Queue one chunk on a link. At most the link's `max_chunk` bytes.
    /// The core never has more than a small window of chunks outstanding
    /// per link; the platform confirms them with `BleEvent::Sent`.
    Send {
        /// Link the chunk goes to.
        link: u32,
        /// The chunk.
        data: Vec<u8>,
    },
    /// Close a link. `ban` asks the platform not to connect to that
    /// advertiser again for ten minutes; the core always sends `false`.
    Disconnect {
        /// Link to close.
        link: u32,
        /// Also stay away from the device behind it for a while.
        ban: bool,
    },
}

/// What the platform tells the core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BleEvent {
    /// Bluetooth became usable (`on`) or unusable (switched off, permission
    /// missing or withdrawn, no adapter). `on: false` implies every link is
    /// gone. The platform may repeat it with the same value (some answer
    /// every `Start` with it); only a change means something.
    Adapter {
        /// Usable right now.
        on: bool,
    },
    /// A link is ready to carry chunks in both directions.
    LinkUp {
        /// Chosen by the platform; unique for the life of the process,
        /// never reused.
        link: u32,
        /// This device is the GATT client (it found the other one and
        /// connected to it).
        central: bool,
        /// Largest chunk this link takes: the negotiated ATT MTU minus 3.
        max_chunk: u16,
    },
    /// A link is gone, for whatever reason.
    LinkDown {
        /// The link.
        link: u32,
    },
    /// A chunk arrived.
    Chunk {
        /// Link it arrived on.
        link: u32,
        /// The chunk, exactly as the other side passed it to `Send`.
        data: Vec<u8>,
    },
    /// `count` more chunks of this link left the platform's queue (handed
    /// to the Bluetooth stack), in order.
    Sent {
        /// The link.
        link: u32,
        /// How many chunks since the last `Sent`.
        count: u32,
    },
}

/// The platform side of Bluetooth: receives the core's commands. Must not
/// block; implementations forward to their own queue or stream.
pub trait BleDriver: Send + Sync + 'static {
    /// Takes one command.
    fn command(&self, cmd: BleCommand);
}
