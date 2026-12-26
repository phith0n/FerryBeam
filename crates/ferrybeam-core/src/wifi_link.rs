//! A temporary Wi-Fi network between two nearby devices, used to move file
//! bytes fast when they have no fast path otherwise.
//!
//! The platform (Kotlin, C++/WinRT, reached through the Flutter app) only
//! brings the network up and down and reports this device's address on it.
//! Everything else lives in the core: agreeing on a link over the sync
//! session, the second endpoint that carries transfers over it, and when a
//! link is made and ended. See `docs/architecture/wifi-link.md`.
//!
//! This file fixes the contract between the core and the platform
//! ([`WifiLinkDriver`], [`WifiLinkCommand`], [`WifiLinkEvent`]).

use std::net::Ipv6Addr;

/// What the core asks the platform to do. Delivered in order; none of them
/// has a result: the platform reports what happened with [`WifiLinkEvent`]s.
#[derive(Clone, PartialEq, Eq)]
pub enum WifiLinkCommand {
    /// Start a network with this name and passphrase and admit a device
    /// that connects to it. Ends in one [`WifiLinkEvent::Up`] or one
    /// [`WifiLinkEvent::Down`]. Only sent while the platform reports
    /// `Able { host: true, .. }`.
    Host {
        /// Network name.
        ssid: String,
        /// WPA2 passphrase, used for this network only.
        passphrase: String,
    },
    /// Ask the system to connect to that network next to the device's
    /// current Wi-Fi connection. Ends in one [`WifiLinkEvent::Up`] or one
    /// [`WifiLinkEvent::Down`]. Only sent while the platform reports
    /// `Able { join: true, .. }`.
    Join {
        /// Network name.
        ssid: String,
        /// Its passphrase.
        passphrase: String,
    },
    /// Stop hosting, or leave. Idempotent; produces no event.
    Stop,
}

// Written by hand so that a passphrase never reaches a log.
impl std::fmt::Debug for WifiLinkCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host { ssid, .. } => f
                .debug_struct("Host")
                .field("ssid", ssid)
                .finish_non_exhaustive(),
            Self::Join { ssid, .. } => f
                .debug_struct("Join")
                .field("ssid", ssid)
                .finish_non_exhaustive(),
            Self::Stop => f.write_str("Stop"),
        }
    }
}

/// What the platform tells the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiLinkEvent {
    /// What this device can do right now. Sent when a driver attaches and
    /// whenever it changes; both are false until the first one arrives.
    Able {
        /// It can start a network.
        host: bool,
        /// It can join one without giving up its current Wi-Fi connection,
        /// and the application is in the foreground.
        join: bool,
    },
    /// The network is up for this device.
    Up {
        /// This device's IPv6 link-local address on the network.
        addr: Ipv6Addr,
        /// Number of the interface the address is on (the scope ID).
        scope: u32,
    },
    /// The network is gone, or the last `Host` or `Join` did not succeed.
    Down,
}

/// The platform side of the Wi-Fi link: receives the core's commands. Must
/// not block; implementations forward to their own queue or stream.
pub trait WifiLinkDriver: Send + Sync + 'static {
    /// Takes one command.
    fn command(&self, cmd: WifiLinkCommand);
}
