//! Shared application state.

use std::{net::IpAddr, ops::Deref, sync::Arc};

use ferrybeam_api::types::DeviceId;

use crate::{
    clock::Clock, config::Config, db::Db, push::PushDispatcher, ratelimit::RateLimiter,
    realip::ClientIpResolver,
};

/// Everything request handlers need. Cheap to clone.
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

/// The fields behind [`AppState`].
pub struct Inner {
    /// Effective configuration.
    pub config: Config,
    /// Storage.
    pub db: Db,
    /// Time source.
    pub clock: Arc<dyn Clock>,
    /// Per-IP request limiter (keyed by [`crate::ratelimit::ip_key`]).
    pub ip_limiter: RateLimiter<IpAddr>,
    /// Per-device request limiter.
    pub device_limiter: RateLimiter<DeviceId>,
    /// Per-sender wake limiter.
    pub wake_limiter: RateLimiter<DeviceId>,
    /// Push queue.
    pub push: PushDispatcher,
    /// Real client address resolution.
    pub ip_resolver: ClientIpResolver,
}

impl AppState {
    /// Assembles the state.
    pub fn new(config: Config, db: Db, clock: Arc<dyn Clock>, push: PushDispatcher) -> Self {
        let rl = &config.rate_limit;
        let ip_limiter = RateLimiter::new(rl.ip_per_minute, rl.ip_burst);
        let device_limiter = RateLimiter::new(rl.device_per_minute, rl.device_burst);
        let wake_limiter = RateLimiter::new(rl.wake_per_minute, rl.wake_burst);
        let ip_resolver = ClientIpResolver::new(
            &config.server.trusted_proxy_header,
            &config.server.trusted_proxies,
        );
        AppState(Arc::new(Inner {
            config,
            db,
            clock,
            ip_limiter,
            device_limiter,
            wake_limiter,
            push,
            ip_resolver,
        }))
    }
}

impl Deref for AppState {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}
