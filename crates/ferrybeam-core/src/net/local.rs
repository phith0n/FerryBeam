//! The endpoint's own sockets and the local network: the UDP ports it
//! binds (kept across restarts) and mDNS discovery.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use iroh::{
    endpoint::{presets, BindOpts, IdleTimeout, PortmapperConfig, QuicTransportConfig},
    Endpoint, RelayMode,
};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use n0_future::StreamExt;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use super::{builder, kick};
use crate::{
    error::{Error, Result},
    node::{lock, Inner},
    sys::time,
    types::DeviceId,
};

/// mDNS service name: peers appear as `<id>._ferrybeam._udp.local`.
const MDNS_SERVICE: &str = "ferrybeam";

/// Binds the endpoint, on the ports used last time when they are free.
pub(super) async fn bind(inner: &Inner, mode: &RelayMode, relay_only: bool) -> Result<Endpoint> {
    // Prefer the ports used last time (IPv4 and IPv6 have separate sockets),
    // so addresses remembered by peers stay valid across restarts. It also
    // lets a peer that was not restarted go on with the network path it had
    // selected: with a new port that path is gone, and the peer finds a new
    // one only with the next path event (see `PeerSlot::close_leftovers`).
    let saved = |key: &str| -> Result<Option<u16>> {
        Ok(inner
            .store
            .setting(key)?
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p != 0))
    };
    let saved_port = saved("bind_port")?;
    let saved_port6 = saved("bind_port6")?;
    // An endpoint of this process that was just stopped may still be
    // closing in the background and holding that port; wait for it.
    if let Some(port) = saved_port {
        wait_for_port_release(port).await;
    }
    let mut endpoint = None;
    let mut last_err = String::new();
    let attempts: &[Option<u16>] = match (saved_port, relay_only) {
        (Some(_), false) => &[saved_port, None],
        _ => &[None],
    };
    for port in attempts {
        let mut b = builder(inner, mode);
        if let Some(port) = port {
            b = match b.bind_addr((Ipv4Addr::UNSPECIFIED, *port)) {
                Ok(b) => b,
                Err(_) => continue,
            };
            // The IPv6 socket is optional (a host may have no IPv6): if
            // its port is taken, iroh carries on without it.
            if let Some(port6) = saved_port6 {
                let opts = iroh::endpoint::BindOpts::default().set_is_required(false);
                b = match b.bind_addr_with_opts((std::net::Ipv6Addr::UNSPECIFIED, port6), opts) {
                    Ok(b) => b,
                    Err(_) => continue,
                };
            }
        }
        match b.bind().await {
            Ok(ep) => {
                endpoint = Some(ep);
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    let endpoint =
        endpoint.ok_or_else(|| Error::Network(format!("cannot bind endpoint: {last_err}")))?;
    if let Some(port) = endpoint
        .bound_sockets()
        .iter()
        .find(|a| a.is_ipv4())
        .map(|a| a.port())
    {
        if Some(port) != saved_port {
            inner
                .store
                .set_setting("bind_port", Some(&port.to_string()))?;
        }
    }
    if let Some(port6) = endpoint
        .bound_sockets()
        .iter()
        .find(|a| a.is_ipv6())
        .map(|a| a.port())
    {
        if Some(port6) != saved_port6 {
            inner
                .store
                .set_setting("bind_port6", Some(&port6.to_string()))?;
        }
    }
    Ok(endpoint)
}

/// Binds the endpoint of a Wi-Fi link: one socket on this device's address
/// there, on a port the system picks (returned too); no relay, port mapping
/// or discovery.
pub(super) async fn bind_link(
    inner: &Inner,
    addr: Ipv6Addr,
    scope: u32,
) -> Result<(Endpoint, u16)> {
    let failed = |e: String| Error::Network(format!("cannot bind the link endpoint: {e}"));
    // The network of a link-local address; any other address (tests) stands
    // for itself alone.
    let prefix = if addr.is_unicast_link_local() {
        64
    } else {
        128
    };
    let tuning = &inner.cfg.tuning;
    let (alive, idle) = (tuning.wifi_link_keep_alive, tuning.wifi_link_idle_timeout);
    let limit = IdleTimeout::try_from(idle).map_err(|e| failed(e.to_string()))?;
    let transport = QuicTransportConfig::builder()
        .keep_alive_interval(alive)
        .default_path_keep_alive_interval(alive)
        .max_idle_timeout(Some(limit))
        .default_path_max_idle_timeout(idle)
        .build();
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(inner.secret.clone())
        .relay_mode(RelayMode::Disabled)
        .portmapper_config(PortmapperConfig::Disabled)
        .transport_config(transport)
        .clear_ip_transports()
        .bind_addr_with_opts(
            SocketAddrV6::new(addr, 0, 0, scope),
            BindOpts::default().set_prefix_len(prefix),
        )
        .map_err(|e| failed(e.to_string()))?
        .bind()
        .await
        .map_err(|e| failed(e.to_string()))?;
    let socket = endpoint.bound_sockets().first().copied();
    let port = socket.ok_or_else(|| failed("no socket".into()))?.port();
    Ok((endpoint, port))
}

/// The sockets the endpoint is bound to.
pub(super) fn sockets(endpoint: &Endpoint) -> Vec<SocketAddr> {
    endpoint.bound_sockets()
}

/// Starts mDNS: announces this device on the local network and redials a
/// member as soon as it is seen there.
pub(super) fn discover(inner: &Arc<Inner>, endpoint: &Endpoint, cancel: &CancellationToken) {
    if !inner.cfg.enable_mdns {
        return;
    }
    match MdnsAddressLookup::builder()
        .service_name(MDNS_SERVICE)
        .build(endpoint.id())
    {
        Ok(mdns) => match endpoint.address_lookup() {
            Ok(services) => {
                services.add(mdns.clone());
                inner
                    .rt
                    .spawn(mdns_task(Arc::downgrade(inner), mdns, cancel.clone()));
            }
            Err(e) => warn!("mDNS not registered: {e}"),
        },
        Err(e) => warn!("mDNS is not available on this network: {e}"),
    }
}

/// Redials a member as soon as mDNS sees it on the local network.
async fn mdns_task(weak: Weak<Inner>, mdns: MdnsAddressLookup, cancel: CancellationToken) {
    let mut events = mdns.subscribe().await;
    loop {
        let event = tokio::select! {
            _ = cancel.cancelled() => return,
            e = events.next() => e,
        };
        let Some(event) = event else {
            return;
        };
        if let DiscoveryEvent::Discovered { endpoint_info, .. } = event {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let device = DeviceId::from(endpoint_info.endpoint_id);
            kick(&inner, &device);
        }
    }
}

/// UDP ports of endpoints of this process whose close is still running in
/// the background, with a flag that turns true when the port is free.
static CLOSING_PORTS: Mutex<Vec<(u16, watch::Receiver<bool>)>> = Mutex::new(Vec::new());

/// Waits (bounded) until a previous endpoint of this process has let go of
/// `port`, so a node restarted in the same process gets its old port back
/// and the addresses its peers remember stay valid.
async fn wait_for_port_release(port: u16) {
    let waiting: Vec<watch::Receiver<bool>> = lock(&CLOSING_PORTS)
        .iter()
        .filter(|(p, done)| *p == port && !*done.borrow())
        .map(|(_, done)| done.clone())
        .collect();
    for mut done in waiting {
        let _ = time::timeout(Duration::from_secs(5), done.wait_for(|d| *d)).await;
    }
}

/// The port of an endpoint that is being closed in the background, noted
/// so that the next endpoint of this process can wait for it.
pub(super) struct Closing(watch::Sender<bool>);

impl Closing {
    /// Notes the IPv4 port of `endpoint`, about to be closed.
    pub(super) fn of(endpoint: &Endpoint) -> Self {
        let port = endpoint
            .bound_sockets()
            .iter()
            .find(|a| a.is_ipv4())
            .map(|a| a.port());
        let (released_tx, released_rx) = watch::channel(false);
        if let Some(port) = port {
            let mut closing = lock(&CLOSING_PORTS);
            closing.retain(|(_, done)| !*done.borrow());
            closing.push((port, released_rx));
        }
        Self(released_tx)
    }

    /// The endpoint is closed: its port is free.
    pub(super) fn done(self) {
        let _ = self.0.send(true);
    }
}
