//! Start-up configuration of a [`crate::Node`].

use std::{fmt, path::PathBuf, sync::Arc, time::Duration};

use crate::{
    keystore::{KeyProtector, PlainKeyProtector},
    mailbox::OfflineDelivery,
    types::{Platform, RelayPolicy},
};

/// FerryBeam's own relay. Used while the relay setting is
/// [`RelayChoice::Official`](crate::RelayChoice::Official), i.e. nothing was
/// chosen.
pub const OFFICIAL_RELAY: &str = "https://relay.ferrybeam.com";

/// FerryBeam's own server (mailbox / push / relay admission). Used while the
/// `server_url` setting is unset.
pub const OFFICIAL_SERVER: &str = "https://api.ferrybeam.com";

/// Everything a node needs to start.
#[derive(Clone)]
pub struct NodeConfig {
    /// Directory holding the database, the key file and the files FerryBeam
    /// keeps (`files/`: received files, partial downloads, files handed over
    /// for sending). Created if missing. One running node per directory.
    /// It may move between starts (iOS app updates): files inside it are
    /// recorded relative to it.
    pub data_dir: PathBuf,
    /// Device name used when the identity is first created. Later starts
    /// ignore it; use `Node::rename` to change the name.
    pub device_name: String,
    /// Platform of this device.
    pub platform: Platform,
    /// `true` (the default): an unset relay or server setting means
    /// [`OFFICIAL_RELAY`] / [`OFFICIAL_SERVER`]. `false` is for tests and
    /// development, which must never touch the official services: an unset
    /// relay setting then means iroh's public relays and an unset server
    /// setting means no server. Explicit settings apply either way.
    pub official_services: bool,
    /// Protects the device secret key at rest.
    pub key_protector: Arc<dyn KeyProtector>,
    /// Custom offline delivery implementation (tests, experiments). `None`
    /// = the built-in server client, active whenever a server is in use
    /// (see [`Settings::server_url`](crate::Settings::server_url)). When
    /// this is `Some`, the built-in client is not used and the node only
    /// calls `deliver` (no registration, mailbox reading or wake-ups).
    pub offline_delivery: Option<Arc<dyn OfflineDelivery>>,
    /// Relay policy used until the user changes the setting. `None` =
    /// `RelayPolicy::Default`. Only consulted while no policy is stored.
    pub initial_relay_policy: Option<RelayPolicy>,
    /// Slow-line file rule used until the user changes the setting. `None`
    /// = ask above [`Tuning::default_slow_file_limit`]. Only consulted
    /// while none is stored.
    pub initial_slow_files: Option<crate::SlowFiles>,
    /// Announce and look up peers with mDNS on the local network.
    pub enable_mdns: bool,
    /// Ask the router for a port mapping (UPnP, PCP, NAT-PMP), which helps
    /// direct connections across the internet. The probe reaches the
    /// gateway on the local network as soon as the endpoint binds, which on
    /// iOS raises the local network permission prompt at launch; the iPhone
    /// app turns it off.
    pub enable_portmapper: bool,
    /// Use Bluetooth Low Energy when the platform attaches a driver
    /// ([`Node::ble_attach`](crate::Node::ble_attach)). Off by default; the
    /// app turns it on, the command line client does not.
    pub enable_ble: bool,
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
            official_services: true,
            key_protector: Arc::new(PlainKeyProtector),
            offline_delivery: None,
            initial_relay_policy: None,
            initial_slow_files: None,
            enable_mdns: true,
            enable_portmapper: true,
            enable_ble: false,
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
            .field("official_services", &self.official_services)
            .field("enable_mdns", &self.enable_mdns)
            .field("enable_portmapper", &self.enable_portmapper)
            .field("enable_ble", &self.enable_ble)
            .field("tuning", &self.tuning)
            .finish_non_exhaustive()
    }
}

/// Timeouts and limits.
#[derive(Clone, Debug)]
pub struct Tuning {
    /// The [`SlowFiles::AskAbove`](crate::SlowFiles::AskAbove) limit in
    /// force until the user changes the setting: larger files ask before
    /// they travel over a slow line. 10 MiB.
    pub default_slow_file_limit: u64,
    /// Largest file that may travel over a shared relay (FerryBeam's own
    /// or iroh's public ones; a relay the user runs has no cap), whatever
    /// the user answers. `None` = no cap. 100 MiB unless the embedding
    /// program says otherwise: a program that forgets it is still capped.
    pub shared_relay_file_cap: Option<u64>,
    /// Lifetime of a text pairing ticket (`TicketKind::Text`). 10 minutes.
    pub ticket_ttl: Duration,
    /// Lifetime of a QR pairing ticket (`TicketKind::Qr`). 60 seconds: the
    /// application shows a new one every half of this, so a code that was
    /// just replaced on screen still works for the other half.
    pub qr_ticket_ttl: Duration,
    /// How long a device waits for its user to answer a join request.
    pub pairing_response_timeout: Duration,
    /// Wrong secrets aimed at one ticket before that ticket is voided.
    pub pairing_max_failures: u32,
    /// Deadline for establishing a connection to a peer.
    pub dial_timeout: Duration,
    /// How long `create_pairing_ticket` waits, counted from the moment the
    /// network started (node start, policy change or `network_changed`),
    /// for the connection to the home relay, so the ticket can name the
    /// relay. Past that moment a ticket is made at once with what is known.
    /// Default: 5 seconds.
    pub ticket_relay_wait: Duration,
    /// When joining with a ticket that names a relay and direct addresses,
    /// the connection is first tried over the relay alone, and only after
    /// this long also over the direct addresses (see "Dialing a pairing code"
    /// in `docs/architecture/connectivity.md` for why). Default: 5 seconds.
    pub pairing_relay_head_start: Duration,
    /// When joining while this device is not yet connected to its own home
    /// relay (it has just come online: iroh may take tens of seconds to
    /// redial a relay after the network returns), the join's dial timeout
    /// is extended until this long after the network started, so a relay
    /// path still has a chance. Direct addresses are tried as usual.
    /// Default: 30 seconds.
    pub pairing_relay_wait: Duration,
    /// First delay before redialing a peer.
    pub reconnect_min: Duration,
    /// Longest delay between redials.
    pub reconnect_max: Duration,
    /// How long a transfer waits on a relay path before the user is asked
    /// whether a large file may use the relay (`Default` policy). A fresh
    /// connection usually starts on the relay and upgrades to a direct path
    /// within moments, and an established one can drop to the relay for a
    /// while when it was idle; during this time the transfer simply waits
    /// (state `WaitingDirect`, no file bytes over the relay).
    pub relay_grace: Duration,
    /// Downloads running at the same time.
    pub max_concurrent_downloads: usize,
    /// Largest file this device downloads at all (automatically or when
    /// asked). Larger announced files end in `Failed` with the error code
    /// `too_large`. Default: 64 GiB.
    pub max_file_size: u64,
    /// Free space a download must leave on the volume of the data
    /// directory. The reserve actually used is the smaller of this value and
    /// a tenth of the volume's capacity, so small volumes are not locked
    /// out. A download that would eat into it does not start (`Failed`,
    /// `insufficient_space`); one that is running stops when the free space
    /// falls below half of it (other writers on the same volume). Default:
    /// 1 GiB.
    pub min_free_space: u64,
    /// Partial files (`.fbpart`) that did not change for this long are
    /// removed when the node starts; the download, if still wanted, starts
    /// over. Default: 7 days.
    pub stale_part_after: Duration,
    /// Capacity of the event channel per subscriber.
    pub event_capacity: usize,
    /// When a server is configured, how long `Node::start` waits for the
    /// registration before connecting to the relay. Failure (or timeout)
    /// does not stop the start: registration continues in the background.
    pub server_register_timeout: Duration,
    /// Timeout of every other request to the server.
    pub server_request_timeout: Duration,
    /// How often the mailbox is read while running (desktop devices have
    /// no push). Design: about a minute.
    pub mailbox_poll_interval: Duration,
    /// First delay before retrying a failed registration or delivery.
    pub server_retry_min: Duration,
    /// Longest delay between retries (exponential backoff).
    pub server_retry_max: Duration,
    /// Shortest time between two wake requests for the same device.
    pub wake_interval: Duration,
    /// A member whose deliveries the server keeps refusing (`forbidden` /
    /// `not_found`) is reported with a `mailbox_forbidden` event only after
    /// the refusals lasted this long. Retries continue regardless.
    pub mailbox_refused_report_after: Duration,
    /// FerryBeam warns (`StorageUsage::over_limit`, `storage_warning`
    /// event) when its data directory holds more than this. Default: 5 GiB.
    pub storage_warn_used: u64,
    /// ... or when less than this percentage of the volume is free.
    /// Default: 10.
    pub storage_warn_free_percent: u8,
    /// Files under `<data_dir>/files/` that no item refers to are deleted
    /// once they did not change for this long (the margin covers files
    /// being handed over while their entry is not written yet). Default:
    /// 1 hour.
    pub orphan_grace: Duration,
    /// A message that could not be handed to a recipient for this long
    /// (still `waiting`: never reached it directly, never went into its
    /// mailbox) is given up (`expired`). Also how long a file this device
    /// sent is protected from the cleanup rules while a recipient may still
    /// fetch it. Default: 30 days.
    pub delivery_ttl: Duration,
    /// Bluetooth scanning while the device only looks for members that are
    /// away (no ticket out, no join under way, no session that lost its
    /// Bluetooth link): advertising runs all the time, scanning runs
    /// without a break for this long from the start of the search, then in
    /// windows (`docs/architecture/bluetooth.md`). Default: 5 minutes.
    pub ble_scan_continuous: Duration,
    /// Length of one scanning window after that. Default: 10 seconds.
    pub ble_scan_window: Duration,
    /// One window per this long (plus up to a tenth of it, drawn at random
    /// once per search) until `ble_scan_slow_after`. Default: 60 seconds.
    pub ble_scan_period: Duration,
    /// From this long after the start of the search, one window per
    /// `ble_scan_slow_period`. Default: 30 minutes.
    pub ble_scan_slow_after: Duration,
    /// See `ble_scan_slow_after`. Default: 180 seconds.
    pub ble_scan_slow_period: Duration,
    /// While a session has no path but Bluetooth and nothing changes, this
    /// device tries this often to give it a network path. Default: 5 minutes.
    pub bluetooth_return_period: Duration,
    /// Bytes of a file still to fetch from which on it is worth a Wi-Fi link
    /// (`docs/architecture/wifi-link.md`). Default: 4 MiB.
    pub wifi_link_min_file: u64,
    /// A Wi-Fi link that is not ready this long after the first `Want` is
    /// given up; long enough for a user to read the phone's system prompt.
    /// Default: 2 minutes.
    pub wifi_link_setup_timeout: Duration,
    /// How long a device looks for the other one over Bluetooth, from the
    /// first `Want`; a Wi-Fi link is made only with a device that is near.
    /// Default: 60 seconds.
    pub wifi_link_near_wait: Duration,
    /// A Wi-Fi link no transfer has used for this long ends. Default: 60
    /// seconds.
    pub wifi_link_idle: Duration,
    /// After an attempt at a Wi-Fi link that came to nothing the pair does
    /// not try again for this long; twice as long after each further time in
    /// a row that a network was started for it. Default: 10 minutes.
    pub wifi_link_retry_after: Duration,
    /// Longest such pause, and how long a failure counts. Default: 24 hours.
    pub wifi_link_retry_max: Duration,
    /// Keep-alive interval of the connection of a Wi-Fi link. Default: 1
    /// second.
    pub wifi_link_keep_alive: Duration,
    /// When the connection of a Wi-Fi link hears nothing for this long, the
    /// link is dead. Default: 5 seconds.
    pub wifi_link_idle_timeout: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            default_slow_file_limit: 10 * 1024 * 1024,
            shared_relay_file_cap: Some(100 * 1024 * 1024),
            ticket_ttl: Duration::from_secs(600),
            qr_ticket_ttl: Duration::from_secs(60),
            pairing_response_timeout: Duration::from_secs(120),
            pairing_max_failures: 5,
            dial_timeout: Duration::from_secs(20),
            ticket_relay_wait: Duration::from_secs(5),
            pairing_relay_head_start: Duration::from_secs(5),
            pairing_relay_wait: Duration::from_secs(30),
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
            relay_grace: Duration::from_secs(15),
            max_concurrent_downloads: 4,
            max_file_size: 64 * 1024 * 1024 * 1024,
            min_free_space: 1024 * 1024 * 1024,
            stale_part_after: Duration::from_secs(7 * 24 * 3600),
            event_capacity: 1024,
            server_register_timeout: Duration::from_secs(3),
            server_request_timeout: Duration::from_secs(15),
            mailbox_poll_interval: Duration::from_secs(60),
            server_retry_min: Duration::from_secs(2),
            server_retry_max: Duration::from_secs(300),
            wake_interval: Duration::from_secs(120),
            mailbox_refused_report_after: Duration::from_secs(600),
            storage_warn_used: 5 * 1024 * 1024 * 1024,
            storage_warn_free_percent: 10,
            orphan_grace: Duration::from_secs(3600),
            delivery_ttl: Duration::from_secs(30 * 24 * 3600),
            ble_scan_continuous: Duration::from_secs(300),
            ble_scan_window: Duration::from_secs(10),
            ble_scan_period: Duration::from_secs(60),
            ble_scan_slow_after: Duration::from_secs(1800),
            ble_scan_slow_period: Duration::from_secs(180),
            bluetooth_return_period: Duration::from_secs(300),
            wifi_link_min_file: 4 * 1024 * 1024,
            wifi_link_setup_timeout: Duration::from_secs(120),
            wifi_link_near_wait: Duration::from_secs(60),
            wifi_link_idle: Duration::from_secs(60),
            wifi_link_retry_after: Duration::from_secs(600),
            wifi_link_retry_max: Duration::from_secs(24 * 3600),
            wifi_link_keep_alive: Duration::from_secs(1),
            wifi_link_idle_timeout: Duration::from_secs(5),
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
    /// Server url used while the `server_url` setting is unset (instead of
    /// the official server, or none with `official_services` off).
    pub server_url: Option<String>,
    /// Reach the relays through this HTTP proxy (`http://127.0.0.1:PORT`), so
    /// a test can cut one device off while another keeps the same relays.
    pub relay_proxy: Option<String>,
    /// The pauses before the attempts to leave Bluetooth that follow news
    /// (instead of a second to a minute), so a test can have them over with,
    /// or keep this node from making any.
    pub bluetooth_return_waits: Option<[Duration; 5]>,
    /// Bind no IP transports: every connection of this node stays on the
    /// relay. Requires `relay_map`.
    pub relay_only: bool,
    /// Bind no IP transports, with or without a relay (Bluetooth tests:
    /// with the `Offline` policy, Bluetooth is the only way out).
    pub no_ip: bool,
    /// Pause this long after every chunk a file is served in, so tests can
    /// interrupt a transfer half way.
    pub send_chunk_delay: Option<Duration>,
    /// Serve no byte of a file at or past this offset: the sender waits
    /// before the chunk that would cross it until the value is raised (or
    /// the node shuts down). Lets tests stop a transfer at a known point
    /// regardless of machine speed. Can be changed while the node runs.
    pub send_limit: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Pretend the volume of the data directory has this many free
    /// bytes (on a volume so large that `min_free_space` applies as is)
    /// instead of asking the system.
    /// Can be changed while the node runs.
    pub free_space: Option<Arc<std::sync::atomic::AtomicU64>>,
}
