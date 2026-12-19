//! Signed update manifest: what the apps for Windows, macOS, Linux and
//! Android (direct APK) read to learn that a newer version exists, and
//! (feature `client`, not in a browser) fetching it and downloading a package.
//!
//! # Format
//!
//! The download site serves one JSON object, the *envelope*:
//!
//! ```json
//! {"signed": "<text of the manifest>", "signature": "<base64>"}
//! ```
//!
//! `signature` is standard base64 of the 64 byte Ed25519 signature over the
//! UTF-8 bytes of `signed` (plain Ed25519, no prefix, as made by
//! `openssl pkeyutl -sign -rawin`). Only after the signature checks out is
//! `signed` parsed: a JSON object keyed by platform (`windows`, `macos`,
//! `android`, ...), each entry carrying `version`, and for platforms with a
//! package `url`, `sha256` and `size` (Windows also `portable`, an object with
//! the same three keys). Unknown keys are ignored.
//!
//! An entry may also say more about its version ([`Advice`]):
//!
//! * `notes`: what the version brings, for the app to show with the update,
//!   as a key of the manifest's `notes` table (below);
//! * `important_below`: `X.Y.Z`; a copy older than that is told the update
//!   is important ([`Urgency::Important`]);
//! * `required_below`: `X.Y.Z`; a copy older than that must update
//!   ([`Urgency::Required`]).
//!
//! All three are optional, and one that is malformed counts as absent: it
//! never hides the release. Both thresholds are versions rather than a mark
//! on the newest release, so they keep their meaning when a later, ordinary
//! release replaces the entry. A threshold above the entry's own `version`
//! is malformed like any other and counts as absent: nobody is asked to
//! update to something the manifest does not offer, and a mistyped
//! threshold asks nobody for anything.
//!
//! The release notes themselves stand once, in the object `notes` beside the
//! platforms' entries. Each of its keys names one set of notes, an object of
//! language code to plain text: `{"notes": {"1.2.3": {"en": "..."}}}`.
//! Entries that offer the same version name the same key and so share one
//! copy; notes written for one platform get a key of their own
//! (`1.2.3-macos`). A key is any text, and one the table does not have means
//! no notes.
//!
//! The official public key is `update-signing.pub.pem` at the root of this
//! crate; [`Source::official`] reads it at compile time.
//!
//! # What counts as a release
//!
//! [`Manifest::release`] returns an entry only when all of it is usable:
//!
//! * `version` is `X.Y.Z`: three decimal numbers without sign or leading
//!   zeros ([`parse_version`]);
//! * `url` has the same origin (scheme, host, port) as the manifest URL and
//!   carries no user name or password;
//! * `sha256` is 64 hex digits (returned in lowercase);
//! * `size` is between 1 byte and [`MAX_PACKAGE_SIZE`].
//!
//! An unusable main package means no release. An unusable `portable` entry
//! only drops the portable package ([`Release::portable`] is `None`): the
//! installer is the package the app uses, the portable archive is offered
//! only as a link, and one bad optional entry must not hide a good update.
//!
//! # iPhone: the App Store
//!
//! The manifest records an iPhone version when it is uploaded to the store,
//! before users can get it, so the iPhone app asks the App Store instead:
//! [`parse_app_store_lookup`] reads Apple's public lookup answer
//! ([`APP_STORE_LOOKUP_URL`]) and [`is_newer_store_version`] compares the
//! store's version, which may have two parts (`1.1`), with the app's own
//! `X.Y.Z`; with feature `client`, `check_app_store` does both. That answer
//! is not signed. It is only ever used to show that a newer version exists
//! and to open the App Store page, whose address is built here from the
//! app's numeric store id, never taken from the answer.
//!
//! The notes and thresholds of the manifest's `ios` entry still apply, as
//! far as the store's version allows: [`store_advice`].

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, Ipv6Addr},
};

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Map, Value};
use url::{Host, Url};

/// Where the official apps read the manifest.
pub const OFFICIAL_MANIFEST_URL: &str = "https://dl.ferrybeam.com/latest.json";

/// Where the iPhone app asks the App Store for its current version (Apple's
/// public lookup; see the module documentation).
pub const APP_STORE_LOOKUP_URL: &str = "https://itunes.apple.com/lookup?bundleId=app.ferrybeam";

/// The official manifest signing key (SPKI PEM).
const OFFICIAL_PUBLIC_KEY_PEM: &str = include_str!("../update-signing.pub.pem");

/// Largest accepted package (1 GiB).
pub const MAX_PACKAGE_SIZE: u64 = 1 << 30;

/// Largest accepted manifest envelope (256 KiB).
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;

/// Largest accepted release notes of one language (16 KiB); longer ones are
/// dropped.
pub const MAX_NOTES_BYTES: usize = 16 * 1024;

/// Most languages read from one set of notes.
const MAX_NOTES_LANGUAGES: usize = 16;

/// The key of the release notes table, beside the platforms' entries in the
/// signed text.
const NOTES_TABLE: &str = "notes";

/// DER prefix of an Ed25519 `SubjectPublicKeyInfo` (RFC 8410); the 32 key
/// bytes follow.
const ED25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// Errors of this module. [`UpdateError::code`] is a stable short string for
/// logs; the messages are English and for logs only.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// The manifest URL or public key given to [`Source::new`] is not usable.
    #[error("invalid update source: {0}")]
    BadSource(String),
    /// No usable HTTP response: DNS, connect, TLS, timeout, a status other
    /// than 200 (redirects included).
    #[error("network error: {0}")]
    Network(String),
    /// The envelope or the signed manifest is malformed or too large.
    #[error("malformed update manifest: {0}")]
    BadManifest(String),
    /// The signature is not valid base64, not 64 bytes, or does not verify.
    #[error("update manifest signature is invalid")]
    BadSignature,
    /// A package to download is not acceptable (origin, hash, size), or what
    /// arrived does not match it.
    #[error("update package rejected: {0}")]
    BadPackage(String),
    /// Reading or writing the local file failed.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

impl UpdateError {
    /// Stable short code: `bad_source`, `network`, `bad_manifest`,
    /// `bad_signature`, `bad_package` or `io`.
    pub fn code(&self) -> &'static str {
        match self {
            UpdateError::BadSource(_) => "bad_source",
            UpdateError::Network(_) => "network",
            UpdateError::BadManifest(_) => "bad_manifest",
            UpdateError::BadSignature => "bad_signature",
            UpdateError::BadPackage(_) => "bad_package",
            UpdateError::Io(_) => "io",
        }
    }
}

// ------------------------------------------------------------------ source

/// Where the manifest comes from and which key signs it.
#[derive(Debug, Clone)]
pub struct Source {
    manifest_url: Url,
    key: VerifyingKey,
}

impl Source {
    /// The official source: [`OFFICIAL_MANIFEST_URL`], signed with the key in
    /// `update-signing.pub.pem`.
    pub fn official() -> Source {
        Source::new(OFFICIAL_MANIFEST_URL, OFFICIAL_PUBLIC_KEY_PEM)
            .expect("the official update source is valid")
    }

    /// A source with its own manifest URL and Ed25519 public key (SPKI PEM,
    /// `-----BEGIN PUBLIC KEY-----`).
    ///
    /// The URL must be `https`, or `http` with the host `127.0.0.1`,
    /// `localhost` or `[::1]` (tests), and must not contain a user name or
    /// password.
    pub fn new(manifest_url: &str, public_key_pem: &str) -> Result<Source, UpdateError> {
        let url = fetch_url(manifest_url, "manifest url")?;
        let key = parse_public_key_pem(public_key_pem)?;
        Ok(Source {
            manifest_url: url,
            key,
        })
    }

    /// The manifest URL.
    pub fn manifest_url(&self) -> &str {
        self.manifest_url.as_str()
    }

    /// The key the manifest must be signed with.
    pub fn public_key(&self) -> &VerifyingKey {
        &self.key
    }

    /// Whether `url` is an acceptable package URL for this source: same
    /// origin as the manifest, no credentials.
    fn package_url(&self, url: &str) -> Option<Url> {
        let url = Url::parse(url).ok()?;
        let same_origin = url.scheme() == self.manifest_url.scheme()
            && url.host() == self.manifest_url.host()
            && url.port_or_known_default() == self.manifest_url.port_or_known_default();
        let no_credentials = url.username().is_empty() && url.password().is_none();
        (same_origin && no_credentials).then_some(url)
    }
}

/// Parses a URL this module fetches: `https`, or `http` with the host
/// `127.0.0.1`, `localhost` or `[::1]` (tests); no user name or password.
/// `what` names it in the error.
fn fetch_url(raw: &str, what: &str) -> Result<Url, UpdateError> {
    let url = Url::parse(raw.trim()).map_err(|e| UpdateError::BadSource(format!("{what}: {e}")))?;
    let host = url
        .host()
        .ok_or_else(|| UpdateError::BadSource(format!("{what} has no host")))?;
    match url.scheme() {
        "https" => {}
        "http" if is_loopback(&host) => {}
        _ => {
            return Err(UpdateError::BadSource(format!(
                "{what} must be https (http only on a loopback host)"
            )))
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UpdateError::BadSource(format!(
            "{what} must not contain credentials"
        )));
    }
    Ok(url)
}

fn is_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => *ip == Ipv4Addr::LOCALHOST,
        Host::Ipv6(ip) => *ip == Ipv6Addr::LOCALHOST,
    }
}

/// Parses an Ed25519 public key in SPKI PEM form, strictly: one
/// `PUBLIC KEY` block whose DER is exactly the RFC 8410 prefix and 32 bytes.
fn parse_public_key_pem(pem: &str) -> Result<VerifyingKey, UpdateError> {
    const BEGIN: &str = "-----BEGIN PUBLIC KEY-----";
    const END: &str = "-----END PUBLIC KEY-----";
    let bad = |what: &str| UpdateError::BadSource(format!("public key: {what}"));
    let body = pem
        .trim()
        .strip_prefix(BEGIN)
        .and_then(|rest| rest.strip_suffix(END))
        .ok_or_else(|| bad("not a PUBLIC KEY PEM block"))?;
    let b64: String = body.split_ascii_whitespace().collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|_| bad("invalid base64"))?;
    if der.len() != ED25519_SPKI_PREFIX.len() + 32 {
        return Err(bad("wrong length for an Ed25519 key"));
    }
    let (prefix, key) = der.split_at(ED25519_SPKI_PREFIX.len());
    if prefix != ED25519_SPKI_PREFIX {
        return Err(bad("not an Ed25519 key"));
    }
    let key: [u8; 32] = key.try_into().expect("length checked above");
    VerifyingKey::from_bytes(&key).map_err(|_| bad("invalid Ed25519 point"))
}

// ---------------------------------------------------------------- manifest

/// One downloadable file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Download URL, same origin as the manifest.
    pub url: String,
    /// SHA-256 of the file, 64 lowercase hex digits.
    pub sha256: String,
    /// Size in bytes, 1 ..= [`MAX_PACKAGE_SIZE`].
    pub size: u64,
}

/// The release of one platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// `X.Y.Z`.
    pub version: String,
    /// What the app downloads (the installer on Windows).
    pub package: Package,
    /// The portable archive (Windows only); `None` when absent or unusable.
    pub portable: Option<Package>,
    /// Release notes and how strongly the update is asked for.
    pub advice: Advice,
}

/// A parsed `X.Y.Z`.
type Version = (u64, u64, u64);

/// How strongly an update is asked for; ordered from weakest to strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    /// An ordinary update: offered, and the user may put it off.
    Normal,
    /// The running copy is older than `important_below`.
    Important,
    /// The running copy is older than `required_below`.
    Required,
}

/// What an entry says about its version besides the package: release notes
/// and the versions below which the update is important or required (see
/// the module documentation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Advice {
    /// Release notes by language code (`en`, `zh`, ...): plain text, lines
    /// separated by `\n`, without control characters, each at most
    /// [`MAX_NOTES_BYTES`].
    pub notes: BTreeMap<String, String>,
    important_below: Option<Version>,
    required_below: Option<Version>,
}

impl Advice {
    /// Reads `notes`, `important_below` and `required_below` of an entry
    /// whose version is `version`; `table` is the manifest's notes table,
    /// in which the entry's `notes` is a key. Whatever is malformed counts
    /// as absent, and so do a threshold above `version` and a key that
    /// `table` does not have.
    fn parse(
        entry: &Map<String, Value>,
        version: Version,
        table: Option<&Map<String, Value>>,
    ) -> Advice {
        let threshold = |key: &str| {
            let below = parse_version(entry.get(key)?.as_str()?)?;
            (below <= version).then_some(below)
        };
        let notes = entry
            .get("notes")
            .and_then(Value::as_str)
            .and_then(|key| table?.get(key)?.as_object())
            .map(|notes| {
                notes
                    .iter()
                    .filter(|(language, _)| is_language_code(language))
                    .filter_map(|(language, text)| {
                        Some((language.clone(), clean_notes(text.as_str()?)?))
                    })
                    .take(MAX_NOTES_LANGUAGES)
                    .collect()
            })
            .unwrap_or_default();
        Advice {
            notes,
            important_below: threshold("important_below"),
            required_below: threshold("required_below"),
        }
    }

    /// How strongly a copy of version `current` (`X.Y.Z`) is asked to
    /// update. [`Urgency::Normal`] when `current` is not of that form.
    pub fn urgency(&self, current: &str) -> Urgency {
        let Some(current) = parse_version(current) else {
            return Urgency::Normal;
        };
        let older_than = |below: Option<Version>| below.is_some_and(|below| current < below);
        if older_than(self.required_below) {
            Urgency::Required
        } else if older_than(self.important_below) {
            Urgency::Important
        } else {
            Urgency::Normal
        }
    }

    /// The release notes in `language` (a code such as `zh`), else the
    /// English ones, else `None`.
    pub fn notes_in(&self, language: &str) -> Option<&str> {
        self.notes
            .get(language)
            .or_else(|| self.notes.get("en"))
            .map(String::as_str)
    }
}

/// A language code as `notes` is keyed by: 2 to 8 lowercase ASCII letters
/// or `-` (`en`, `zh`, `zh-hant`).
fn is_language_code(code: &str) -> bool {
    (2..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

/// Release notes as the app may show them: at most [`MAX_NOTES_BYTES`] as
/// given, line ends as `\n`, and without control characters or characters
/// that reorder text. `None` when too long or when nothing is left.
fn clean_notes(text: &str) -> Option<String> {
    if text.len() > MAX_NOTES_BYTES {
        return None;
    }
    let reorders = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let clean: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|&c| c == '\n' || !(c.is_control() || reorders(c)))
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

/// A manifest whose signature has been verified ([`verify`]).
#[derive(Debug, Clone)]
pub struct Manifest {
    entries: Map<String, Value>,
}

impl Manifest {
    /// The release of `platform` (`"windows"`, `"macos"`, `"android"`), if
    /// the manifest has a fully valid one (see the module documentation).
    /// Entries without a package (`ios`, `web`) yield `None`.
    pub fn release(&self, source: &Source, platform: &str) -> Option<Release> {
        let entry = self.entries.get(platform)?.as_object()?;
        let (version, advice) = self.advice(platform)?;
        let package = parse_package(source, entry)?;
        let portable = entry
            .get("portable")
            .and_then(Value::as_object)
            .and_then(|p| parse_package(source, p));
        Some(Release {
            version,
            package,
            portable,
            advice,
        })
    }

    /// The version of `platform`'s entry (`X.Y.Z`) and what the entry says
    /// about it, whether or not the entry has a package (`ios` has none).
    /// `None` without an entry or without a valid version.
    pub fn advice(&self, platform: &str) -> Option<(String, Advice)> {
        let entry = self.entries.get(platform)?.as_object()?;
        let version = entry.get("version")?.as_str()?;
        let table = self.entries.get(NOTES_TABLE).and_then(Value::as_object);
        let advice = Advice::parse(entry, parse_version(version)?, table);
        Some((version.to_string(), advice))
    }
}

/// What the manifest's entry of `platform` (`ios`) adds to an update that
/// the App Store offers as `store_version` (`X.Y` or `X.Y.Z`).
///
/// The manifest records a version when it is uploaded to the store, which
/// may be days before the store has it, so the entry is trusted only as far
/// as the store's own version goes:
///
/// * the notes are kept when the store's version is the entry's version;
/// * a threshold is kept when the store's version has reached it, so a copy
///   is never told that an update is important or required while the store
///   cannot give it one that settles that.
///
/// Empty when there is no such entry or `store_version` does not parse.
pub fn store_advice(manifest: &Manifest, platform: &str, store_version: &str) -> Advice {
    let (Some((version, advice)), Some(store)) = (
        manifest.advice(platform),
        parse_store_version(store_version),
    ) else {
        return Advice::default();
    };
    let reached = |below: Option<Version>| below.filter(|below| *below <= store);
    Advice {
        notes: if parse_version(&version) == Some(store) {
            advice.notes
        } else {
            BTreeMap::new()
        },
        important_below: reached(advice.important_below),
        required_below: reached(advice.required_below),
    }
}

fn parse_package(source: &Source, entry: &Map<String, Value>) -> Option<Package> {
    let package = Package {
        url: entry.get("url")?.as_str()?.to_string(),
        sha256: entry.get("sha256")?.as_str()?.to_string(),
        size: entry.get("size")?.as_u64()?,
    };
    validate_package(source, &package).ok()
}

/// Checks a package against `source` and returns it normalized (lowercase
/// hash, URL as given).
fn validate_package(source: &Source, package: &Package) -> Result<Package, UpdateError> {
    if source.package_url(&package.url).is_none() {
        return Err(UpdateError::BadPackage(
            "url is not on the manifest's origin".into(),
        ));
    }
    if package.sha256.len() != 64 || !package.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UpdateError::BadPackage(
            "sha256 is not 64 hex digits".into(),
        ));
    }
    if !(1..=MAX_PACKAGE_SIZE).contains(&package.size) {
        return Err(UpdateError::BadPackage(format!(
            "size {} out of range",
            package.size
        )));
    }
    Ok(Package {
        url: package.url.clone(),
        sha256: package.sha256.to_ascii_lowercase(),
        size: package.size,
    })
}

/// Parses and verifies an envelope (see the module documentation). The
/// signed text is parsed only after its signature has been verified with
/// `source`'s key.
pub fn verify(envelope: &[u8], source: &Source) -> Result<Manifest, UpdateError> {
    #[derive(serde::Deserialize)]
    struct Envelope {
        signed: String,
        signature: String,
    }
    let envelope: Envelope = serde_json::from_slice(envelope)
        .map_err(|e| UpdateError::BadManifest(format!("envelope: {e}")))?;
    let signature = base64::engine::general_purpose::STANDARD
        .decode(envelope.signature.trim())
        .map_err(|_| UpdateError::BadSignature)?;
    let signature: [u8; 64] = signature
        .try_into()
        .map_err(|_| UpdateError::BadSignature)?;
    source
        .key
        .verify_strict(
            envelope.signed.as_bytes(),
            &Signature::from_bytes(&signature),
        )
        .map_err(|_| UpdateError::BadSignature)?;
    let entries: Map<String, Value> = serde_json::from_str(&envelope.signed)
        .map_err(|e| UpdateError::BadManifest(format!("signed manifest: {e}")))?;
    Ok(Manifest { entries })
}

// ---------------------------------------------------------------- versions

/// Parses `X.Y.Z`: exactly three decimal numbers separated by dots, without
/// sign, leading zeros, whitespace or suffix (`1.2.3+4` and `1.2` are
/// rejected).
pub fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.');
    let mut next = || version_number(parts.next()?);
    let parsed = (next()?, next()?, next()?);
    parts.next().is_none().then_some(parsed)
}

/// One part of a version: decimal digits without sign or leading zeros.
fn version_number(part: &str) -> Option<u64> {
    let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let no_leading_zero = part == "0" || !part.starts_with('0');
    if digits && no_leading_zero {
        part.parse().ok()
    } else {
        None
    }
}

/// Parses an App Store version: `X.Y` or `X.Y.Z` with the same digit rules
/// as [`parse_version`]; a missing third part is 0.
fn parse_store_version(version: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<&str> = version.split('.').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let major = version_number(parts[0])?;
    let minor = version_number(parts[1])?;
    let patch = match parts.get(2) {
        Some(part) => version_number(part)?,
        None => 0,
    };
    Some((major, minor, patch))
}

/// Whether the App Store's version `store` (`X.Y` or `X.Y.Z`, so `1.1` is
/// `1.1.0`) is newer than the app's own `current` (`X.Y.Z`). False when
/// either does not parse.
pub fn is_newer_store_version(store: &str, current: &str) -> bool {
    match (parse_store_version(store), parse_version(current)) {
        (Some(store), Some(current)) => store > current,
        _ => false,
    }
}

// --------------------------------------------------------------- app store

/// The iPhone app's version in the App Store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreRelease {
    /// As the store gives it: `X.Y` or `X.Y.Z`.
    pub version: String,
    /// The app's App Store page, `https://apps.apple.com/app/id<trackId>`.
    pub url: String,
}

/// Reads the answer of Apple's lookup ([`APP_STORE_LOOKUP_URL`]): the entry
/// of `results` whose `bundleId` is `bundle_id` (other entries are
/// ignored), or `None` when there is none (`resultCount` 0: the app is not
/// in that storefront).
///
/// The entry's `version` must be a store version (see
/// [`is_newer_store_version`]) and its `trackId` a positive integer; the
/// page's address is built from `trackId`, so `trackViewUrl` and every
/// other field of the answer are never used. Malformed JSON, no `results`
/// array, or a malformed matching entry is [`UpdateError::BadManifest`].
pub fn parse_app_store_lookup(
    body: &[u8],
    bundle_id: &str,
) -> Result<Option<StoreRelease>, UpdateError> {
    let bad = |what: &str| UpdateError::BadManifest(format!("app store lookup: {what}"));
    let answer: Value = serde_json::from_slice(body).map_err(|e| bad(&e.to_string()))?;
    let results = answer
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("no results array"))?;
    let Some(entry) = results
        .iter()
        .find(|r| r.get("bundleId").and_then(Value::as_str) == Some(bundle_id))
    else {
        return Ok(None);
    };
    let version = entry
        .get("version")
        .and_then(Value::as_str)
        .filter(|v| parse_store_version(v).is_some())
        .ok_or_else(|| bad("version is not X.Y or X.Y.Z"))?;
    let track_id = entry
        .get("trackId")
        .and_then(Value::as_u64)
        .filter(|id| *id > 0)
        .ok_or_else(|| bad("trackId is not a positive integer"))?;
    Ok(Some(StoreRelease {
        version: version.to_string(),
        url: format!("https://apps.apple.com/app/id{track_id}"),
    }))
}

/// Whether `candidate` is a newer `X.Y.Z` than `current` (numeric, so
/// `1.10.0` is newer than `1.9.0`). False when either is not of that form.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

// -------------------------------------------------------------- networking

#[cfg(all(
    feature = "client",
    not(all(target_family = "wasm", target_os = "unknown"))
))]
mod net {
    use std::{
        ffi::OsString,
        fs::{self, File},
        io::{self, Write as _},
        path::{Path, PathBuf},
        time::Duration,
    };

    use reqwest::StatusCode;
    use sha2::{Digest as _, Sha256};

    use url::Url;

    use super::{
        fetch_url, is_newer, is_newer_store_version, parse_app_store_lookup, validate_package,
        verify, Manifest, Package, Release, Source, StoreRelease, UpdateError, MAX_MANIFEST_BYTES,
    };
    use crate::client::base_http_builder;

    /// Total time allowed for fetching the manifest.
    const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
    /// Connect timeout of both requests.
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
    /// A download fails when no bytes arrive for this long.
    const DOWNLOAD_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

    fn network(e: reqwest::Error) -> UpdateError {
        let e = e.without_url();
        let mut text = e.to_string();
        let mut source = std::error::Error::source(&e);
        while let Some(inner) = source {
            text.push_str(": ");
            text.push_str(&inner.to_string());
            source = inner.source();
        }
        UpdateError::Network(text)
    }

    fn expect_ok(status: StatusCode) -> Result<(), UpdateError> {
        if status == StatusCode::OK {
            Ok(())
        } else {
            Err(UpdateError::Network(format!("HTTP {}", status.as_u16())))
        }
    }

    /// Fetches and verifies the manifest of `source` and returns the release
    /// of `platform` if it is newer than `current_version` (`X.Y.Z`).
    ///
    /// One GET, redirects not followed, 15 s in total, at most
    /// [`MAX_MANIFEST_BYTES`]; any status other than 200 is an error.
    pub async fn check(
        source: &Source,
        platform: &str,
        current_version: &str,
    ) -> Result<Option<Release>, UpdateError> {
        Ok(fetch(source)
            .await?
            .release(source, platform)
            .filter(|release| is_newer(&release.version, current_version)))
    }

    /// Fetches the manifest of `source` and verifies its signature; limits
    /// as for [`check`]. For a platform whose update does not come from the
    /// manifest (iPhone: [`store_advice`](super::store_advice)).
    pub async fn fetch(source: &Source) -> Result<Manifest, UpdateError> {
        let body = fetch_small(source.manifest_url.clone()).await?;
        verify(&body, source)
    }

    /// Asks the App Store (`lookup_url`, normally
    /// [`APP_STORE_LOOKUP_URL`](super::APP_STORE_LOOKUP_URL)) for the app
    /// `bundle_id` and returns its store version if it is newer than
    /// `current_version` (`X.Y.Z`); see [`parse_app_store_lookup`].
    ///
    /// The answer carries no signature: whoever controls the connection can
    /// announce a version or hide one. That is acceptable because the
    /// result is only ever used to show a prompt and to open the App Store
    /// page, whose address is built from the store id and always is
    /// `https://apps.apple.com/...`; the App Store decides what is installed.
    ///
    /// `lookup_url` must be `https`, or `http` on a loopback host (tests).
    /// One GET, redirects not followed, 15 s in total, at most
    /// [`MAX_MANIFEST_BYTES`]; any status other than 200 is an error.
    pub async fn check_app_store(
        lookup_url: &str,
        bundle_id: &str,
        current_version: &str,
    ) -> Result<Option<StoreRelease>, UpdateError> {
        let url = fetch_url(lookup_url, "app store lookup url")?;
        let body = fetch_small(url).await?;
        Ok(parse_app_store_lookup(&body, bundle_id)?
            .filter(|release| is_newer_store_version(&release.version, current_version)))
    }

    /// One GET of a small JSON document: redirects not followed, 15 s in
    /// total, only status 200, at most [`MAX_MANIFEST_BYTES`] (checked
    /// while reading, not only against `Content-Length`).
    async fn fetch_small(url: Url) -> Result<Vec<u8>, UpdateError> {
        let http = base_http_builder()
            .timeout(CHECK_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(network)?;
        let mut response = http.get(url).send().await.map_err(network)?;
        expect_ok(response.status())?;
        let too_large = || UpdateError::BadManifest("larger than 256 KiB".into());
        if response
            .content_length()
            .is_some_and(|len| len > MAX_MANIFEST_BYTES as u64)
        {
            return Err(too_large());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            if body.len() + chunk.len() > MAX_MANIFEST_BYTES {
                return Err(too_large());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// Deletes the file when dropped, unless disarmed: covers errors and a
    /// cancelled download alike.
    struct RemoveOnDrop {
        path: PathBuf,
        armed: bool,
    }

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            if self.armed {
                let _ = fs::remove_file(&self.path);
            }
        }
    }

    fn remove_if_exists(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Downloads `package` to `dest` and verifies it.
    ///
    /// The package is checked against `source` again (same origin as the
    /// manifest, hash and size well-formed). The body is written to
    /// `<dest>.part`; `progress` gets the number of bytes received so far
    /// after every chunk. More than `package.size` bytes stop the download at
    /// once; at the end the size and SHA-256 must match exactly, and only
    /// then does the file become `dest`.
    ///
    /// An existing `dest` is removed first. After an error (or when the
    /// future is dropped) neither `dest` nor `<dest>.part` exists, so a file
    /// at `dest` is always a verified one.
    ///
    /// One GET, redirects not followed, connect timeout 10 s, fails when no
    /// data arrives for 30 s, no limit on the total time.
    pub async fn download(
        source: &Source,
        package: &Package,
        dest: &Path,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<(), UpdateError> {
        let package = validate_package(source, package)?;
        let url = source
            .package_url(&package.url)
            .expect("validate_package checked the url");

        let mut part_name: OsString = dest.as_os_str().to_owned();
        part_name.push(".part");
        let mut part = RemoveOnDrop {
            path: PathBuf::from(part_name),
            armed: true,
        };
        remove_if_exists(dest)?;

        let http = base_http_builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(DOWNLOAD_IDLE_TIMEOUT)
            .build()
            .map_err(network)?;
        let mut response = http.get(url).send().await.map_err(network)?;
        expect_ok(response.status())?;
        if let Some(len) = response.content_length() {
            if len != package.size {
                return Err(UpdateError::BadPackage(format!(
                    "server announces {len} bytes, expected {}",
                    package.size
                )));
            }
        }

        let mut file = File::create(&part.path)?;
        let mut hasher = Sha256::new();
        let mut received: u64 = 0;
        progress(0);
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            received += chunk.len() as u64;
            if received > package.size {
                return Err(UpdateError::BadPackage(format!(
                    "more than the expected {} bytes",
                    package.size
                )));
            }
            hasher.update(&chunk);
            file.write_all(&chunk)?;
            progress(received);
        }
        if received != package.size {
            return Err(UpdateError::BadPackage(format!(
                "received {received} of {} bytes",
                package.size
            )));
        }
        file.sync_all()?;
        drop(file);
        if hex::encode(hasher.finalize()) != package.sha256 {
            return Err(UpdateError::BadPackage("sha256 does not match".into()));
        }
        remove_if_exists(dest)?;
        fs::rename(&part.path, dest)?;
        part.armed = false;
        Ok(())
    }
}

#[cfg(all(
    feature = "client",
    not(all(target_family = "wasm", target_os = "unknown"))
))]
pub use net::{check, check_app_store, download, fetch};

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer as _, SigningKey};

    use super::*;

    const TEST_URL: &str = "https://dl.example.test/latest.json";
    const SHA: &str = "00112233445566778899AABBCCDDEEFF00112233445566778899aabbccddeeff";

    /// Fixture made once with OpenSSL 3.2:
    /// `openssl genpkey -algorithm ed25519 -out key.pem`,
    /// `openssl pkey -in key.pem -pubout`,
    /// `openssl pkeyutl -sign -inkey key.pem -rawin -in msg.txt | base64`.
    const OPENSSL_PUB_PEM: &str = "-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAupsEXN1JmNzwCT7IJQEVZcc4m6eaVuskmTDwCYTHMBQ=
-----END PUBLIC KEY-----
";
    const OPENSSL_MESSAGE: &str = r#"{"windows":{"version":"9.8.7","url":"https://dl.example.test/w.exe","sha256":"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff","size":3}}"#;
    const OPENSSL_SIGNATURE: &str =
        "hWGt6ZynFSfivqUzmUTWk8hBuBgC3Lj9BkcOLfxGusxmwBgPgr9swrXdT5v3kK6WpEA2ukagb0VID+OaMZDDAQ==";

    fn test_key() -> SigningKey {
        SigningKey::from_bytes(&[42u8; 32])
    }

    fn pem_of(key: &VerifyingKey) -> String {
        let mut der = ED25519_SPKI_PREFIX.to_vec();
        der.extend_from_slice(key.as_bytes());
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
        format!("-----BEGIN PUBLIC KEY-----\n{b64}\n-----END PUBLIC KEY-----\n")
    }

    fn source() -> Source {
        Source::new(TEST_URL, &pem_of(&test_key().verifying_key())).unwrap()
    }

    fn envelope(signed: &str, key: &SigningKey) -> Vec<u8> {
        let signature = base64::engine::general_purpose::STANDARD
            .encode(key.sign(signed.as_bytes()).to_bytes());
        serde_json::to_vec(&serde_json::json!({ "signed": signed, "signature": signature }))
            .unwrap()
    }

    fn manifest(signed: Value) -> Manifest {
        let text = signed.to_string();
        verify(&envelope(&text, &test_key()), &source()).unwrap()
    }

    fn windows_entry() -> Value {
        serde_json::json!({
            "version": "1.2.3",
            "commit": "abc",
            "future_key": [1, 2],
            "url": "https://dl.example.test/releases/1.2.3/FerryBeam-1.2.3-Setup.exe",
            "sha256": SHA,
            "size": 1234,
            "portable": {
                "url": "https://dl.example.test/releases/1.2.3/FerryBeam-1.2.3-portable.zip",
                "sha256": SHA,
                "size": 99
            }
        })
    }

    /// The `ios` entry as the release workflow writes it: no package.
    fn ios_entry(version: &str) -> Value {
        serde_json::json!({ "version": version, "commit": "abc", "build": 7 })
    }

    /// A manifest of one entry, `platform`, whose `notes` names the key
    /// `1.2.3` of a notes table that holds `notes` under it.
    fn with_notes(platform: &str, entry: Value, notes: Value) -> Manifest {
        let entry = plus(entry, serde_json::json!({ "notes": "1.2.3" }));
        manifest(serde_json::json!({ platform: entry, "notes": { "1.2.3": notes } }))
    }

    fn plus(mut entry: Value, extra: Value) -> Value {
        for (key, value) in extra.as_object().unwrap() {
            entry[key.as_str()] = value.clone();
        }
        entry
    }

    #[test]
    fn an_entry_without_advice_is_an_ordinary_release() {
        let m = manifest(serde_json::json!({ "windows": windows_entry() }));
        let release = m.release(&source(), "windows").unwrap();
        assert_eq!(release.advice, Advice::default());
        assert_eq!(release.advice.urgency("1.0.0"), Urgency::Normal);
        assert_eq!(release.advice.notes_in("en"), None);
    }

    #[test]
    fn thresholds_decide_the_urgency() {
        let entry = plus(
            windows_entry(),
            serde_json::json!({ "important_below": "1.2.0", "required_below": "1.1.0" }),
        );
        let m = manifest(serde_json::json!({ "windows": entry }));
        let advice = m.release(&source(), "windows").unwrap().advice;
        for (current, urgency) in [
            ("1.0.9", Urgency::Required),
            ("1.1.0", Urgency::Important),
            ("1.1.99", Urgency::Important),
            ("1.2.0", Urgency::Normal),
            ("1.2.2", Urgency::Normal),
            ("9.0.0", Urgency::Normal),
            // Not a version: never more than an ordinary update.
            ("1.0", Urgency::Normal),
            ("", Urgency::Normal),
        ] {
            assert_eq!(advice.urgency(current), urgency, "{current}");
        }
        assert!(Urgency::Normal < Urgency::Important && Urgency::Important < Urgency::Required);

        // "Required" alone is stronger than no "important" at all.
        let entry = plus(
            windows_entry(),
            serde_json::json!({ "required_below": "1.2.3" }),
        );
        let m = manifest(serde_json::json!({ "windows": entry }));
        let advice = m.release(&source(), "windows").unwrap().advice;
        assert_eq!(advice.urgency("1.2.2"), Urgency::Required);
        assert_eq!(advice.urgency("1.2.3"), Urgency::Normal);
    }

    #[test]
    fn a_threshold_above_the_entry_s_version_counts_as_absent() {
        // The entry offers 1.2.3. A threshold above that (a mistyped one,
        // say) asks nobody for anything; the release itself stays.
        let entry = plus(
            windows_entry(),
            serde_json::json!({ "important_below": "2.0.0", "required_below": "1.2.4" }),
        );
        let m = manifest(serde_json::json!({ "windows": entry }));
        let advice = m.release(&source(), "windows").unwrap().advice;
        assert_eq!(advice, Advice::default());
        for current in ["1.0.0", "1.2.2", "1.2.3"] {
            assert_eq!(advice.urgency(current), Urgency::Normal, "{current}");
        }

        // Each threshold on its own: the bad one goes, the good one stays.
        let entry = plus(
            windows_entry(),
            serde_json::json!({ "important_below": "1.2.3", "required_below": "12.0.0" }),
        );
        let m = manifest(serde_json::json!({ "windows": entry }));
        let advice = m.release(&source(), "windows").unwrap().advice;
        assert_eq!(advice.urgency("1.2.2"), Urgency::Important);
        assert_eq!(advice.urgency("1.2.3"), Urgency::Normal);

        // The same for an entry without a package, as the iPhone reads it.
        let entry = plus(
            ios_entry("1.3.0"),
            serde_json::json!({ "required_below": "13.0.0" }),
        );
        let m = manifest(serde_json::json!({ "ios": entry }));
        assert_eq!(store_advice(&m, "ios", "1.3.0"), Advice::default());
    }

    #[test]
    fn malformed_advice_counts_as_absent_and_keeps_the_release() {
        for extra in [
            serde_json::json!({ "important_below": "1.2", "required_below": 3 }),
            serde_json::json!({ "important_below": "01.2.0", "required_below": "1.2.0 " }),
            serde_json::json!({ "important_below": null, "required_below": ["1.2.0"] }),
            // Notes are named by key, never written in the entry.
            serde_json::json!({ "notes": { "en": "text" }, "required_below": {} }),
            serde_json::json!({ "notes": ["1.2.3"] }),
            serde_json::json!({ "notes": 5 }),
        ] {
            let m = manifest(serde_json::json!({
                "windows": plus(windows_entry(), extra.clone()),
                "notes": { "1.2.3": { "en": "text" }, "5": { "en": "text" } },
            }));
            let release = m.release(&source(), "windows").expect("the release stays");
            assert_eq!(release.advice, Advice::default(), "{extra}");
        }

        // Sets of notes with nothing usable in them.
        for notes in [
            serde_json::json!("text"),
            serde_json::json!(["text"]),
            serde_json::json!({ "en": 5, "EN": "x", "e": "x", "toolongcode": "x" }),
            serde_json::json!({ "en": " \n\t " }),
        ] {
            let m = with_notes("windows", windows_entry(), notes.clone());
            let release = m.release(&source(), "windows").expect("the release stays");
            assert_eq!(release.advice, Advice::default(), "{notes}");
        }
    }

    #[test]
    fn notes_are_named_by_a_key_of_the_notes_table() {
        let named = |key: &str| plus(windows_entry(), serde_json::json!({ "notes": key }));
        let table = serde_json::json!({
            "1.2.3": { "en": "• For everyone" },
            "1.2.3-macos": { "en": "• For the Mac" },
            "": { "en": "• Under no name" },
        });
        // Two entries share one set of notes; a third has notes of its own.
        let m = manifest(serde_json::json!({
            "windows": named("1.2.3"),
            "android": named("1.2.3"),
            "macos": named("1.2.3-macos"),
            "linux": named("1.2.4"),
            "linux-rpm": windows_entry(),
            "notes": table,
        }));
        let notes = |platform: &str| {
            let advice = m.release(&source(), platform).unwrap().advice;
            advice.notes_in("en").map(str::to_string)
        };
        assert_eq!(notes("windows").as_deref(), Some("• For everyone"));
        assert_eq!(notes("android").as_deref(), Some("• For everyone"));
        assert_eq!(notes("macos").as_deref(), Some("• For the Mac"));
        // A key the table does not have, and an entry that names none.
        assert_eq!(notes("linux"), None);
        assert_eq!(notes("linux-rpm"), None);
        // The table is not a platform.
        assert!(m.release(&source(), "notes").is_none());
        assert!(m.advice("notes").is_none());

        // Without a table, or with one that is not an object, a key finds
        // nothing and the release stays.
        for table in [None, Some(serde_json::json!("1.2.3")), Some(Value::Null)] {
            let mut signed = serde_json::json!({ "windows": named("1.2.3") });
            if let Some(table) = table {
                signed["notes"] = table;
            }
            let release = manifest(signed).release(&source(), "windows").unwrap();
            assert_eq!(release.advice, Advice::default());
        }
    }

    #[test]
    fn notes_are_read_per_language_and_cleaned() {
        let long = "x".repeat(MAX_NOTES_BYTES + 1);
        let m = with_notes(
            "windows",
            windows_entry(),
            serde_json::json!({
                "en": "  • One\r\n• Two\u{0007}\u{202E} \u{2066}three\t.\n",
                "zh": "• 一\n• 二",
                "zh-hant": "• 壹",
                "de": long,
            }),
        );
        let advice = m.release(&source(), "windows").unwrap().advice;
        assert_eq!(advice.notes_in("en"), Some("• One\n• Two three."));
        assert_eq!(advice.notes_in("zh"), Some("• 一\n• 二"));
        assert_eq!(advice.notes_in("zh-hant"), Some("• 壹"));
        // Too long: dropped, and like any language without notes, English.
        assert_eq!(advice.notes_in("de"), advice.notes_in("en"));
        assert_eq!(advice.notes_in("fr"), advice.notes_in("en"));
        assert_eq!(advice.notes.len(), 3);

        // Exactly at the limit is kept.
        let m = with_notes(
            "windows",
            windows_entry(),
            serde_json::json!({ "zh": "y".repeat(MAX_NOTES_BYTES) }),
        );
        let advice = m.release(&source(), "windows").unwrap().advice;
        assert_eq!(advice.notes_in("zh").map(str::len), Some(MAX_NOTES_BYTES));
        // No English to fall back on.
        assert_eq!(advice.notes_in("fr"), None);
    }

    #[test]
    fn at_most_sixteen_languages_are_read() {
        let notes: Map<String, Value> = (0..40u8)
            .map(|i| {
                let code = format!("{}{}", (b'a' + i / 26) as char, (b'a' + i % 26) as char);
                (code, Value::String("• x".into()))
            })
            .collect();
        let m = with_notes("windows", windows_entry(), Value::Object(notes));
        let advice = m.release(&source(), "windows").unwrap().advice;
        assert_eq!(advice.notes.len(), MAX_NOTES_LANGUAGES);
    }

    #[test]
    fn an_entry_without_a_package_still_has_advice() {
        let entry = plus(
            ios_entry("1.3.0"),
            serde_json::json!({ "notes": "1.3.0", "important_below": "1.3.0" }),
        );
        let m = manifest(serde_json::json!({
            "ios": entry,
            "web": { "version": "bad" },
            "notes": { "1.3.0": { "en": "• New" } },
        }));
        assert!(m.release(&source(), "ios").is_none());
        let (version, advice) = m.advice("ios").unwrap();
        assert_eq!(version, "1.3.0");
        assert_eq!(advice.urgency("1.2.9"), Urgency::Important);
        assert_eq!(advice.notes_in("zh"), Some("• New"));
        assert!(m.advice("web").is_none());
        assert!(m.advice("macos").is_none());
    }

    #[test]
    fn store_advice_goes_only_as_far_as_the_store_s_version() {
        let entry = plus(
            ios_entry("1.3.0"),
            serde_json::json!({
                "notes": "1.3.0",
                "important_below": "1.3.0",
                "required_below": "1.2.5",
            }),
        );
        let m = manifest(serde_json::json!({
            "ios": entry,
            "notes": { "1.3.0": { "en": "• New in 1.3.0" } },
        }));

        // The store has what the manifest records: everything applies.
        for store in ["1.3.0", "1.3"] {
            let advice = store_advice(&m, "ios", store);
            assert_eq!(advice.notes_in("en"), Some("• New in 1.3.0"), "{store}");
            assert_eq!(advice.urgency("1.2.9"), Urgency::Important, "{store}");
            assert_eq!(advice.urgency("1.2.4"), Urgency::Required, "{store}");
        }

        // 1.3.0 is still in review and the store offers 1.2.5: the notes are
        // of another version, "important below 1.3.0" cannot be settled by
        // the store yet, "required below 1.2.5" can.
        let advice = store_advice(&m, "ios", "1.2.5");
        assert_eq!(advice.notes_in("en"), None);
        assert_eq!(advice.urgency("1.2.4"), Urgency::Required);
        assert_eq!(advice.urgency("1.2.5"), Urgency::Normal);

        // The store is behind both thresholds: an ordinary update.
        let advice = store_advice(&m, "ios", "1.2.4");
        assert_eq!(advice, Advice::default());

        // The store is ahead of the manifest: thresholds hold, notes do not.
        let advice = store_advice(&m, "ios", "1.4.0");
        assert_eq!(advice.notes_in("en"), None);
        assert_eq!(advice.urgency("1.2.9"), Urgency::Important);

        // Nothing to go by.
        assert_eq!(store_advice(&m, "macos", "1.3.0"), Advice::default());
        assert_eq!(store_advice(&m, "ios", "soon"), Advice::default());
        assert_eq!(store_advice(&m, "ios", "1"), Advice::default());
    }

    #[test]
    fn official_source_parses() {
        let source = Source::official();
        assert_eq!(source.manifest_url(), OFFICIAL_MANIFEST_URL);
        assert_eq!(
            pem_of(source.public_key()).trim(),
            // A checkout may have given the file other line endings.
            OFFICIAL_PUBLIC_KEY_PEM.replace('\r', "").trim()
        );
    }

    #[test]
    fn source_rejects_bad_urls_and_keys() {
        let pem = pem_of(&test_key().verifying_key());
        for url in [
            "http://dl.example.test/latest.json",
            "ftp://dl.example.test/latest.json",
            "http://127.0.0.2/latest.json",
            "https://user:pw@dl.example.test/latest.json",
            "not a url",
        ] {
            assert!(Source::new(url, &pem).is_err(), "{url}");
        }
        for url in [
            "http://127.0.0.1:8080/latest.json",
            "http://localhost/latest.json",
            "http://[::1]:9/latest.json",
        ] {
            assert!(Source::new(url, &pem).is_ok(), "{url}");
        }

        let der = base64::engine::general_purpose::STANDARD;
        let wrap = |bytes: &[u8]| {
            format!(
                "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----",
                der.encode(bytes)
            )
        };
        let mut good = ED25519_SPKI_PREFIX.to_vec();
        good.extend_from_slice(test_key().verifying_key().as_bytes());
        assert!(Source::new(TEST_URL, &wrap(&good)).is_ok());
        assert!(Source::new(TEST_URL, &wrap(&good[..43])).is_err());
        let mut longer = good.clone();
        longer.push(0);
        assert!(Source::new(TEST_URL, &wrap(&longer)).is_err());
        let mut wrong_prefix = good.clone();
        wrong_prefix[8] = 0x71; // Ed448 OID
        assert!(Source::new(TEST_URL, &wrap(&wrong_prefix)).is_err());
        let private = wrap(&good).replace("PUBLIC KEY", "PRIVATE KEY");
        assert!(Source::new(TEST_URL, &private).is_err());
        assert!(Source::new(
            TEST_URL,
            "-----BEGIN PUBLIC KEY-----\n!!!\n-----END PUBLIC KEY-----"
        )
        .is_err());
    }

    #[test]
    fn signed_manifest_verifies() {
        let m = manifest(serde_json::json!({ "windows": windows_entry() }));
        let release = m.release(&source(), "windows").unwrap();
        assert_eq!(release.version, "1.2.3");
        assert_eq!(release.package.size, 1234);
        assert_eq!(release.package.sha256, SHA.to_ascii_lowercase());
        assert_eq!(release.portable.unwrap().size, 99);
        assert!(m.release(&source(), "macos").is_none());
    }

    #[test]
    fn openssl_signature_verifies() {
        let source = Source::new("https://dl.example.test/latest.json", OPENSSL_PUB_PEM).unwrap();
        let envelope = serde_json::to_vec(&serde_json::json!({
            "signed": OPENSSL_MESSAGE,
            "signature": OPENSSL_SIGNATURE,
        }))
        .unwrap();
        let release = verify(&envelope, &source)
            .unwrap()
            .release(&source, "windows")
            .unwrap();
        assert_eq!(release.version, "9.8.7");
        assert_eq!(release.package.size, 3);
    }

    #[test]
    fn tampering_is_rejected() {
        let key = test_key();
        let signed = serde_json::json!({ "windows": windows_entry() }).to_string();
        let good = envelope(&signed, &key);
        assert!(verify(&good, &source()).is_ok());

        // One changed byte in `signed`.
        let mut env: Value = serde_json::from_slice(&good).unwrap();
        env["signed"] = Value::String(signed.replace("1.2.3", "1.2.4"));
        let changed = serde_json::to_vec(&env).unwrap();
        assert_eq!(
            verify(&changed, &source()).unwrap_err().code(),
            "bad_signature"
        );

        // Wrong key.
        let other = SigningKey::from_bytes(&[7u8; 32]);
        assert_eq!(
            verify(&envelope(&signed, &other), &source())
                .unwrap_err()
                .code(),
            "bad_signature"
        );

        // Bad base64.
        let mut env: Value = serde_json::from_slice(&good).unwrap();
        env["signature"] = Value::String("not base64!".into());
        let bad_b64 = serde_json::to_vec(&env).unwrap();
        assert_eq!(
            verify(&bad_b64, &source()).unwrap_err().code(),
            "bad_signature"
        );

        // Truncated signature.
        let sig = key.sign(signed.as_bytes()).to_bytes();
        let mut env: Value = serde_json::from_slice(&good).unwrap();
        env["signature"] =
            Value::String(base64::engine::general_purpose::STANDARD.encode(&sig[..63]));
        let truncated = serde_json::to_vec(&env).unwrap();
        assert_eq!(
            verify(&truncated, &source()).unwrap_err().code(),
            "bad_signature"
        );

        // Malformed envelopes.
        for bad in [
            &b"not json"[..],
            b"{}",
            b"[]",
            br#"{"signed": 1, "signature": "AA=="}"#,
            br#"{"signed": "x"}"#,
        ] {
            assert_eq!(verify(bad, &source()).unwrap_err().code(), "bad_manifest");
        }

        // A correctly signed text that is not a JSON object.
        assert_eq!(
            verify(&envelope("[1,2]", &key), &source())
                .unwrap_err()
                .code(),
            "bad_manifest"
        );
    }

    #[test]
    fn version_comparison() {
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(is_newer("2.0.0", "1.99.99"));
        assert!(is_newer("1.1.1", "1.1.0"));
        assert!(!is_newer("1.1.0", "1.1.0"));
        assert!(!is_newer("1.0.9", "1.1.0"));
        for bad in [
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.2.3+4",
            "1.2.3-rc1",
            " 1.2.3",
            "1..3",
            "01.2.3",
            "1.2.-3",
            "",
            "1.2.99999999999999999999",
        ] {
            assert!(!is_newer(bad, "1.0.0"), "{bad}");
            assert!(!is_newer("9.9.9", bad), "{bad}");
        }
        assert_eq!(parse_version("0.0.0"), Some((0, 0, 0)));
        assert_eq!(parse_version("10.20.30"), Some((10, 20, 30)));
    }

    fn release_with(entry: Value) -> Option<Release> {
        manifest(serde_json::json!({ "windows": entry })).release(&source(), "windows")
    }

    fn with(key: &str, value: Value) -> Value {
        let mut entry = windows_entry();
        entry[key] = value;
        entry
    }

    #[test]
    fn invalid_releases_are_dropped() {
        assert!(release_with(windows_entry()).is_some());
        let cases = [
            (
                "other origin",
                with("url", "https://evil.example.test/x.exe".into()),
            ),
            (
                "other port",
                with("url", "https://dl.example.test:8443/x.exe".into()),
            ),
            ("http", with("url", "http://dl.example.test/x.exe".into())),
            (
                "credentials",
                with("url", "https://u:p@dl.example.test/x.exe".into()),
            ),
            ("not a url", with("url", "/releases/x.exe".into())),
            ("short sha", with("sha256", "abc".into())),
            ("non-hex sha", with("sha256", SHA.replace('0', "g").into())),
            ("zero size", with("size", 0.into())),
            ("huge size", with("size", (MAX_PACKAGE_SIZE + 1).into())),
            ("negative size", with("size", (-1).into())),
            ("string size", with("size", "12".into())),
            ("bad version", with("version", "1.2".into())),
            ("numeric version", with("version", 1.into())),
        ];
        for (name, entry) in cases {
            assert!(release_with(entry).is_none(), "{name}");
        }
        for key in ["version", "url", "sha256", "size"] {
            let mut entry = windows_entry();
            entry.as_object_mut().unwrap().remove(key);
            assert!(release_with(entry).is_none(), "missing {key}");
        }
        assert!(release_with(Value::String("1.2.3".into())).is_none());

        // The explicit default port is the same origin.
        assert!(release_with(with("url", "https://dl.example.test:443/x.exe".into())).is_some());
        // Exactly the maximum size is accepted.
        assert!(release_with(with("size", MAX_PACKAGE_SIZE.into())).is_some());
    }

    #[test]
    fn bad_portable_only_drops_portable() {
        let mut entry = windows_entry();
        entry["portable"]["url"] = "https://evil.example.test/p.zip".into();
        let release = release_with(entry).unwrap();
        assert!(release.portable.is_none());
        assert_eq!(release.package.size, 1234);

        let mut entry = windows_entry();
        entry.as_object_mut().unwrap().remove("portable");
        assert!(release_with(entry).unwrap().portable.is_none());
    }

    #[test]
    fn ios_and_web_have_no_release() {
        let m = manifest(serde_json::json!({
            "ios": { "version": "1.2.3", "commit": "abc", "build": 57 },
            "web": { "version": "1.2.3", "url": "https://web.ferrybeam.com" },
            "windows": windows_entry(),
        }));
        assert!(m.release(&source(), "ios").is_none());
        assert!(m.release(&source(), "web").is_none());
        assert!(m.release(&source(), "windows").is_some());
    }

    /// Linux has one entry per kind of package, each shaped like the
    /// Android or Mac entry; the entries already there read as before.
    #[test]
    fn linux_packages_are_entries_of_their_own() {
        let entry = |file: &str, size: u64| {
            serde_json::json!({
                "version": "1.2.3",
                "commit": "abc",
                "published": "2026-12-10T08:00:00Z",
                "url": format!("https://dl.example.test/releases/1.2.3/{file}"),
                "sha256": SHA,
                "size": size,
            })
        };
        let m = manifest(serde_json::json!({
            "windows": windows_entry(),
            "linux": entry("FerryBeam-1.2.3-linux-x64.deb", 10),
            "linux-rpm": entry("FerryBeam-1.2.3-linux-x64.rpm", 20),
            "linux-tar": entry("FerryBeam-1.2.3-linux-x64.tar.gz", 30),
        }));
        for (platform, file, size) in [
            ("linux", "FerryBeam-1.2.3-linux-x64.deb", 10),
            ("linux-rpm", "FerryBeam-1.2.3-linux-x64.rpm", 20),
            ("linux-tar", "FerryBeam-1.2.3-linux-x64.tar.gz", 30),
        ] {
            let release = m.release(&source(), platform).expect(platform);
            assert_eq!(release.version, "1.2.3");
            assert_eq!(
                release.package.url,
                format!("https://dl.example.test/releases/1.2.3/{file}")
            );
            assert_eq!(release.package.size, size);
            assert!(release.portable.is_none());
        }
        assert_eq!(
            m.release(&source(), "windows"),
            manifest(serde_json::json!({ "windows": windows_entry() }))
                .release(&source(), "windows")
        );
        assert!(m.release(&source(), "linux-x64").is_none());
    }

    // ----------------------------------------------------------- app store

    const BUNDLE: &str = "app.ferrybeam";

    /// The relevant part of a real answer of the lookup.
    const LOOKUP_SAMPLE: &str = r#"

{"resultCount": 1, "results": [{"bundleId": "app.ferrybeam", "version": "1.1",
"trackId": 6838398416, "trackViewUrl": "https://apps.apple.com/us/app/ferrybeam/id6838398416?uo=4",
"kind": "software", "price": 0.0}]}
"#;

    fn lookup(entry: Value) -> Result<Option<StoreRelease>, UpdateError> {
        let body = serde_json::json!({ "resultCount": 1, "results": [entry] });
        parse_app_store_lookup(body.to_string().as_bytes(), BUNDLE)
    }

    fn store_entry() -> Value {
        serde_json::json!({
            "bundleId": BUNDLE,
            "version": "1.2.3",
            "trackId": 6838398416u64,
            "trackViewUrl": "https://apps.apple.com/us/app/ferrybeam/id6838398416?uo=4",
        })
    }

    fn store_with(key: &str, value: Value) -> Value {
        let mut entry = store_entry();
        entry[key] = value;
        entry
    }

    #[test]
    fn app_store_lookup_sample_parses() {
        let release = parse_app_store_lookup(LOOKUP_SAMPLE.as_bytes(), BUNDLE)
            .unwrap()
            .unwrap();
        assert_eq!(
            release,
            StoreRelease {
                version: "1.1".into(),
                url: "https://apps.apple.com/app/id6838398416".into(),
            }
        );
    }

    #[test]
    fn app_store_lookup_without_our_app_is_none() {
        let none = br#"{"resultCount": 0, "results": []}"#;
        assert!(parse_app_store_lookup(none, BUNDLE).unwrap().is_none());

        // Another app's entry is ignored, however malformed.
        let other = serde_json::json!({
            "resultCount": 2,
            "results": [
                { "bundleId": "com.example.other", "version": "junk", "trackId": -1 },
                "not an object",
            ],
        });
        assert!(parse_app_store_lookup(other.to_string().as_bytes(), BUNDLE)
            .unwrap()
            .is_none());

        // Our entry after another app's.
        let both = serde_json::json!({
            "results": [
                { "bundleId": "com.example.other", "version": "9.9", "trackId": 1 },
                store_entry(),
            ],
        });
        let release = parse_app_store_lookup(both.to_string().as_bytes(), BUNDLE)
            .unwrap()
            .unwrap();
        assert_eq!(release.version, "1.2.3");

        // The bundle id must match exactly.
        let dev = lookup(store_with("bundleId", "app.ferrybeam.dev".into())).unwrap();
        assert!(dev.is_none());
        let upper = lookup(store_with("bundleId", "APP.FERRYBEAM".into())).unwrap();
        assert!(upper.is_none());
    }

    #[test]
    fn app_store_lookup_takes_two_and_three_part_versions() {
        for version in ["1.1", "1.2.3", "0.0", "10.20.30"] {
            let release = lookup(store_with("version", version.into()))
                .unwrap()
                .unwrap();
            assert_eq!(release.version, version);
        }
    }

    #[test]
    fn app_store_lookup_rejects_malformed_entries() {
        let cases = [
            ("one part", store_with("version", "1".into())),
            ("four parts", store_with("version", "1.2.3.4".into())),
            ("prefix", store_with("version", "v1.2".into())),
            ("suffix", store_with("version", "1.2-beta".into())),
            ("build", store_with("version", "1.2.3+4".into())),
            ("leading zero", store_with("version", "1.02".into())),
            ("sign", store_with("version", "1.-2".into())),
            ("space", store_with("version", " 1.2".into())),
            ("empty part", store_with("version", "1..2".into())),
            ("empty", store_with("version", "".into())),
            ("numeric version", store_with("version", 1.1.into())),
            ("zero trackId", store_with("trackId", 0.into())),
            ("negative trackId", store_with("trackId", (-5).into())),
            ("string trackId", store_with("trackId", "6838398416".into())),
            ("float trackId", store_with("trackId", 6838398416.5.into())),
        ];
        for (name, entry) in cases {
            let err = lookup(entry).unwrap_err();
            assert_eq!(err.code(), "bad_manifest", "{name}");
        }
        for key in ["version", "trackId"] {
            let mut entry = store_entry();
            entry.as_object_mut().unwrap().remove(key);
            assert_eq!(
                lookup(entry).unwrap_err().code(),
                "bad_manifest",
                "missing {key}"
            );
        }
        for body in [
            &b"not json"[..],
            b"",
            b"[]",
            b"{}",
            br#"{"results": {}}"#,
            br#"{"resultCount": 0}"#,
        ] {
            assert_eq!(
                parse_app_store_lookup(body, BUNDLE).unwrap_err().code(),
                "bad_manifest",
                "{}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[test]
    fn app_store_page_is_never_taken_from_the_answer() {
        for hostile in [
            "https://evil.example/phish",
            "javascript:alert(1)",
            "itms-apps://evil.example/",
        ] {
            let release = lookup(store_with("trackViewUrl", hostile.into()))
                .unwrap()
                .unwrap();
            assert_eq!(release.url, "https://apps.apple.com/app/id6838398416");
        }
        let mut entry = store_entry();
        entry.as_object_mut().unwrap().remove("trackViewUrl");
        let release = lookup(entry).unwrap().unwrap();
        assert_eq!(release.url, "https://apps.apple.com/app/id6838398416");
    }

    #[test]
    fn store_version_comparison() {
        assert!(!is_newer_store_version("1.1", "1.1.0"));
        assert!(is_newer_store_version("1.2", "1.1.0"));
        assert!(is_newer_store_version("1.1.1", "1.1.0"));
        assert!(is_newer_store_version("1.10", "1.9.3"));
        assert!(is_newer_store_version("2.0", "1.99.99"));
        assert!(!is_newer_store_version("1.1.0", "1.1.0"));
        assert!(!is_newer_store_version("1.0", "1.0.1"));
        assert!(!is_newer_store_version("1.0.9", "1.1.0"));
        for bad in [
            "1", "1.2.3.4", "v1.2", "1.2-rc1", "1.02", " 1.2", "1..2", "", "1.-2",
        ] {
            assert!(!is_newer_store_version(bad, "1.0.0"), "{bad}");
        }
        // The app's own version is always X.Y.Z.
        for bad in ["1.0", "1", "1.0.0.0", "junk"] {
            assert!(!is_newer_store_version("9.9", bad), "{bad}");
        }
        assert_eq!(parse_store_version("1.1"), Some((1, 1, 0)));
        assert_eq!(parse_store_version("1.2.3"), Some((1, 2, 3)));
    }

    #[test]
    fn lookup_url_rules_match_the_manifest_url() {
        assert!(fetch_url(APP_STORE_LOOKUP_URL, "lookup").is_ok());
        for bad in [
            "http://itunes.apple.com/lookup",
            "ftp://itunes.apple.com/lookup",
            "http://127.0.0.2/lookup",
            "https://u:p@itunes.apple.com/lookup",
            "not a url",
        ] {
            assert_eq!(
                fetch_url(bad, "lookup").unwrap_err().code(),
                "bad_source",
                "{bad}"
            );
        }
        assert!(fetch_url("http://localhost:9/lookup", "lookup").is_ok());
    }
}
