//! Integration tests of the built-in server client: an in-process
//! `ferrybeam-server`, an in-process relay and several nodes.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::{
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::*;
use ferrybeam_api::{
    auth::DeviceKey,
    client::Client,
    types::{self as api, PushPayload},
};
use ferrybeam_core::{
    envelope, hlc,
    msg::{Msg, MsgBody},
    DeliveryState, DeviceId, ErrorCode, Event, Node, RelayPolicy,
};
use ferrybeam_server::{
    config::Config,
    push::{PushFuture, PushMessage, PushSender},
    Deps, RunningServer,
};

const HOUR: Duration = Duration::from_secs(3600);

/// Records every push the server sends.
#[derive(Default)]
struct Pushes(Mutex<Vec<PushMessage>>);

impl Pushes {
    fn all(&self) -> Vec<PushMessage> {
        self.0.lock().unwrap().clone()
    }
}

impl PushSender for Pushes {
    fn name(&self) -> &'static str {
        "test"
    }

    fn send<'a>(&'a self, message: &'a PushMessage) -> PushFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(message.clone());
            Ok(())
        })
    }
}

/// An in-process `ferrybeam-server` that can be stopped and restarted on the
/// same port and database.
struct Srv {
    running: Option<RunningServer>,
    config: Config,
    addr: SocketAddr,
    pushes: Arc<Pushes>,
    _dir: tempfile::TempDir,
}

impl Srv {
    async fn start(adjust: impl FnOnce(&mut Config)) -> Srv {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.server.listen = "127.0.0.1:0".parse().unwrap();
        config.server.database = dir.path().join("server.sqlite");
        config.server.shutdown_grace_secs = 1;
        config.rate_limit.ip_per_minute = 0;
        config.rate_limit.device_per_minute = 0;
        config.rate_limit.wake_per_minute = 0;
        config.relay.auth_token = "relay-token".into();
        config.limits.cleanup_interval_secs = 3600;
        adjust(&mut config);
        config.validate().expect("valid server config");
        let pushes = Arc::new(Pushes::default());
        let running = ferrybeam_server::start(config.clone(), deps(&pushes))
            .await
            .expect("server starts");
        let addr = running.public_addr;
        config.server.listen = addr;
        Srv {
            running: Some(running),
            config,
            addr,
            pushes,
            _dir: dir,
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    async fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.shutdown().await;
        }
    }

    async fn restart(&mut self) {
        for _ in 0..100 {
            match ferrybeam_server::start(self.config.clone(), deps(&self.pushes)).await {
                Ok(running) => {
                    self.running = Some(running);
                    return;
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
        panic!("server does not restart on {}", self.addr);
    }
}

fn deps(pushes: &Arc<Pushes>) -> Deps {
    Deps {
        push_sender: Some(pushes.clone()),
        ..Deps::default()
    }
}

fn opts(relay: &Relay, srv: &Srv) -> Opts {
    Opts {
        server: Some(srv.url()),
        poll: Some(HOUR),
        ..Opts::relay(relay)
    }
}

fn stat(node: &Node, name: &str) -> u64 {
    node.debug_server_stats()[name]
}

/// Waits until the node registered (again) after `before` registrations and
/// holds no pending registration.
async fn registered_after(node: &Node, before: u64) {
    let ok = wait_until(LONG, || {
        stat(node, "registrations") > before && node.server_status().registered
    })
    .await;
    assert!(ok, "node did not register: {:?}", node.server_status());
}

async fn wait_offline(node: &Node, other: ferrybeam_core::DeviceId) {
    let ok = wait_until(LONG, || {
        node.circle()
            .unwrap()
            .members
            .iter()
            .any(|m| m.id == other && m.state == ferrybeam_core::ConnState::Offline)
    })
    .await;
    assert!(ok, "peer still connected");
}

async fn wait_text(node: &Node, text: &str) {
    let ok = wait_until(LONG, || texts(node).iter().any(|t| t == text)).await;
    assert!(ok, "{text:?} did not arrive; timeline: {:?}", texts(node));
}

/// Reads the device key of a stopped node (plain key protector).
fn secret_of(dir: &Path) -> iroh::SecretKey {
    let data = std::fs::read(dir.join("identity.key")).unwrap();
    let bytes: [u8; 32] = data[4..36].try_into().unwrap();
    iroh::SecretKey::from_bytes(&bytes)
}

/// A text of `secret` for `to`, signed by hand, with a fresh stamp.
fn text_msg(secret: &iroh::SecretKey, to: DeviceId, text: &str) -> Msg {
    static LAST: Mutex<u64> = Mutex::new(0);
    let stamp = {
        let mut last = LAST.lock().unwrap();
        *last = hlc::compose(hlc::wall_ms(), 0).max(*last + 1);
        *last
    };
    Msg::create(
        secret,
        stamp,
        vec![to],
        false,
        MsgBody::Text { text: text.into() },
    )
    .unwrap()
}

/// Seals one message for `to`.
fn seal(msg: &Msg, to: &DeviceId) -> Vec<u8> {
    envelope::seal(
        None,
        std::slice::from_ref(msg),
        to,
        envelope::MAX_ENVELOPE_BYTES,
    )
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailbox_carries_texts_to_an_offline_device_without_duplicates() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    assert!(a.server_status().registered, "registered during start");
    let (a_regs, b_regs) = (stat(&a, "registrations"), stat(&b, "registrations"));
    pair(&a, &b).await;
    // Membership changed: both update their `allow` list.
    registered_after(&a, a_regs).await;
    registered_after(&b, b_regs).await;

    let online = a.say("while online");
    b.wait_holds(online).await;
    a.wait_delivery(online, &b, DeliveryState::Delivered).await;
    synced(&[&a, &b]).await;
    let b_id = b.id();
    let b_peer = b.id();
    let b_stopped = b.stop().await;
    wait_offline(&a, b_id).await;

    // Three quick texts: one envelope.
    let ids: Vec<_> = ["one", "two", "three"].iter().map(|t| a.say(t)).collect();
    let ok = wait_until(LONG, || {
        stat(&a, "ops_sent") >= 3 && a.server_status().pending_deliveries == 0
    })
    .await;
    assert!(ok, "delivered: {:?}", a.debug_server_stats());
    assert!(
        stat(&a, "envelopes_sent") < stat(&a, "ops_sent"),
        "messages were batched: {:?}",
        a.debug_server_stats()
    );
    // In beta's mailbox: "sent", not yet confirmed by beta.
    for id in &ids {
        let item = a.node.item(*id).unwrap().unwrap();
        assert_eq!(item.deliveries[0].device, b_peer);
        assert_eq!(item.deliveries[0].state, DeliveryState::Sent);
    }
    let a_stopped = a.stop().await;

    // Beta starts alone and finds the texts in its mailbox.
    let b = b_stopped.start().await;
    wait_text(&b, "three").await;
    assert_eq!(b.texts(), vec!["while online", "one", "two", "three"]);
    assert!(stat(&b, "envelopes_fetched") >= 1);

    // Alpha returns: the direct connection offers the same messages again;
    // beta confirms them, nothing is doubled.
    let a = a_stopped.start().await;
    synced(&[&a, &b]).await;
    for id in &ids {
        a.wait_delivery(*id, &b, DeliveryState::Delivered).await;
    }
    assert_eq!(b.texts(), vec!["while online", "one", "two", "three"]);
    assert_eq!(a.item_ids(), b.item_ids());
    assert!(wait_until(LONG, || a.debug_roster() == b.debug_roster()).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn push_payloads_apply_the_embedded_envelope_or_read_the_mailbox() {
    let relay = relay().await;
    let mut srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    let b_regs = stat(&b, "registrations");
    b.set_push_token(Some(ferrybeam_core::PushRegistration::fcm("token-of-beta")))
        .await
        .unwrap();
    registered_after(&b, b_regs).await;
    let b_regs = stat(&b, "registrations");
    pair(&a, &b).await;
    registered_after(&b, b_regs).await;
    let a_id = a.id();
    let a_stopped = a.stop().await;
    let a_secret = secret_of(&a_stopped.dir());
    let b_id = b.id();

    // 1. Embedded envelope: applied even though the server has nothing.
    let env1 = seal(&text_msg(&a_secret, b_id, "embedded"), &b_id);
    let payload = PushPayload::mail(api::DeviceId::from_bytes(*a_id.as_bytes()), &env1);
    assert!(payload.p.is_some());
    b.handle_push(&serde_json::to_string(&payload).unwrap())
        .await
        .unwrap();
    assert_eq!(b.texts().last().map(String::as_str), Some("embedded"));

    // 2. No embedded envelope: the push makes beta read its mailbox (the
    // poll interval is an hour, so nothing else would).
    let fetched = stat(&b, "envelopes_fetched");
    let client = Client::new(
        srv.url(),
        DeviceKey::from_secret_bytes(&a_secret.to_bytes()),
    )
    .unwrap();
    client
        .post_envelope(
            api::DeviceId::from_bytes(*b_id.as_bytes()),
            seal(&text_msg(&a_secret, b_id, "fetched"), &b_id),
        )
        .await
        .unwrap();
    let ok = wait_until(LONG, || !srv.pushes.all().is_empty()).await;
    assert!(ok, "the server pushes to the registered token");
    let mut push = srv.pushes.all()[0].payload.clone();
    assert_eq!(srv.pushes.all()[0].token, "token-of-beta");
    push.p = None;
    assert!(!b.texts().contains(&"fetched".to_string()));
    b.handle_push(&serde_json::to_string(&push).unwrap())
        .await
        .unwrap();
    assert_eq!(b.texts().last().map(String::as_str), Some("fetched"));
    assert_eq!(stat(&b, "envelopes_fetched"), fetched + 1);

    // 3. Broken envelopes do not block the ones behind them.
    let stranger = DeviceId::from(iroh::SecretKey::generate().public());
    let not_for_beta = seal(&text_msg(&a_secret, stranger, "lost"), &stranger);
    let mut flipped = seal(&text_msg(&a_secret, b_id, "lost"), &b_id);
    flipped[40] ^= 1;
    let junk: Vec<Vec<u8>> = vec![b"garbage".to_vec(), not_for_beta, flipped];
    for env in junk {
        client
            .post_envelope(api::DeviceId::from_bytes(*b_id.as_bytes()), env)
            .await
            .unwrap();
    }
    client
        .post_envelope(
            api::DeviceId::from_bytes(*b_id.as_bytes()),
            seal(&text_msg(&a_secret, b_id, "after junk"), &b_id),
        )
        .await
        .unwrap();
    let skipped = stat(&b, "envelopes_skipped");
    let wake = PushPayload::wake(api::DeviceId::from_bytes(*a_id.as_bytes()));
    b.handle_push(&serde_json::to_string(&wake).unwrap())
        .await
        .unwrap();
    assert_eq!(b.texts().last().map(String::as_str), Some("after junk"));
    assert!(!b.texts().contains(&"lost".to_string()));
    assert_eq!(stat(&b, "envelopes_skipped"), skipped + 3);
    // Everything was acknowledged: another read finds nothing.
    let fetched = stat(&b, "envelopes_fetched");
    b.handle_push(&serde_json::to_string(&wake).unwrap())
        .await
        .unwrap();
    assert_eq!(stat(&b, "envelopes_fetched"), fetched);
    assert_eq!(stat(&b, "envelopes_skipped"), skipped + 3);

    // Garbage payloads are rejected; a dead server is not an error.
    assert!(b.handle_push("not json").await.is_err());
    srv.stop().await;
    b.handle_push(&serde_json::to_string(&wake).unwrap())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn allow_list_follows_membership() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    // Gamma reports persistent refusals after 2 s instead of 10 minutes.
    let c_opts = Opts {
        refused_report_after: Some(Duration::from_secs(2)),
        ..opts(&relay, &srv)
    };
    let c = Peer::start("gamma", c_opts).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let ok = wait_until(LONG, || {
        [&a, &b, &c]
            .iter()
            .all(|p| p.server_status().registered && stat(p, "registrations") >= 2)
    })
    .await;
    assert!(ok);
    // Give the last membership registrations a moment to settle.
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The new member may deliver to the others: their `allow` lists grew.
    let b_id = b.id();
    let b_stopped = b.stop().await;
    wait_offline(&c, b_id).await;
    c.say("gamma to beta");
    let ok = wait_until(LONG, || stat(&c, "envelopes_sent") >= 1).await;
    assert!(ok, "gamma delivered to beta: {:?}", c.debug_server_stats());
    let b = b_stopped.start().await;
    wait_text(&b, "gamma to beta").await;
    synced(&[&a, &b, &c]).await;

    // Gamma goes away and is removed while it is offline.
    let c_id = c.id();
    let c_stopped = c.stop().await;
    wait_offline(&a, c_id).await;
    let (a_regs, b_regs) = (stat(&a, "registrations"), stat(&b, "registrations"));
    a.remove_member(c_id).await.unwrap();
    synced(&[&a, &b]).await;
    registered_after(&a, a_regs).await;
    registered_after(&b, b_regs).await;
    let _a = a.stop().await;
    let _b = b.stop().await;
    // Alpha also put the removal into gamma's mailbox; take it out, as if
    // it had not arrived yet.
    let c_key = secret_of(&c_stopped.dir());
    let c_client = Client::new(srv.url(), DeviceKey::from_secret_bytes(&c_key.to_bytes())).unwrap();
    let page = c_client.fetch_mailbox(None).await.unwrap();
    if let Some(last) = page.messages.last() {
        c_client.ack_mailbox(last.id).await.unwrap();
    }

    // Gamma does not know yet; its deliveries are refused by the server.
    let c = c_stopped.start().await;
    let mut events = c.events();
    c.say("from the removed device");
    let refused = wait_event(&mut events, LONG, |ev| match ev {
        Event::Error {
            code: ErrorCode::MailboxForbidden,
            item,
            ..
        } => Some(*item),
        _ => None,
    })
    .await;
    assert!(
        refused.is_some(),
        "gamma is told the server refused: {:?}, {} members, status {:?}",
        c.debug_server_stats(),
        c.circle().unwrap().members.len(),
        c.server_status()
    );
    assert!(refused.unwrap().is_some(), "the event names the text item");
    assert!(
        c.server_status().pending_deliveries >= 1,
        "refused deliveries stay queued and keep being retried"
    );
    let refusals = stat(&c, "deliveries_refused");
    let ok = wait_until(LONG, || stat(&c, "deliveries_refused") > refusals).await;
    assert!(ok, "still retrying after the report");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreachable_server_does_not_block_and_recovery_delivers() {
    let relay = relay().await;
    let mut srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    pair(&a, &b).await;
    let ok = wait_until(LONG, || {
        stat(&a, "registrations") >= 2 && stat(&b, "registrations") >= 2
    })
    .await;
    assert!(ok);
    tokio::time::sleep(Duration::from_millis(500)).await;

    srv.stop().await;
    let started = Instant::now();
    let a = a.stop().await.start().await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "start took {took:?}");
    assert!(!a.server_status().registered);
    assert!(a.server_status().active);

    // Everything that does not need the server keeps working.
    synced(&[&a, &b]).await;
    let down = a.say("server is down");
    b.wait_holds(down).await;
    assert_eq!(b.texts(), vec!["server is down"]);

    // Beta leaves; alpha queues for it while the server is unreachable.
    let b_id = b.id();
    let b_stopped = b.stop().await;
    wait_offline(&a, b_id).await;
    let queued = a.say("queued while down");
    // (Device info updates may be queued as well.)
    let ok = wait_until(LONG, || a.server_status().pending_deliveries >= 1).await;
    assert!(ok, "{:?}", a.server_status());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        a.server_status().pending_deliveries >= 1,
        "kept while failing"
    );

    // The server returns: alpha registers by itself and delivers.
    srv.restart().await;
    let ok = wait_until(LONG, || {
        a.server_status().registered && a.server_status().pending_deliveries == 0
    })
    .await;
    assert!(ok, "{:?} {:?}", a.server_status(), a.debug_server_stats());
    assert_eq!(
        a.node.item(queued).unwrap().unwrap().deliveries[0].state,
        DeliveryState::Sent
    );
    let _a = a.stop().await;
    let b = b_stopped.start().await;
    wait_text(&b, "queued while down").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_policy_never_contacts_the_server() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let opts = Opts {
        server: Some(srv.url()),
        ..Opts::relay(&relay).policy(RelayPolicy::Offline)
    };
    let a = Peer::start("alpha", opts).await;
    // A roster change (a rename) would be mailed if the server were used.
    a.rename("local only").unwrap();
    a.network_changed().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let status = a.server_status();
    assert!(status.configured && !status.active && !status.registered);
    assert!(a.debug_server_stats().values().all(|v| *v == 0));
    // The token is saved and registration waits for a policy that allows it.
    a.set_push_token(Some(ferrybeam_core::PushRegistration::fcm("tok")))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stat(&a, "registrations"), 0);
    // Leaving `Offline` registers before the relay is used.
    let mut settings = a.settings();
    settings.relay_policy = RelayPolicy::Default;
    a.set_settings(settings).await.unwrap();
    assert!(a.server_status().registered);
    // An unusable server url is refused.
    let mut settings = a.settings();
    settings.server_url = Some("ftp://example.com/x".into());
    assert!(a.set_settings(settings).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rate_limits_are_respected() {
    let relay = relay().await;
    let srv = Srv::start(|c| {
        c.rate_limit.device_per_minute = 30;
        c.rate_limit.device_burst = 3;
    })
    .await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    pair(&a, &b).await;
    synced(&[&a, &b]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let b_id = b.id();
    let b_stopped = b.stop().await;
    wait_offline(&a, b_id).await;

    // Separate envelopes (slower than the batching window) beyond the burst.
    let sent: Vec<String> = (0..8).map(|i| format!("limited {i}")).collect();
    for t in &sent {
        a.say(t);
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    let ok = wait_until(LONG, || a.server_status().pending_deliveries == 0).await;
    assert!(ok, "{:?} {:?}", a.server_status(), a.debug_server_stats());
    assert!(
        stat(&a, "rate_limited") >= 1,
        "the burst was exceeded: {:?}",
        a.debug_server_stats()
    );
    let _a = a.stop().await;
    let b = b_stopped.start().await;
    wait_text(&b, "limited 7").await;
    assert_eq!(b.texts(), sent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_mailbox_is_reported_and_direct_sync_catches_up() {
    let relay = relay().await;
    let srv = Srv::start(|c| {
        c.limits.max_envelope_bytes = 2048;
        c.limits.max_mailbox_bytes = 2048;
    })
    .await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    pair(&a, &b).await;
    synced(&[&a, &b]).await;
    // Beta must have told the server that alpha may deliver to it before it
    // goes away; otherwise the server refuses alpha's envelopes outright
    // (`mailbox_forbidden`) and the mailbox never fills.
    let ok = wait_until(LONG, || stat(&b, "registrations") >= 2).await;
    assert!(ok, "beta registered its new member with the server");
    let b_id = b.id();
    let b_stopped = b.stop().await;
    wait_offline(&a, b_id).await;

    let mut events = a.events();
    let sent: Vec<String> = (0..4).map(|i| format!("{i}{}", "x".repeat(700))).collect();
    let mut ids = Vec::new();
    for t in &sent {
        ids.push(a.say(t));
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    let full = wait_event(&mut events, LONG, |ev| match ev {
        Event::Error {
            code: ErrorCode::MailboxFull,
            item,
            ..
        } => Some(*item),
        _ => None,
    })
    .await;
    assert!(full.is_some(), "the full mailbox is reported");
    assert!(
        full.unwrap().is_some_and(|item| ids.contains(&item)),
        "the event names a message"
    );
    assert!(stat(&a, "envelopes_sent") >= 1);
    assert!(
        a.server_status().pending_deliveries >= 1,
        "the rest is kept"
    );

    // Beta returns while alpha is online: mailbox and direct sync together
    // deliver everything exactly once, and the queue empties.
    let b = b_stopped.start().await;
    synced(&[&a, &b]).await;
    for id in &ids {
        a.wait_delivery(*id, &b, DeliveryState::Delivered).await;
    }
    assert_eq!(b.texts(), sent);
    let ok = wait_until(LONG, || a.server_status().pending_deliveries == 0).await;
    assert!(ok, "{:?}", a.server_status());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_members_are_woken_with_restraint() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    // Beta is an iPhone (APNs, development environment).
    let bad = ferrybeam_core::PushRegistration::apns("not hex", "app.ferrybeam.dev", true);
    assert!(b.set_push_token(Some(bad)).await.is_err());
    b.set_push_token(Some(ferrybeam_core::PushRegistration::apns(
        "ab01cd",
        "app.ferrybeam.dev",
        true,
    )))
    .await
    .unwrap();
    pair(&a, &b).await;
    let b_regs = stat(&b, "registrations");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(b.server_status().registered && b_regs >= 1);
    let b_id = b.id();
    let _b = b.stop().await;
    wait_offline(&a, b_id).await;

    // Too large for an envelope: beta is woken instead (after a short grace).
    let big = a.say(&"w".repeat(20 * KB));
    let ok = wait_until(LONG, || {
        srv.pushes
            .all()
            .iter()
            .any(|p| p.payload.t == api::PushKind::Wake)
    })
    .await;
    assert!(ok, "beta gets a wake push: {:?}", a.debug_server_stats());
    // (The server pushes before it answers the request.)
    assert!(wait_until(LONG, || stat(&a, "wakes_sent") >= 1).await);
    let wake = srv.pushes.all().into_iter().last().unwrap();
    assert_eq!(wake.provider, api::PushProvider::ApnsSandbox);
    assert_eq!(
        (wake.token.as_str(), wake.topic.as_deref()),
        ("ab01cd", Some("app.ferrybeam.dev"))
    );
    assert_eq!(stat(&a, "wakes_sent"), 1);
    // It waits for beta itself.
    assert_eq!(
        a.node.item(big).unwrap().unwrap().deliveries[0].state,
        DeliveryState::Waiting
    );

    // More pending work right away does not wake beta again.
    a.say(&"v".repeat(20 * KB));
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(stat(&a, "wakes_sent"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_registration_of_the_recipient_still_gets_the_mail() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    // Beta does not talk to the server by itself; the test registers it by
    // hand to control when the server learns its `allow` list.
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let (a_id, b_id) = (a.id(), b.id());
    let b_stopped = b.stop().await;
    wait_offline(&a, b_id).await;
    let b_key = secret_of(&b_stopped.dir());
    let b_client = Client::new(srv.url(), DeviceKey::from_secret_bytes(&b_key.to_bytes())).unwrap();
    let register = |allow: Vec<api::DeviceId>| api::RegisterDeviceRequest {
        platform: api::Platform::Cli,
        push: None,
        allow,
    };
    // Registered, but still with the `allow` list from before the pairing.
    b_client.register_device(&register(vec![])).await.unwrap();

    let mut events = a.events();
    a.say("sent before beta registered");
    let ok = wait_until(LONG, || stat(&a, "deliveries_refused") >= 2).await;
    assert!(
        ok,
        "the server refuses for now: {:?}",
        a.debug_server_stats()
    );
    assert!(
        a.server_status().pending_deliveries >= 1,
        "kept in the queue"
    );

    // Beta's registration catches up; alpha's retries go through.
    b_client
        .register_device(&register(vec![api::DeviceId::from_bytes(*a_id.as_bytes())]))
        .await
        .unwrap();
    let ok = wait_until(LONG, || a.server_status().pending_deliveries == 0).await;
    assert!(ok, "{:?} {:?}", a.server_status(), a.debug_server_stats());
    while let Some(ev) = events.try_recv() {
        assert!(
            !matches!(
                ev,
                Event::Error {
                    code: ErrorCode::MailboxForbidden,
                    ..
                }
            ),
            "a short refusal is not reported: {ev:?}"
        );
    }
    let _a = a.stop().await;

    // Beta comes back (now using the server) while alpha is away.
    let mut b_stopped = b_stopped;
    b_stopped.opts.server = Some(srv.url());
    b_stopped.opts.poll = Some(HOUR);
    let b = b_stopped.start().await;
    wait_text(&b, "sent before beta registered").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_right_after_pairing_sends_the_registration() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let b = Peer::start("beta", opts(&relay, &srv)).await;
    pair(&a, &b).await;
    // No waiting for beta's registration: shutdown sends it.
    let b_id = b.id();
    let b_stopped = b.stop().await;
    wait_offline(&a, b_id).await;
    let mut events = a.events();
    a.say("right after pairing");
    let ok = wait_until(LONG, || a.server_status().pending_deliveries == 0).await;
    assert!(ok, "{:?} {:?}", a.server_status(), a.debug_server_stats());
    assert_eq!(
        stat(&a, "deliveries_refused"),
        0,
        "{:?}",
        a.debug_server_stats()
    );
    while let Some(ev) = events.try_recv() {
        assert!(!matches!(
            ev,
            Event::Error {
                code: ErrorCode::MailboxForbidden,
                ..
            }
        ));
    }
    let _a = a.stop().await;
    let b = b_stopped.start().await;
    wait_text(&b, "right after pairing").await;
}
