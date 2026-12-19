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
    #[prost(oneof = "op_payload::Body", tags = "10, 11, 12, 13, 14, 15")]
    pub body: Option<op_payload::Body>,
}

pub mod op_payload {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Body {
        #[prost(message, tag = "10")]
        Text(super::TextBody),
        #[prost(message, tag = "11")]
        File(super::FileBody),
        #[prost(message, tag = "12")]
        Delete(super::DeleteBody),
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
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct DeleteBody {
    #[prost(bytes = "vec", tag = "1")]
    pub target_author: Vec<u8>,
    #[prost(uint64, tag = "2")]
    pub target_seq: u64,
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
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct MemberRemoveBody {
    #[prost(bytes = "vec", tag = "1")]
    pub circle_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub device: Vec<u8>,
    /// Highest sequence number of the removed device the remover had seen.
    /// Operations of the removed device above this number are discarded by
    /// everyone, which keeps all timelines identical.
    #[prost(uint64, tag = "3")]
    pub last_seq: u64,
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
    /// `"ferrybeam/op/1\0" || payload`.
    #[prost(bytes = "vec", tag = "2")]
    pub signature: Vec<u8>,
}

/// Several signed operations sealed into one mailbox envelope (version 2).
#[derive(Clone, PartialEq, prost::Message)]
pub struct OpBatch {
    #[prost(message, repeated, tag = "1")]
    pub ops: Vec<SignedOp>,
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

#[derive(Clone, PartialEq, prost::Message)]
pub struct PairRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub secret: Vec<u8>,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, tag = "3")]
    pub platform: String,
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
}

// ---------------------------------------------------------------- sync

#[derive(Clone, PartialEq, prost::Message)]
pub struct VvEntry {
    #[prost(bytes = "vec", tag = "1")]
    pub author: Vec<u8>,
    /// Highest sequence number received without gaps.
    #[prost(uint64, tag = "2")]
    pub seq: u64,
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
    /// Ask the receiver to send again whatever is above `vv`.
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
    /// Optional `MemberRemove` operation explaining the rejection.
    #[prost(message, optional, tag = "2")]
    pub proof: Option<SignedOp>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncFrame {
    #[prost(oneof = "sync_frame::Kind", tags = "1, 2, 3, 4, 5, 6")]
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
    }
}

// ---------------------------------------------------------------- transfer

#[derive(Clone, PartialEq, prost::Message)]
pub struct XferRequest {
    #[prost(bytes = "vec", tag = "1")]
    pub author: Vec<u8>,
    #[prost(uint64, tag = "2")]
    pub seq: u64,
    #[prost(uint64, tag = "3")]
    pub offset: u64,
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
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct XferHeader {
    #[prost(enumeration = "XferStatus", tag = "1")]
    pub status: i32,
    /// Total file size.
    #[prost(uint64, tag = "2")]
    pub size: u64,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct XferTrailer {
    /// BLAKE3 hash of the whole file (32 bytes).
    #[prost(bytes = "vec", tag = "1")]
    pub blake3: Vec<u8>,
}
