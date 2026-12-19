//! Checking for a newer app version and downloading it, as Dart sees it.
//!
//! The manifest is fetched and its signature verified, the App Store is
//! asked (iPhone), and the package is downloaded and its size and SHA-256
//! checked, all in `ferrybeam_api::update`; this module only maps types.
//! Errors carry the update module's stable codes: `bad_source`, `network`,
//! `bad_manifest`, `bad_signature`, `bad_package`, `io` (and `invalid_state`
//! when the bridge task itself failed).

use std::{
    future::Future,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use ferrybeam_api::update::{self as updater, Advice, Package, Source, UpdateError, Urgency};
use flutter_rust_bridge::frb;

use crate::{api::node::FbError, runtime::runtime};

/// A release newer than the running version.
#[derive(Debug, Clone)]
pub struct FbUpdate {
    /// `X.Y.Z`; on iPhone the App Store's version, `X.Y` or `X.Y.Z`.
    pub version: String,
    /// The package the app downloads (the installer on Windows, the DMG on
    /// macOS, the APK on Android); on iPhone the app's App Store page.
    pub url: String,
    /// SHA-256 of the package, 64 lowercase hex digits; empty on iPhone.
    pub sha256: String,
    /// Size of the package in bytes; 0 on iPhone.
    pub size: u64,
    /// The portable archive (Windows only), to offer as a link; `None` when
    /// there is none.
    pub portable_url: Option<String>,
    /// What the version brings, in every language the manifest has (Dart
    /// picks one); empty when there are none. Plain text as the manifest
    /// gives it after `ferrybeam_api::update` cleaned it.
    pub notes: Vec<FbReleaseNotes>,
    /// How strongly the running version is asked to update.
    pub urgency: FbUrgency,
}

/// The release notes in one language.
#[derive(Debug, Clone)]
pub struct FbReleaseNotes {
    /// Language code as the manifest keys it (`en`, `zh`, `zh-hant`).
    pub language: String,
    /// Lines separated by `\n`.
    pub text: String,
}

/// How strongly an update is asked for (`ferrybeam_api::update::Urgency`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FbUrgency {
    /// An ordinary update: offered, and the user may put it off.
    Normal,
    /// The running version is older than the manifest's `important_below`.
    Important,
    /// The running version is older than the manifest's `required_below`.
    Required,
}

/// The notes and urgency of `advice` for a copy of `current_version`.
fn advice_of(advice: Advice, current_version: &str) -> (Vec<FbReleaseNotes>, FbUrgency) {
    let urgency = match advice.urgency(current_version) {
        Urgency::Normal => FbUrgency::Normal,
        Urgency::Important => FbUrgency::Important,
        Urgency::Required => FbUrgency::Required,
    };
    let notes = advice
        .notes
        .into_iter()
        .map(|(language, text)| FbReleaseNotes { language, text })
        .collect();
    (notes, urgency)
}

/// Another manifest and signing key than FerryBeam's own: test builds only.
/// On iPhone `manifest_url` is the App Store lookup address to ask instead;
/// the manifest is then read next to it ([`manifest_next_to`]) and verified
/// with `public_key_pem`.
#[derive(Debug, Clone)]
pub struct FbUpdateSource {
    /// `https://...`, or `http://` on `127.0.0.1`, `localhost` or `[::1]`.
    pub manifest_url: String,
    /// Ed25519 public key as SPKI PEM (`-----BEGIN PUBLIC KEY-----`).
    pub public_key_pem: String,
}

/// The iPhone app's bundle id, as the App Store knows it.
const IOS_BUNDLE_ID: &str = "app.ferrybeam";

/// Bytes received by the running (or last) download.
static PROGRESS: AtomicU64 = AtomicU64::new(0);

fn source_of(test_source: Option<FbUpdateSource>) -> Result<Source, UpdateError> {
    match test_source {
        None => Ok(Source::official()),
        Some(s) => Source::new(&s.manifest_url, &s.public_key_pem),
    }
}

/// Logs a failure in one line and maps it for Dart. Being offline is
/// ordinary (`info`); anything else is worth a look (`warn`).
fn failed(what: &str, e: UpdateError) -> FbError {
    match e {
        UpdateError::Network(_) => tracing::info!("{what} failed: {} ({e})", e.code()),
        _ => tracing::warn!("{what} failed: {} ({e})", e.code()),
    }
    FbError {
        code: e.code().to_string(),
        message: e.to_string(),
    }
}

/// Runs a future on the bridge's own runtime (see runtime.rs): reqwest needs
/// a Tokio context, which FRB's executor need not be.
async fn on_rt<F, T>(future: F) -> Result<T, FbError>
where
    F: Future<Output = Result<T, FbError>> + Send + 'static,
    T: Send + 'static,
{
    runtime().spawn(future).await.map_err(|e| FbError {
        code: "invalid_state".to_string(),
        message: format!("bridge task failed: {e}"),
    })?
}

/// The release of `platform` (`windows`, `macos`, `android` or `ios`) if it
/// is newer than `current_version` (`X.Y.Z`, no build suffix), else `None`.
///
/// Fetches the signed manifest (15 s at most) and verifies its signature
/// before reading it. `test_source` is `None` in user builds (FerryBeam's
/// own manifest and key).
///
/// `ios` asks the App Store instead (Apple's lookup, 15 s at most; not
/// signed, see `ferrybeam_api::update::check_app_store`): the result's `url`
/// is the app's App Store page, `sha256` is empty and `size` 0, and it is
/// never downloaded. When the store has a newer version, the signed
/// manifest's `ios` entry adds notes and urgency as far as the store's
/// version allows; without the manifest the update is an ordinary one. A
/// `test_source` gives the lookup address to ask, and the manifest next to
/// it is verified with its key.
///
/// The result carries the release notes and the urgency for
/// `current_version`.
pub async fn check_update(
    platform: String,
    current_version: String,
    test_source: Option<FbUpdateSource>,
) -> Result<Option<FbUpdate>, FbError> {
    if platform == "ios" {
        return check_app_store(current_version, test_source).await;
    }
    on_rt(async move {
        let source = source_of(test_source).map_err(|e| failed("update check", e))?;
        let release = updater::check(&source, &platform, &current_version)
            .await
            .map_err(|e| failed("update check", e))?;
        let Some(r) = release else {
            return Ok(None);
        };
        let (notes, urgency) = advice_of(r.advice, &current_version);
        tracing::info!("update available: {} ({urgency:?})", r.version);
        Ok(Some(FbUpdate {
            version: r.version,
            url: r.package.url,
            sha256: r.package.sha256,
            size: r.package.size,
            portable_url: r.portable.map(|p| p.url),
            notes,
            urgency,
        }))
    })
    .await
}

/// The iPhone's part of [`check_update`]. When the App Store has a newer
/// version, the signed manifest is read too for its notes and thresholds
/// (`ferrybeam_api::update::store_advice`); if that fails, the update is an
/// ordinary one without notes, exactly as without a manifest.
async fn check_app_store(
    current_version: String,
    test_source: Option<FbUpdateSource>,
) -> Result<Option<FbUpdate>, FbError> {
    on_rt(async move {
        let (lookup_url, manifest_source) = match test_source {
            None => (
                updater::APP_STORE_LOOKUP_URL.to_string(),
                Ok(Source::official()),
            ),
            Some(s) => {
                let manifest = Source::new(&manifest_next_to(&s.manifest_url), &s.public_key_pem);
                (s.manifest_url, manifest)
            }
        };
        let release = updater::check_app_store(&lookup_url, IOS_BUNDLE_ID, &current_version)
            .await
            .map_err(|e| failed("update check", e))?;
        let Some(r) = release else {
            return Ok(None);
        };
        let manifest = match manifest_source {
            Ok(source) => updater::fetch(&source).await,
            Err(e) => Err(e),
        };
        let advice = match manifest {
            Ok(manifest) => updater::store_advice(&manifest, "ios", &r.version),
            Err(e) => {
                // Logged in one line; the store's update stays as it is.
                failed("update manifest for the App Store version", e);
                Advice::default()
            }
        };
        let (notes, urgency) = advice_of(advice, &current_version);
        tracing::info!(
            "update available in the App Store: {} ({urgency:?})",
            r.version
        );
        Ok(Some(FbUpdate {
            version: r.version,
            url: r.url,
            sha256: String::new(),
            size: 0,
            portable_url: None,
            notes,
            urgency,
        }))
    })
    .await
}

/// Test builds on iPhone: the manifest next to the lookup address given as
/// `--update-url`, i.e. that address with its query and last path segment
/// replaced by `latest.json` (`http://127.0.0.1:8123/lookup` →
/// `http://127.0.0.1:8123/latest.json`), as the Mac's Sparkle feed is found
/// next to the manifest.
fn manifest_next_to(lookup_url: &str) -> String {
    let base = lookup_url.split(['?', '#']).next().unwrap_or(lookup_url);
    let host = base.find("://").map_or(0, |i| i + 3);
    let dir = match base[host..].rfind('/') {
        Some(slash) => &base[..host + slash],
        None => base,
    };
    format!("{dir}/latest.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_maps_notes_and_urgency() {
        let (notes, urgency) = advice_of(Advice::default(), "1.0.0");
        assert!(notes.is_empty());
        assert_eq!(urgency, FbUrgency::Normal);

        // The thresholds are private to `ferrybeam_api` (its own tests cover
        // them); the notes go over in the manifest's order.
        let mut advice = Advice::default();
        advice.notes.insert("zh".into(), "• 二".into());
        advice.notes.insert("en".into(), "• One\n• Two".into());
        let (notes, urgency) = advice_of(advice, "1.0.0");
        assert_eq!(urgency, FbUrgency::Normal);
        let notes: Vec<_> = notes
            .iter()
            .map(|n| (n.language.as_str(), n.text.as_str()))
            .collect();
        assert_eq!(notes, [("en", "• One\n• Two"), ("zh", "• 二")]);
    }

    #[test]
    fn the_test_manifest_is_next_to_the_lookup_address() {
        for (lookup, manifest) in [
            (
                "http://127.0.0.1:8123/lookup",
                "http://127.0.0.1:8123/latest.json",
            ),
            (
                "http://127.0.0.1:8123/store/lookup?bundleId=x",
                "http://127.0.0.1:8123/store/latest.json",
            ),
            (
                "http://localhost:8123/",
                "http://localhost:8123/latest.json",
            ),
            ("http://localhost:8123", "http://localhost:8123/latest.json"),
            (
                "https://example.test/a/b#frag",
                "https://example.test/a/latest.json",
            ),
        ] {
            assert_eq!(manifest_next_to(lookup), manifest, "{lookup}");
        }
    }
}

/// Downloads the main package of `update` to `dest` and verifies its size
/// and SHA-256. Progress is read with [`update_download_progress`].
///
/// The data goes to `<dest>.part` first; an existing file at `dest` is
/// replaced. When this returns an error, neither `dest` nor `<dest>.part`
/// exists, so a file at `dest` is always a verified one. The URL must be on
/// the manifest's own site (`test_source` as for [`check_update`]). Not
/// used on iPhone, where the App Store installs updates.
pub async fn download_update(
    update: FbUpdate,
    dest: String,
    test_source: Option<FbUpdateSource>,
) -> Result<(), FbError> {
    PROGRESS.store(0, Ordering::Relaxed);
    on_rt(async move {
        let source = source_of(test_source).map_err(|e| failed("update download", e))?;
        let package = Package {
            url: update.url,
            sha256: update.sha256,
            size: update.size,
        };
        let progress = |received: u64| PROGRESS.store(received, Ordering::Relaxed);
        updater::download(&source, &package, &PathBuf::from(dest), &progress)
            .await
            .map_err(|e| failed("update download", e))?;
        tracing::info!("update {} downloaded", update.version);
        Ok(())
    })
    .await
}

/// Bytes of the running (or last) download received so far; 0 before the
/// first download and right after one starts.
#[frb(sync)]
pub fn update_download_progress() -> u64 {
    PROGRESS.load(Ordering::Relaxed)
}
