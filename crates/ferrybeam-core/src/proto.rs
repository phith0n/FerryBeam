//! Wire messages (Protobuf, via `prost` derive macros).
//!
//! The messages are declared by hand instead of being generated from `.proto`
//! files so that building the core does not need `protoc` (important for the
//! Android cross build). Field numbers are part of the wire contract.

#![allow(missing_docs)]

#[derive(Clone, PartialEq, prost::Message)]
pub struct TextBody {
    #[prost(string, tag = "1")]
    pub text: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct FileBody {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(uint64, tag = "2")]
    pub size: u64,
    #[prost(string, tag = "3")]
    pub mime: String,
    /// Empty = no batch.
    #[prost(bytes = "vec", tag = "4")]
    pub batch_id: Vec<u8>,
    /// Empty = not part of a folder. `/` separated, includes the file name.
    #[prost(string, tag = "5")]
    pub rel_path: String,
    /// BLAKE3 hash of the file content (32 bytes).
    #[prost(bytes = "vec", tag = "6")]
    pub blake3: Vec<u8>,
}

/// Withdraws a message from every device involved in it.
#[derive(Clone, PartialEq, prost::Message)]
pub struct RetractBody {
    /// Author of the message withdrawn (32 bytes).
    #[prost(bytes = "vec", tag = "1")]
    pub target_author: Vec<u8>,
    /// Its stamp.
    #[prost(uint64, tag = "2")]
    pub target_stamp: u64,
}

// ---------------------------------------------------------------- messages

/// The signed part of a message (text, file entry or retraction). Messages
/// go to the devices named in `recipients` only; they are not part of any
/// log. `SignedMsg.payload` holds these bytes.
#[derive(Clone, PartialEq, prost::Message)]
pub struct MsgPayload {
    // Field 1 (the circle id) is retired.
    /// Author device (32 bytes).
    #[prost(bytes = "vec", tag = "2")]
    pub author: Vec<u8>,
    /// The author's hybrid logical clock when it sent the message; unique
    /// per author, and the message's identity together with the author.
    #[prost(uint64, tag = "3")]
    pub stamp: u64,
    /// Receiving devices (32 bytes each): 1 to 64, ascending, no
    /// duplicates, never the author.
    #[prost(bytes = "vec", repeated, tag = "4")]
    pub recipients: Vec<Vec<u8>>,
    /// The author chose "all devices" (display only).
    #[prost(bool, tag = "5")]
    pub to_all: bool,
    #[prost(oneof = "msg_payload::Body", tags = "10, 11, 12")]
    pub body: Option<msg_payload::Body>,
}

pub mod msg_payload {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Body {
        #[prost(message, tag = "10")]
        Text(super::TextBody),
        #[prost(message, tag = "11")]
        File(super::FileBody),
        #[prost(message, tag = "12")]
        Retract(super::RetractBody),
    }
}

/// A message with its signature: what is stored, sent and sealed.
#[derive(Clone, PartialEq, prost::Message)]
pub struct SignedMsg {
    /// Encoded [`MsgPayload`]. The signature covers exactly these bytes.
    #[prost(bytes = "vec", tag = "1")]
    pub payload: Vec<u8>,
    /// Ed25519 signature (64 bytes) by the author over
    /// `"ferrybeam/msg/1\0" || payload`.
    #[prost(bytes = "vec", tag = "2")]
    pub signature: Vec<u8>,
}

/// Plaintext of a mailbox envelope: roster rows and messages.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Parcel {
    // Field 1 (ledger operations) is retired.
    #[prost(message, repeated, tag = "2")]
    pub msgs: Vec<SignedMsg>,
    /// The sender's roster (or rows of it).
    #[prost(message, optional, tag = "3")]
    pub roster: Option<RosterHello>,
}

// ---------------------------------------------------------------- roster

/// A membership record of the device roster (`crate::roster::Record`).
#[derive(Clone, PartialEq, prost::Message)]
pub struct RosterRecord {
    /// Device the record is about (32 bytes).
    #[prost(bytes = "vec", tag = "1")]
    pub subject: Vec<u8>,
    /// 1 = present, 2 = removed.
    #[prost(uint32, tag = "2")]
    pub status: u32,
    /// Hybrid logical clock of the writer.
    #[prost(uint64, tag = "3")]
    pub stamp: u64,
    /// Device that wrote the record (32 bytes).
    #[prost(bytes = "vec", tag = "4")]
    pub writer: Vec<u8>,
    /// Ed25519 signature (64 bytes) by the writer.
    #[prost(bytes = "vec", tag = "5")]
    pub signature: Vec<u8>,
}

/// A profile record of the device roster (`crate::roster::Profile`).
#[derive(Clone, PartialEq, prost::Message)]
pub struct RosterProfile {
    #[prost(bytes = "vec", tag = "1")]
    pub subject: Vec<u8>,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, tag = "3")]
    pub platform: String,
    /// Empty = none.
    #[prost(string, tag = "4")]
    pub relay_url: String,
    #[prost(uint64, tag = "5")]
    pub stamp: u64,
    /// Ed25519 signature (64 bytes) by the subject.
    #[prost(bytes = "vec", tag = "6")]
    pub signature: Vec<u8>,
}

/// A roster, or some rows of one (`crate::roster::Hello`).
#[derive(Clone, PartialEq, prost::Message)]
pub struct RosterHello {
    #[prost(message, repeated, tag = "1")]
    pub records: Vec<RosterRecord>,
    #[prost(message, repeated, tag = "2")]
    pub profiles: Vec<RosterProfile>,
}

// ---------------------------------------------------------------- pairing

#[derive(Clone, PartialEq, prost::Message)]
pub struct PairTicket {
    #[prost(bytes = "vec", tag = "1")]
    pub host: Vec<u8>,
    /// Empty = none.
    #[prost(string, tag = "2")]
    pub relay_url: String,
    /// Socket addresses as text (`192.168.1.5:4433`, `[fe80::1]:4433`).
    #[prost(string, repeated, tag = "3")]
    pub direct_addrs: Vec<String>,
    /// One time secret, 16 bytes.
    #[prost(bytes = "vec", tag = "4")]
    pub secret: Vec<u8>,
    /// Unix milliseconds.
    #[prost(uint64, tag = "5")]
    pub expires_at_ms: u64,
}

/// First frame of a pairing, from the device that used the code: the
/// ticket's one time secret. Its roster (a [`RosterHello`]) follows as a
/// second frame, which the other device reads once the secret was right.
#[derive(Clone, PartialEq, prost::Message)]
pub struct PairRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub secret: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, prost::Enumeration)]
#[repr(i32)]
pub enum PairStatus {
    Unspecified = 0,
    Accepted = 1,
    /// The user declined.
    Rejected = 2,
    /// Wrong secret, used ticket, or voided ticket.
    Refused = 3,
    Expired = 4,
    /// Nobody answered in time.
    Timeout = 5,
    /// The receiver is in the middle of another pairing. Nothing changed;
    /// the ticket can be used again.
    Busy = 9,
}

/// Answer of the device that showed the code.
#[derive(Clone, PartialEq, prost::Message)]
pub struct PairResponse {
    #[prost(enumeration = "PairStatus", tag = "1")]
    pub status: i32,
    /// With `Accepted`: its roster, with the joiner's taken in.
    #[prost(message, optional, tag = "2")]
    pub roster: Option<RosterHello>,
    /// With `Accepted`: "the joiner is present", written by this device.
    #[prost(message, optional, tag = "3")]
    pub e1: Option<RosterRecord>,
}

/// Last frame, from the device that used the code: "the host is present",
/// written by it. Pairing is complete for the host when it has this.
#[derive(Clone, PartialEq, prost::Message)]
pub struct PairDone {
    #[prost(message, optional, tag = "1")]
    pub e2: Option<RosterRecord>,
}

// ---------------------------------------------------------------- sync

/// First frame of a session, each way: the sender's whole roster.
#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncHello {
    #[prost(message, optional, tag = "1")]
    pub roster: Option<RosterHello>,
    /// Random value chosen each time the sender's node starts. A different
    /// value on a new connection means the peer restarted, so any older
    /// connection to it is dead. Empty = unknown.
    #[prost(bytes = "vec", tag = "2")]
    pub instance: Vec<u8>,
}

/// Liveness probe on an established sync session; answered with `Pong`.
#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncPing {
    #[prost(uint64, tag = "1")]
    pub nonce: u64,
}

/// Messages from their author.
#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncMsgs {
    #[prost(message, repeated, tag = "1")]
    pub msgs: Vec<SignedMsg>,
}

/// What a receiver says about a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, prost::Enumeration)]
#[repr(i32)]
pub enum MsgAckState {
    Unspecified = 0,
    /// Stored (or deleted here before, or a duplicate).
    Received = 1,
    /// The file of the message is complete and verified on this device.
    FileDone = 2,
    /// Not accepted.
    Refused = 3,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct MsgAck {
    /// Author of the message (32 bytes).
    #[prost(bytes = "vec", tag = "1")]
    pub author: Vec<u8>,
    #[prost(uint64, tag = "2")]
    pub stamp: u64,
    #[prost(enumeration = "MsgAckState", tag = "3")]
    pub state: i32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncMsgAcks {
    #[prost(message, repeated, tag = "1")]
    pub acks: Vec<MsgAck>,
}

/// Agreeing on a Wi-Fi link with the peer (`docs/architecture/wifi-link.md`).
/// A frame without a known kind is ignored.
#[derive(Clone, PartialEq, prost::Message)]
pub struct WifiLink {
    #[prost(oneof = "wifi_link::Kind", tags = "1, 2, 3, 4")]
    pub kind: Option<wifi_link::Kind>,
}

pub mod wifi_link {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Want(super::WifiLinkWant),
        #[prost(message, tag = "2")]
        Offer(super::WifiLinkOffer),
        #[prost(message, tag = "3")]
        Ready(super::WifiLinkReady),
        #[prost(message, tag = "4")]
        End(super::WifiLinkEnd),
    }
}

/// "A link with you would help me now, and I can take part in one."
#[derive(Clone, PartialEq, prost::Message)]
pub struct WifiLinkWant {}

/// From the host: its network is up.
#[derive(Clone, PartialEq, prost::Message)]
pub struct WifiLinkOffer {
    /// Network name.
    #[prost(string, tag = "1")]
    pub ssid: String,
    /// WPA2 passphrase of this network.
    #[prost(string, tag = "2")]
    pub passphrase: String,
}

/// From the joiner: it is on the network, and the host can dial it.
#[derive(Clone, PartialEq, prost::Message)]
pub struct WifiLinkReady {
    /// IPv6 link-local address of the joiner's link endpoint (16 bytes).
    #[prost(bytes = "vec", tag = "1")]
    pub addr: Vec<u8>,
    /// Its UDP port.
    #[prost(uint32, tag = "2")]
    pub port: u32,
}

/// The link is over, or an offer is declined.
#[derive(Clone, PartialEq, prost::Message)]
pub struct WifiLinkEnd {}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncFrame {
    #[prost(oneof = "sync_frame::Kind", tags = "1, 2, 3, 4, 5, 6, 7")]
    pub kind: Option<sync_frame::Kind>,
}

pub mod sync_frame {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Hello(super::SyncHello),
        /// The sender's roster changed during the session: all of it.
        #[prost(message, tag = "2")]
        Roster(super::RosterHello),
        #[prost(message, tag = "3")]
        Ping(super::SyncPing),
        #[prost(message, tag = "4")]
        Pong(super::SyncPing),
        #[prost(message, tag = "5")]
        Msgs(super::SyncMsgs),
        #[prost(message, tag = "6")]
        MsgAcks(super::SyncMsgAcks),
        #[prost(message, tag = "7")]
        WifiLink(super::WifiLink),
    }
}

// ---------------------------------------------------------------- transfer

#[derive(Clone, PartialEq, prost::Message)]
pub struct XferRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub author: Vec<u8>,
    /// Stamp of the file message.
    #[prost(uint64, tag = "2")]
    pub seq: u64,
    #[prost(uint64, tag = "3")]
    pub offset: u64,
    /// The receiver's relay policy (`XferPolicy`). The sender applies the
    /// stricter of this and its own to the path it sends on.
    #[prost(enumeration = "XferPolicy", tag = "4")]
    pub policy: i32,
    /// The receiver's user agreed to this file travelling over the relay.
    #[prost(bool, tag = "5")]
    pub relay_ok: bool,
    /// The receiver's user agreed to this file travelling over Bluetooth.
    #[prost(bool, tag = "6")]
    pub bt_ok: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, prost::Enumeration)]
#[repr(i32)]
pub enum XferPolicy {
    Default = 0,
    DirectOnly = 1,
    /// Nothing over a relay; Bluetooth as under `Default` (the receiver's
    /// policy is `Offline`).
    NoRelay = 2,
}

/// Path a transfer travels on, as seen by the sending side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, prost::Enumeration)]
#[repr(i32)]
pub enum XferPath {
    Unknown = 0,
    Direct = 1,
    Relay = 2,
    Bluetooth = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, prost::Enumeration)]
#[repr(i32)]
pub enum XferStatus {
    Unspecified = 0,
    Ok = 1,
    /// This device does not hold the complete file.
    NotFound = 2,
    /// The source file was modified or removed.
    SourceUnavailable = 3,
    /// The requested offset is beyond the end of the file.
    BadOffset = 4,
    /// Too many transfers at once; try again later.
    Busy = 5,
    /// The sender's path is the relay and a policy requires a direct path.
    WaitDirect = 6,
    /// The sender's path is the relay and the file needs the user's consent.
    NeedConfirm = 7,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct XferHeader {
    #[prost(enumeration = "XferStatus", tag = "1")]
    pub status: i32,
    /// Total file size.
    #[prost(uint64, tag = "2")]
    pub size: u64,
    /// Path the sender is on when it answers.
    #[prost(enumeration = "XferPath", tag = "3")]
    pub path: i32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct XferTrailer {
    /// BLAKE3 hash of the whole file (32 bytes), when the file is complete.
    #[prost(bytes = "vec", tag = "1")]
    pub blake3: Vec<u8>,
    /// `Ok` when everything was sent; `WaitDirect` / `NeedConfirm` when the
    /// sender stopped because of the relay policy (ask again later).
    #[prost(enumeration = "XferStatus", tag = "2")]
    pub status: i32,
    /// The slow line the sender stopped on, when `status` is a hold.
    #[prost(enumeration = "XferPath", tag = "3")]
    pub path: i32,
}
