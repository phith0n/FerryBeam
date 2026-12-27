//! `ferrybeam-server`: the lightweight middleman of FerryBeam.
//!
//! It never carries file traffic. It only
//!
//! * keeps device registrations (push token + who may deliver to the device),
//! * stores small opaque envelopes for offline devices (the text mailbox),
//! * forwards wake requests as push messages,
//! * answers the access-control callback of the official `iroh-relay`.
//!
//! The HTTP contract lives in the `ferrybeam-api` crate;
//! `docs/reference/server-api.md` describes the behaviour and
//! `docs/operations/deployment.md` the configuration.
//!
//! The crate is a library plus a thin binary so that tests (and the
//! integration tests of other crates) can run a real server in-process with
//! [`start`].

#![forbid(unsafe_code)]

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    middleware::{from_fn, from_fn_with_state},
    routing::{get, post, put},
    Router,
};
use tokio::{net::TcpListener, sync::watch, task::JoinHandle};
use tracing::{debug, info, warn};

pub mod clock;
pub mod config;
pub mod cors;
pub mod db;
pub mod error;
pub mod middleware;
pub mod plan;
pub mod push;
pub mod ratelimit;
pub mod realip;
pub mod routes;
pub mod state;

use clock::{Clock, SystemClock};
use config::Config;
use db::{CleanupStats, Db, DbError};
use push::{PushDispatcher, PushError, PushSender};
use state::AppState;

/// Builds an HTTP client that uses rustls with the *ring* provider and the
/// bundled Mozilla roots, independent of any process-wide rustls provider.
pub fn http_client(timeout: Duration) -> Result<reqwest::Client, reqwest::Error> {
    http_client_builder(timeout, false).build()
}

/// Like [`http_client`], but speaks only HTTP/2 (APNs requires it): `h2` is
/// offered in TLS ALPN, and plain `http://` origins (tests) get HTTP/2
/// without upgrade.
pub fn http2_client(timeout: Duration) -> Result<reqwest::Client, reqwest::Error> {
    http_client_builder(timeout, true)
        .http2_prior_knowledge()
        .build()
}

fn http_client_builder(timeout: Duration, h2_only: bool) -> reqwest::ClientBuilder {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("ring supports the default TLS protocol versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    if h2_only {
        // reqwest does not set ALPN on a preconfigured TLS config.
        tls.alpn_protocols = vec![b"h2".to_vec()];
    }
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .connect_timeout(timeout.min(Duration::from_secs(10)))
        .user_agent(concat!("ferrybeam-server/", env!("CARGO_PKG_VERSION")))
}

/// Dependencies that tests replace.
pub struct Deps {
    /// Time source.
    pub clock: Arc<dyn Clock>,
    /// Push sender; `None` = build from configuration (FCM and / or APNs
    /// when credentials are configured, otherwise the no-op sender).
    pub push_sender: Option<Arc<dyn PushSender>>,
}

impl Default for Deps {
    fn default() -> Self {
        Deps {
            clock: Arc::new(SystemClock),
            push_sender: None,
        }
    }
}

/// Why the server could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The database could not be opened.
    #[error(transparent)]
    Db(#[from] DbError),
    /// The push sender could not be built (bad service account file, …).
    #[error(transparent)]
    Push(#[from] PushError),
    /// A listener could not be bound.
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        /// The address.
        addr: SocketAddr,
        /// The I/O error.
        source: std::io::Error,
    },
}

/// Builds the routers: the public one and, when `server.internal_listen` is
/// set, a separate one for `/internal/*`.
pub fn build_routers(state: AppState) -> (Router, Option<Router>) {
    let v1 = Router::new()
        .route(
            "/v1/device",
            put(routes::put_device).delete(routes::delete_device),
        )
        .route("/v1/mailbox", get(routes::get_mailbox))
        .route("/v1/mailbox/ack", post(routes::ack_mailbox))
        .route("/v1/mailbox/{recipient}", post(routes::post_mailbox))
        .route("/v1/wake/{recipient}", post(routes::wake))
        .route("/v1/plan/redeem", post(routes::redeem))
        .route_layer(from_fn_with_state(
            state.clone(),
            middleware::authenticate_layer,
        ));
    let internal = Router::new().route("/internal/relay-auth", post(routes::relay_auth));

    let finish = |router: Router<AppState>| {
        router
            .fallback(routes::not_found)
            .method_not_allowed_fallback(routes::method_not_allowed)
            // Added last = outermost: `common` wraps the timeout, so even a
            // timed-out request gets logged and carries the server time header.
            // CORS sits outside authentication and the timeout: preflights are
            // answered before any rate limit or signature check, and every
            // response to an allowed page (errors included) is readable by it.
            .layer(from_fn(middleware::request_timeout))
            .layer(from_fn_with_state(state.clone(), cors::cors))
            .layer(from_fn_with_state(state.clone(), middleware::common))
            .with_state(state.clone())
    };

    let public = Router::new()
        .route("/healthz", get(routes::healthz))
        .merge(v1);
    if state.config.server.internal_listen.is_some() {
        let internal = internal.route("/healthz", get(routes::healthz));
        (finish(public), Some(finish(internal)))
    } else {
        (finish(public.merge(internal)), None)
    }
}

/// One cleanup pass: expired envelopes and nonces, inactive devices, idle
/// rate-limit buckets.
pub async fn run_cleanup(state: &AppState) -> Result<CleanupStats, DbError> {
    let now_ms = state.clock.now_ms();
    let stats = state
        .db
        .cleanup(
            now_ms,
            state.config.mailbox_ttl_ms(),
            state.config.device_inactive_ms(),
        )
        .await?;
    state.ip_limiter.prune(now_ms);
    state.device_limiter.prune(now_ms);
    state.wake_limiter.prune(now_ms);
    state.redeem_limiter.prune(now_ms);
    Ok(stats)
}

async fn cleanup_task(state: AppState, mut shutdown: watch::Receiver<bool>) {
    let interval = Duration::from_secs(state.config.limits.cleanup_interval_secs);
    loop {
        match run_cleanup(&state).await {
            Ok(stats) if stats != CleanupStats::default() => info!(
                expired_messages = stats.expired_messages,
                expired_nonces = stats.expired_nonces,
                inactive_devices = stats.inactive_devices,
                "cleanup"
            ),
            Ok(_) => debug!("cleanup: nothing to do"),
            Err(e) => warn!(error = %e, "cleanup failed"),
        }
        tokio::select! {
            _ = shutdown_signalled(&mut shutdown) => break,
            _ = tokio::time::sleep(interval) => {}
        }
    }
}

/// Resolves when the shutdown flag turns `true` (or its sender is dropped).
async fn shutdown_signalled(shutdown: &mut watch::Receiver<bool>) {
    while !*shutdown.borrow() {
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}

/// A running server. Dropping it without calling [`RunningServer::shutdown`]
/// leaves the tasks running until the runtime ends.
pub struct RunningServer {
    /// Address of the public listener.
    pub public_addr: SocketAddr,
    /// Address of the separate internal listener, if configured.
    pub internal_addr: Option<SocketAddr>,
    /// The application state (database, limiters, clock, …).
    pub state: AppState,
    shutdown: watch::Sender<bool>,
    servers: Vec<JoinHandle<()>>,
    background: Vec<JoinHandle<()>>,
}

impl RunningServer {
    /// `http://<public address>`
    pub fn public_url(&self) -> String {
        format!("http://{}", self.public_addr)
    }

    /// `http://<address serving /internal/*>`
    pub fn internal_url(&self) -> String {
        format!("http://{}", self.internal_addr.unwrap_or(self.public_addr))
    }

    /// Graceful shutdown: stop accepting connections, let in-flight requests
    /// and pushes finish (bounded by `server.shutdown_grace_secs`), stop the
    /// background tasks.
    pub async fn shutdown(self) {
        let grace = Duration::from_secs(self.state.config.server.shutdown_grace_secs);
        let _ = self.shutdown.send(true);
        let deadline = tokio::time::Instant::now() + grace;
        for mut task in self.servers.into_iter().chain(self.background) {
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                warn!("shutdown grace period elapsed, aborting remaining work");
                task.abort();
            }
        }
        info!("server stopped");
    }
}

/// Opens the database, binds the listeners and starts serving.
///
/// Port 0 in the configuration picks a free port; the chosen addresses are in
/// the returned [`RunningServer`].
pub async fn start(config: Config, deps: Deps) -> Result<RunningServer, StartError> {
    let db = Db::open(&config.server.database)?;
    let sender = match deps.push_sender {
        Some(sender) => sender,
        None => push::sender_from_config(&config.push)?,
    };
    info!(push = sender.name(), "push sender ready");
    if config.relay.auth_token.is_empty() {
        warn!("relay.auth_token is not set: /internal/relay-auth rejects every request");
    }

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (dispatcher, push_worker) = PushDispatcher::start(
        sender,
        db.clone(),
        config.push.queue_size,
        config.push.concurrency,
        shutdown_rx.clone(),
    );
    let state = AppState::new(config, db, deps.clock, dispatcher);
    let (public, internal) = build_routers(state.clone());

    let bind = |addr: SocketAddr| async move {
        TcpListener::bind(addr)
            .await
            .map_err(|source| StartError::Bind { addr, source })
    };
    let public_listener = bind(state.config.server.listen).await?;
    let public_addr = public_listener
        .local_addr()
        .unwrap_or(state.config.server.listen);
    let mut servers = vec![spawn_server(public_listener, public, shutdown_rx.clone())];

    let mut internal_addr = None;
    if let (Some(router), Some(addr)) = (internal, state.config.server.internal_listen) {
        let listener = bind(addr).await?;
        internal_addr = Some(listener.local_addr().unwrap_or(addr));
        servers.push(spawn_server(listener, router, shutdown_rx.clone()));
    }

    let background = vec![
        tokio::spawn(cleanup_task(state.clone(), shutdown_rx)),
        push_worker,
    ];

    info!(%public_addr, internal_addr = ?internal_addr, "listening");
    Ok(RunningServer {
        public_addr,
        internal_addr,
        state,
        shutdown: shutdown_tx,
        servers,
        background,
    })
}

fn spawn_server(
    listener: TcpListener,
    router: Router,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let result = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move { shutdown_signalled(&mut shutdown).await })
        .await;
        if let Err(e) = result {
            warn!(error = %e, "server task ended with an error");
        }
    })
}
