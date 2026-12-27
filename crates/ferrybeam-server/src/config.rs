//! Configuration: a TOML file plus environment variable overrides.
//!
//! Every key of the TOML file can be overridden by an environment variable
//! named `FERRYBEAM__<SECTION>__<KEY>` (upper case, sections separated by a
//! double underscore), for example:
//!
//! ```text
//! FERRYBEAM__SERVER__LISTEN=0.0.0.0:8080
//! FERRYBEAM__LIMITS__MAX_ENVELOPE_BYTES=16384
//! FERRYBEAM__SERVER__TRUSTED_PROXIES=["10.0.0.0/8"]
//! FERRYBEAM__RELAY__AUTH_TOKEN=secret
//! FERRYBEAM__PUSH__FCM__SERVICE_ACCOUNT_FILE=/secrets/fcm.json
//! ```
//!
//! The value is read as a TOML value when that fits the key's type (numbers,
//! booleans, arrays) and as a plain string otherwise.

use std::{fmt, net::SocketAddr, path::Path, path::PathBuf};

use ferrybeam_api::limits;
use ipnet::IpNet;
use serde::Deserialize;

/// Prefix of environment variables that override configuration keys.
pub const ENV_PREFIX: &str = "FERRYBEAM__";

/// Errors while loading or validating configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read config file {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The I/O error.
        source: std::io::Error,
    },
    /// The file is not valid TOML or has unknown / mistyped keys.
    #[error("invalid config file {path}: {message}")]
    Parse {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// An environment override could not be applied.
    #[error("invalid environment override {var}: {message}")]
    Env {
        /// The variable name.
        var: String,
        /// What is wrong.
        message: String,
    },
    /// The values are syntactically fine but make no sense together.
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

/// Complete server configuration. Every field has a default.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Listeners, database, reverse proxy handling.
    pub server: ServerConfig,
    /// Request signature checking.
    pub auth: AuthConfig,
    /// Quotas.
    pub limits: LimitsConfig,
    /// Request rate limits.
    pub rate_limit: RateLimitConfig,
    /// `iroh-relay` access-control callback.
    pub relay: RelayConfig,
    /// What a plan ("Plus") gives the devices it covers.
    pub plan: PlanConfig,
    /// Push delivery.
    pub push: PushConfig,
    /// Logging.
    pub log: LogConfig,
}

/// `[server]`
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// Address of the public listener (`/healthz`, `/v1/*`).
    pub listen: SocketAddr,
    /// Optional separate listener for `/internal/*`. When set, the internal
    /// routes are served **only** there and the public listener answers 404
    /// for them. When unset, they are served on the public listener.
    pub internal_listen: Option<SocketAddr>,
    /// SQLite database file. `:memory:` gives a throw-away database.
    pub database: PathBuf,
    /// Header that carries the real client address when running behind a
    /// reverse proxy, e.g. `X-Forwarded-For` or `X-Real-IP`. Empty = use the
    /// TCP peer address.
    pub trusted_proxy_header: String,
    /// Addresses / networks of the reverse proxies whose
    /// `trusted_proxy_header` is believed, as CIDR (`10.0.0.0/8`) or single
    /// addresses (`127.0.0.1`). Required when the header is set.
    #[serde(deserialize_with = "deserialize_nets")]
    pub trusted_proxies: Vec<IpNet>,
    /// How long to wait for in-flight requests on shutdown.
    pub shutdown_grace_secs: u64,
    /// Web origins (`https://web.example.com`, `http://localhost:5173`) whose
    /// pages may call `/v1/*` from a browser (CORS). Empty = no CORS headers.
    pub cors_allowed_origins: Vec<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            listen: SocketAddr::from(([127, 0, 0, 1], 8080)),
            internal_listen: None,
            database: PathBuf::from("ferrybeam.sqlite"),
            trusted_proxy_header: String::new(),
            trusted_proxies: Vec::new(),
            shutdown_grace_secs: 10,
            cors_allowed_origins: Vec::new(),
        }
    }
}

fn deserialize_nets<'de, D>(deserializer: D) -> Result<Vec<IpNet>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Vec::<String>::deserialize(deserializer)?;
    raw.iter()
        .map(|entry| {
            let entry = entry.trim();
            entry
                .parse::<IpNet>()
                .or_else(|_| entry.parse::<std::net::IpAddr>().map(IpNet::from))
                .map_err(|_| {
                    serde::de::Error::custom(format!(
                        "`{entry}` is neither an IP address nor a CIDR network"
                    ))
                })
        })
        .collect()
}

/// `[auth]`
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthConfig {
    /// Allowed difference between request timestamp and server time.
    pub timestamp_window_secs: u64,
}

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig {
            timestamp_window_secs: ferrybeam_api::auth::DEFAULT_TIMESTAMP_WINDOW_MS / 1000,
        }
    }
}

/// `[limits]`
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LimitsConfig {
    /// Largest accepted envelope in bytes.
    pub max_envelope_bytes: u64,
    /// Largest total size of one device's mailbox in bytes.
    pub max_mailbox_bytes: u64,
    /// Envelopes older than this are deleted.
    pub mailbox_ttl_secs: u64,
    /// How often the background cleanup runs.
    pub cleanup_interval_secs: u64,
    /// Largest accepted `allow` list.
    pub max_allow_entries: u64,
    /// Maximum number of registered devices; 0 = unlimited.
    pub max_devices: u64,
    /// A device that has not made an authenticated request (and has not
    /// connected to the relay) for this many days is unregistered by the
    /// cleanup task; 0 = never.
    pub device_inactive_days: u64,
    /// `GET /v1/mailbox` page size when `limit` is absent.
    pub mailbox_page_default: u32,
    /// Largest `GET /v1/mailbox` page size; larger `limit`s are clamped.
    pub mailbox_page_max: u32,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        LimitsConfig {
            max_envelope_bytes: limits::DEFAULT_MAX_ENVELOPE_BYTES,
            max_mailbox_bytes: limits::DEFAULT_MAX_MAILBOX_BYTES,
            mailbox_ttl_secs: limits::DEFAULT_MAILBOX_TTL_SECS,
            cleanup_interval_secs: 600,
            max_allow_entries: limits::DEFAULT_MAX_ALLOW_ENTRIES,
            max_devices: 0,
            device_inactive_days: 180,
            mailbox_page_default: limits::DEFAULT_MAILBOX_PAGE,
            mailbox_page_max: limits::MAX_MAILBOX_PAGE,
        }
    }
}

/// `[rate_limit]` – token buckets; `*_per_minute = 0` disables that limit.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RateLimitConfig {
    /// Sustained requests per minute per client IP (IPv6: per /64), applied
    /// to `/v1/*` before any signature work.
    pub ip_per_minute: u32,
    /// Burst size of the per-IP bucket.
    pub ip_burst: u32,
    /// Sustained authenticated requests per minute per device.
    pub device_per_minute: u32,
    /// Burst size of the per-device bucket.
    pub device_burst: u32,
    /// Sustained wake requests per minute per sending device.
    pub wake_per_minute: u32,
    /// Burst size of the wake bucket.
    pub wake_burst: u32,
    /// Sustained attempts to redeem an activation code per minute per device.
    pub redeem_per_minute: u32,
    /// Burst size of the redeem bucket.
    pub redeem_burst: u32,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        RateLimitConfig {
            // Several devices of one household share an address, hence the
            // per-IP budget is a multiple of the per-device one.
            ip_per_minute: 600,
            ip_burst: 300,
            device_per_minute: 300,
            device_burst: 150,
            wake_per_minute: 6,
            wake_burst: 6,
            redeem_per_minute: 1,
            redeem_burst: 5,
        }
    }
}

/// `[relay]`
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RelayConfig {
    /// Bearer token `iroh-relay` must present on `POST /internal/relay-auth`
    /// (its `access.http.bearer_token` / `IROH_RELAY_HTTP_BEARER_TOKEN`).
    /// Empty = the callback rejects every request with 401.
    pub auth_token: String,
}

impl fmt::Debug for RelayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = if self.auth_token.is_empty() {
            "<unset>"
        } else {
            "<redacted>"
        };
        f.debug_struct("RelayConfig")
            .field("auth_token", &shown)
            .finish()
    }
}

/// `[plan]` – what a plan gives the devices it covers; 0 = nothing special.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlanConfig {
    /// Bytes per second the relay reads from a covered device, sent to the
    /// relay with the callback answer. 0 = the relay's own limit.
    pub relay_rx_bytes_per_second: u32,
    /// Burst size that goes with it. 0 = the relay's default for that rate.
    pub relay_rx_burst_bytes: u32,
    /// Largest file a covered device may send over the official relay, told
    /// to the device. 0 = the app's built-in cap.
    pub relay_file_cap_bytes: u64,
}

/// `[push]`
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PushConfig {
    /// Maximum number of pushes waiting to be sent; further ones are dropped.
    pub queue_size: usize,
    /// Maximum number of pushes being sent at the same time.
    pub concurrency: usize,
    /// FCM settings.
    pub fcm: FcmConfig,
    /// APNs settings.
    pub apns: ApnsConfig,
}

impl Default for PushConfig {
    fn default() -> Self {
        PushConfig {
            queue_size: 1024,
            concurrency: 16,
            fcm: FcmConfig::default(),
            apns: ApnsConfig::default(),
        }
    }
}

/// `[push.apns]`
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApnsConfig {
    /// Path to the APNs authentication key (`AuthKey_<key id>.p8`, created
    /// at developer.apple.com > Keys). Empty = no APNs (pushes to iOS
    /// devices are only logged).
    pub key_file: String,
    /// The key's 10-character Key ID.
    pub key_id: String,
    /// The 10-character Team ID of the developer account.
    pub team_id: String,
    /// Bundle identifiers (`apns-topic`) pushes may be sent to. A device
    /// registers its own bundle identifier; others are not sent to.
    pub bundle_ids: Vec<String>,
    /// APNs production origin. Only changed for tests.
    pub production_base: String,
    /// APNs development (sandbox) origin. Only changed for tests.
    pub sandbox_base: String,
    /// Timeout of one HTTP request to Apple.
    pub timeout_secs: u64,
    /// `apns-expiration` of `mail` pushes, seconds from now.
    pub mail_ttl_secs: u64,
    /// `apns-expiration` of `wake` pushes, seconds from now.
    pub wake_ttl_secs: u64,
}

impl Default for ApnsConfig {
    fn default() -> Self {
        ApnsConfig {
            key_file: String::new(),
            key_id: String::new(),
            team_id: "365SB2575S".to_string(),
            bundle_ids: vec!["app.ferrybeam".to_string(), "app.ferrybeam.dev".to_string()],
            production_base: "https://api.push.apple.com".to_string(),
            sandbox_base: "https://api.sandbox.push.apple.com".to_string(),
            timeout_secs: 10,
            mail_ttl_secs: 24 * 60 * 60,
            wake_ttl_secs: 5 * 60,
        }
    }
}

/// `[push.fcm]`
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FcmConfig {
    /// Path to the Firebase service account JSON. Empty = push disabled
    /// (pushes are only logged).
    pub service_account_file: String,
    /// FCM API origin. Only changed for tests.
    pub api_base: String,
    /// Timeout of one HTTP request to Google.
    pub timeout_secs: u64,
    /// `android.ttl` of `mail` pushes in seconds.
    pub mail_ttl_secs: u64,
    /// `android.ttl` of `wake` pushes in seconds. Short: a wake that arrives
    /// much later is useless.
    pub wake_ttl_secs: u64,
}

impl Default for FcmConfig {
    fn default() -> Self {
        FcmConfig {
            service_account_file: String::new(),
            api_base: "https://fcm.googleapis.com".to_string(),
            timeout_secs: 10,
            mail_ttl_secs: 24 * 60 * 60,
            wake_ttl_secs: 5 * 60,
        }
    }
}

/// `[log]`
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogConfig {
    /// `trace`, `debug`, `info`, `warn` or `error`; or a full
    /// `tracing_subscriber` filter such as `info,ferrybeam_server=debug`.
    /// The `RUST_LOG` environment variable takes precedence.
    pub level: String,
    /// `text` or `json`.
    pub format: LogFormat,
}

impl Default for LogConfig {
    fn default() -> Self {
        LogConfig {
            level: "info".to_string(),
            format: LogFormat::Text,
        }
    }
}

/// Log output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Human readable lines.
    Text,
    /// One JSON object per line.
    Json,
}

impl Config {
    /// Loads the configuration: defaults, then the TOML file (if any), then
    /// environment overrides from the process environment; then validates.
    pub fn load(path: Option<&Path>) -> Result<Config, ConfigError> {
        Self::load_with_env(path, std::env::vars())
    }

    /// Like [`Config::load`] with an explicit environment, for tests.
    pub fn load_with_env(
        path: Option<&Path>,
        env: impl IntoIterator<Item = (String, String)>,
    ) -> Result<Config, ConfigError> {
        let mut table = toml::Table::new();
        if let Some(path) = path {
            let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
                path: path.to_path_buf(),
                source,
            })?;
            table = text
                .parse::<toml::Table>()
                .map_err(|e| ConfigError::Parse {
                    path: path.to_path_buf(),
                    message: e.to_string(),
                })?;
            // Surface file errors against the file, before overrides are mixed in.
            toml::Value::Table(table.clone())
                .try_into::<Config>()
                .map_err(|e| ConfigError::Parse {
                    path: path.to_path_buf(),
                    message: e.to_string(),
                })?;
        }

        let mut overrides: Vec<(String, String)> = env
            .into_iter()
            .filter(|(name, _)| name.starts_with(ENV_PREFIX))
            .collect();
        overrides.sort();
        for (var, raw) in overrides {
            table = apply_override(table, &var, &raw)?;
        }

        let config: Config = toml::Value::Table(table)
            .try_into()
            .map_err(|e: toml::de::Error| ConfigError::Invalid(e.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    /// Parses a TOML string (no environment overrides). For tests and docs.
    pub fn from_toml(text: &str) -> Result<Config, ConfigError> {
        let config: Config = toml::from_str(text).map_err(|e| ConfigError::Parse {
            path: PathBuf::from("<string>"),
            message: e.to_string(),
        })?;
        config.validate()?;
        Ok(config)
    }

    /// Cross-field sanity checks.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |msg: &str| Err(ConfigError::Invalid(msg.to_string()));
        if self.auth.timestamp_window_secs == 0 {
            return invalid("auth.timestamp_window_secs must be greater than 0");
        }
        if self.limits.max_envelope_bytes == 0 {
            return invalid("limits.max_envelope_bytes must be greater than 0");
        }
        if self.limits.max_envelope_bytes > 16 * 1024 * 1024 {
            return invalid("limits.max_envelope_bytes must be at most 16 MiB");
        }
        if self.limits.max_mailbox_bytes < self.limits.max_envelope_bytes {
            return invalid("limits.max_mailbox_bytes must be at least limits.max_envelope_bytes");
        }
        if self.limits.mailbox_ttl_secs == 0 {
            return invalid("limits.mailbox_ttl_secs must be greater than 0");
        }
        if self.limits.cleanup_interval_secs == 0 {
            return invalid("limits.cleanup_interval_secs must be greater than 0");
        }
        if self.limits.mailbox_page_max == 0
            || self.limits.mailbox_page_default == 0
            || self.limits.mailbox_page_default > self.limits.mailbox_page_max
        {
            return invalid(
                "limits.mailbox_page_default must be between 1 and limits.mailbox_page_max",
            );
        }
        if self.limits.max_allow_entries > 1024 {
            // The registration body is capped at 64 KiB; 1024 ids fit comfortably.
            return invalid("limits.max_allow_entries must be at most 1024");
        }
        for (name, per_minute, burst) in [
            (
                "ip",
                self.rate_limit.ip_per_minute,
                self.rate_limit.ip_burst,
            ),
            (
                "device",
                self.rate_limit.device_per_minute,
                self.rate_limit.device_burst,
            ),
            (
                "wake",
                self.rate_limit.wake_per_minute,
                self.rate_limit.wake_burst,
            ),
            (
                "redeem",
                self.rate_limit.redeem_per_minute,
                self.rate_limit.redeem_burst,
            ),
        ] {
            if per_minute > 0 && burst == 0 {
                return Err(ConfigError::Invalid(format!(
                    "rate_limit.{name}_burst must be greater than 0 when rate_limit.{name}_per_minute is set"
                )));
            }
        }
        // The relay cannot apply a smaller rate and would fall back to its own.
        if (1..10).contains(&self.plan.relay_rx_bytes_per_second) {
            return invalid("plan.relay_rx_bytes_per_second must be 0 or at least 10");
        }
        if !self.server.trusted_proxy_header.is_empty() {
            if axum::http::HeaderName::from_bytes(self.server.trusted_proxy_header.as_bytes())
                .is_err()
            {
                return invalid("server.trusted_proxy_header is not a valid header name");
            }
            if self.server.trusted_proxies.is_empty() {
                return invalid(
                    "server.trusted_proxies must list the reverse proxy addresses when server.trusted_proxy_header is set",
                );
            }
        }
        if self.push.queue_size == 0 || self.push.concurrency == 0 {
            return invalid("push.queue_size and push.concurrency must be greater than 0");
        }
        if self.push.fcm.timeout_secs == 0 {
            return invalid("push.fcm.timeout_secs must be greater than 0");
        }
        let apns = &self.push.apns;
        if apns.timeout_secs == 0 {
            return invalid("push.apns.timeout_secs must be greater than 0");
        }
        if !apns.key_file.trim().is_empty() {
            let ten_alnum = |s: &str| s.len() == 10 && s.bytes().all(|b| b.is_ascii_alphanumeric());
            if !ten_alnum(&apns.key_id) {
                return invalid("push.apns.key_id must be the 10-character Key ID of the key");
            }
            if !ten_alnum(&apns.team_id) {
                return invalid("push.apns.team_id must be the 10-character Team ID");
            }
            if apns.bundle_ids.is_empty() {
                return invalid("push.apns.bundle_ids must list at least one bundle identifier");
            }
        }
        for origin in &self.server.cors_allowed_origins {
            if !is_web_origin(origin) {
                return Err(ConfigError::Invalid(format!(
                    "server.cors_allowed_origins: `{origin}` is not an origin like `https://web.example.com` (lower case, no path, no trailing slash)"
                )));
            }
        }
        if let Some(internal) = self.server.internal_listen {
            // Port 0 means "pick any free port", so two such listeners never clash.
            if internal == self.server.listen && internal.port() != 0 {
                return invalid("server.internal_listen must differ from server.listen");
            }
        }
        Ok(())
    }

    /// Timestamp window in milliseconds.
    pub fn timestamp_window_ms(&self) -> u64 {
        self.auth.timestamp_window_secs.saturating_mul(1000)
    }

    /// Envelope TTL in milliseconds.
    pub fn mailbox_ttl_ms(&self) -> u64 {
        self.limits.mailbox_ttl_secs.saturating_mul(1000)
    }

    /// Device inactivity limit in milliseconds, `None` when disabled.
    pub fn device_inactive_ms(&self) -> Option<u64> {
        (self.limits.device_inactive_days > 0).then(|| {
            self.limits
                .device_inactive_days
                .saturating_mul(24 * 60 * 60 * 1000)
        })
    }
}

/// Whether `s` is a serialized web origin as browsers send it in `Origin`:
/// `http(s)://host[:port]`, lower case, without path, query or user info.
fn is_web_origin(s: &str) -> bool {
    let Some(authority) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
    else {
        return false;
    };
    !authority.is_empty()
        && authority.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'.' | b'-' | b':' | b'[' | b']')
        })
}

/// Applies one `FERRYBEAM__A__B=value` override to the table.
fn apply_override(table: toml::Table, var: &str, raw: &str) -> Result<toml::Table, ConfigError> {
    let env_err = |message: String| ConfigError::Env {
        var: var.to_string(),
        message,
    };
    let path: Vec<String> = var[ENV_PREFIX.len()..]
        .split("__")
        .map(|part| part.to_ascii_lowercase())
        .collect();
    if path.iter().any(|part| part.is_empty()) {
        return Err(env_err(
            "expected FERRYBEAM__<SECTION>__<KEY> with non-empty parts".to_string(),
        ));
    }

    // Candidate interpretations of the value: as TOML first, as a string second.
    let mut candidates = Vec::new();
    if let Ok(parsed) = format!("v = {raw}").parse::<toml::Table>() {
        if let Some(value) = parsed.get("v") {
            candidates.push(value.clone());
        }
    }
    candidates.push(toml::Value::String(raw.to_string()));

    let mut last_error = String::new();
    for value in candidates {
        let mut candidate = table.clone();
        if let Err(message) = set_path(&mut candidate, &path, value) {
            return Err(env_err(message));
        }
        match toml::Value::Table(candidate.clone()).try_into::<Config>() {
            Ok(_) => return Ok(candidate),
            Err(e) => last_error = e.to_string(),
        }
    }
    Err(env_err(last_error))
}

fn set_path(table: &mut toml::Table, path: &[String], value: toml::Value) -> Result<(), String> {
    let (last, parents) = path.split_last().expect("path is non-empty");
    let mut current = table;
    for part in parents {
        let entry = current
            .entry(part.clone())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        current = entry
            .as_table_mut()
            .ok_or_else(|| format!("`{part}` is not a section"))?;
    }
    current.insert(last.clone(), value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn defaults_match_the_spec() {
        let c = Config::load_with_env(None, env(&[])).unwrap();
        assert_eq!(c.limits.max_envelope_bytes, 16 * 1024);
        assert_eq!(c.limits.max_mailbox_bytes, 1024 * 1024);
        assert_eq!(c.limits.mailbox_ttl_secs, 7 * 24 * 3600);
        assert_eq!(c.auth.timestamp_window_secs, 300);
        let rl = &c.rate_limit;
        assert_eq!((rl.ip_per_minute, rl.ip_burst), (600, 300));
        assert_eq!((rl.device_per_minute, rl.device_burst), (300, 150));
        assert_eq!((rl.wake_per_minute, rl.wake_burst), (6, 6));
        assert!(c.push.fcm.service_account_file.is_empty());
        assert!(c.relay.auth_token.is_empty());
    }

    #[test]
    fn file_then_env_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.toml");
        std::fs::write(
            &path,
            r#"
            [server]
            listen = "0.0.0.0:9000"
            database = "/data/fb.sqlite"

            [limits]
            max_envelope_bytes = 1000
            max_mailbox_bytes = 5000

            [relay]
            auth_token = "from-file"
            "#,
        )
        .unwrap();

        let c = Config::load_with_env(
            Some(&path),
            env(&[
                ("FERRYBEAM__LIMITS__MAX_ENVELOPE_BYTES", "2000"),
                ("FERRYBEAM__SERVER__LISTEN", "127.0.0.1:7000"),
                ("FERRYBEAM__SERVER__INTERNAL_LISTEN", "127.0.0.1:7001"),
                ("FERRYBEAM__SERVER__TRUSTED_PROXY_HEADER", "X-Forwarded-For"),
                (
                    "FERRYBEAM__SERVER__TRUSTED_PROXIES",
                    r#"["10.0.0.0/8", "127.0.0.1", "fd00::/8"]"#,
                ),
                // A token that looks like a number must still end up a string.
                ("FERRYBEAM__RELAY__AUTH_TOKEN", "123456"),
                (
                    "FERRYBEAM__PUSH__FCM__SERVICE_ACCOUNT_FILE",
                    "/secrets/fcm.json",
                ),
                ("FERRYBEAM__LOG__FORMAT", "json"),
                (
                    "FERRYBEAM__SERVER__CORS_ALLOWED_ORIGINS",
                    r#"["https://web.example.com", "http://localhost:5173"]"#,
                ),
                ("UNRELATED", "x"),
            ]),
        )
        .unwrap();

        assert_eq!(c.server.listen, "127.0.0.1:7000".parse().unwrap());
        assert_eq!(
            c.server.internal_listen,
            Some("127.0.0.1:7001".parse().unwrap())
        );
        assert_eq!(c.server.database, PathBuf::from("/data/fb.sqlite"));
        assert_eq!(c.limits.max_envelope_bytes, 2000);
        assert_eq!(c.limits.max_mailbox_bytes, 5000);
        assert_eq!(c.server.trusted_proxies.len(), 3);
        assert_eq!(c.server.trusted_proxies[1].to_string(), "127.0.0.1/32");
        assert_eq!(c.relay.auth_token, "123456");
        assert_eq!(c.push.fcm.service_account_file, "/secrets/fcm.json");
        assert_eq!(c.log.format, LogFormat::Json);
        assert_eq!(
            c.server.cors_allowed_origins,
            ["https://web.example.com", "http://localhost:5173"]
        );
    }

    #[test]
    fn unknown_keys_and_bad_values_are_errors() {
        assert!(matches!(
            Config::from_toml("[server]\nlistne = \"0.0.0.0:1\""),
            Err(ConfigError::Parse { .. })
        ));
        assert!(matches!(
            Config::load_with_env(None, env(&[("FERRYBEAM__LIMITS__NOPE", "1")])),
            Err(ConfigError::Env { .. })
        ));
        assert!(matches!(
            Config::load_with_env(None, env(&[("FERRYBEAM__LIMITS__MAX_DEVICES", "many")])),
            Err(ConfigError::Env { .. })
        ));
        assert!(matches!(
            Config::load_with_env(None, env(&[("FERRYBEAM__SERVER____LISTEN", "x")])),
            Err(ConfigError::Env { .. })
        ));
    }

    #[test]
    fn validation_catches_inconsistent_values() {
        for text in [
            "[limits]\nmax_envelope_bytes = 0",
            "[limits]\nmax_mailbox_bytes = 10",
            "[limits]\nmailbox_ttl_secs = 0",
            "[limits]\nmailbox_page_default = 1000",
            "[auth]\ntimestamp_window_secs = 0",
            "[rate_limit]\nip_burst = 0",
            "[server]\ntrusted_proxy_header = \"X-Forwarded-For\"",
            "[server]\ntrusted_proxy_header = \"bad header\"\ntrusted_proxies = [\"10.0.0.1/32\"]",
            "[server]\nlisten = \"127.0.0.1:1\"\ninternal_listen = \"127.0.0.1:1\"",
            "[push.apns]\nkey_file = \"k.p8\"\nkey_id = \"short\"",
            "[push.apns]\nkey_file = \"k.p8\"\nkey_id = \"ABCDE12345\"\nbundle_ids = []",
            "[server]\ncors_allowed_origins = [\"*\"]",
            "[server]\ncors_allowed_origins = [\"web.example.com\"]",
            "[server]\ncors_allowed_origins = [\"https://web.example.com/\"]",
            "[server]\ncors_allowed_origins = [\"https://Web.Example.com\"]",
            "[server]\ncors_allowed_origins = [\"https://\"]",
            "[server]\ncors_allowed_origins = [\"null\"]",
        ] {
            assert!(
                matches!(Config::from_toml(text), Err(ConfigError::Invalid(_))),
                "{text}"
            );
        }
    }

    /// The development configuration shipped in `deploy/dev/` must stay loadable.
    #[test]
    fn shipped_config_files_are_valid() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/dev/ferrybeam-server.toml");
        Config::load_with_env(Some(&path), env(&[]))
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }

    #[test]
    fn debug_output_redacts_the_relay_token() {
        let c = Config::from_toml("[relay]\nauth_token = \"super-secret-token\"").unwrap();
        let dbg = format!("{c:?}");
        assert!(!dbg.contains("super-secret-token"));
        assert!(dbg.contains("<redacted>"));
    }
}
