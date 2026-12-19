//! Pairing without a direction for the user to choose: one device shows a
//! code, the other one uses it, and the two work out which of them moves
//! into the other's circle. Also: when a user is asked, the two kinds of
//! tickets and their lifetimes, and what the reversed exchange refuses.

mod common;

use std::time::Duration;

use common::*;
use ferrybeam_core::{
    proto, ticket::PairingTicket, CircleId, DeviceId, Error, Event, EventStream, ALPN_PAIR,
};
use iroh::{
    endpoint::{presets, Connection, RecvStream, SendStream},
    Endpoint, EndpointAddr, RelayMode, TransportAddr,
};
use prost::Message;

fn circle_of(peer: &Peer) -> CircleId {
    peer.circle().unwrap().id
}

/// The `Paired` event still to come (or already waiting) on `events`.
async fn paired_with(events: &mut EventStream) -> (DeviceId, String) {
    wait_event(events, LONG, |ev| match ev {
        Event::Paired { device, name } => Some((*device, name.clone())),
        _ => None,
    })
    .await
    .expect("a `Paired` event")
}

/// `user` uses `ticket`. Nobody answers anything meanwhile, and none of
/// `watched` may have asked its user.
async fn pair_unasked(user: &Peer, ticket: &str, watched: &[&Peer]) -> ferrybeam_core::Result<()> {
    let mut streams: Vec<EventStream> = watched.iter().map(|p| p.events()).collect();
    let result = user.pair(ticket).await;
    for (peer, events) in watched.iter().zip(&mut streams) {
        while let Some(ev) = events.try_recv() {
            assert!(
                !matches!(ev, Event::PairingRequest { .. }),
                "{} asked its user",
                peer.name
            );
        }
        assert!(peer.pending_pairing_requests().is_empty());
    }
    result
}

// ---------------------------------------------------------------- who moves

/// Row 1: both on their own. The device that used the code joins the one
/// that showed it. Both are told whom they were paired with.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn alone_uses_the_code_of_alone() {
    let relay = relay().await;
    let shown = Peer::start("desk", Opts::relay(&relay)).await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let circle = circle_of(&shown);
    let (mut shown_events, mut user_events) = (shown.events(), user.events());

    let ticket = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    pair_unasked(&user, &ticket, &[&shown, &user])
        .await
        .expect("pairing succeeds");
    synced(&[&shown, &user]).await;
    assert_eq!(circle_of(&shown), circle, "the device that showed stays");
    assert_eq!(circle_of(&user), circle, "the device that used it moved");
    assert_eq!(shown.member_count(), 2);
    assert_eq!(user.member_count(), 2);
    assert_eq!(
        paired_with(&mut shown_events).await,
        (user.id(), "phone".to_string())
    );
    assert_eq!(
        paired_with(&mut user_events).await,
        (shown.id(), "desk".to_string())
    );
}

/// Row 2: a device on its own uses the code of a device that has a group.
/// It joins that group.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn alone_uses_the_code_of_a_group() {
    let relay = relay().await;
    let shown = Peer::start("desk", Opts::relay(&relay)).await;
    let other = grouped(&shown).await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let circle = circle_of(&shown);

    let ticket = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    pair_unasked(&user, &ticket, &[&shown, &user, &other])
        .await
        .expect("pairing succeeds");
    synced(&[&shown, &user, &other]).await;
    for peer in [&shown, &user, &other] {
        assert_eq!(circle_of(peer), circle);
        assert_eq!(peer.member_count(), 3);
    }
}

/// Row 3, the reason for all this: a phone that already has its devices
/// together scans the code of a new computer. The computer joins the
/// phone's group; nothing changes for the phone's other devices except
/// the new member.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_group_uses_the_code_of_alone() {
    let relay = relay().await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let other = grouped(&user).await;
    let before = user.say("from before the new computer");
    other.wait_holds(before).await;
    let shown = Peer::start("new-pc", Opts::relay(&relay)).await;
    let circle = circle_of(&user);
    let lonely_circle = circle_of(&shown);
    let (mut shown_events, mut user_events) = (shown.events(), user.events());

    let ticket = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    pair_unasked(&user, &ticket, &[&shown, &user, &other])
        .await
        .expect("pairing succeeds");
    synced(&[&shown, &user, &other]).await;
    assert_ne!(circle, lonely_circle);
    for peer in [&shown, &user, &other] {
        assert_eq!(circle_of(peer), circle, "{} is in the group", peer.name);
        assert_eq!(peer.member_count(), 3);
    }
    assert_eq!(
        paired_with(&mut shown_events).await,
        (user.id(), "phone".to_string())
    );
    assert_eq!(
        paired_with(&mut user_events).await,
        (shown.id(), "new-pc".to_string())
    );
    // The new member sees what is sent from now on, not what was before.
    let after = other.say("welcome");
    shown.wait_holds(after).await;
    assert_eq!(shown.texts(), vec!["welcome"]);
    // The ticket was used up.
    let again = Peer::start("tablet", Opts::relay(&relay)).await;
    assert!(matches!(
        again.pair(&ticket).await,
        Err(Error::TicketRefused)
    ));
}

/// Row 4: two devices that each have a group. Nothing is merged, nothing
/// changes; the device that used the code is told why. The answer uses the
/// ticket up (its holder cannot keep asking until the answer changes), and
/// the device that showed it is told to show a new code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_group_uses_the_code_of_another_group() {
    let relay = relay().await;
    let shown = Peer::start("desk", Opts::relay(&relay)).await;
    let _shown_other = grouped(&shown).await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let user_other = grouped(&user).await;
    let (shown_circle, user_circle) = (circle_of(&shown), circle_of(&user));

    let ticket = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut shown_events = shown.events();
    let refused = pair_unasked(&user, &ticket, &[&shown, &user]).await;
    assert!(matches!(refused, Err(Error::BothInCircles)), "{refused:?}");
    assert_eq!(refused.unwrap_err().code().as_str(), "both_in_circles");
    assert_eq!(circle_of(&shown), shown_circle);
    assert_eq!(circle_of(&user), user_circle);
    assert_eq!(shown.member_count(), 2);
    assert_eq!(user.member_count(), 2);
    // The page that shows the code is told that this one is spent.
    let spent = wait_event(&mut shown_events, LONG, |ev| match ev {
        Event::TicketSpent { kind } => Some(*kind),
        _ => None,
    })
    .await;
    assert_eq!(spent, Some(TicketKind::Text));

    // "Start over as a new device" on the phone. The code it tried before
    // is gone; with the new one the page shows by then, the phone joins (a
    // text code into a group: the desk is asked).
    user.leave_circle().await.unwrap();
    assert_eq!(user.member_count(), 1, "leaving takes effect at once");
    let again = user.pair(&ticket).await;
    assert!(matches!(again, Err(Error::TicketRefused)), "{again:?}");
    let ticket = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    answering(&shown.node, true, user.pair(&ticket))
        .await
        .expect("a new code works once the phone is on its own");
    synced(&[&shown, &user]).await;
    assert_eq!(circle_of(&user), shown_circle);
    assert_eq!(shown.member_count(), 3);
    assert!(wait_until(LONG, || user_other.member_count() == 1).await);
}

/// Row 5: the two devices are in one group already.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_uses_the_code_of_a_member() {
    let relay = relay().await;
    let shown = Peer::start("desk", Opts::relay(&relay)).await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    pair(&shown, &user).await;
    let circle = circle_of(&shown);

    for kind in [TicketKind::Qr, TicketKind::Text] {
        let ticket = shown.create_pairing_ticket(kind).await.unwrap();
        let refused = pair_unasked(&user, &ticket, &[&shown, &user]).await;
        assert!(matches!(refused, Err(Error::AlreadyPaired)), "{refused:?}");
        assert_eq!(refused.unwrap_err().code().as_str(), "already_paired");
        // That answer used the ticket up.
        let again = user.pair(&ticket).await;
        assert!(matches!(again, Err(Error::TicketRefused)), "{again:?}");
    }
    assert_eq!(circle_of(&shown), circle);
    assert_eq!(circle_of(&user), circle);
    assert_eq!(shown.member_count(), 2);
    synced(&[&shown, &user]).await;
}

/// A device leaves its group while no member of that group is there to
/// hear it: it is on its own at once, and the device with a group that
/// scans its code takes it in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_group_uses_the_code_of_a_device_that_just_left_its_group() {
    let relay = relay().await;
    let shown = Peer::start("desk", Opts::relay(&relay)).await;
    let old = grouped(&shown).await;
    // Nobody is there to hear that the desk leaves.
    let _old = old.stop().await;
    shown.leave_circle().await.unwrap();
    assert_eq!(shown.member_count(), 1, "on its own at once");
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let _user_other = grouped(&user).await;
    let circle = circle_of(&user);

    let ticket = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    pair_unasked(&user, &ticket, &[&shown, &user])
        .await
        .expect("pairing succeeds");
    synced(&[&shown, &user]).await;
    assert_eq!(circle_of(&shown), circle);
    assert_eq!(shown.member_count(), 3);
}

/// Two devices use each other's codes at the same moment. Whatever comes
/// of it, they never end up each in the circle the other one left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn using_each_others_codes_at_once_does_no_harm() {
    let relay = relay().await;
    for round in 0..3 {
        let a = Peer::start("alpha", Opts::relay(&relay)).await;
        let b = Peer::start("beta", Opts::relay(&relay)).await;
        let ticket_a = a.create_pairing_ticket(TicketKind::Qr).await.unwrap();
        let ticket_b = b.create_pairing_ticket(TicketKind::Qr).await.unwrap();
        let (ra, rb) = tokio::join!(a.pair(&ticket_b), b.pair(&ticket_a));
        for r in [&ra, &rb] {
            assert!(
                matches!(
                    r,
                    Ok(()) | Err(Error::PairingBusy) | Err(Error::AlreadyPaired)
                ),
                "round {round}: {r:?}"
            );
        }
        if ra.is_err() && rb.is_err() {
            // Both gave way: nothing changed, and trying again works (the
            // tickets were not used up).
            assert_eq!(a.member_count(), 1);
            assert_eq!(b.member_count(), 1);
            a.pair(&ticket_b).await.expect("the second try succeeds");
        }
        synced(&[&a, &b]).await;
        assert_eq!(circle_of(&a), circle_of(&b), "round {round}");
        assert_eq!(a.member_count(), 2);
        assert_eq!(b.member_count(), 2);
        a.shutdown().await;
        b.shutdown().await;
    }
}

// ---------------------------------------------------------------- when the user is asked

/// QR code: never. Text code: only when it lets a new device into a group
/// that exists already, on the device that showed it. The device that
/// used a code is never asked, and neither is anybody in the reversed
/// exchange. (Every cell of the table; the QR cells of "alone" and "group"
/// are also the first two tests above.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_text_code_into_a_group_is_confirmed() {
    let relay = relay().await;
    let start = |name: &'static str| Peer::start(name, Opts::relay(&relay));

    // Text code, shown by a device on its own: not asked.
    let shown = start("desk").await;
    let user = start("phone").await;
    let ticket = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    pair_unasked(&user, &ticket, &[&shown, &user])
        .await
        .expect("text code, alone");
    synced(&[&shown, &user]).await;

    // Text code, shown by a device that has a group now: asked, there and
    // only there, and nothing is shared before the answer.
    let third = start("tablet").await;
    let ticket = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut shown_events = shown.events();
    let mut bystander_events = user.events();
    let third_id = third.id();
    let confirm = async {
        let (request_id, device, name) = wait_event(&mut shown_events, LONG, |ev| match ev {
            Event::PairingRequest {
                request_id,
                device,
                name,
                ..
            } => Some((*request_id, *device, name.clone())),
            _ => None,
        })
        .await
        .expect("the device that showed the text code is asked");
        assert_eq!((device, name.as_str()), (third_id, "tablet"));
        assert_eq!(shown.pending_pairing_requests().len(), 1);
        // Not a member until confirmed.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(shown.member_count(), 2);
        assert_eq!(third.member_count(), 1);
        shown.respond_pairing(request_id, true).unwrap();
    };
    let (result, ()) = tokio::join!(third.pair(&ticket), confirm);
    result.expect("text code, group, accepted");
    synced(&[&shown, &user, &third]).await;
    assert!(user.pending_pairing_requests().is_empty());
    while let Some(ev) = bystander_events.try_recv() {
        assert!(!matches!(ev, Event::PairingRequest { .. }));
    }

    // QR code, shown by a device that has a group: not asked.
    let fourth = start("laptop").await;
    let ticket = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    pair_unasked(&fourth, &ticket, &[&shown, &fourth, &user])
        .await
        .expect("QR code, group");
    synced(&[&shown, &fourth]).await;
    assert_eq!(shown.member_count(), 4);

    // Reversed (a device with a group uses the code of one on its own),
    // with either kind of code: not asked, on either side.
    for (name, kind) in [("tv", TicketKind::Qr), ("watch", TicketKind::Text)] {
        let lonely = start(name).await;
        let ticket = lonely.create_pairing_ticket(kind).await.unwrap();
        pair_unasked(&user, &ticket, &[&lonely, &user, &shown])
            .await
            .unwrap_or_else(|e| panic!("reversed, {kind:?}: {e}"));
        synced(&[&lonely, &user]).await;
        assert_eq!(circle_of(&lonely), circle_of(&shown));
    }
    assert!(wait_until(LONG, || shown.member_count() == 6).await);
}

// ---------------------------------------------------------------- tickets

/// A QR code lives for a minute (six seconds here) and is replaced half
/// way: the one before works until its own time is up and not after. The
/// text code is another ticket with its own, longer life.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_kind_of_ticket_has_its_own_lifetime() {
    let relay = relay().await;
    let opts = Opts {
        qr_ticket_ttl: Some(Duration::from_secs(6)),
        ..Opts::relay(&relay)
    };
    let shown = Peer::start("desk", opts).await;
    let first_user = Peer::start("phone", Opts::relay(&relay)).await;
    let second_user = Peer::start("tablet", Opts::relay(&relay)).await;

    let text = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let qr1 = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    let life = |t: &str| {
        let t = PairingTicket::decode(t).unwrap();
        t.expires_at_ms as i64 - ferrybeam_core::hlc::wall_ms() as i64
    };
    assert!((5_000..=6_000).contains(&life(&qr1)), "{}", life(&qr1));
    assert!(
        (590_000..=600_000).contains(&life(&text)),
        "{}",
        life(&text)
    );
    assert_ne!(
        PairingTicket::decode(&qr1).unwrap().secret,
        PairingTicket::decode(&text).unwrap().secret
    );

    // Half way the page shows a new code; the one it replaced still works.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let qr2 = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    first_user
        .pair(&qr1)
        .await
        .expect("a QR code that was just replaced still works");
    synced(&[&shown, &first_user]).await;

    // Past its time a QR code is refused as expired...
    tokio::time::sleep(Duration::from_millis(6200)).await;
    let late = second_user.pair(&qr2).await;
    assert!(matches!(late, Err(Error::TicketExpired)), "{late:?}");
    assert_eq!(second_user.member_count(), 1);
    // ...while the text code made before both is as good as new.
    answering(&shown.node, true, second_user.pair(&text))
        .await
        .expect("the text code outlives the QR codes");
    synced(&[&shown, &second_user]).await;
    assert_eq!(shown.member_count(), 3);
}

/// The other way round: a text code that has run out does not take the QR
/// code with it. And however many QR codes come and go, the text code made
/// before them keeps its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_two_kinds_do_not_get_in_each_others_way() {
    let relay = relay().await;
    let opts = Opts {
        ticket_ttl: Some(Duration::ZERO),
        ..Opts::relay(&relay)
    };
    let short = Peer::start("desk", opts).await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let text = short.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let qr = short.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    let expired = user.pair(&text).await;
    assert!(matches!(expired, Err(Error::TicketExpired)), "{expired:?}");
    user.pair(&qr).await.expect("the QR code is not affected");
    synced(&[&short, &user]).await;

    let shown = Peer::start("laptop", Opts::relay(&relay)).await;
    let text = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut codes = Vec::new();
    for _ in 0..12 {
        codes.push(shown.create_pairing_ticket(TicketKind::Qr).await.unwrap());
    }
    // Eight QR codes are kept: the oldest ones made room.
    let tablet = Peer::start("tablet", Opts::relay(&relay)).await;
    let dropped = tablet.pair(&codes[0]).await;
    assert!(matches!(dropped, Err(Error::TicketRefused)), "{dropped:?}");
    tablet
        .pair(&text)
        .await
        .expect("the text code was not pushed out by the QR codes");
    synced(&[&shown, &tablet]).await;
}

/// When the page that shows the codes is closed, the codes it showed stop
/// working; a pairing that is already waiting for its answer goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_the_page_voids_the_unused_tickets() {
    let relay = relay().await;
    let shown = Peer::start("desk", Opts::relay(&relay)).await;
    let _other = grouped(&shown).await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let waiting = Peer::start("tablet", Opts::relay(&relay)).await;

    let used = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let qr = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    let text = shown.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut shown_events = shown.events();
    let close_then_accept = async {
        let request_id = wait_event(&mut shown_events, LONG, |ev| match ev {
            Event::PairingRequest { request_id, .. } => Some(*request_id),
            _ => None,
        })
        .await
        .expect("a request");
        // The page is closed while the request waits.
        shown.void_pairing_tickets();
        for ticket in [&qr, &text] {
            let refused = user.pair(ticket).await;
            assert!(matches!(refused, Err(Error::TicketRefused)), "{refused:?}");
        }
        assert_eq!(user.member_count(), 1);
        shown.respond_pairing(request_id, true).unwrap();
    };
    let (result, ()) = tokio::join!(waiting.pair(&used), close_then_accept);
    result.expect("the pairing that was under way goes on");
    synced(&[&shown, &waiting]).await;
    assert_eq!(shown.member_count(), 3);

    // A new page, new codes: those work.
    let fresh = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    user.pair(&fresh).await.expect("a new code works");
    synced(&[&shown, &user]).await;
}

// ---------------------------------------------------------------- the reversed exchange, by hand

async fn raw_endpoint(relay: &Relay, secret: iroh::SecretKey, alpns: Vec<Vec<u8>>) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .alpns(alpns)
        .relay_mode(RelayMode::Custom(relay.map.clone()))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .expect("raw endpoint binds")
}

async fn send_frame<M: Message>(send: &mut SendStream, msg: &M) {
    let body = msg.encode_to_vec();
    send.write_all(&(body.len() as u32).to_be_bytes())
        .await
        .unwrap();
    send.write_all(&body).await.unwrap();
}

async fn read_frame<M: Message + Default>(recv: &mut RecvStream) -> Option<M> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.ok()?;
    let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
    recv.read_exact(&mut body).await.ok()?;
    M::decode(body.as_slice()).ok()
}

fn status(status: proto::PairStatus) -> proto::PairResponse {
    proto::PairResponse {
        status: status as i32,
        circle_id: Vec::new(),
        members: Vec::new(),
        add_op: None,
        removals: Vec::new(),
    }
}

fn plain_request(secret: &[u8]) -> proto::PairRequest {
    proto::PairRequest {
        secret: secret.to_vec(),
        name: "intruder".into(),
        platform: "cli".into(),
        invite: Vec::new(),
        grouped: false,
    }
}

/// A ticket of a device the test plays by hand.
fn ticket_of(endpoint: &Endpoint, key: &iroh::SecretKey, secret: [u8; 16]) -> String {
    PairingTicket {
        host: DeviceId::from(key.public()),
        relay_url: None,
        direct_addrs: endpoint
            .bound_sockets()
            .into_iter()
            .filter(|a| a.is_ipv4())
            .map(|a| std::net::SocketAddr::from(([127, 0, 0, 1], a.port())))
            .collect(),
        secret,
        expires_at_ms: u64::MAX / 2,
    }
    .encode()
}

/// Connects `from` to the pairing protocol of `to`.
async fn dial(from: &Endpoint, to: &Peer) -> Connection {
    let info = to.device().unwrap();
    let addrs = info
        .direct_addrs
        .iter()
        .filter_map(|a| a.parse::<std::net::SocketAddr>().ok())
        .map(TransportAddr::Ip);
    from.connect(
        EndpointAddr::from_parts(info.id.to_public().unwrap(), addrs),
        ALPN_PAIR,
    )
    .await
    .expect("connects")
}

/// Presents `secret` to `to` as a plain request to join; returns the
/// status of the answer.
async fn present(from: &Endpoint, to: &Peer, secret: &[u8]) -> i32 {
    let conn = dial(from, to).await;
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    send_frame(&mut send, &plain_request(secret)).await;
    let reply: proto::PairResponse = read_frame(&mut recv).await.expect("a reply");
    conn.close(0u32.into(), b"");
    reply.status
}

/// What the device with a group sends to the device whose code it used:
/// an invitation that is good for that device, on that connection, once.
/// Anybody else who presents it is refused, and so is the same device on
/// another connection. And a device with a group never moves, whatever
/// the other one answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_invitation_is_for_one_device_on_one_connection() {
    let relay = relay().await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let _other = grouped(&user).await;
    let circle = circle_of(&user);

    // The device that "showed the code" is played by hand.
    let key = iroh::SecretKey::generate();
    let shown = raw_endpoint(&relay, key.clone(), vec![ALPN_PAIR.to_vec()]).await;
    let stranger = raw_endpoint(&relay, iroh::SecretKey::generate(), Vec::new()).await;
    let refused = proto::PairStatus::Refused as i32;

    let played = async {
        let conn = shown.accept().await.unwrap().await.unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let request: proto::PairRequest = read_frame(&mut recv).await.expect("request");
        assert_eq!(request.secret, [9u8; 16]);
        assert_eq!(request.name, "phone");
        assert!(request.grouped, "a device with a group says so");
        assert_eq!(request.invite.len(), 16);
        // Another device got hold of the invitation: refused.
        assert_eq!(present(&stranger, &user, &request.invite).await, refused);
        // The right device, but not on the connection it was given on.
        assert_eq!(present(&shown, &user, &request.invite).await, refused);
        // On the right connection: a wrong secret is refused...
        send_frame(&mut send, &status(proto::PairStatus::Reversed)).await;
        let (mut send2, mut recv2) = conn.open_bi().await.unwrap();
        send_frame(&mut send2, &plain_request(&[7u8; 16])).await;
        let reply: proto::PairResponse = read_frame(&mut recv2).await.expect("a reply");
        assert_eq!(reply.status, refused);
        conn.close(0u32.into(), b"");
    };
    let ticket = ticket_of(&shown, &key, [9; 16]);
    let (result, ()) = tokio::join!(user.pair(&ticket), played);
    assert!(matches!(result, Err(Error::Protocol(_))), "{result:?}");
    assert_eq!(circle_of(&user), circle);
    assert_eq!(user.member_count(), 2);

    // ...and "I accept you into my circle" is not an answer a device with
    // a group takes: it does not leave its group.
    let played = async {
        let conn = shown.accept().await.unwrap().await.unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let _request: proto::PairRequest = read_frame(&mut recv).await.expect("request");
        send_frame(&mut send, &status(proto::PairStatus::Accepted)).await;
        conn.closed().await;
    };
    let ticket = ticket_of(&shown, &key, [9; 16]);
    let (result, ()) = tokio::join!(user.pair(&ticket), played);
    assert!(matches!(result, Err(Error::Protocol(_))), "{result:?}");
    assert_eq!(circle_of(&user), circle);
    assert_eq!(user.member_count(), 2);
    assert!(user.pending_pairing_requests().is_empty());
    shown.close().await;
    stranger.close().await;
}

/// The reversed exchange starts like any other: with the secret of the
/// ticket that was shown. A wrong one, or one that was used before, gets
/// nowhere, and neither device changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_reversed_exchange_needs_the_secret_of_the_ticket() {
    let relay = relay().await;
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let _other = grouped(&user).await;
    let shown = Peer::start("new-pc", Opts::relay(&relay)).await;
    let (user_circle, shown_circle) = (circle_of(&user), circle_of(&shown));

    // A wrong secret.
    let ticket = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    let mut forged = PairingTicket::decode(&ticket).unwrap();
    for byte in &mut forged.secret[4..] {
        *byte ^= 0x5A;
    }
    let refused = user.pair(&forged.encode()).await;
    assert!(matches!(refused, Err(Error::TicketRefused)), "{refused:?}");
    assert_eq!(circle_of(&user), user_circle);
    assert_eq!(circle_of(&shown), shown_circle);
    assert_eq!(shown.member_count(), 1);
    assert_eq!(user.member_count(), 2);

    // The real one works once...
    user.pair(&ticket).await.expect("the real ticket works");
    synced(&[&user, &shown]).await;
    assert_eq!(circle_of(&shown), user_circle);
    // ...and only once: another device with a group of its own gets the
    // answer for a used ticket, not the one for two groups.
    let late = Peer::start("tablet", Opts::relay(&relay)).await;
    let _late_other = grouped(&late).await;
    let reused = late.pair(&ticket).await;
    assert!(matches!(reused, Err(Error::TicketRefused)), "{reused:?}");
    assert_eq!(late.member_count(), 2);
    assert_eq!(shown.member_count(), 3);
}

/// A device that answered "I join you" opens its stream and asks. A peer
/// that then says nothing does not keep it: after a few seconds it gives
/// up, nothing has changed on it, and it can be paired with at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_silent_peer_does_not_hold_the_device_that_reversed() {
    let relay = relay().await;
    let shown = Peer::start("new-pc", Opts::relay(&relay)).await;
    let circle = circle_of(&shown);
    let ticket =
        PairingTicket::decode(&shown.create_pairing_ticket(TicketKind::Qr).await.unwrap()).unwrap();

    let silent = raw_endpoint(&relay, iroh::SecretKey::generate(), Vec::new()).await;
    let conn = dial(&silent, &shown).await;
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let request = proto::PairRequest {
        secret: ticket.secret.to_vec(),
        name: "silent".into(),
        platform: "cli".into(),
        invite: vec![5; 16],
        grouped: true,
    };
    send_frame(&mut send, &request).await;
    let reply: proto::PairResponse = read_frame(&mut recv).await.expect("a reply");
    assert_eq!(reply.status, proto::PairStatus::Reversed as i32);
    // It asks to join, with the invitation...
    let (_send2, mut recv2) = conn.accept_bi().await.unwrap();
    let asked: proto::PairRequest = read_frame(&mut recv2).await.expect("its request");
    assert_eq!(asked.secret, vec![5; 16]);
    assert!(!asked.grouped && asked.invite.is_empty());
    assert_eq!(asked.name, "new-pc");
    // ...and gets no answer. It closes the connection by itself.
    let started = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(25), conn.closed())
        .await
        .expect("the device gives up");
    assert!(
        started.elapsed() >= Duration::from_secs(5),
        "gave up too early"
    );
    assert_eq!(circle_of(&shown), circle);
    assert_eq!(shown.member_count(), 1);
    silent.close().await;

    // Its turn and its slot are free again.
    let user = Peer::start("phone", Opts::relay(&relay)).await;
    let ticket = shown.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    user.pair(&ticket).await.expect("pairs at once");
    synced(&[&shown, &user]).await;
}

// ---------------------------------------------------------------- a removed device that does not know it

/// A device that was removed and does not know it yet (it learns that when
/// it connects to a member; over Bluetooth it may not have) uses a code of
/// the device that removed it: it is shown the removal that took it out,
/// signed and about itself, instead of "both devices belong to other
/// devices" or a pairing that leaves the two disagreeing. (The device then
/// takes the removal in and pairs again at once; `tests/ble.rs`.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_that_uses_a_code_is_shown_its_removal() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let circle = circle_of(&a);
    let stopped = b.stop().await;
    let b_key = key_of(&stopped.dir());
    let b_id = DeviceId::from(b_key.public());
    a.remove_member(b_id).await.unwrap();
    let ticket = a.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    let secret = PairingTicket::decode(&ticket).unwrap().secret;

    // Beta, which still believes it is in the circle, played by hand.
    let beta = raw_endpoint(&relay, b_key, vec![]).await;
    let conn = dial(&beta, &a).await;
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let request = proto::PairRequest {
        secret: secret.to_vec(),
        name: "beta".into(),
        platform: "cli".into(),
        invite: rand::random::<[u8; 16]>().to_vec(),
        grouped: true,
    };
    send_frame(&mut send, &request).await;
    let reply: proto::PairResponse = read_frame(&mut recv).await.expect("a reply");
    conn.close(0u32.into(), b"");
    assert_eq!(reply.status, proto::PairStatus::Removed as i32);
    let removal = ferrybeam_core::op::Op::verify(&reply.removals[0]).expect("signed");
    let m = removal.as_member_op(&circle).expect("of this circle");
    assert!(m.removal && m.device == b_id && removal.author == a.id());
    // Nothing else changed.
    assert_eq!(a.member_count(), 1);
}
