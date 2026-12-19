//! Plain data types exposed by the [`crate::Node`] facade.

use std::{fmt, path::PathBuf, str::FromStr};

use data_encoding::HEXLOWER;
use serde::{Serialize, Serializer};

use crate::error::{Error, ErrorCode, Result};

/// A device identity: the 32 byte Ed25519 public key (iroh `EndpointId`).
///
/// The text form is always 64 lowercase hex characters.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId([u8; 32]);

impl DeviceId {
    /// Wraps raw public key bytes. No curve check is done here.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Parses a byte slice of length 32.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| Error::InvalidArgument("device id must be 32 bytes".into()))?;
        Ok(Self(arr))
    }

    /// Raw bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// 64 character lowercase hex form.
    pub fn to_hex(&self) -> String {
        HEXLOWER.encode(&self.0)
    }

    /// First 8 hex characters, for logs and compact display.
    pub fn short(&self) -> String {
        HEXLOWER.encode(&self.0[..4])
    }

    /// Converts into an iroh public key (validates the curve point).
    pub fn to_public(&self) -> Result<iroh::PublicKey> {
        iroh::PublicKey::from_bytes(&self.0)
            .map_err(|_| Error::InvalidArgument("device id is not a valid public key".into()))
    }
}

impl From<iroh::PublicKey> for DeviceId {
    fn from(k: iroh::PublicKey) -> Self {
        Self(*k.as_bytes())
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({})", self.short())
    }
}

impl FromStr for DeviceId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        let bytes = HEXLOWER
            .decode(s.trim().to_ascii_lowercase().as_bytes())
            .map_err(|_| Error::InvalidArgument("device id must be 64 hex characters".into()))?;
        Self::from_slice(&bytes)
    }
}

impl Serialize for DeviceId {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

/// Random 16 byte identifier of a device circle.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CircleId([u8; 16]);

impl CircleId {
    /// Generates a fresh random circle id.
    pub fn random() -> Self {
        Self(rand::random())
    }

    /// Wraps raw bytes.
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// Parses a byte slice of length 16.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; 16] = bytes
            .try_into()
            .map_err(|_| Error::Protocol("circle id must be 16 bytes".into()))?;
        Ok(Self(arr))
    }

    /// Raw bytes.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// 32 character lowercase hex form.
    pub fn to_hex(&self) -> String {
        HEXLOWER.encode(&self.0)
    }
}

impl fmt::Display for CircleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for CircleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CircleId({})", self.to_hex())
    }
}

impl Serialize for CircleId {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

/// Identifies one message, and therefore one timeline item:
/// `(author, stamp)`. The same on every device involved.
///
/// Text form: `<author hex>:<stamp>`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ItemId {
    /// Device that created the item.
    pub author: DeviceId,
    /// The message's stamp (the author's hybrid logical clock when it sent
    /// it; about 18 decimal digits). For ledger operations inside the core:
    /// the position in the author's log.
    pub seq: u64,
}

impl ItemId {
    /// Creates an item id.
    pub fn new(author: DeviceId, seq: u64) -> Self {
        Self { author, seq }
    }

    /// Short form for logs: the author's 8-character prefix and the last
    /// six digits of the stamp (`8e9ebb48:123456`). The full form would be
    /// cut by the log's masking to the stamp's first digits, which are the
    /// same for every message of a few minutes.
    pub fn short(&self) -> String {
        format!("{}:{:06}", self.author.short(), self.seq % 1_000_000)
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.author, self.seq)
    }
}

impl FromStr for ItemId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        let (a, q) = s.trim().split_once(':').ok_or_else(|| {
            Error::InvalidArgument("item id must look like <device>:<seq>".into())
        })?;
        let author = a.parse()?;
        let seq = q
            .parse()
            .map_err(|_| Error::InvalidArgument("item id sequence must be a number".into()))?;
        Ok(Self { author, seq })
    }
}

impl Serialize for ItemId {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

/// Platform a device runs on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    /// Windows desktop app.
    Windows,
    /// Android app.
    Android,
    /// Linux desktop.
    Linux,
    /// macOS desktop.
    Macos,
    /// iOS app.
    Ios,
    /// Command line client.
    Cli,
}

impl Platform {
    /// Wire/string name (`windows|android|linux|macos|ios|cli`).
    pub fn as_str(&self) -> &'static str {
        match self {
            Platform::Windows => "windows",
            Platform::Android => "android",
            Platform::Linux => "linux",
            Platform::Macos => "macos",
            Platform::Ios => "ios",
            Platform::Cli => "cli",
        }
    }

    /// Parses a wire name; unknown names (from newer peers) map to `Cli`.
    pub fn parse_lossy(s: &str) -> Self {
        s.parse().unwrap_or(Platform::Cli)
    }

    /// Phones default to a 20 MB auto download limit.
    pub fn is_mobile(&self) -> bool {
        matches!(self, Platform::Android | Platform::Ios)
    }
}

impl FromStr for Platform {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "windows" => Platform::Windows,
            "android" => Platform::Android,
            "linux" => Platform::Linux,
            "macos" => Platform::Macos,
            "ios" => Platform::Ios,
            "cli" => Platform::Cli,
            other => {
                return Err(Error::InvalidArgument(format!(
                    "unknown platform {other:?}"
                )))
            }
        })
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How this device currently reaches a peer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnState {
    /// No connection.
    Offline,
    /// Connected, traffic flows through a relay server.
    Relay,
    /// Connected over Bluetooth LE only (nearby, tens of KB/s).
    Bluetooth,
    /// Connected over a direct IP path (LAN or hole punched).
    Direct,
}

impl ConnState {
    /// Parses a name produced by [`ConnState::as_str`].
    pub fn parse(s: &str) -> Option<ConnState> {
        match s {
            "offline" => Some(ConnState::Offline),
            "relay" => Some(ConnState::Relay),
            "bluetooth" => Some(ConnState::Bluetooth),
            "direct" => Some(ConnState::Direct),
            _ => None,
        }
    }

    /// Lowercase name.
    pub fn as_str(&self) -> &'static str {
        match self {
            ConnState::Offline => "offline",
            ConnState::Relay => "relay",
            ConnState::Bluetooth => "bluetooth",
            ConnState::Direct => "direct",
        }
    }

    /// A slow line: the relay or Bluetooth. The rules for file bytes
    /// ([`RelayPolicy`], the confirmation threshold) apply to both.
    pub fn is_slow(&self) -> bool {
        matches!(self, ConnState::Relay | ConnState::Bluetooth)
    }
}

/// Relay policy of the circle (stored locally on each device).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayPolicy {
    /// Servers are used: the relay for connecting, syncing and (as
    /// [`SlowFiles`] allows) file bytes.
    Default,
    /// Never contact any server: no relay, only mDNS, ticket addresses and
    /// Bluetooth.
    Offline,
}

impl RelayPolicy {
    /// Stable name (`default|offline`).
    pub fn as_str(&self) -> &'static str {
        match self {
            RelayPolicy::Default => "default",
            RelayPolicy::Offline => "offline",
        }
    }
}

/// What file bytes may do on a slow line (the relay, Bluetooth). A direct
/// path is never limited. This is the receiving device's setting; `Never`
/// also keeps this device from sending file bytes over a slow line.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SlowFiles {
    /// Files of up to this many bytes go by themselves; larger ones are
    /// held until the user agrees (`RelayConfirmNeeded`, `confirm_relay`).
    AskAbove(u64),
    /// Every file goes without asking.
    Unlimited,
    /// File bytes only ever travel on a direct path.
    Never,
}

impl SlowFiles {
    /// A file of `size` bytes goes over a slow line without asking.
    pub fn within(&self, size: u64) -> bool {
        match self {
            SlowFiles::AskAbove(limit) => size <= *limit,
            SlowFiles::Unlimited => true,
            SlowFiles::Never => false,
        }
    }

    /// Stored and displayed form: the number of bytes, `unlimited` or
    /// `never`.
    pub fn as_stored(&self) -> String {
        match self {
            SlowFiles::AskAbove(limit) => limit.to_string(),
            SlowFiles::Unlimited => "unlimited".to_string(),
            SlowFiles::Never => "never".to_string(),
        }
    }
}

impl FromStr for SlowFiles {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "unlimited" => SlowFiles::Unlimited,
            "never" => SlowFiles::Never,
            other => SlowFiles::AskAbove(other.parse().map_err(|_| {
                Error::InvalidArgument(format!(
                    "unknown slow-line file rule {s:?} (expected a number of bytes, unlimited or never)"
                ))
            })?),
        })
    }
}

/// As [`SlowFiles::as_stored`], the size as a number.
impl Serialize for SlowFiles {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            SlowFiles::AskAbove(limit) => s.serialize_u64(*limit),
            other => s.serialize_str(&other.as_stored()),
        }
    }
}

impl FromStr for RelayPolicy {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s.to_ascii_lowercase().replace('-', "_").as_str() {
            "default" => RelayPolicy::Default,
            "offline" => RelayPolicy::Offline,
            other => {
                return Err(Error::InvalidArgument(format!(
                    "unknown relay policy {other:?} (expected default or offline)"
                )))
            }
        })
    }
}

/// Which relay servers the node uses (a setting). Whatever is chosen is
/// used; there is no fallback to another choice.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "mode", content = "url", rename_all = "snake_case")]
pub enum RelayChoice {
    /// FerryBeam's own relay ([`crate::config::OFFICIAL_RELAY`]). This is
    /// what "nothing chosen" means: it is never stored.
    #[default]
    Official,
    /// iroh's public relays.
    IrohPublic,
    /// One self-hosted relay (an `https://` url).
    Custom(String),
}

impl RelayChoice {
    /// Stored form: nothing for `Official`, `iroh_public` or the url itself.
    pub fn as_stored(&self) -> Option<&str> {
        match self {
            RelayChoice::Official => None,
            RelayChoice::IrohPublic => Some("iroh_public"),
            RelayChoice::Custom(url) => Some(url),
        }
    }

    /// Reads the stored form (see [`RelayChoice::as_stored`]).
    pub fn from_stored(s: Option<&str>) -> Self {
        match s {
            None | Some("") => RelayChoice::Official,
            Some("iroh_public") => RelayChoice::IrohPublic,
            Some(url) => RelayChoice::Custom(url.to_string()),
        }
    }
}

/// Information about this device.
#[derive(Clone, Debug, Serialize)]
pub struct DeviceInfo {
    /// Device id (public key).
    pub id: DeviceId,
    /// User visible name.
    pub name: String,
    /// Platform.
    pub platform: Platform,
    /// Home relay currently in use, if any.
    pub relay_url: Option<String>,
    /// Direct socket addresses the endpoint currently listens on.
    pub direct_addrs: Vec<String>,
}

/// One member of the circle.
#[derive(Clone, Debug, Serialize)]
pub struct Member {
    /// Device id (public key).
    pub id: DeviceId,
    /// User visible name.
    pub name: String,
    /// Platform.
    pub platform: Platform,
    /// Relay url the device announced, if any.
    pub relay_url: Option<String>,
    /// True for the local device.
    pub is_self: bool,
    /// Connection state. Always `Direct` is never reported for self; self is `Offline`.
    pub state: ConnState,
    /// True once the initial backlog exchange with this peer has completed on
    /// the current connection and the peer acknowledged everything we have.
    pub in_sync: bool,
    /// Round-trip time of the path the connection uses now, in
    /// milliseconds; `None` while offline (and for self).
    pub rtt_ms: Option<u32>,
}

/// The circle this device belongs to.
#[derive(Clone, Debug, Serialize)]
pub struct Circle {
    /// Circle id.
    pub id: CircleId,
    /// Active members, self first, then by name.
    pub members: Vec<Member>,
}

/// Local state of a file item.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    /// This device sent the file; the source path is still valid.
    Local,
    /// Not downloaded and not queued (above the auto download limit, or cancelled).
    Remote,
    /// Waiting for a download slot or for the first connection attempt.
    Queued,
    /// Bytes are flowing.
    Downloading,
    /// Waiting for a direct path (policy `DirectOnly`, or the user chose to wait).
    WaitingDirect,
    /// Waiting for the user to answer a "continue over relay?" question.
    NeedRelayConfirm,
    /// No device that holds the file is reachable; will retry automatically.
    WaitingPeer,
    /// Completely received and verified.
    Done,
    /// Failed; `error` says why. Can be retried with `download`.
    Failed,
    /// The source file was changed or removed on the sending device.
    SourceUnavailable,
}

impl FileState {
    /// Stable snake_case name, also used in the database.
    pub fn as_str(&self) -> &'static str {
        match self {
            FileState::Local => "local",
            FileState::Remote => "remote",
            FileState::Queued => "queued",
            FileState::Downloading => "downloading",
            FileState::WaitingDirect => "waiting_direct",
            FileState::NeedRelayConfirm => "need_relay_confirm",
            FileState::WaitingPeer => "waiting_peer",
            FileState::Done => "done",
            FileState::Failed => "failed",
            FileState::SourceUnavailable => "source_unavailable",
        }
    }

    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "local" => FileState::Local,
            "queued" => FileState::Queued,
            "downloading" => FileState::Downloading,
            "waiting_direct" => FileState::WaitingDirect,
            "need_relay_confirm" => FileState::NeedRelayConfirm,
            "waiting_peer" => FileState::WaitingPeer,
            "done" => FileState::Done,
            "failed" => FileState::Failed,
            "source_unavailable" => FileState::SourceUnavailable,
            _ => FileState::Remote,
        }
    }

    /// True while a download task should be running for the item.
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            FileState::Queued
                | FileState::Downloading
                | FileState::WaitingDirect
                | FileState::NeedRelayConfirm
                | FileState::WaitingPeer
        )
    }
}

/// File part of a timeline item.
#[derive(Clone, Debug, Serialize)]
pub struct FileItem {
    /// File name as announced by the sender (not sanitized; display only).
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// MIME type guessed by the sender.
    pub mime: String,
    /// Groups the files of one send action / one folder (hex), if any.
    pub batch_id: Option<String>,
    /// Relative path inside the folder (`dir/sub/name`), `/` separated, if any.
    pub rel_path: Option<String>,
    /// Local state.
    pub state: FileState,
    /// Bytes present locally (equals `size` for `Local` and `Done`).
    pub bytes_done: u64,
    /// Local path: the source file for `Local`, the saved file for `Done`.
    /// Files kept inside FerryBeam are resolved against the current data
    /// directory; use this path to preview the file.
    pub local_path: Option<PathBuf>,
    /// `local_path` is a file FerryBeam keeps (inside the data directory):
    /// it can be exported and cleaned up. `false` for a file sent by
    /// reference (desktop).
    pub internal: bool,
    /// When the internal copy appeared (download completed / file handed
    /// over for sending), Unix milliseconds.
    pub stored_at_ms: Option<u64>,
    /// When the file was last exported / saved elsewhere, Unix milliseconds.
    pub exported_at_ms: Option<u64>,
    /// Failure reason for `Failed` (English, for logs).
    pub error: Option<String>,
    /// Machine readable failure reason for `Failed` / `SourceUnavailable`;
    /// use this to pick a localized message.
    pub error_code: Option<ErrorCode>,
    /// Path the running download currently uses: `Direct`, `Relay` or
    /// `Bluetooth`.
    /// `Offline` when no transfer connection is in use for this item.
    pub path: ConnState,
    /// For `Done` items downloaded by this device: the path the transfer was
    /// on when it completed (`Direct` or `Relay`). Persisted. `None` for
    /// other states and for files this device sent.
    pub done_path: Option<ConnState>,
}

/// Content of a timeline item.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ItemContent {
    /// A text message.
    Text {
        /// The text.
        text: String,
    },
    /// A file entry.
    File(FileItem),
}

/// One message on this device's timeline (a text or a file entry).
#[derive(Clone, Debug, Serialize)]
pub struct TimelineItem {
    /// `(author, stamp)`: the same on every device involved.
    pub id: ItemId,
    /// Wall clock part of the stamp, Unix milliseconds.
    pub timestamp_ms: u64,
    /// The full stamp (hybrid logical clock; sort key with the author).
    pub hlc: u64,
    /// Display name of the author: its current name while it is a member,
    /// otherwise the last name this device saw.
    pub author_name: String,
    /// True when this device created the item.
    pub is_mine: bool,
    /// The author chose "all devices" (the "all devices" conversation).
    pub to_all: bool,
    /// The devices the message was sent to (this device among them when it
    /// is not the author), with names.
    pub recipients: Vec<Recipient>,
    /// For this device's own messages: the delivery state per recipient,
    /// in the order of `recipients`. Empty for received messages.
    pub deliveries: Vec<Delivery>,
    /// Text or file.
    #[serde(flatten)]
    pub content: ItemContent,
}

/// A device a message was sent to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Recipient {
    /// Device id.
    pub device: DeviceId,
    /// Its name: the current one while it is a member, otherwise the last
    /// one this device saw.
    pub name: String,
    /// Its platform, the same way (`None` when never seen).
    pub platform: Option<Platform>,
    /// True for this device.
    pub is_self: bool,
}

/// How far one of this device's messages got to one recipient. The same for
/// a text and a file: a file is only bigger, so it is "delivered" once the
/// recipient has all of it, and "sent" for as long as it is on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    /// Not handed to anybody yet ("waiting for the device to come online").
    Waiting,
    /// On its way: in the recipient's server mailbox, or (a file) the
    /// recipient knows of it but does not have all of it yet ("sent").
    Sent,
    /// The recipient has it, a file whole and verified ("delivered").
    Delivered,
    /// Could not be handed over for `Tuning::delivery_ttl` (30 days); no
    /// longer tried ("not delivered").
    Expired,
    /// The recipient is no longer a member, or the message was deleted or
    /// withdrawn here before it got there.
    Cancelled,
    /// The recipient refused it (a defect, or a device not following the
    /// rules).
    Refused,
}

impl DeliveryState {
    /// Stable snake_case name.
    pub fn as_str(&self) -> &'static str {
        match self {
            DeliveryState::Waiting => "waiting",
            DeliveryState::Sent => "sent",
            DeliveryState::Delivered => "delivered",
            DeliveryState::Expired => "expired",
            DeliveryState::Cancelled => "cancelled",
            DeliveryState::Refused => "refused",
        }
    }
}

/// The delivery of one of this device's messages to one recipient.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Delivery {
    /// The recipient.
    pub device: DeviceId,
    /// How far the message got.
    pub state: DeliveryState,
    /// When the state last changed, Unix milliseconds.
    pub updated_ms: u64,
}

/// Whom a message goes to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "devices", rename_all = "snake_case")]
pub enum SendTo {
    /// Every other member of the circle at the moment of sending (later
    /// members do not get it).
    All,
    /// These devices (each another member; this device is ignored).
    Devices(Vec<DeviceId>),
}

/// Which messages a timeline query returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", content = "device", rename_all = "snake_case")]
pub enum Scope {
    /// Every message this device holds.
    Everything,
    /// The messages sent to "all devices" (the "all devices" conversation).
    All,
    /// The messages, not sent to "all devices", that `device` sent or
    /// received (the conversation with it).
    With(DeviceId),
}

/// An entry of the conversation list.
#[derive(Clone, Debug, Serialize)]
pub struct Conversation {
    /// `All` or `With(device)`: pass it to `Node::timeline`.
    pub scope: Scope,
    /// The device's name; empty for `All` (the interface names it).
    pub name: String,
    /// The device's platform (its current one while it is a member,
    /// otherwise the last one seen); `None` for `All`.
    pub platform: Option<Platform>,
    /// The device is a member now (always true for `All`).
    pub is_member: bool,
    /// The most recent message of the conversation.
    pub last: Option<TimelineItem>,
}

/// User adjustable settings. All of them are stored locally.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Settings {
    /// Relay policy.
    pub relay_policy: RelayPolicy,
    /// Files over a slow line (relay, Bluetooth).
    pub slow_files: SlowFiles,
    /// Files up to this size are downloaded automatically. `None` = no limit.
    pub auto_download_limit: Option<u64>,
    /// Relay servers.
    pub relay: RelayChoice,
    /// FerryBeam server url (mailbox / push). `None` = nothing chosen, which
    /// means the official server ([`crate::config::OFFICIAL_SERVER`]); it
    /// is not stored.
    pub server_url: Option<String>,
}

/// What `Node::cleanup` removes. Both conditions must hold when both are
/// given; with neither, every file FerryBeam keeps qualifies (still subject
/// to the protections in `docs/design.md` 14.7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CleanupRule {
    /// Only files whose internal copy is older than this.
    #[serde(serialize_with = "secs_opt")]
    pub older_than: Option<std::time::Duration>,
    /// Only files that were exported at least once.
    pub exported_only: bool,
}

fn secs_opt<S: serde::Serializer>(
    v: &Option<std::time::Duration>,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    match v {
        Some(d) => s.serialize_some(&d.as_secs()),
        None => s.serialize_none(),
    }
}

/// Result of `Node::cleanup` / `Node::delete_stored`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CleanupReport {
    /// Files deleted (with `dry_run`: that would be deleted).
    pub files: u64,
    /// Bytes freed (would be freed).
    pub bytes: u64,
    /// Items skipped because they are being transferred.
    pub busy: u64,
    /// Files this device sent that some recipient may still fetch (a
    /// delivery not finished, and younger than `Tuning::delivery_ttl`);
    /// kept (always 0 for `delete_stored`).
    pub kept_for_peers: u64,
}

/// Space used by FerryBeam, see `Node::storage_usage`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct StorageUsage {
    /// Received files kept inside FerryBeam.
    pub received_files: u64,
    /// Their size.
    pub received_bytes: u64,
    /// Files handed over to FerryBeam for sending (phones).
    pub sent_files: u64,
    /// Their size.
    pub sent_bytes: u64,
    /// Of the two kinds above, the files that were exported.
    pub exported_files: u64,
    /// Their size.
    pub exported_bytes: u64,
    /// Partial downloads.
    pub partial_bytes: u64,
    /// Everything in the data directory (database included).
    pub total_bytes: u64,
    /// Free space of the volume holding the data directory, if known.
    pub volume_free: Option<u64>,
    /// Capacity of that volume, if known.
    pub volume_total: Option<u64>,
    /// `total_bytes` is above `Tuning::storage_warn_used`.
    pub over_limit: bool,
    /// Free space is below `Tuning::storage_warn_free_percent` of the volume.
    pub low_space: bool,
}

/// State of the built-in server client, see `Node::server_status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServerStatus {
    /// The server in use: the `server_url` setting, or the official server
    /// while it is unset. `None` when not configured.
    pub url: Option<String>,
    /// A server is in use and the built-in client is in use (no custom
    /// `offline_delivery`).
    pub configured: bool,
    /// Configured, and the relay policy is not `Offline`.
    pub active: bool,
    /// The server holds this device's registration (as far as this node
    /// knows).
    pub registered: bool,
    /// What waits to go into mailboxes: queued ledger operations and
    /// messages that are still `waiting`, one per item and recipient.
    pub pending_deliveries: u64,
}

/// Phase of an upload, see [`Event::UploadProgress`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadState {
    /// Another device is downloading the file from this one.
    Sending,
    /// The other device received everything it asked for.
    Done,
    /// The stream ended early (connection lost, cancelled by the receiver,
    /// source file changed). The receiver may come back for the rest.
    Aborted,
}

/// A file this device is currently serving to another device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Upload {
    /// Identifies this upload stream (unique while the node runs).
    pub upload_id: u64,
    /// The file item.
    pub item: ItemId,
    /// Device that is downloading it.
    pub peer: DeviceId,
    /// Position in the file reached so far (starts at the offset the
    /// receiver resumed from).
    pub bytes_sent: u64,
    /// File size.
    pub total: u64,
    /// Path the transfer connection currently uses.
    pub path: ConnState,
}

/// Events emitted by a node. Delivered to every subscriber.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The timeline changed: a message arrived, was sent, deleted or
    /// withdrawn, its file state changed, or a delivery state of it changed.
    TimelineChanged {
        /// The item that changed, when a single item is concerned.
        item: Option<ItemId>,
    },
    /// The member list or a member's name/platform changed.
    CircleChanged,
    /// Progress of a download on this device.
    TransferProgress {
        /// File item.
        item: ItemId,
        /// Current state.
        state: FileState,
        /// Bytes received so far.
        bytes_done: u64,
        /// Total size.
        total: u64,
        /// Path the transfer connection uses right now (`Direct` / `Relay` /
        /// `Bluetooth`);
        /// `Offline` while no connection is in use (queued, waiting for a
        /// peer). For `Done` it is the path the last bytes travelled on.
        path: ConnState,
    },
    /// Progress of a file this device serves to another device. One event
    /// when the upload starts, about two per second while bytes flow, one
    /// when it ends. The same data can be read with `Node::uploads`.
    UploadProgress {
        /// Identifies the upload stream.
        upload_id: u64,
        /// File item.
        item: ItemId,
        /// Device that is downloading it.
        peer: DeviceId,
        /// Phase.
        state: UploadState,
        /// Position in the file reached so far.
        bytes_sent: u64,
        /// File size.
        total: u64,
        /// Path the transfer connection uses.
        path: ConnState,
    },
    /// `send_files` is reading the files to compute their content hashes;
    /// the timeline entries appear when it is done. Emitted at the start,
    /// about five times per second, and once at the end (`done == total`).
    SendPreparing {
        /// Identifies one `send_files` call.
        send_id: u64,
        /// Files hashed so far.
        files_done: u64,
        /// Files in this call.
        files_total: u64,
        /// Bytes hashed so far.
        bytes_done: u64,
        /// Total bytes in this call.
        bytes_total: u64,
    },
    /// Connection state of a peer changed.
    PeerState {
        /// Peer device.
        device: DeviceId,
        /// New state.
        state: ConnState,
    },
    /// A pairing this device took part in is complete: `device` and this
    /// device are in one circle now (whichever of the two moved, and
    /// whichever of them showed the code). Sent once on each of the two
    /// devices; other members of the circle only get `CircleChanged`.
    Paired {
        /// The other device.
        device: DeviceId,
        /// Its name.
        name: String,
    },
    /// A code this device showed stopped working before its time: it was
    /// used (whatever came of it: a pairing, a refusal, a request that
    /// waits for an answer), or voided after wrong secrets. Not sent when
    /// a ticket merely expires or `void_pairing_tickets` is called. A page
    /// that shows the code should show a new one.
    TicketSpent {
        /// Which code.
        kind: crate::ticket::TicketKind,
    },
    /// A device presented a valid text code and asks to join the group
    /// this device is in (see `Node::pair` for when the user is asked).
    /// Answer with `respond_pairing`.
    PairingRequest {
        /// Identifier to pass to `respond_pairing`.
        request_id: u64,
        /// Device asking to join.
        device: DeviceId,
        /// Name it announced.
        name: String,
        /// Platform it announced.
        platform: Platform,
    },
    /// A file of at least the confirmation threshold would travel over a
    /// slow line. Answer with `confirm_relay`.
    RelayConfirmNeeded {
        /// File item.
        item: ItemId,
        /// File size.
        size: u64,
        /// The slow line in question: `Relay` or `Bluetooth`.
        path: ConnState,
    },
    /// Something went wrong in the background.
    Error {
        /// Machine readable code.
        code: ErrorCode,
        /// Human readable (English) detail.
        message: String,
        /// Related item, if any.
        item: Option<ItemId>,
        /// Related device, if any (the recipient of a mailbox error).
        device: Option<DeviceId>,
    },
    /// FerryBeam uses a lot of space or the device runs out of it (checked
    /// after each completed download and each cleanup). Sent when one of
    /// the two conditions becomes true; again only after it was false.
    StorageWarning {
        /// Space used by FerryBeam.
        total_bytes: u64,
        /// Free space of the volume, if known.
        volume_free: Option<u64>,
        /// Above `Tuning::storage_warn_used`.
        over_limit: bool,
        /// Below `Tuning::storage_warn_free_percent` free.
        low_space: bool,
    },
    /// The subscriber was too slow and missed this many events; it should
    /// re-read the state it displays.
    Lagged {
        /// Number of dropped events.
        missed: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::RelayChoice;

    #[test]
    fn relay_choice_stored_form_round_trips() {
        for choice in [
            RelayChoice::Official,
            RelayChoice::IrohPublic,
            RelayChoice::Custom("https://relay.example/".into()),
        ] {
            assert_eq!(RelayChoice::from_stored(choice.as_stored()), choice);
        }
        assert_eq!(RelayChoice::Official.as_stored(), None);
        assert_eq!(
            serde_json::to_value(RelayChoice::Custom("https://r.example/".into())).unwrap(),
            serde_json::json!({"mode": "custom", "url": "https://r.example/"})
        );
        assert_eq!(
            serde_json::to_value(RelayChoice::IrohPublic).unwrap(),
            serde_json::json!({"mode": "iroh_public"})
        );
    }
}
