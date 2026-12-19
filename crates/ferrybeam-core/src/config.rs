//! Start-up configuration of a [`crate::Node`].

use std::{fmt, path::PathBuf, sync::Arc, time::Duration};

use crate::{
    keystore::{KeyProtector, PlainKeyProtector},
    mailbox::OfflineDelivery,
    types::{Platform, RelayPolicy},
};

/// Everything a node needs to start.
#[derive(Clone)]
pub struct NodeConfig {
    /// Directory holding the database, the key file and (by default) the
    /// downloads. Created if missing. One running node per directory.
    pub data_dir: PathBuf,
    /// Device name used when the identity is first created. Later starts
    /// ignore it; use `Node::rename` to change the name.
    pub device_name: String,
    /// Platform of this device.
    pub platform: Platform,
    /// FerryBeam server url (mailbox / push); only used as the initial value
    /// of the `server_url` setting.
    pub server_url: Option<String>,
    /// Default ("official") relay urls. Empty = iroh public relays, which is
    /// the development default. A `relay_url` in the settings overrides this.
    pub default_relays: Vec<String>,
    /// Protects the device secret key at rest.
    pub key_protector: Arc<dyn KeyProtector>,
    /// Offline delivery (mailbox) implementation. `None` = nothing is
    /// delivered while a peer is offline (phase one behaviour).
    pub offline_delivery: Option<Arc<dyn OfflineDelivery>>,
    /// Initial download directory. `None` = `<data_dir>/downloads`.
    pub default_download_dir: Option<PathBuf>,
    /// Relay policy used until the user changes the setting. `None` =
    /// `RelayPolicy::Default`. Only consulted while no policy is stored.
    pub initial_relay_policy: Option<RelayPolicy>,
    /// Announce and look up peers with mDNS on the local network.
    pub enable_mdns: bool,
    /// Timeouts and limits; the defaults follow the design document.
    pub tuning: Tuning,
    /// Test-only switches.
    #[cfg(feature = "test-utils")]
    pub test: TestOptions,
}

impl NodeConfig {
    /// Configuration with defaults for everything but the data directory,
    /// the device name and the platform. Uses [`PlainKeyProtector`].
    pub fn new(
        data_dir: impl Into<PathBuf>,
        device_name: impl Into<String>,
        platform: Platform,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            device_name: device_name.into(),
            platform,
            server_url: None,
            default_relays: Vec::new(),
            key_protector: Arc::new(PlainKeyProtector),
            offline_delivery: None,
            default_download_dir: None,
            initial_relay_policy: None,
            enable_mdns: true,
            tuning: Tuning::default(),
            #[cfg(feature = "test-utils")]
            test: TestOptions::default(),
        }
    }
}

impl fmt::Debug for NodeConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NodeConfig")
            .field("data_dir", &self.data_dir)
            .field("device_name", &self.device_name)
            .field("platform", &self.platform)
            .field("server_url", &self.server_url)
            .field("default_relays", &self.default_relays)
            .field("enable_mdns", &self.enable_mdns)
            .field("tuning", &self.tuning)
            .finish_non_exhaustive()
    }
}

/// Timeouts and limits.
#[derive(Clone, Debug)]
pub struct Tuning {
    /// Files of at least this size need a confirmation before they travel
    /// over the relay under the `Default` policy. Design: 20 MB.
    pub relay_confirm_threshold: u64,
    /// Lifetime of a pairing ticket. Design: 10 minutes.
    pub ticket_ttl: Duration,
    /// How long the host waits for the user to answer a join request.
    pub pairing_response_timeout: Duration,
    /// Wrong secrets tolerated before every outstanding ticket is voided.
    pub pairing_max_failures: u32,
    /// Deadline for establishing a connection to a peer.
    pub dial_timeout: Duration,
    /// First delay before redialing a peer.
    pub reconnect_min: Duration,
    /// Longest delay between redials.
    pub reconnect_max: Duration,
    /// After a transfer connection is opened it usually starts on the relay
    /// and upgrades to a direct path within moments. Policy decisions that
    /// would bother the user wait this long for the upgrade.
    pub relay_grace: Duration,
    /// Downloads running at the same time.
    pub max_concurrent_downloads: usize,
    /// Capacity of the event channel per subscriber.
    pub event_capacity: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            relay_confirm_threshold: 20 * 1024 * 1024,
            ticket_ttl: Duration::from_secs(600),
            pairing_response_timeout: Duration::from_secs(120),
            pairing_max_failures: 5,
            dial_timeout: Duration::from_secs(20),
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
            relay_grace: Duration::from_secs(3),
            max_concurrent_downloads: 4,
            event_capacity: 1024,
        }
    }
}

/// Switches that only exist for tests (feature `test-utils`).
#[cfg(feature = "test-utils")]
#[derive(Clone, Debug, Default)]
pub struct TestOptions {
    /// Use this relay map (from `iroh::test_utils::run_relay_server`) and
    /// accept its self-signed certificate.
    pub relay_map: Option<iroh::RelayMap>,
    /// Bind no IP transports: every connection of this node stays on the
    /// relay. Requires `relay_map`.
    pub relay_only: bool,
    /// Pause this long after every chunk a file is served in, so tests can
    /// interrupt a transfer half way.
    pub send_chunk_delay: Option<Duration>,
}
