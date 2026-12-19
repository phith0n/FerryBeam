//! Reading what the page sends: the arguments of a call are a JSON array,
//! its elements the JSON the core's own types serialize to (the core has no
//! `Deserialize` for them; a page is the only one that needs it).

use std::time::Duration;

use ferrybeam_core::{
    CleanupRule, DeviceId, Error, ItemId, RelayChoice, Result, Scope, SendTo, Settings, SlowFiles,
    TicketKind,
};
use serde_json::Value;

fn invalid(what: &str) -> Error {
    Error::InvalidArgument(format!("malformed call: {what}"))
}

/// The arguments of one call.
#[derive(Debug)]
pub struct Args(Vec<Value>);

static NULL: Value = Value::Null;

impl Args {
    /// Parses a JSON array.
    pub fn parse(json: &str) -> Result<Self> {
        match serde_json::from_str(json) {
            Ok(Value::Array(values)) => Ok(Self(values)),
            _ => Err(invalid("arguments must be a JSON array")),
        }
    }

    fn at(&self, index: usize) -> &Value {
        self.0.get(index).unwrap_or(&NULL)
    }

    /// A string.
    pub fn string(&self, index: usize) -> Result<&str> {
        self.at(index)
            .as_str()
            .ok_or_else(|| invalid("expected a string"))
    }

    /// A boolean.
    pub fn bool(&self, index: usize) -> Result<bool> {
        self.at(index)
            .as_bool()
            .ok_or_else(|| invalid("expected true or false"))
    }

    /// A non-negative whole number.
    pub fn u64(&self, index: usize) -> Result<u64> {
        whole(self.at(index)).ok_or_else(|| invalid("expected a whole number"))
    }

    /// A number, or absent / `null`.
    pub fn opt_u64(&self, index: usize) -> Result<Option<u64>> {
        match self.at(index) {
            Value::Null => Ok(None),
            v => whole(v)
                .map(Some)
                .ok_or_else(|| invalid("expected a whole number")),
        }
    }

    /// An item id (`<device>:<stamp>`).
    pub fn item(&self, index: usize) -> Result<ItemId> {
        self.string(index)?.parse()
    }

    /// An item id, or absent / `null`.
    pub fn opt_item(&self, index: usize) -> Result<Option<ItemId>> {
        match self.at(index) {
            Value::Null => Ok(None),
            _ => self.item(index).map(Some),
        }
    }

    /// A list of item ids.
    pub fn items(&self, index: usize) -> Result<Vec<ItemId>> {
        self.at(index)
            .as_array()
            .ok_or_else(|| invalid("expected a list of item ids"))?
            .iter()
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| invalid("expected an item id"))?
                    .parse()
            })
            .collect()
    }

    /// A device id (64 hex digits).
    pub fn device(&self, index: usize) -> Result<DeviceId> {
        self.string(index)?.parse()
    }

    /// [`TicketKind`]: `"qr"` or `"text"`.
    pub fn ticket_kind(&self, index: usize) -> Result<TicketKind> {
        match self.string(index)? {
            "qr" => Ok(TicketKind::Qr),
            "text" => Ok(TicketKind::Text),
            _ => Err(invalid("unknown kind of pairing code")),
        }
    }

    /// [`SendTo`].
    pub fn send_to(&self, index: usize) -> Result<SendTo> {
        send_to(self.at(index))
    }

    /// [`Scope`].
    pub fn scope(&self, index: usize) -> Result<Scope> {
        scope(self.at(index))
    }

    /// [`Settings`].
    pub fn settings(&self, index: usize) -> Result<Settings> {
        settings(self.at(index))
    }

    /// [`CleanupRule`].
    pub fn cleanup_rule(&self, index: usize) -> Result<CleanupRule> {
        cleanup_rule(self.at(index))
    }
}

/// JSON numbers the page can send are doubles: a whole one in range counts.
fn whole(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| f.fract() == 0.0 && (0.0..=9_007_199_254_740_992.0).contains(f))
            .map(|f| f as u64)
    })
}

fn tagged<'a>(v: &'a Value, tag: &str) -> Result<&'a str> {
    v.get(tag)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("expected a tagged object"))
}

/// `{"kind":"all"}` or `{"kind":"devices","devices":[..]}`.
pub fn send_to(v: &Value) -> Result<SendTo> {
    match tagged(v, "kind")? {
        "all" => Ok(SendTo::All),
        "devices" => v
            .get("devices")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("expected a list of devices"))?
            .iter()
            .map(|d| {
                d.as_str()
                    .ok_or_else(|| invalid("expected a device id"))?
                    .parse()
            })
            .collect::<Result<Vec<DeviceId>>>()
            .map(SendTo::Devices),
        _ => Err(invalid("unknown recipients")),
    }
}

/// `{"kind":"everything"}`, `{"kind":"all"}` or
/// `{"kind":"with","device":".."}`.
pub fn scope(v: &Value) -> Result<Scope> {
    match tagged(v, "kind")? {
        "everything" => Ok(Scope::Everything),
        "all" => Ok(Scope::All),
        "with" => v
            .get("device")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("expected a device id"))?
            .parse()
            .map(Scope::With),
        _ => Err(invalid("unknown scope")),
    }
}

/// [`Settings`] as the core serializes them.
pub fn settings(v: &Value) -> Result<Settings> {
    let relay_policy = v
        .get("relay_policy")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("settings without a relay policy"))?
        .parse()?;
    let slow_files = match v.get("slow_files") {
        Some(Value::String(s)) => s.parse()?,
        Some(n) => SlowFiles::AskAbove(whole(n).ok_or_else(|| invalid("slow file rule"))?),
        None => return Err(invalid("settings without a slow file rule")),
    };
    let auto_download_limit = match v.get("auto_download_limit") {
        None | Some(Value::Null) => None,
        Some(n) => Some(whole(n).ok_or_else(|| invalid("auto download limit"))?),
    };
    let relay = match v.get("relay") {
        Some(relay) => match tagged(relay, "mode")? {
            "official" => RelayChoice::Official,
            "iroh_public" => RelayChoice::IrohPublic,
            "custom" => RelayChoice::Custom(
                relay
                    .get("url")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("a custom relay needs a url"))?
                    .to_string(),
            ),
            _ => return Err(invalid("unknown relay choice")),
        },
        None => return Err(invalid("settings without a relay choice")),
    };
    let server_url = match v.get("server_url") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(invalid("server url")),
    };
    Ok(Settings {
        relay_policy,
        slow_files,
        auto_download_limit,
        relay,
        server_url,
    })
}

/// `{"older_than": seconds | null, "exported_only": bool}`.
pub fn cleanup_rule(v: &Value) -> Result<CleanupRule> {
    let older_than = match v.get("older_than") {
        None | Some(Value::Null) => None,
        Some(n) => Some(Duration::from_secs(
            whole(n).ok_or_else(|| invalid("age in seconds"))?,
        )),
    };
    let exported_only = v
        .get("exported_only")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("cleanup rule without exported_only"))?;
    Ok(CleanupRule {
        older_than,
        exported_only,
    })
}

/// What `start` is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOptions {
    /// Name of the device when it is new.
    pub device_name: String,
    /// `true` only in a build for users: an unset relay or server means
    /// FerryBeam's own. `false`: never those (iroh's public relays, no
    /// server), whatever the stored settings say about "official".
    pub official_services: bool,
    /// With `official_services == false`: the relay to use instead of
    /// iroh's public ones.
    pub relay: Option<String>,
    /// With `official_services == false`: the server to use.
    pub server_url: Option<String>,
}

impl StartOptions {
    /// Parses `{"device_name": .., "official_services": .., "relay"?: ..,
    /// "server_url"?: ..}`. The overrides are refused together with
    /// `official_services`: a build for users has no switch.
    pub fn parse(json: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(json).map_err(|_| invalid("start options"))?;
        let text = |key: &str| match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
            Some(_) => Err(invalid("start options")),
        };
        let options = Self {
            device_name: text("device_name")?.unwrap_or_default(),
            official_services: v
                .get("official_services")
                .and_then(Value::as_bool)
                .ok_or_else(|| invalid("start options without official_services"))?,
            relay: text("relay")?,
            server_url: text("server_url")?,
        };
        if options.official_services && (options.relay.is_some() || options.server_url.is_some()) {
            return Err(invalid(
                "relay and server cannot be chosen together with the official services",
            ));
        }
        Ok(options)
    }
}

#[cfg(test)]
mod tests {
    use ferrybeam_core::RelayPolicy;
    use serde_json::json;

    use super::*;

    const DEVICE: &str = "42410636e5b5271b289704df763a8e972fdb01dccc7ea20feac294e2aa94c7c2";

    /// What the core serializes must be read back as the same value: the
    /// page sends these objects as it got them.
    #[test]
    fn what_the_core_writes_is_read_back() {
        let device: DeviceId = DEVICE.parse().unwrap();
        for to in [SendTo::All, SendTo::Devices(vec![device])] {
            assert_eq!(send_to(&serde_json::to_value(&to).unwrap()).unwrap(), to);
        }
        for s in [Scope::Everything, Scope::All, Scope::With(device)] {
            assert_eq!(scope(&serde_json::to_value(s).unwrap()).unwrap(), s);
        }
        for relay in [
            RelayChoice::Official,
            RelayChoice::IrohPublic,
            RelayChoice::Custom("https://relay.example".into()),
        ] {
            for slow_files in [
                SlowFiles::AskAbove(10 << 20),
                SlowFiles::Unlimited,
                SlowFiles::Never,
            ] {
                let s = Settings {
                    relay_policy: RelayPolicy::Offline,
                    slow_files,
                    auto_download_limit: Some(20 << 20),
                    relay: relay.clone(),
                    server_url: Some("https://api.example".into()),
                };
                assert_eq!(settings(&serde_json::to_value(&s).unwrap()).unwrap(), s);
            }
        }
        let defaults = Settings {
            relay_policy: RelayPolicy::Default,
            slow_files: SlowFiles::AskAbove(1),
            auto_download_limit: None,
            relay: RelayChoice::Official,
            server_url: None,
        };
        assert_eq!(
            settings(&serde_json::to_value(&defaults).unwrap()).unwrap(),
            defaults
        );
        for rule in [
            CleanupRule {
                older_than: Some(Duration::from_secs(86_400)),
                exported_only: true,
            },
            CleanupRule::default(),
        ] {
            assert_eq!(
                cleanup_rule(&serde_json::to_value(rule).unwrap()).unwrap(),
                rule
            );
        }
    }

    #[test]
    fn arguments_are_read_by_position() {
        let item = format!("{DEVICE}:117680974577270784");
        let args = Args::parse(
            &json!([item, true, 7, null, [item], "qr", {"kind": "all"}, 12.0]).to_string(),
        )
        .unwrap();
        // The stamp is above 2^53: it must not pass through a JS number.
        assert_eq!(args.item(0).unwrap().to_string(), item);
        assert!(args.bool(1).unwrap());
        assert_eq!(args.u64(2).unwrap(), 7);
        assert_eq!(args.opt_u64(3).unwrap(), None);
        assert_eq!(args.opt_item(3).unwrap(), None);
        assert_eq!(args.items(4).unwrap().len(), 1);
        assert_eq!(args.ticket_kind(5).unwrap(), TicketKind::Qr);
        assert_eq!(args.send_to(6).unwrap(), SendTo::All);
        assert_eq!(args.u64(7).unwrap(), 12);
        // Missing arguments read as null.
        assert_eq!(args.opt_u64(20).unwrap(), None);
        assert!(args.string(20).is_err());
    }

    #[test]
    fn malformed_calls_are_invalid_arguments() {
        let code = |e: Error| e.code().as_str();
        assert_eq!(code(Args::parse("{}").unwrap_err()), "invalid_argument");
        let args = Args::parse(r#"["x", -1, 1.5, {"kind": "nobody"}]"#).unwrap();
        assert_eq!(code(args.item(0).unwrap_err()), "invalid_argument");
        assert_eq!(code(args.device(0).unwrap_err()), "invalid_argument");
        assert!(args.u64(1).is_err());
        assert!(args.u64(2).is_err());
        assert!(args.send_to(3).is_err());
        assert!(args.scope(3).is_err());
        assert!(args.settings(3).is_err());
    }

    #[test]
    fn start_options() {
        let dev = StartOptions::parse(
            r#"{"device_name":" Chrome on Mac ","official_services":false,"relay":"https://relay.test","server_url":""}"#,
        )
        .unwrap();
        assert_eq!(dev.device_name, "Chrome on Mac");
        assert!(!dev.official_services);
        assert_eq!(dev.relay.as_deref(), Some("https://relay.test"));
        assert_eq!(dev.server_url, None);
        let users = StartOptions::parse(r#"{"device_name":"x","official_services":true}"#).unwrap();
        assert!(users.official_services && users.relay.is_none());
        // No switch in a build for users.
        assert!(StartOptions::parse(
            r#"{"device_name":"x","official_services":true,"relay":"https://evil.example"}"#
        )
        .is_err());
        assert!(StartOptions::parse(r#"{"device_name":"x"}"#).is_err());
    }
}
