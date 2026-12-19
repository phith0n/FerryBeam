//! Checking for a newer app version and downloading it, as Dart sees it.
//!
//! The manifest is fetched and its signature verified, and the package is
//! downloaded and its size and SHA-256 checked, all in
//! `ferrybeam_api::update`; this module only maps types. Errors carry the
//! update module's stable codes: `bad_source`, `network`, `bad_manifest`,
//! `bad_signature`, `bad_package`, `io` (and `invalid_state` when the bridge
//! task itself failed).

use std::{
    future::Future,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use ferrybeam_api::update::{self as updater, Package, Source, UpdateError};
use flutter_rust_bridge::frb;

use crate::{api::node::FbError, runtime::runtime};

/// A release newer than the running version.
#[derive(Debug, Clone)]
pub struct FbUpdate {
    /// `X.Y.Z`.
    pub version: String,
    /// The package the app downloads (the installer on Windows, the DMG on
    /// macOS, the APK on Android).
    pub url: String,
    /// SHA-256 of the package, 64 lowercase hex digits.
    pub sha256: String,
    /// Size of the package in bytes.
    pub size: u64,
    /// The portable archive (Windows only), to offer as a link; `None` when
    /// there is none.
    pub portable_url: Option<String>,
}

/// Another manifest and signing key than FerryBeam's own: test builds only.
#[derive(Debug, Clone)]
pub struct FbUpdateSource {
    /// `https://...`, or `http://` on `127.0.0.1`, `localhost` or `[::1]`.
    pub manifest_url: String,
    /// Ed25519 public key as SPKI PEM (`-----BEGIN PUBLIC KEY-----`).
    pub public_key_pem: String,
}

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

/// The release of `platform` (`windows`, `macos` or `android`) if it is
/// newer than `current_version` (`X.Y.Z`, no build suffix), else `None`.
///
/// Fetches the signed manifest (15 s at most) and verifies its signature
/// before reading it. `test_source` is `None` in user builds (FerryBeam's
/// own manifest and key).
pub async fn check_update(
    platform: String,
    current_version: String,
    test_source: Option<FbUpdateSource>,
) -> Result<Option<FbUpdate>, FbError> {
    on_rt(async move {
        let source = source_of(test_source).map_err(|e| failed("update check", e))?;
        let release = updater::check(&source, &platform, &current_version)
            .await
            .map_err(|e| failed("update check", e))?;
        if let Some(release) = &release {
            tracing::info!("update available: {}", release.version);
        }
        Ok(release.map(|r| FbUpdate {
            version: r.version,
            url: r.package.url,
            sha256: r.package.sha256,
            size: r.package.size,
            portable_url: r.portable.map(|p| p.url),
        }))
    })
    .await
}

/// Downloads the main package of `update` to `dest` and verifies its size
/// and SHA-256. Progress is read with [`update_download_progress`].
///
/// The data goes to `<dest>.part` first; an existing file at `dest` is
/// replaced. When this returns an error, neither `dest` nor `<dest>.part`
/// exists, so a file at `dest` is always a verified one. The URL must be on
/// the manifest's own site (`test_source` as for [`check_update`]).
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
