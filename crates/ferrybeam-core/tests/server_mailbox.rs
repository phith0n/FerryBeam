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
    DeliveryState, DeviceId, Error, ErrorCode, Event, EventStream, FileState, Node, RelayPolicy,
    SendTo,
};
use ferrybeam_server::{
    config::Config,
    db::Db,
    plan::{generate_code, NewCodes},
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

    fn db(&self) -> &Db {
        &self.running.as_ref().expect("server runs").state.db
    }

    /// A new activation code for 30 days.
    async fn code(&self) -> String {
        let code = generate_code().unwrap();
        let batch = NewCodes {
            codes: vec![code.clone()],
            days: 30,
            max_uses: 1,
            redeem_by_ms: None,
            note: None,
        };
        self.db().create_codes(batch, hlc::wall_ms()).await.unwrap();
        code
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
        removed: Vec::new(),
        left: false,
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

// -------------------------------------------------------------------- plans

/// How many `PlanChanged` events are waiting in `events`.
fn plan_events(events: &mut EventStream) -> usize {
    let mut n = 0;
    while let Some(ev) = events.try_recv() {
        n += usize::from(matches!(ev, Event::PlanChanged));
    }
    n
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redeemed_plan_is_announced_once_and_survives_a_restart_without_the_server() {
    let relay = relay().await;
    let mut srv = Srv::start(|c| c.plan.relay_file_cap_bytes = 5_000_000_000).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let mut events = a.events();
    for wrong in ["", "ABCDE-FGHJK-MNPQR"] {
        assert!(matches!(
            a.redeem_code(wrong).await,
            Err(Error::InvalidCode)
        ));
    }
    assert_eq!(a.plan(), None);
    assert_eq!(plan_events(&mut events), 0);

    let plan = a.redeem_code(&srv.code().await).await.unwrap();
    assert_eq!(plan.relay_file_cap, Some(5_000_000_000));
    assert!(plan.expires_at_ms > hlc::wall_ms());
    assert_eq!(a.plan(), Some(plan));
    // Registering again brings the same plan, which is no news.
    let regs = stat(&a, "registrations");
    a.set_push_token(Some(ferrybeam_core::PushRegistration::fcm("token")))
        .await
        .unwrap();
    registered_after(&a, regs).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(plan_events(&mut events), 1);

    srv.stop().await;
    let a = a.stop().await.start().await;
    assert!(!a.server_status().registered);
    assert_eq!(a.plan(), Some(plan));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn other_devices_of_the_group_learn_the_plan_by_themselves() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let refreshing = Opts {
        plan_refresh: Some(Duration::from_millis(500)),
        ..opts(&relay, &srv)
    };
    let b = Peer::start("beta", refreshing).await;
    pair(&a, &b).await;
    let mut events = b.events();
    let plan = a.redeem_code(&srv.code().await).await.unwrap();
    let ok = wait_until(LONG, || b.plan() == Some(plan)).await;
    assert!(ok, "beta knows {:?}", b.plan());
    assert!(plan_events(&mut events) >= 1);
    // The reconnect for the plan does not keep the devices apart.
    synced(&[&a, &b]).await;

    // Coming to the foreground right after an answer asks nothing.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let regs = stat(&a, "registrations");
    a.check_presence();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(stat(&a, "registrations"), regs);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plan_that_runs_out_is_announced_without_the_server() {
    let relay = relay().await;
    let mut srv = Srv::start(|_| {}).await;
    let often = Opts {
        poll: Some(Duration::from_millis(200)),
        ..opts(&relay, &srv)
    };
    let a = Peer::start("alpha", often).await;
    // One day, granted a day ago less four seconds.
    let until = hlc::wall_ms() + 4_000;
    let id = api::DeviceId::from_bytes(*a.id().as_bytes());
    srv.db()
        .grant_plan(id, 1, None, until - 86_400_000)
        .await
        .unwrap();
    let mut events = a.events();
    let ok = wait_until(LONG, || a.plan().map(|p| p.expires_at_ms) == Some(until)).await;
    assert!(ok, "learned from the mailbox answer");
    srv.stop().await;
    let regs = stat(&a, "registrations");
    assert!(hlc::wall_ms() < until, "the plan still runs");
    assert_eq!(plan_events(&mut events), 1);

    let ended = wait_event(&mut events, Duration::from_secs(10), |ev| {
        matches!(ev, Event::PlanChanged).then_some(())
    });
    assert!(ended.await.is_some(), "the end is announced");
    assert!(hlc::wall_ms() >= until, "not before the end");
    assert_eq!(a.plan(), None);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(plan_events(&mut events), 0, "announced once");
    assert_eq!(stat(&a, "registrations"), regs, "no answer in between");
    // Nor does a restart bring the ended plan back.
    let a = a.stop().await.start().await;
    assert_eq!(a.plan(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailbox_poll_brings_a_new_plan_and_registers_only_for_news() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let polling = Opts {
        poll: Some(Duration::from_millis(300)),
        ..opts(&relay, &srv)
    };
    let a = Peer::start("alpha", polling.clone()).await;
    let b = Peer::start("beta", polling).await;
    pair(&a, &b).await;
    // Both lists are at the server before the plan starts.
    let settled = || stat(&a, "registrations") >= 2 && stat(&b, "registrations") >= 2;
    assert!(wait_until(LONG, settled).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let quiet = async |when: &str| {
        let count = || (stat(&a, "registrations"), stat(&b, "registrations"));
        let before = count();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(count(), before, "registered again {when}");
    };
    quiet("without a plan").await;

    // One day, granted a day ago less eight seconds.
    let until = hlc::wall_ms() + 8_000;
    let id = api::DeviceId::from_bytes(*a.id().as_bytes());
    srv.db()
        .grant_plan(id, 1, None, until - 86_400_000)
        .await
        .unwrap();
    let knows = |p: &Peer| p.plan().map(|p| p.expires_at_ms) == Some(until);
    let ok = wait_until(Duration::from_secs(3), || knows(&a) && knows(&b)).await;
    assert!(ok, "{:?} {:?}", a.plan(), b.plan());
    tokio::time::sleep(Duration::from_secs(1)).await;
    quiet("with an unchanged plan").await;
    assert!(wait_until(LONG, || a.plan().is_none() && b.plan().is_none()).await);
    // Now the devices remember an ended plan and the server says 0.
    quiet("after the plan ended").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plan_revoked_while_the_device_was_off_is_gone_for_good() {
    let relay = relay().await;
    let mut srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    a.redeem_code(&srv.code().await).await.unwrap();
    let id = api::DeviceId::from_bytes(*a.id().as_bytes());
    let a = a.stop().await;
    assert!(srv.db().revoke_plan(id).await.unwrap());

    let a = a.start().await;
    assert!(a.server_status().registered, "registered during start");
    assert_eq!(a.plan(), None);
    srv.stop().await;
    let a = a.stop().await.start().await;
    assert_eq!(a.plan(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plan_of_one_server_does_not_count_for_another() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    let plan = a.redeem_code(&srv.code().await).await.unwrap();

    // Nobody answers there, so nothing replaces the saved plan.
    let mut settings = a.settings();
    settings.server_url = Some("http://127.0.0.1:9".into());
    a.set_settings(settings).await.unwrap();
    assert_eq!(a.plan(), None);
    let a = a.stop().await.start().await;
    assert_eq!(a.plan(), None);

    let mut settings = a.settings();
    settings.server_url = None;
    a.set_settings(settings).await.unwrap();
    let ok = wait_until(LONG, || a.plan() == Some(plan)).await;
    assert!(ok, "{:?}", a.plan());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_cap_of_the_official_relay_follows_the_plan() {
    let relay = relay().await;
    let srv = Srv::start(|c| c.plan.relay_file_cap_bytes = 400 * KB as u64).await;
    let capped = Opts {
        plan_refresh: Some(Duration::from_millis(500)),
        relay_file_cap: Some(100 * KB as u64),
        ..opts(&relay, &srv).relay_only().slow_unlimited()
    };
    let a = Peer::start("alpha", capped.clone()).await;
    let b = Peer::start("beta", capped).await;
    pair(&a, &b).await;
    let send = |name: &str, size: usize| {
        let path = a.outside().join(name);
        make_file(&path, size, size as u64);
        path
    };
    let over_built_in = a
        .send_files(vec![send("a.bin", 200 * KB)], SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(over_built_in, FileState::WaitingDirect).await;

    // With the plan on both devices the waiting file goes by itself.
    a.redeem_code(&srv.code().await).await.unwrap();
    b.wait_file(over_built_in, FileState::Done).await;
    let over_plan = a
        .send_files(vec![send("b.bin", 500 * KB)], SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(over_plan, FileState::WaitingDirect).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plan_with_a_smaller_file_cap_does_not_lower_the_built_in_one() {
    let relay = relay().await;
    let srv = Srv::start(|c| c.plan.relay_file_cap_bytes = 10 * KB as u64).await;
    let capped = Opts {
        plan_refresh: Some(Duration::from_millis(500)),
        relay_file_cap: Some(100 * KB as u64),
        ..opts(&relay, &srv).relay_only().slow_unlimited()
    };
    let a = Peer::start("alpha", capped.clone()).await;
    let b = Peer::start("beta", capped).await;
    pair(&a, &b).await;
    let plan = a.redeem_code(&srv.code().await).await.unwrap();
    assert!(wait_until(LONG, || b.plan() == Some(plan)).await);
    let path = a.outside().join("a.bin");
    make_file(&path, 50 * KB, 1);
    let id = a.send_files(vec![path], SendTo::All).await.unwrap()[0];
    b.wait_file(id, FileState::Done).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failing_server_is_asked_about_the_plan_with_growing_pauses() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let relay = relay().await;
    let mut srv = Srv::start(|_| {}).await;
    let refreshing = Opts {
        plan_refresh: Some(Duration::from_secs(1)),
        ..opts(&relay, &srv)
    };
    let a = Peer::start("alpha", refreshing).await;
    let plan = a.redeem_code(&srv.code().await).await.unwrap();
    srv.stop().await;

    // In its place: a server that answers every request with an error.
    let mut listener = tokio::net::TcpListener::bind(srv.addr).await;
    for _ in 0..50 {
        if listener.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        listener = tokio::net::TcpListener::bind(srv.addr).await;
    }
    let listener = listener.expect("the port is free again");
    let asked = Arc::new(Mutex::new(0u32));
    let count = asked.clone();
    let broken = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = [0u8; 4096];
            let n = stream.read(&mut head).await.unwrap_or(0);
            if head[..n].starts_with(b"PUT /v1/device ") {
                *count.lock().unwrap() += 1;
            }
            let answer = b"HTTP/1.1 500 Oops\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            let _ = stream.write_all(answer).await;
        }
    });
    tokio::time::sleep(Duration::from_secs(6)).await;
    broken.abort();
    // Pauses of 0.2, 0.4, 0.8 and then 1 s (the test's backoff).
    let asked = *asked.lock().unwrap();
    assert!((3..=10).contains(&asked), "{asked} registrations in 6 s");
    assert_eq!(a.plan(), Some(plan), "kept meanwhile");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn too_many_wrong_codes_do_not_hold_up_other_requests() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let a = Peer::start("alpha", opts(&relay, &srv)).await;
    for _ in 0..6 {
        a.redeem_code("ABCDE-FGHJK-MNPQR").await.unwrap_err();
    }
    let regs = stat(&a, "registrations");
    a.set_push_token(Some(ferrybeam_core::PushRegistration::fcm("token")))
        .await
        .unwrap();
    let ok = wait_until(Duration::from_secs(5), || stat(&a, "registrations") > regs).await;
    assert!(ok, "the new push token did not reach the server");
}

/// Passes connections on to the test server and keeps what the device sent
/// over them. A connection the server does not take is not recorded.
struct Tap {
    url: String,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Tap {
    async fn start(srv: &Srv) -> Tap {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let sent: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let (server, log) = (srv.addr, sent.clone());
        tokio::spawn(async move {
            while let Ok((device, _)) = listener.accept().await {
                let log = log.clone();
                tokio::spawn(async move {
                    let Ok(upstream) = tokio::net::TcpStream::connect(server).await else {
                        return;
                    };
                    let (mut from_device, mut to_device) = device.into_split();
                    let (mut from_server, mut to_server) = upstream.into_split();
                    let slot = {
                        let mut log = log.lock().unwrap();
                        log.push(Vec::new());
                        log.len() - 1
                    };
                    let up = async {
                        let mut buf = [0u8; 8192];
                        while let Ok(n @ 1..) = from_device.read(&mut buf).await {
                            log.lock().unwrap()[slot].extend_from_slice(&buf[..n]);
                            if to_server.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    };
                    tokio::select! {
                        _ = up => {}
                        _ = tokio::io::copy(&mut from_server, &mut to_device) => {}
                    }
                });
            }
        });
        Tap { url, sent }
    }

    /// How often `text` was sent.
    fn count(&self, text: &str) -> usize {
        let sent = self.sent.lock().unwrap();
        sent.iter()
            .map(|bytes| String::from_utf8_lossy(bytes).matches(text).count())
            .sum()
    }

    fn opts(&self, relay: &Relay, srv: &Srv) -> Opts {
        Opts {
            server: Some(self.url.clone()),
            ..opts(relay, srv)
        }
    }
}

const LEFT: &str = r#""left":true"#;

/// When the plan of `device` ends, as the server has it.
async fn plan_at(srv: &Srv, device: DeviceId) -> Option<u64> {
    let id = api::DeviceId::from_bytes(*device.as_bytes());
    srv.db().plan_expiry(id, hlc::wall_ms()).await.unwrap()
}

async fn wait_plan_at(srv: &Srv, device: DeviceId, expected: Option<u64>) {
    for _ in 0..400 {
        if plan_at(srv, device).await == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the server has {:?}", plan_at(srv, device).await);
}

/// Changes the push token, so that the device registers again.
async fn register_again(node: &Node, token: &str) {
    let regs = stat(node, "registrations");
    node.set_push_token(Some(ferrybeam_core::PushRegistration::fcm(token)))
        .await
        .unwrap();
    registered_after(node, regs).await;
}

/// Two paired devices that a plan covers, `a` having redeemed the code.
async fn covered_pair(srv: &Srv, a: Opts, b: Opts) -> (Peer, Peer, u64) {
    let a = Peer::start("alpha", a).await;
    let b = Peer::start("beta", b).await;
    pair(&a, &b).await;
    let until = a.redeem_code(&srv.code().await).await.unwrap();
    wait_plan_at(srv, b.id(), Some(until.expires_at_ms)).await;
    (a, b, until.expires_at_ms)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_device_reports_it_and_takes_it_out_of_the_plan() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let tap = Tap::start(&srv).await;
    let (a, b, until) = covered_pair(&srv, tap.opts(&relay, &srv), opts(&relay, &srv)).await;
    let b_id = b.id();
    let _off = b.stop().await;
    a.remove_member(b_id).await.unwrap();
    wait_plan_at(&srv, b_id, None).await;
    assert_eq!(plan_at(&srv, a.id()).await, Some(until));
    let report = format!(r#""removed":["{b_id}"]"#);
    assert!(tap.count(&report) >= 1, "{report}");
    assert_eq!(tap.count(LEFT), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_is_told_once_and_a_plan_of_ones_own_stays() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let tap = Tap::start(&srv).await;
    let (a, b, until) = covered_pair(&srv, opts(&relay, &srv), tap.opts(&relay, &srv)).await;
    // Alpha is off, so only beta itself can tell the server.
    let a_id = a.id();
    let a = a.stop().await;
    wait_offline(&b, a_id).await;
    b.leave_circle().await.unwrap();
    wait_plan_at(&srv, b.id(), None).await;
    assert_eq!(plan_at(&srv, a_id).await, Some(until));
    let ok = wait_until(LONG, || b.plan().is_none()).await;
    assert!(ok, "beta learns that it has no plan");

    let own = b.redeem_code(&srv.code().await).await.unwrap();
    for token in ["one", "two"] {
        register_again(&b, token).await;
    }
    assert_eq!(b.plan(), Some(own));
    assert_eq!(plan_at(&srv, b.id()).await, Some(own.expires_at_ms));
    assert_eq!(tap.count(LEFT), 1);
    let a = a.start().await;
    assert_eq!(a.plan().map(|p| p.expires_at_ms), Some(until));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_that_learns_it_was_removed_gives_up_its_place_once() {
    let relay = relay().await;
    let srv = Srv::start(|_| {}).await;
    let tap = Tap::start(&srv).await;
    let (a, b, until) = covered_pair(&srv, opts(&relay, &srv), tap.opts(&relay, &srv)).await;
    a.remove_member(b.id()).await.unwrap();
    let ok = wait_until(LONG, || tap.count(LEFT) == 1).await;
    assert!(ok, "beta tells the server");
    let ok = wait_until(LONG, || b.plan().is_none()).await;
    assert!(ok, "{:?}", b.plan());
    register_again(&b, "one").await;
    assert_eq!(tap.count(LEFT), 1);
    assert_eq!(plan_at(&srv, b.id()).await, None);
    assert_eq!(plan_at(&srv, a.id()).await, Some(until));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_while_the_server_is_down_is_told_after_a_restart() {
    let relay = relay().await;
    let mut srv = Srv::start(|_| {}).await;
    let tap = Tap::start(&srv).await;
    let (a, b, until) = covered_pair(&srv, opts(&relay, &srv), tap.opts(&relay, &srv)).await;
    let (a_id, b_id) = (a.id(), b.id());
    let _off = a.stop().await;
    srv.stop().await;
    b.leave_circle().await.unwrap();
    let b = b.stop().await.start().await;
    assert_eq!(tap.count(LEFT), 0);
    srv.restart().await;
    wait_plan_at(&srv, b_id, None).await;
    assert_eq!(plan_at(&srv, a_id).await, Some(until));
    register_again(&b, "one").await;
    assert_eq!(tap.count(LEFT), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn code_redeemed_before_the_server_heard_of_the_leaving_is_for_the_leaver() {
    let relay = relay().await;
    let mut srv = Srv::start(|_| {}).await;
    // A long pause after a failed registration, as real ones have.
    let patient = Opts {
        server_retry: Some(Duration::from_secs(60)),
        ..opts(&relay, &srv)
    };
    let (a, b, until) = covered_pair(&srv, opts(&relay, &srv), patient).await;
    let a_id = a.id();
    let _off = a.stop().await;
    let code = srv.code().await;
    srv.stop().await;
    b.leave_circle().await.unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    srv.restart().await;
    let own = b.redeem_code(&code).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        (plan_at(&srv, a_id).await, plan_at(&srv, b.id()).await),
        (Some(until), Some(own.expires_at_ms)),
        "alpha keeps its plan as it was, beta has the one it redeemed"
    );
}
