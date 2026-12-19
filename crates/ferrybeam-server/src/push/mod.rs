//! Push delivery: the sender abstraction, the no-op sender and the dispatcher
//! that decouples request handling from talking to the push service.

use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

use ferrybeam_api::types::{redact_token, DeviceId, PushPayload, PushProvider};
use tokio::sync::{mpsc, watch, Semaphore};
use tracing::{debug, info, warn};

use crate::db::{Db, PushTarget};

pub mod apns;
pub mod fcm;

/// One push to send.
#[derive(Clone)]
pub struct PushMessage {
    /// The device being notified (for logging and token invalidation).
    pub recipient: DeviceId,
    /// The push service.
    pub provider: PushProvider,
    /// The recipient's registration token.
    pub token: String,
    /// APNs: the app's bundle identifier. `None` for FCM.
    pub topic: Option<String>,
    /// The data payload ("Push and wake" in `docs/reference/server-api.md`).
    pub payload: PushPayload,
}

impl PushMessage {
    /// Builds a message for a stored push target.
    pub fn new(recipient: DeviceId, target: PushTarget, payload: PushPayload) -> Self {
        PushMessage {
            recipient,
            provider: target.provider,
            token: target.token,
            topic: target.topic,
            payload,
        }
    }
}

impl std::fmt::Debug for PushMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Neither the token nor the embedded envelope may reach the logs.
        f.debug_struct("PushMessage")
            .field("recipient", &self.recipient)
            .field("provider", &self.provider)
            .field("token", &redact_token(&self.token))
            .field("topic", &self.topic)
            .field("payload", &self.payload)
            .finish()
    }
}

/// Why a push was not delivered to the push service.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    /// The push service says the token is dead (app uninstalled, token
    /// rotated, wrong project). The stored token must be cleared.
    #[error("push token is no longer valid: {0}")]
    InvalidToken(String),
    /// Temporary failure (network, 5xx, quota); the push is dropped.
    #[error("push service temporarily unavailable: {0}")]
    Unavailable(String),
    /// The push service rejected the message for another reason.
    #[error("push rejected: {0}")]
    Rejected(String),
    /// Our own credentials are wrong or could not be used.
    #[error("push credentials problem: {0}")]
    Credentials(String),
}

/// Boxed future returned by [`PushSender::send`].
pub type PushFuture<'a> = Pin<Box<dyn Future<Output = Result<(), PushError>> + Send + 'a>>;

/// Something that can deliver a push message to a push service.
pub trait PushSender: Send + Sync + 'static {
    /// Short name for logs.
    fn name(&self) -> &'static str;

    /// Whether this sender really delivers to `provider`. `false` for the
    /// no-op sender and for a provider without credentials; the wake
    /// endpoint then reports `queued: false`.
    fn delivers(&self, provider: PushProvider) -> bool {
        let _ = provider;
        true
    }

    /// Sends one message. Implementations do their own retries.
    fn send<'a>(&'a self, message: &'a PushMessage) -> PushFuture<'a>;
}

/// The sender used when no push credentials are configured: logs and drops.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPushSender;

impl PushSender for NoopPushSender {
    fn name(&self) -> &'static str {
        "noop"
    }

    fn delivers(&self, _provider: PushProvider) -> bool {
        false
    }

    fn send<'a>(&'a self, message: &'a PushMessage) -> PushFuture<'a> {
        Box::pin(async move {
            debug!(
                recipient = %message.recipient.fmt_short(),
                kind = message.payload.t.as_str(),
                "push not sent: no push credentials configured"
            );
            Ok(())
        })
    }
}

/// Hands each message to the sender of its provider: FCM, APNs, or neither
/// when that provider has no credentials configured (then the message is
/// dropped like with [`NoopPushSender`]).
pub struct ProviderPushSender {
    fcm: Option<Arc<dyn PushSender>>,
    apns: Option<Arc<dyn PushSender>>,
}

impl ProviderPushSender {
    /// Combines the configured senders; `None` = not configured.
    pub fn new(fcm: Option<Arc<dyn PushSender>>, apns: Option<Arc<dyn PushSender>>) -> Self {
        ProviderPushSender { fcm, apns }
    }

    fn for_provider(&self, provider: PushProvider) -> Option<&Arc<dyn PushSender>> {
        match provider {
            PushProvider::Fcm => self.fcm.as_ref(),
            PushProvider::Apns | PushProvider::ApnsSandbox => self.apns.as_ref(),
        }
    }
}

impl PushSender for ProviderPushSender {
    fn name(&self) -> &'static str {
        match (self.fcm.is_some(), self.apns.is_some()) {
            (true, true) => "fcm+apns",
            (true, false) => "fcm",
            (false, true) => "apns",
            (false, false) => "noop",
        }
    }

    fn delivers(&self, provider: PushProvider) -> bool {
        self.for_provider(provider)
            .is_some_and(|sender| sender.delivers(provider))
    }

    fn send<'a>(&'a self, message: &'a PushMessage) -> PushFuture<'a> {
        match self.for_provider(message.provider) {
            Some(sender) => sender.send(message),
            None => NoopPushSender.send(message),
        }
    }
}

/// Builds the push sender described by the configuration: FCM when a
/// service account file is configured, APNs when a key file is configured,
/// the no-op sender when neither is.
pub fn sender_from_config(
    config: &crate::config::PushConfig,
) -> Result<Arc<dyn PushSender>, PushError> {
    let fcm: Option<Arc<dyn PushSender>> = if config.fcm.service_account_file.trim().is_empty() {
        None
    } else {
        Some(Arc::new(fcm::FcmPushSender::from_config(&config.fcm)?))
    };
    let apns: Option<Arc<dyn PushSender>> = if config.apns.key_file.trim().is_empty() {
        None
    } else {
        Some(Arc::new(apns::ApnsPushSender::from_config(&config.apns)?))
    };
    if fcm.is_none() && apns.is_none() {
        return Ok(Arc::new(NoopPushSender));
    }
    Ok(Arc::new(ProviderPushSender::new(fcm, apns)))
}

/// Queues pushes and sends them in the background with bounded concurrency.
///
/// Request handlers never wait for the push service: a slow or unreachable
/// FCM / APNs must not slow down or fail mailbox deliveries.
#[derive(Clone)]
pub struct PushDispatcher {
    tx: mpsc::Sender<PushMessage>,
    sender: Arc<dyn PushSender>,
}

impl PushDispatcher {
    /// Starts the background worker. It stops when `shutdown` turns `true`
    /// (after finishing in-flight sends) or when every dispatcher handle is
    /// dropped.
    pub fn start(
        sender: Arc<dyn PushSender>,
        db: Db,
        queue_size: usize,
        concurrency: usize,
        shutdown: watch::Receiver<bool>,
    ) -> (PushDispatcher, tokio::task::JoinHandle<()>) {
        let (tx, rx) = mpsc::channel(queue_size.max(1));
        let worker = tokio::spawn(run_worker(
            sender.clone(),
            db,
            rx,
            concurrency.max(1),
            shutdown,
        ));
        (PushDispatcher { tx, sender }, worker)
    }

    /// Whether pushes to `target` are really delivered (credentials for its
    /// provider configured).
    pub fn delivers(&self, target: &PushTarget) -> bool {
        self.sender.delivers(target.provider)
    }

    /// Queues a push. Returns `false` when the queue is full or the worker
    /// has stopped; the push is dropped in that case (the envelope is still
    /// in the mailbox, the device will see it on its next poll).
    pub fn enqueue(&self, message: PushMessage) -> bool {
        match self.tx.try_send(message) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(message)) => {
                warn!(
                    recipient = %message.recipient.fmt_short(),
                    "push queue full, dropping push"
                );
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }
}

async fn run_worker(
    sender: Arc<dyn PushSender>,
    db: Db,
    mut rx: mpsc::Receiver<PushMessage>,
    concurrency: usize,
    mut shutdown: watch::Receiver<bool>,
) {
    let permits = Arc::new(Semaphore::new(concurrency));
    loop {
        let message = tokio::select! {
            biased;
            _ = wait_for_shutdown(&mut shutdown) => break,
            message = rx.recv() => match message {
                Some(message) => message,
                None => break,
            },
        };
        let permit = match permits.clone().acquire_owned().await {
            Ok(permit) => permit,
            Err(_) => break,
        };
        let sender = sender.clone();
        let db = db.clone();
        tokio::spawn(async move {
            deliver(sender.as_ref(), &db, message).await;
            drop(permit);
        });
    }
    // Let in-flight sends finish (bounded: each has its own HTTP timeout).
    let _ = tokio::time::timeout(
        Duration::from_secs(5),
        permits.acquire_many(concurrency as u32),
    )
    .await;
}

async fn wait_for_shutdown(shutdown: &mut watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        if shutdown.changed().await.is_err() {
            // Sender dropped without signalling: keep running until the
            // queue itself closes.
            std::future::pending::<()>().await;
        }
    }
}

/// One line per push at info level (they are as frequent as mailbox
/// deliveries and wake requests): kind, service, outcome. The token itself
/// is never logged, only [`redact_token`] of it.
async fn deliver(sender: &dyn PushSender, db: &Db, message: PushMessage) {
    let recipient = message.recipient.fmt_short();
    let kind = message.payload.t.as_str();
    let provider = message.provider.as_str();
    match sender.send(&message).await {
        Ok(()) if sender.delivers(message.provider) => {
            info!(%recipient, kind, provider, "push accepted by the push service");
        }
        Ok(()) => {
            info!(
                %recipient,
                kind,
                provider,
                "push not sent: no credentials for this push service"
            );
        }
        Err(PushError::InvalidToken(reason)) => {
            match db
                .clear_push_token(message.recipient, message.token.clone())
                .await
            {
                Ok(true) => info!(
                    %recipient,
                    kind,
                    provider,
                    token = %redact_token(&message.token),
                    %reason,
                    "push token invalid, cleared"
                ),
                Ok(false) => debug!(%recipient, "push token invalid but already replaced"),
                Err(e) => warn!(%recipient, error = %e, "failed to clear invalid push token"),
            }
        }
        Err(e) => {
            warn!(%recipient, kind, provider, error = %e, "push failed");
        }
    }
}
