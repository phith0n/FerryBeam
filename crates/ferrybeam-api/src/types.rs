//! JSON request / response bodies and the device id type.

use std::{fmt, str::FromStr};

use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::limits::PUSH_INLINE_MAX_B64_CHARS;

/// The base64 flavour used everywhere in this API: standard alphabet
/// (`A-Z a-z 0-9 + /`) **with** `=` padding (RFC 4648 §4).
pub const BASE64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// Encodes bytes with [`BASE64`].
pub fn b64_encode(bytes: impl AsRef<[u8]>) -> String {
    BASE64.encode(bytes)
}

/// Decodes text with [`BASE64`].
pub fn b64_decode(text: impl AsRef<[u8]>) -> Result<Vec<u8>, base64::DecodeError> {
    BASE64.decode(text)
}

/// A device identity: the raw 32 byte Ed25519 public key.
///
/// These are the same bytes as an iroh `EndpointId`. The text form is always
/// 64 lowercase hex characters; uppercase or shorter / longer input is
/// rejected so that one key has exactly one text representation.
///
/// Parsing does not check that the bytes are a valid curve point; that happens
/// when a signature is verified.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId([u8; 32]);

/// Error returned when a string is not a valid [`DeviceId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("device id must be 64 lowercase hex characters")]
pub struct DeviceIdParseError;

impl DeviceId {
    /// Length of the key in bytes.
    pub const LENGTH: usize = 32;

    /// Wraps raw public key bytes.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        DeviceId(bytes)
    }

    /// The raw public key bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Parses a byte slice of exactly 32 bytes.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, DeviceIdParseError> {
        let arr: [u8; 32] = bytes.try_into().map_err(|_| DeviceIdParseError)?;
        Ok(DeviceId(arr))
    }

    /// Parses 64 lowercase hex characters.
    pub fn from_hex(s: &str) -> Result<Self, DeviceIdParseError> {
        if s.len() != 64 || !is_lower_hex(s) {
            return Err(DeviceIdParseError);
        }
        let mut out = [0u8; 32];
        hex::decode_to_slice(s, &mut out).map_err(|_| DeviceIdParseError)?;
        Ok(DeviceId(out))
    }

    /// 64 lowercase hex characters.
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// First 10 hex characters, for logs.
    pub fn fmt_short(&self) -> String {
        hex::encode(&self.0[..5])
    }
}

pub(crate) fn is_lower_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({})", self.to_hex())
    }
}

impl FromStr for DeviceId {
    type Err = DeviceIdParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        DeviceId::from_hex(s)
    }
}

impl From<[u8; 32]> for DeviceId {
    fn from(bytes: [u8; 32]) -> Self {
        DeviceId(bytes)
    }
}

impl Serialize for DeviceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for DeviceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        DeviceId::from_hex(&s).map_err(serde::de::Error::custom)
    }
}

/// Device platform.
///
/// The server only stores this value. Unknown strings are preserved as
/// [`Platform::Other`] so that a newer client can talk to an older server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Platform {
    /// `windows`
    Windows,
    /// `android`
    Android,
    /// `linux`
    Linux,
    /// `macos`
    Macos,
    /// `ios`
    Ios,
    /// `cli`
    Cli,
    /// `web` (the browser client)
    Web,
    /// Any other value. The server accepts 1–32 characters of `a-z 0-9 _ -`.
    Other(String),
}

impl Platform {
    /// The wire representation.
    pub fn as_str(&self) -> &str {
        match self {
            Platform::Windows => "windows",
            Platform::Android => "android",
            Platform::Linux => "linux",
            Platform::Macos => "macos",
            Platform::Ios => "ios",
            Platform::Cli => "cli",
            Platform::Web => "web",
            Platform::Other(s) => s,
        }
    }

    /// Parses the wire representation. Never fails; see [`Platform::is_well_formed`].
    pub fn parse(s: &str) -> Self {
        match s {
            "windows" => Platform::Windows,
            "android" => Platform::Android,
            "linux" => Platform::Linux,
            "macos" => Platform::Macos,
            "ios" => Platform::Ios,
            "cli" => Platform::Cli,
            "web" => Platform::Web,
            other => Platform::Other(other.to_string()),
        }
    }

    /// Whether the value is acceptable to the server: 1–32 characters of
    /// `a-z`, `0-9`, `_`, `-`.
    pub fn is_well_formed(&self) -> bool {
        let s = self.as_str();
        (1..=32).contains(&s.len())
            && s.bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Platform {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Platform {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Ok(Platform::parse(&s))
    }
}

/// Push provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PushProvider {
    /// Firebase Cloud Messaging (HTTP v1).
    #[serde(rename = "fcm")]
    Fcm,
    /// Apple Push Notification service, production environment (App Store
    /// and TestFlight builds).
    #[serde(rename = "apns")]
    Apns,
    /// Apple Push Notification service, development environment (builds
    /// signed with a development profile: `aps-environment = development`).
    #[serde(rename = "apns-sandbox")]
    ApnsSandbox,
}

impl PushProvider {
    /// The wire representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            PushProvider::Fcm => "fcm",
            PushProvider::Apns => "apns",
            PushProvider::ApnsSandbox => "apns-sandbox",
        }
    }

    /// Parses the wire representation.
    pub fn parse(s: &str) -> Option<PushProvider> {
        match s {
            "fcm" => Some(PushProvider::Fcm),
            "apns" => Some(PushProvider::Apns),
            "apns-sandbox" => Some(PushProvider::ApnsSandbox),
            _ => None,
        }
    }

    /// Whether this is one of the two APNs environments.
    pub fn is_apns(&self) -> bool {
        matches!(self, PushProvider::Apns | PushProvider::ApnsSandbox)
    }
}

/// A push registration: `{"provider": "fcm", "token": "..."}`, or for APNs
/// `{"provider": "apns" | "apns-sandbox", "token": "<hex>", "topic": "<bundle id>"}`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRegistration {
    /// Which push service the token belongs to.
    pub provider: PushProvider,
    /// The provider's registration token. Treat as a secret: never log it in full.
    /// For APNs: the device token as hex.
    pub token: String,
    /// APNs only: the app's bundle identifier (the `apns-topic`); the server
    /// sends only to topics it is configured for. Absent for FCM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
}

impl PushRegistration {
    /// Shorthand for an FCM registration.
    pub fn fcm(token: impl Into<String>) -> Self {
        PushRegistration {
            provider: PushProvider::Fcm,
            token: token.into(),
            topic: None,
        }
    }

    /// Shorthand for an APNs registration; `sandbox` selects the development
    /// environment.
    pub fn apns(token: impl Into<String>, topic: impl Into<String>, sandbox: bool) -> Self {
        PushRegistration {
            provider: if sandbox {
                PushProvider::ApnsSandbox
            } else {
                PushProvider::Apns
            },
            token: token.into(),
            topic: Some(topic.into()),
        }
    }
}

impl fmt::Debug for PushRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushRegistration")
            .field("provider", &self.provider)
            .field("token", &redact_token(&self.token))
            .field("topic", &self.topic)
            .finish()
    }
}

/// Shortens a push token for logging: the first 6 characters plus the length.
pub fn redact_token(token: &str) -> String {
    let head: String = token.chars().take(6).collect();
    format!("{head}…({} chars)", token.chars().count())
}

/// Body of `PUT /v1/device`.
///
/// The request **replaces** the whole registration: send the complete state
/// every time. `push: None` (JSON `null`) clears a previously stored token and
/// `allow` replaces the previous list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterDeviceRequest {
    /// The device's platform.
    pub platform: Platform,
    /// Push registration, or `None` when the device cannot be woken by push.
    #[serde(default)]
    pub push: Option<PushRegistration>,
    /// Devices allowed to deliver envelopes to, and wake, this device: the
    /// other members of the circle. A device does not need to list itself.
    #[serde(default)]
    pub allow: Vec<DeviceId>,
    /// Devices this device knows were removed from its group. They stop
    /// being covered by the caller's plan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<DeviceId>,
    /// This device left its group by itself: it stops being covered by the
    /// plan it had. Sent once.
    #[serde(default, skip_serializing_if = "is_false")]
    pub left: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Effective server side quotas, reported on registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerLimits {
    /// Largest envelope the mailbox accepts, in bytes.
    #[serde(default = "defaults::max_envelope_bytes")]
    pub max_envelope_bytes: u64,
    /// Largest total mailbox size per device, in bytes.
    #[serde(default = "defaults::max_mailbox_bytes")]
    pub max_mailbox_bytes: u64,
    /// How long an envelope is kept before it expires, in seconds.
    #[serde(default = "defaults::mailbox_ttl_secs")]
    pub mailbox_ttl_secs: u64,
    /// Largest accepted `allow` list.
    #[serde(default = "defaults::max_allow_entries")]
    pub max_allow_entries: u64,
}

impl Default for ServerLimits {
    fn default() -> Self {
        ServerLimits {
            max_envelope_bytes: defaults::max_envelope_bytes(),
            max_mailbox_bytes: defaults::max_mailbox_bytes(),
            mailbox_ttl_secs: defaults::mailbox_ttl_secs(),
            max_allow_entries: defaults::max_allow_entries(),
        }
    }
}

mod defaults {
    use crate::limits::*;

    pub(super) fn max_envelope_bytes() -> u64 {
        DEFAULT_MAX_ENVELOPE_BYTES
    }
    pub(super) fn max_mailbox_bytes() -> u64 {
        DEFAULT_MAX_MAILBOX_BYTES
    }
    pub(super) fn mailbox_ttl_secs() -> u64 {
        DEFAULT_MAILBOX_TTL_SECS
    }
    pub(super) fn max_allow_entries() -> u64 {
        DEFAULT_MAX_ALLOW_ENTRIES
    }
}

/// Response of `PUT /v1/device` (status 200).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RegisterDeviceResponse {
    /// `true` when the device was not registered before this request.
    #[serde(default)]
    pub created: bool,
    /// The server's effective quotas.
    #[serde(default)]
    pub limits: ServerLimits,
    /// The plan this device is covered by; absent when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
}

/// A paid plan ("Plus") that covers a group of devices.
///
/// The server decides who is covered; a device learns it from its
/// registration and from redeeming a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// When the plan ends, Unix milliseconds.
    pub expires_at_ms: u64,
    /// Largest file that may travel over the official relay under this plan,
    /// in bytes. Absent = the app's built-in cap applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_file_cap_bytes: Option<u64>,
}

/// Body of `POST /v1/plan/redeem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemRequest {
    /// The activation code as the user typed it; case, spaces and dashes are
    /// ignored by the server.
    pub code: String,
}

/// Response of `POST /v1/plan/redeem` (status 200).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemResponse {
    /// The caller's plan after the code was applied.
    pub plan: Plan,
}

/// Response of `POST /v1/mailbox/{recipient}` (status 201).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostEnvelopeResponse {
    /// Id assigned to the stored envelope. Ids grow monotonically and are
    /// never reused.
    pub id: u64,
}

/// One stored envelope as returned by `GET /v1/mailbox`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxMessage {
    /// Server assigned id; pass the largest one you processed to the ack call.
    pub id: u64,
    /// The device that delivered the envelope (authenticated by the server).
    pub sender: DeviceId,
    /// Server time at which the envelope was stored, Unix milliseconds.
    pub received_at_ms: u64,
    /// The opaque envelope bytes, base64 ([`BASE64`]: standard alphabet, padded).
    pub payload_b64: String,
}

impl MailboxMessage {
    /// Decodes [`MailboxMessage::payload_b64`].
    pub fn payload(&self) -> Result<Vec<u8>, base64::DecodeError> {
        b64_decode(&self.payload_b64)
    }
}

impl fmt::Debug for MailboxMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The payload is ciphertext, but keep it out of logs anyway.
        f.debug_struct("MailboxMessage")
            .field("id", &self.id)
            .field("sender", &self.sender)
            .field("received_at_ms", &self.received_at_ms)
            .field("payload_b64_len", &self.payload_b64.len())
            .finish()
    }
}

/// Response of `GET /v1/mailbox` (status 200).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MailboxPage {
    /// Messages in ascending `id` order.
    pub messages: Vec<MailboxMessage>,
    /// `true` when more messages remain after this page. Ack this page, then
    /// fetch again.
    #[serde(default)]
    pub more: bool,
    /// When the caller's plan ends, Unix milliseconds; 0 = no plan. Absent
    /// from a server that knows no plans. A device whose saved plan differs
    /// registers again to learn the details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_expires_at_ms: Option<u64>,
}

/// Body of `POST /v1/mailbox/ack`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AckRequest {
    /// Delete every envelope in the caller's mailbox whose id is `<=` this.
    pub up_to_id: u64,
}

/// Response of `POST /v1/mailbox/ack` (status 200).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AckResponse {
    /// Number of envelopes deleted by this call.
    #[serde(default)]
    pub deleted: u64,
}

/// Response of `POST /v1/wake/{recipient}` (status 202).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WakeResponse {
    /// `true` when the recipient has a push token and a push was queued.
    /// `false` when there is nothing to wake it with. Delivery is never
    /// guaranteed either way.
    #[serde(default)]
    pub queued: bool,
}

/// Kind of push message (field `t` of [`PushPayload`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PushKind {
    /// An envelope was delivered to the mailbox.
    Mail,
    /// Another device asked for this device to wake up and connect.
    Wake,
}

impl PushKind {
    /// The wire representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            PushKind::Mail => "mail",
            PushKind::Wake => "wake",
        }
    }
}

/// The push data payload ("Push and wake" in `docs/reference/server-api.md`):
/// `{"t": "mail" | "wake", "from": "<sender hex>", "p": "<envelope base64>"}`.
///
/// With FCM this is the `data` map of a data message, so every value is a
/// string and `p` is simply absent when the envelope was not embedded. The
/// receiving app can JSON-encode the data map and parse it as this type.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushPayload {
    /// What happened.
    pub t: PushKind,
    /// The sender's device id.
    pub from: DeviceId,
    /// The envelope, base64 ([`BASE64`]), embedded only for `mail` and only
    /// when the base64 text is at most
    /// [`PUSH_INLINE_MAX_B64_CHARS`] characters. When
    /// absent the receiver must read its mailbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p: Option<String>,
}

impl PushPayload {
    /// Payload for a delivered envelope; embeds the envelope when it is small enough.
    pub fn mail(from: DeviceId, envelope: &[u8]) -> Self {
        // 4 * ceil(n / 3) characters; avoid encoding when it cannot fit.
        let encoded_len = envelope.len().div_ceil(3) * 4;
        let p = (encoded_len <= PUSH_INLINE_MAX_B64_CHARS).then(|| b64_encode(envelope));
        PushPayload {
            t: PushKind::Mail,
            from,
            p,
        }
    }

    /// Payload for a wake request.
    pub fn wake(from: DeviceId) -> Self {
        PushPayload {
            t: PushKind::Wake,
            from,
            p: None,
        }
    }

    /// The embedded envelope, decoded. `None` when nothing was embedded.
    pub fn envelope(&self) -> Option<Result<Vec<u8>, base64::DecodeError>> {
        self.p.as_deref().map(b64_decode)
    }

    /// The payload as string key / value pairs, as used for an FCM `data` map.
    pub fn to_data_pairs(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![
            ("t", self.t.as_str().to_string()),
            ("from", self.from.to_hex()),
        ];
        if let Some(p) = &self.p {
            out.push(("p", p.clone()));
        }
        out
    }
}

impl fmt::Debug for PushPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushPayload")
            .field("t", &self.t)
            .field("from", &self.from)
            .field("p_len", &self.p.as_ref().map(|p| p.len()))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

    #[test]
    fn device_id_text_form_is_strict() {
        let id = DeviceId::from_hex(HEX).unwrap();
        assert_eq!(id.to_string(), HEX);
        assert_eq!(id.to_hex().parse::<DeviceId>().unwrap(), id);
        assert_eq!(id.fmt_short(), "d75a980182");

        assert!(DeviceId::from_hex(&HEX.to_uppercase()).is_err());
        assert!(DeviceId::from_hex(&HEX[..62]).is_err());
        assert!(DeviceId::from_hex(&format!("{HEX}00")).is_err());
        assert!(DeviceId::from_hex(&format!("+{}", &HEX[1..])).is_err());
        assert!(DeviceId::from_hex("").is_err());
    }

    #[test]
    fn device_id_serde_is_hex_string() {
        let id = DeviceId::from_hex(HEX).unwrap();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{HEX}\""));
        assert_eq!(serde_json::from_str::<DeviceId>(&json).unwrap(), id);
        assert!(serde_json::from_str::<DeviceId>("\"abc\"").is_err());
    }

    #[test]
    fn register_request_matches_spec_shape() {
        let id = DeviceId::from_hex(HEX).unwrap();
        let req = RegisterDeviceRequest {
            platform: Platform::Android,
            push: Some(PushRegistration::fcm("tok")),
            allow: vec![id],
            removed: Vec::new(),
            left: false,
        };
        assert_eq!(
            serde_json::to_string(&req).unwrap(),
            format!(
                r#"{{"platform":"android","push":{{"provider":"fcm","token":"tok"}},"allow":["{HEX}"]}}"#
            )
        );

        let none = RegisterDeviceRequest {
            platform: Platform::Cli,
            push: None,
            allow: vec![],
            removed: Vec::new(),
            left: false,
        };
        assert_eq!(
            serde_json::to_string(&none).unwrap(),
            r#"{"platform":"cli","push":null,"allow":[]}"#
        );

        // Missing optional members and unknown members are tolerated.
        let parsed: RegisterDeviceRequest =
            serde_json::from_str(r#"{"platform":"windows","future":1}"#).unwrap();
        assert_eq!(parsed.platform, Platform::Windows);
        assert!(parsed.push.is_none());
        assert!(parsed.allow.is_empty());

        // An unknown provider is an error, an unknown platform is preserved.
        assert!(serde_json::from_str::<RegisterDeviceRequest>(
            r#"{"platform":"cli","push":{"provider":"mipush","token":"t"}}"#
        )
        .is_err());
        let other: RegisterDeviceRequest =
            serde_json::from_str(r#"{"platform":"harmonyos"}"#).unwrap();
        assert_eq!(other.platform, Platform::Other("harmonyos".into()));
        assert!(other.platform.is_well_formed());
        assert!(!Platform::Other("Bad Value".into()).is_well_formed());
        assert!(!Platform::Other(String::new()).is_well_formed());
    }

    #[test]
    fn removed_and_left_are_only_sent_when_set() {
        let old: RegisterDeviceRequest =
            serde_json::from_str(r#"{"platform":"cli","push":null,"allow":[]}"#).unwrap();
        assert!(old.removed.is_empty() && !old.left);
        // Byte for byte what a client without the fields sends.
        assert_eq!(
            serde_json::to_string(&old).unwrap(),
            r#"{"platform":"cli","push":null,"allow":[]}"#
        );
        let new = RegisterDeviceRequest {
            removed: vec![DeviceId::from_hex(HEX).unwrap()],
            left: true,
            ..old
        };
        let json = serde_json::to_string(&new).unwrap();
        assert_eq!(
            json,
            format!(
                r#"{{"platform":"cli","push":null,"allow":[],"removed":["{HEX}"],"left":true}}"#
            )
        );
        let parsed: RegisterDeviceRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, new);
    }

    #[test]
    fn plan_is_optional_in_a_registration_answer() {
        // A server without plans, and a device without one.
        let old: RegisterDeviceResponse = serde_json::from_str(r#"{"created":true}"#).unwrap();
        assert_eq!(old.plan, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("plan"));

        let bare = r#"{"created":false,"plan":{"expires_at_ms":5,"later":1}}"#;
        let bare: RegisterDeviceResponse = serde_json::from_str(bare).unwrap();
        let plan = Plan {
            expires_at_ms: 5,
            relay_file_cap_bytes: None,
        };
        assert_eq!(bare.plan, Some(plan));
        assert_eq!(
            serde_json::to_string(&plan).unwrap(),
            r#"{"expires_at_ms":5}"#
        );
        let full = Plan {
            relay_file_cap_bytes: Some(1 << 30),
            ..plan
        };
        let json = serde_json::to_string(&full).unwrap();
        assert_eq!(
            json,
            r#"{"expires_at_ms":5,"relay_file_cap_bytes":1073741824}"#
        );
        assert_eq!(serde_json::from_str::<Plan>(&json).unwrap(), full);
        assert!(serde_json::from_str::<Plan>("{}").is_err());
    }

    #[test]
    fn mailbox_page_tells_no_plan_from_a_server_without_plans() {
        let page = |json: &str| serde_json::from_str::<MailboxPage>(json).unwrap();
        let old = page(r#"{"messages":[]}"#);
        assert_eq!(old.plan_expires_at_ms, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("plan"));
        let none = page(r#"{"messages":[],"more":false,"plan_expires_at_ms":0}"#);
        assert_eq!(none.plan_expires_at_ms, Some(0));
        let json = serde_json::to_string(&none).unwrap();
        assert!(json.contains(r#""plan_expires_at_ms":0"#), "{json}");
    }

    #[test]
    fn redeem_bodies_match_the_documented_shape() {
        let request = RedeemRequest {
            code: "ABCDE-12345".into(),
        };
        let json = serde_json::to_string(&request).unwrap();
        assert_eq!(json, r#"{"code":"ABCDE-12345"}"#);
        let parsed: RedeemRequest =
            serde_json::from_str(r#"{"code":"ABCDE-12345","future":true}"#).unwrap();
        assert_eq!(parsed, request);
        assert!(serde_json::from_str::<RedeemRequest>("{}").is_err());

        let response = r#"{"plan":{"expires_at_ms":5},"future":true}"#;
        let response: RedeemResponse = serde_json::from_str(response).unwrap();
        assert_eq!(response.plan.expires_at_ms, 5);
    }

    #[test]
    fn named_platforms_round_trip() {
        for p in [
            Platform::Windows,
            Platform::Android,
            Platform::Linux,
            Platform::Macos,
            Platform::Ios,
            Platform::Cli,
            Platform::Web,
        ] {
            assert_eq!(Platform::parse(p.as_str()), p);
            assert!(p.is_well_formed());
            let json = serde_json::to_string(&p).unwrap();
            assert_eq!(serde_json::from_str::<Platform>(&json).unwrap(), p);
        }
        assert_eq!(Platform::Web.as_str(), "web");
        assert_eq!(Platform::parse("web"), Platform::Web);
    }

    #[test]
    fn push_payload_embeds_only_small_envelopes() {
        let from = DeviceId::from_hex(HEX).unwrap();

        // 2250 bytes -> exactly 3000 base64 characters: embedded.
        let fits = vec![0xabu8; 2250];
        let payload = PushPayload::mail(from, &fits);
        assert_eq!(payload.p.as_ref().unwrap().len(), 3000);
        assert_eq!(payload.envelope().unwrap().unwrap(), fits);

        // One byte more -> 3004 characters: not embedded.
        let too_big = vec![0xabu8; 2251];
        let payload = PushPayload::mail(from, &too_big);
        assert!(payload.p.is_none());
        assert_eq!(
            serde_json::to_string(&payload).unwrap(),
            format!(r#"{{"t":"mail","from":"{HEX}"}}"#)
        );

        let wake = PushPayload::wake(from);
        assert_eq!(
            serde_json::to_string(&wake).unwrap(),
            format!(r#"{{"t":"wake","from":"{HEX}"}}"#)
        );
        assert_eq!(
            wake.to_data_pairs(),
            vec![("t", "wake".to_string()), ("from", HEX.to_string())]
        );
    }

    #[test]
    fn apns_registration_shape() {
        let reg = PushRegistration::apns("ab01", "app.ferrybeam", true);
        let json = serde_json::to_string(&reg).unwrap();
        assert_eq!(
            json,
            r#"{"provider":"apns-sandbox","token":"ab01","topic":"app.ferrybeam"}"#
        );
        assert_eq!(
            serde_json::from_str::<PushRegistration>(&json).unwrap(),
            reg
        );
        for p in [
            PushProvider::Fcm,
            PushProvider::Apns,
            PushProvider::ApnsSandbox,
        ] {
            assert_eq!(PushProvider::parse(p.as_str()), Some(p));
        }
    }

    #[test]
    fn debug_output_hides_secrets() {
        let reg = PushRegistration::fcm("abcdefghijklmnopqrstuvwxyz-secret-token");
        let dbg = format!("{reg:?}");
        assert!(!dbg.contains("secret-token"));
        assert!(dbg.contains("abcdef"));

        let msg = MailboxMessage {
            id: 1,
            sender: DeviceId::from_hex(HEX).unwrap(),
            received_at_ms: 2,
            payload_b64: b64_encode(b"top secret envelope"),
        };
        assert!(!format!("{msg:?}").contains(&msg.payload_b64));
    }
}
