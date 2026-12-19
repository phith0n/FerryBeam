//! Phase-one toolchain probe.
//!
//! Proves that a crate depending on iroh builds and runs inside the Flutter
//! app on Windows and Android, and that both call shapes the real backend
//! needs work across the bridge: an async request/response call and a
//! Rust-to-Dart event stream. None of this ships in phase two; the functions
//! are replaced by the bindings to `ferrybeam-core`'s `Node`.

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

use iroh::{endpoint::presets, Endpoint, Watcher};
use tokio::sync::OnceCell;

use crate::{diag, frb_generated::StreamSink, runtime::runtime};

/// What the probe found.
pub struct IrohProbe {
    /// The endpoint's public key, 64 lowercase hex characters.
    pub endpoint_id: String,
    /// Home relay URL, if a relay connection was established in time.
    pub relay_url: Option<String>,
    /// Whether the endpoint reported a live relay connection.
    pub relay_connected: bool,
    /// Direct addresses the endpoint currently advertises (LAN and reflexive).
    pub direct_addrs: Vec<String>,
    /// Local sockets the endpoint is bound to.
    pub bound_sockets: Vec<String>,
    /// Milliseconds from bind to the relay connection, or to giving up.
    pub elapsed_ms: u64,
    /// How many times `probe_iroh` has run in this process. Greater than one
    /// with an unchanged `endpoint_id` shows the endpoint is a process-wide
    /// singleton that outlives individual calls.
    pub call_count: u32,
    /// Android only: whether Kotlin installed the JNI context before the
    /// first bind. Always false elsewhere.
    pub android_context_installed: bool,
    /// Warnings and errors logged by iroh and its dependencies so far.
    pub diagnostics: Vec<String>,
}

/// One item of the Rust-to-Dart stream.
pub enum ProbeEvent {
    /// Sent once per second.
    Tick { seq: u32, uptime_ms: u64 },
    /// The home relay connection changed.
    Relay { url: Option<String>, connected: bool },
    /// The set of advertised direct addresses changed.
    DirectAddrs { addrs: Vec<String> },
    /// The stream is ending after the requested number of ticks.
    Done,
}

static ENDPOINT: OnceCell<Endpoint> = OnceCell::const_new();
static CALLS: AtomicU32 = AtomicU32::new(0);

async fn endpoint() -> Result<&'static Endpoint, String> {
    ENDPOINT
        .get_or_try_init(|| async {
            diag::install();
            // `presets::N0`: n0's public relays and DNS-based address lookup,
            // which is what design.md section 6 prescribes until FerryBeam's
            // own relay is deployed.
            Endpoint::builder(presets::N0)
                .bind()
                .await
                .map_err(|e| format!("bind failed: {e:#}"))
        })
        .await
}

/// The endpoint, if one has been bound in this process.
pub(crate) fn current_endpoint() -> Option<&'static Endpoint> {
    ENDPOINT.get()
}

fn relay_state(endpoint: &Endpoint) -> (Option<String>, bool) {
    let statuses = endpoint.home_relay_status().get();
    let connected = statuses.iter().find(|s| s.is_connected());
    match connected.or(statuses.first()) {
        Some(status) => (Some(status.url().to_string()), status.is_connected()),
        None => (None, false),
    }
}

fn direct_addrs(endpoint: &Endpoint) -> Vec<String> {
    let mut addrs: Vec<String> = endpoint.addr().ip_addrs().map(|a| a.to_string()).collect();
    addrs.sort();
    addrs
}

/// Binds an iroh endpoint (once per process) and reports its EndpointId and
/// the relay it connected to, waiting up to `wait_relay_secs` for the relay.
pub async fn probe_iroh(wait_relay_secs: u32) -> Result<IrohProbe, String> {
    // Run on our own runtime, not on the bridge's executor: see runtime.rs.
    runtime()
        .spawn(async move {
            let started = Instant::now();
            let endpoint = endpoint().await?;
            let online = tokio::time::timeout(
                Duration::from_secs(wait_relay_secs.into()),
                endpoint.online(),
            )
            .await
            .is_ok();
            if !online {
                diag::note(format!("no relay connection after {wait_relay_secs}s"));
            }
            let (relay_url, relay_connected) = relay_state(endpoint);
            Ok(IrohProbe {
                endpoint_id: endpoint.id().to_string(),
                relay_url,
                relay_connected,
                direct_addrs: direct_addrs(endpoint),
                bound_sockets: endpoint.bound_sockets().iter().map(|a| a.to_string()).collect(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                call_count: CALLS.fetch_add(1, Ordering::SeqCst) + 1,
                android_context_installed: android_context_installed(),
                diagnostics: diag::captured(),
            })
        })
        .await
        .map_err(|e| format!("probe task failed: {e}"))?
}

/// Pushes a [`ProbeEvent::Tick`] every second, plus relay and address changes
/// as they happen, for `ticks` seconds (0 means until the Dart side stops
/// listening).
pub async fn watch_probe(sink: StreamSink<ProbeEvent>, ticks: u32) -> Result<(), String> {
    runtime()
        .spawn(async move {
            let endpoint = endpoint().await?;
            let started = Instant::now();
            let mut last_relay = None;
            let mut last_addrs = None;
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            let mut seq = 0u32;
            loop {
                interval.tick().await;
                seq += 1;
                let relay = relay_state(endpoint);
                if last_relay.as_ref() != Some(&relay) {
                    let event = ProbeEvent::Relay { url: relay.0.clone(), connected: relay.1 };
                    if sink.add(event).is_err() {
                        break;
                    }
                    last_relay = Some(relay);
                }
                let addrs = direct_addrs(endpoint);
                if last_addrs.as_ref() != Some(&addrs) {
                    if sink.add(ProbeEvent::DirectAddrs { addrs: addrs.clone() }).is_err() {
                        break;
                    }
                    last_addrs = Some(addrs);
                }
                let tick = ProbeEvent::Tick { seq, uptime_ms: started.elapsed().as_millis() as u64 };
                if sink.add(tick).is_err() {
                    // The Dart listener is gone.
                    break;
                }
                if ticks != 0 && seq >= ticks {
                    let _ = sink.add(ProbeEvent::Done);
                    break;
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| format!("watch task failed: {e}"))?
}

/// Writes `<dir>/<name>.fbpart`, renames it to `<dir>/<name>`, reads it back
/// and deletes it: the exact sequence a download performs (design.md 5).
/// Used to check that plain file paths work under Android's shared
/// `Download/FerryBeam` directory.
pub async fn probe_download_dir(dir: String) -> Result<String, String> {
    runtime()
        .spawn_blocking(move || {
            use std::fs;
            let dir = std::path::PathBuf::from(dir);
            fs::create_dir_all(&dir).map_err(|e| format!("create_dir_all: {e}"))?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or_default();
            let name = format!("ferrybeam-probe-{stamp}.txt");
            let part = dir.join(format!("{name}.fbpart"));
            let done = dir.join(&name);
            let body = b"FerryBeam storage probe\n";
            fs::write(&part, body).map_err(|e| format!("write .fbpart: {e}"))?;
            fs::rename(&part, &done).map_err(|e| format!("rename: {e}"))?;
            let read = fs::read(&done).map_err(|e| format!("read back: {e}"))?;
            fs::remove_file(&done).map_err(|e| format!("remove: {e}"))?;
            if read != body {
                return Err("read back different bytes".to_string());
            }
            Ok(format!("ok: wrote, renamed, read and removed {}", done.display()))
        })
        .await
        .map_err(|e| format!("storage task failed: {e}"))?
}

fn android_context_installed() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::android::context_installed()
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}
