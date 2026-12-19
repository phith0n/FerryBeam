//! Wire messages (Protobuf, via `prost` derive macros).
//!
//! The messages are declared by hand instead of being generated from `.proto`
//! files so that building the core does not need `protoc` (important for the
//! Android cross build). Field numbers are part of the wire contract: never
//! reuse or renumber them, only add new ones. Unknown fields are ignored by
//! older peers, which is what makes every message forward compatible.

#![allow(missing_docs)]

/// The signed part of an operation. `SignedOp.payload` holds these bytes.
#[derive(Clone, PartialEq, prost::Message)]
pub struct OpPayload {
    /// Author device public key (32 bytes).
    #[prost(bytes = "vec", tag = "1")]
    pub author: Vec<u8>,
    /// Sequence number in the author's log, from 1.
    #[prost(uint64, tag = "2")]
    pub seq: u64,
    /// Hybrid logical clock: `(unix_ms << 16) | counter`.
    #[prost(uint64, tag = "3")]
    pub timestamp: u64,
    /// Hash of the author's previous operation (32 bytes; zero for seq 1).
    #[prost(bytes = "vec", tag = "4")]
    pub prev: Vec<u8>,
    /// Field 5 (`learned`, removals the author knew of) is retired: never
    /// reuse it. Fields 10, 11 and 12 (text, file, tombstone) are retired:
    /// content travels as messages ([`MsgPayload`]), not in the ledger.
    #[prost(oneof = "op_payload::Body", tags = "13, 14, 15")]
    pub body: Option<op_payload::Body>,
}

pub mod op_payload {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Body {
        #[prost(message, tag = "13")]
        MemberAdd(super::MemberAddBody),
        #[prost(message, tag = "14")]
        MemberRemove(super::MemberRemoveBody),
        #[prost(message, tag = "15")]
        DeviceInfo(super::DeviceInfoBody),
    }
}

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

#[derive(Clone, PartialEq, prost::Message)]
pub struct MemberAddBody {
    /// Circle the device is added to (16 bytes). Binds the op to one circle.
    #[prost(bytes = "vec", tag = "1")]
    pub circle_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub device: Vec<u8>,
    #[prost(string, tag = "3")]
    pub name: String,
    #[prost(string, tag = "4")]
    pub platform: String,
    // Field 5 (`auth`, the admission tag the author acted under) is retired.
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct MemberRemoveBody {
    #[prost(bytes = "vec", tag = "1")]
    pub circle_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub device: Vec<u8>,
    // Fields 4-7 (admission tags and the cut-off) are retired: a removal
    // names the device only and holds for good.
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct DeviceInfoBody {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub platform: String,
    /// Empty = none.
    #[prost(string, tag = "3")]
    pub relay_url: String,
}

/// An operation with its signature. This is what is stored, synced and sealed
/// into mailbox envelopes.
#[derive(Clone, PartialEq, prost::Message)]
pub struct SignedOp {
    /// Encoded [`OpPayload`]. The signature covers exactly these bytes.
    #[prost(bytes = "vec", tag = "1")]
    pub payload: Vec<u8>,
    /// Ed25519 signature (64 bytes) by the author over
    /// `"ferrybeam/op/2\0" || payload`.
    #[prost(bytes = "vec", tag = "2")]
    pub signature: Vec<u8>,
}

// ---------------------------------------------------------------- messages

/// The signed part of a message (text, file entry or retraction). Messages
/// go to the devices named in `recipients` only; they are not part of any
/// log. `SignedMsg.payload` holds these bytes.
#[derive(Clone, PartialEq, prost::Message)]
pub struct MsgPayload {
    /// Circle the message was sent in (16 bytes).
    #[prost(bytes = "vec", tag = "1")]
    pub circle_id: Vec<u8>,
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

/// Plaintext of a mailbox envelope: ledger operations and messages.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Parcel {
    #[prost(message, repeated, tag = "1")]
    pub ops: Vec<SignedOp>,
    #[prost(message, repeated, tag = "2")]
    pub msgs: Vec<SignedMsg>,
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

/// What a device sends to the device whose pairing code it used, and (in
/// the reversed exchange, see [`PairStatus::Reversed`]) what the device
/// that showed the code sends back to join the other one.
#[derive(Clone, PartialEq, prost::Message)]
pub struct PairRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub secret: Vec<u8>,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, tag = "3")]
    pub platform: String,
    /// 16 bytes: the sender can take the receiver into its own circle. They
    /// are a one time secret the receiver presents (as `secret`) in the
    /// `PairRequest` it sends back, on a stream it opens on this same
    /// connection, when it answers [`PairStatus::Reversed`].
    ///
    /// Empty: the sender can only join (it is leaving a circle, or this is
    /// the request sent back in a reversed exchange).
    #[prost(bytes = "vec", tag = "4")]
    pub invite: Vec<u8>,
    /// The sender shares a circle with other devices: it does not join the
    /// receiver, it can only take the receiver in (`invite` is set).
    #[prost(bool, tag = "5")]
    pub grouped: bool,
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
    /// Answer to a request with an `invite`: the receiver joins the sender
    /// instead. It opens a stream on this connection and sends a
    /// `PairRequest` whose `secret` is the invite.
    Reversed = 6,
    /// Answer to a `grouped` request: the receiver shares a circle with
    /// other devices too, and the sender is not one of them. Nothing
    /// changed; the ticket can be used again.
    BothInCircles = 7,
    /// Answer to a `grouped` request: the two devices are in the same
    /// circle already. Nothing changed; the ticket can be used again.
    SameCircle = 8,
    /// The receiver is in the middle of another pairing. Nothing changed;
    /// the ticket can be used again.
    Busy = 9,
    /// Answer to a `grouped` request from a device on the receiver's list
    /// of removed devices that does not know it yet: `removals` carries the
    /// removal that took the sender out. Nothing else changed; the ticket
    /// can be used again (the sender, now on its own, pairs again at once).
    Removed = 10,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct MemberEntry {
    #[prost(bytes = "vec", tag = "1")]
    pub device: Vec<u8>,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, tag = "3")]
    pub platform: String,
    #[prost(string, tag = "4")]
    pub relay_url: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct PairResponse {
    #[prost(enumeration = "PairStatus", tag = "1")]
    pub status: i32,
    #[prost(bytes = "vec", tag = "2")]
    pub circle_id: Vec<u8>,
    /// Active members at the time of joining (includes the joiner).
    #[prost(message, repeated, tag = "3")]
    pub members: Vec<MemberEntry>,
    /// The `MemberAdd` operation for the joiner: its proof of membership.
    #[prost(message, optional, tag = "4")]
    pub add_op: Option<SignedOp>,
    // Field 5 (the founder) is retired.
    /// The circle's list of removed devices: one `MemberRemove` each.
    #[prost(message, repeated, tag = "6")]
    pub removals: Vec<SignedOp>,
}

// ---------------------------------------------------------------- sync

#[derive(Clone, PartialEq, prost::Message)]
pub struct VvEntry {
    #[prost(bytes = "vec", tag = "1")]
    pub author: Vec<u8>,
    /// Highest sequence number received without gaps.
    #[prost(uint64, tag = "2")]
    pub seq: u64,
    /// Hash of the operation at `seq` (32 bytes; empty when `seq` is 0).
    /// Two devices that hold different logs of one author find out here.
    #[prost(bytes = "vec", tag = "3")]
    pub tip: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncHello {
    #[prost(bytes = "vec", tag = "1")]
    pub circle_id: Vec<u8>,
    #[prost(message, repeated, tag = "2")]
    pub vv: Vec<VvEntry>,
    /// `MemberAdd` naming the sender, for peers that have not synced it yet.
    #[prost(message, optional, tag = "3")]
    pub proof: Option<SignedOp>,
    /// Random value chosen each time the sender's node starts. A different
    /// value on a new connection means the peer restarted, so any older
    /// connection to it is dead. Empty = unknown.
    #[prost(bytes = "vec", tag = "4")]
    pub instance: Vec<u8>,
    // Field 5 (removal certificates) is retired.
}

/// Liveness probe on an established sync session; answered with `Pong`.
#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncPing {
    #[prost(uint64, tag = "1")]
    pub nonce: u64,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncOps {
    #[prost(message, repeated, tag = "1")]
    pub ops: Vec<SignedOp>,
    /// Set on the frame that ends the initial catch-up.
    #[prost(bool, tag = "2")]
    pub backlog_done: bool,
    /// The sender's own version vector after these operations (optional).
    /// Lets the receiver know what the sender holds without a round trip.
    #[prost(message, repeated, tag = "3")]
    pub vv: Vec<VvEntry>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncHave {
    #[prost(message, repeated, tag = "1")]
    pub vv: Vec<VvEntry>,
    /// Ask the receiver to send again whatever is above `vv` (and to take
    /// `vv` as what this side holds, even where it is less than before).
    #[prost(bool, tag = "2")]
    pub resync: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, prost::Enumeration)]
#[repr(i32)]
pub enum RejectCode {
    Unspecified = 0,
    /// The receiver does not consider the sender a member of its circle.
    NotMember = 1,
    /// Sender and receiver are in different circles.
    CircleMismatch = 2,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncReject {
    #[prost(enumeration = "RejectCode", tag = "1")]
    pub code: i32,
    // Field 2 (removal certificates and fork proofs) is retired.
    /// The removal of the sender (`NotMember`), or the receiver's removal
    /// of itself from the sender's circle (`CircleMismatch`), if known.
    #[prost(message, optional, tag = "3")]
    pub removal: Option<SignedOp>,
}

/// Messages from their author, sent once both sides finished their
/// backlog.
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

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncFrame {
    #[prost(oneof = "sync_frame::Kind", tags = "1, 2, 3, 4, 5, 6, 8, 9")]
    pub kind: Option<sync_frame::Kind>,
}

pub mod sync_frame {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Hello(super::SyncHello),
        #[prost(message, tag = "2")]
        Ops(super::SyncOps),
        #[prost(message, tag = "3")]
        Have(super::SyncHave),
        #[prost(message, tag = "4")]
        Reject(super::SyncReject),
        #[prost(message, tag = "5")]
        Ping(super::SyncPing),
        #[prost(message, tag = "6")]
        Pong(super::SyncPing),
        // Tag 7 (removal certificates) is retired.
        #[prost(message, tag = "8")]
        Msgs(super::SyncMsgs),
        #[prost(message, tag = "9")]
        MsgAcks(super::SyncMsgAcks),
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
