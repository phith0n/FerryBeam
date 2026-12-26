//! A browser gives the endpoint no sockets of its own and no local network:
//! it is reached through its relay only, there is no port to keep and no
//! mDNS.

use std::{
    net::{Ipv6Addr, SocketAddr},
    sync::Arc,
};

use iroh::{Endpoint, RelayMode};
use tokio_util::sync::CancellationToken;

use super::builder;
use crate::{
    error::{Error, Result},
    node::Inner,
};

/// Binds the endpoint.
pub(super) async fn bind(inner: &Inner, mode: &RelayMode, _relay_only: bool) -> Result<Endpoint> {
    builder(inner, mode)
        .bind()
        .await
        .map_err(|e| Error::Network(format!("cannot bind endpoint: {e}")))
}

/// There is no Wi-Fi link in a browser.
pub(super) async fn bind_link(
    _inner: &Inner,
    _addr: Ipv6Addr,
    _scope: u32,
) -> Result<(Endpoint, u16)> {
    Err(Error::Unsupported("no sockets in a browser".into()))
}

/// None.
pub(super) fn sockets(_endpoint: &Endpoint) -> Vec<SocketAddr> {
    Vec::new()
}

/// Nothing to discover.
pub(super) fn discover(_inner: &Arc<Inner>, _endpoint: &Endpoint, _cancel: &CancellationToken) {}

/// Nothing to wait for when an endpoint closes.
pub(super) struct Closing;

impl Closing {
    pub(super) fn of(_endpoint: &Endpoint) -> Self {
        Self
    }

    pub(super) fn done(self) {}
}
