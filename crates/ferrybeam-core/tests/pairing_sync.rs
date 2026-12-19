//! Integration tests: pairing, text sync, membership.

mod common;

use std::time::Duration;

use common::*;
use ferrybeam_core::{ConnState, Error, ErrorCode, Event, ItemContent, Node, RelayPolicy};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_and_text_sync_both_ways() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    assert_eq!(a.member_count(), 1);
    let solo_circle = b.circle().unwrap().id;

    let mut a_events = a.events();
    let ticket = a.create_pairing_ticket().await.unwrap();
    assert!(ticket.starts_with("ferrybeam:pair:"));
    // The host is asked before anything is shared.
    let b_id = b.id();
    let joined = async { b.join(&ticket).await };
    let confirm = async {
        let (request_id, device, name) = wait_event(&mut a_events, LONG, |ev| match ev {
            Event::PairingRequest {
                request_id,
                device,
                name,
                ..
            } => Some((*request_id, *device, name.clone())),
            _ => None,
        })
        .await
        .expect("host sees the join request");
        assert_eq!(device, b_id);
        assert_eq!(name, "beta");
        assert_eq!(a.pending_pairing_requests().len(), 1);
        // Not a member until confirmed.
        assert_eq!(a.member_count(), 1);
        a.respond_pairing(request_id, true).unwrap();
    };
    let (result, ()) = tokio::join!(joined, confirm);
    result.expect("join succeeds");

    synced(&[&a, &b]).await;
    let circle_a = a.circle().unwrap();
    let circle_b = b.circle().unwrap();
    assert_eq!(circle_a.id, circle_b.id);
    assert_ne!(
        circle_b.id, solo_circle,
        "the joiner adopted the host's circle"
    );
    assert_eq!(circle_a.members.len(), 2);
    assert!(circle_a.members[0].is_self && circle_a.members[0].name == "alpha");
    assert_eq!(circle_a.members[1].name, "beta");
    assert_eq!(circle_b.members[1].name, "alpha");
    // Same machine: the path is direct.
    let ok = wait_until(LONG, || {
        a.peer_state(&b) == ConnState::Direct && b.peer_state(&a) == ConnState::Direct
    })
    .await;
    assert!(ok, "expected a direct path, got {:?}", a.peer_state(&b));

    // Text in both directions, delivered live.
    let mut b_events = b.events();
    let id1 = a.say("hello from alpha");
    let seen = wait_event(&mut b_events, LONG, |ev| match ev {
        Event::TimelineChanged { item: Some(id) } if *id == id1 => Some(()),
        _ => None,
    })
    .await;
    assert!(
        seen.is_some(),
        "beta gets a timeline event for the new text"
    );
    let id2 = b.say("hello from beta");
    // Wait in between: two texts written at the same instant on different
    // devices have no inherent order (only a consistent one).
    a.wait_holds(id2).await;
    let id3 = a.say("second from alpha");
    b.wait_holds(id3).await;
    // Both ends confirm what they received.
    a.wait_delivery(id1, &b, ferrybeam_core::DeliveryState::Delivered)
        .await;
    b.wait_delivery(id2, &a, ferrybeam_core::DeliveryState::Delivered)
        .await;
    let expected = vec!["hello from alpha", "hello from beta", "second from alpha"];
    assert_eq!(a.texts(), expected);
    assert_eq!(b.texts(), expected);
    assert_eq!(
        a.item_ids(),
        b.item_ids(),
        "both timelines have the same order"
    );

    // Authorship and names.
    let item = b.item(id1).unwrap().unwrap();
    assert_eq!(item.author_name, "alpha");
    assert!(!item.is_mine);
    assert!(matches!(item.content, ItemContent::Text { .. }));

    // A rename propagates (ledger), and so does "delete everywhere".
    a.rename("alpha-renamed").unwrap();
    b.delete_everywhere(id1).unwrap();
    let ok = wait_until(LONG, || {
        a.texts().len() == 2 && b.circle().unwrap().members[1].name == "alpha-renamed"
    })
    .await;
    assert!(ok);
    assert!(a.item(id1).unwrap().is_none());
    assert!(matches!(b.delete(id1), Err(Error::NotFound(_))));

    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn declined_expired_reused_and_malformed_tickets() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;

    // Declined by the host's user.
    let ticket = a.create_pairing_ticket().await.unwrap();
    let declined = answering(&a.node, false, b.join(&ticket)).await;
    assert!(
        matches!(declined, Err(Error::PairingRejected)),
        "{declined:?}"
    );
    assert_eq!(a.member_count(), 1);
    assert_eq!(b.member_count(), 1);

    // A ticket works once: the declined one is spent.
    let reused = answering(&a.node, true, b.join(&ticket)).await;
    assert!(matches!(reused, Err(Error::TicketRefused)), "{reused:?}");

    // Garbage and own tickets never touch the network.
    assert!(matches!(b.join("hello").await, Err(Error::InvalidTicket)));
    assert!(matches!(
        b.join("ferrybeam:pair:AAAA").await,
        Err(Error::InvalidTicket)
    ));
    let own = b.create_pairing_ticket().await.unwrap();
    assert!(matches!(b.join(&own).await, Err(Error::InvalidArgument(_))));

    // A forged secret is refused. Guesses aimed at a ticket (they share
    // its first bytes, i.e. come from somebody who saw part of it) void
    // that ticket after five; a device that keeps guessing is refused for
    // a while. (Review finding D.)
    let guesser = Peer::start("epsilon", Opts::relay(&relay)).await;
    let good = a.create_pairing_ticket().await.unwrap();
    let mut aimed = ferrybeam_core::ticket::PairingTicket::decode(&good).unwrap();
    for byte in &mut aimed.secret[4..] {
        *byte ^= 0x5A;
    }
    let aimed = aimed.encode();
    for _ in 0..5 {
        let r = guesser.join(&aimed).await;
        assert!(matches!(r, Err(Error::TicketRefused)), "{r:?}");
    }
    let voided = answering(&a.node, true, b.join(&good)).await;
    assert!(matches!(voided, Err(Error::TicketRefused)), "{voided:?}");
    assert_eq!(a.member_count(), 1);
    // Random guesses (a stranger without the ticket) void nothing.
    let kept = a.create_pairing_ticket().await.unwrap();
    let mut random = ferrybeam_core::ticket::PairingTicket::decode(&kept).unwrap();
    random.secret = [0xEE; 16];
    let random = random.encode();
    for _ in 0..5 {
        let r = guesser.join(&random).await;
        assert!(matches!(r, Err(Error::TicketRefused)), "{r:?}");
    }
    // The guesser is now refused even with a real ticket.
    let real = a.create_pairing_ticket().await.unwrap();
    let blocked = answering(&a.node, true, guesser.join(&real)).await;
    assert!(matches!(blocked, Err(Error::TicketRefused)), "{blocked:?}");
    assert_eq!(a.member_count(), 1);

    // Nobody answers: the request times out on both sides.
    let c = Peer::start(
        "gamma",
        Opts {
            pairing_response_timeout: Some(Duration::from_millis(600)),
            ..Opts::relay(&relay)
        },
    )
    .await;
    let ticket = c.create_pairing_ticket().await.unwrap();
    let ignored = b.join(&ticket).await;
    assert!(matches!(ignored, Err(Error::PairingTimeout)), "{ignored:?}");
    assert!(c.pending_pairing_requests().is_empty());

    // Expired tickets are rejected before dialing.
    let d = Peer::start(
        "delta",
        Opts {
            ticket_ttl: Some(Duration::ZERO),
            ..Opts::relay(&relay)
        },
    )
    .await;
    let expired = d.create_pairing_ticket().await.unwrap();
    assert!(matches!(b.join(&expired).await, Err(Error::TicketExpired)));

    // After all that, a normal pairing still works, with the ticket the
    // random guesses were made against.
    answering(&a.node, true, b.join(&kept)).await.unwrap();
    synced(&[&a, &b]).await;
    assert_eq!(a.member_count(), 2);
    // A device that already shares a circle must leave it first.
    let other = c.create_pairing_ticket().await.unwrap();
    assert!(matches!(b.join(&other).await, Err(Error::AlreadyInCircle)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn messages_for_a_device_that_is_away_arrive_after_its_restart() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    // Alone, a device has nobody to send to.
    assert!(matches!(
        b.send_text("beta, before joining", ferrybeam_core::SendTo::All),
        Err(Error::NoRecipients)
    ));
    pair(&a, &b).await;
    let first = a.say("alpha, right after pairing");
    b.wait_holds(first).await;

    // Beta goes away; alpha writes meanwhile.
    let b_stopped = b.stop().await;
    let ok = wait_until(LONG, || {
        a.circle().unwrap().members[1].state == ConnState::Offline
    })
    .await;
    assert!(ok, "alpha notices that beta is gone");
    let away = [
        a.say("alpha, while beta is away 1"),
        a.say("alpha, while beta is away 2"),
    ];
    assert!(
        !a.wait_delivered(away.to_vec(), Duration::from_millis(300))
            .await
    );
    for id in away {
        let item = a.node.item(id).unwrap().unwrap();
        assert_eq!(
            item.deliveries[0].state,
            ferrybeam_core::DeliveryState::Waiting
        );
    }

    let b = b_stopped.start().await;
    // State survived the restart.
    assert_eq!(b.member_count(), 2);
    assert_eq!(b.circle().unwrap().id, a.circle().unwrap().id);
    let last = b.say("beta, right after restart");
    for id in away {
        b.wait_holds(id).await;
        a.wait_delivery(id, &b, ferrybeam_core::DeliveryState::Delivered)
            .await;
    }
    a.wait_holds(last).await;
    synced(&[&a, &b]).await;
    assert_eq!(a.texts().len(), 4);
    assert_eq!(a.texts(), b.texts());
    assert_eq!(a.item_ids(), b.item_ids());
    assert_eq!(a.debug_version_vector(), b.debug_version_vector());
    assert_eq!(a.debug_op_count(), b.debug_op_count());

    // Only one node per data directory.
    let second = Node::start(config(&b.dir(), "beta", &b.opts)).await;
    assert!(matches!(second, Err(Error::DataDirLocked)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_devices_converge_and_events_reach_all_subscribers() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    // Gamma joins through beta, not through the founder.
    pair(&b, &c).await;
    synced(&[&a, &b, &c]).await;
    for p in [&a, &b, &c] {
        assert_eq!(p.member_count(), 3, "{}", p.name);
    }

    let mut first = c.events();
    let mut second = c.events();
    for i in 0..10 {
        a.say(&format!("a{i}"));
        b.say(&format!("b{i}"));
        c.say(&format!("c{i}"));
    }
    synced(&[&a, &b, &c]).await;
    let ok = wait_until(LONG, || [&a, &b, &c].iter().all(|p| p.texts().len() == 30)).await;
    assert!(ok, "every device has all 30 texts");
    assert_eq!(a.item_ids(), b.item_ids());
    assert_eq!(a.item_ids(), c.item_ids());
    assert_eq!(a.debug_version_vector(), c.debug_version_vector());

    // Two independent subscribers both saw timeline events.
    for events in [&mut first, &mut second] {
        let mut count = 0;
        while let Some(ev) = events.try_recv() {
            if matches!(ev, Event::TimelineChanged { .. }) {
                count += 1;
            }
        }
        assert!(count >= 30, "subscriber saw only {count} timeline events");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removed_member_is_refused_and_starts_over() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let here = c.say("gamma was here");
    a.wait_holds(here).await;
    b.wait_holds(here).await;

    let mut c_events = c.events();
    let c_id = c.id();
    a.remove_member(c_id).await.unwrap();
    assert!(matches!(a.remove_member(c_id).await, Err(Error::NotMember)));

    // Everyone agrees that gamma is out, including beta who only heard of it.
    let ok = wait_until(LONG, || a.member_count() == 2 && b.member_count() == 2).await;
    assert!(ok);
    assert!(a.circle().unwrap().members.iter().all(|m| m.id != c_id));
    // Gamma learns it and continues alone, in a new circle.
    let told = wait_event(&mut c_events, LONG, |ev| match ev {
        Event::Error { code, .. } if *code == ErrorCode::RemovedFromCircle => Some(()),
        _ => None,
    })
    .await;
    assert!(told.is_some(), "gamma is told that it was removed");
    let ok = wait_until(LONG, || c.member_count() == 1).await;
    assert!(ok);
    assert_ne!(c.circle().unwrap().id, a.circle().unwrap().id);
    // It keeps what it has.
    assert_eq!(c.texts(), vec!["gamma was here"]);

    // Nothing flows between gamma and the circle any more: messages to all
    // devices do not name it, and alone it has nobody to send to.
    let after = a.say("after the removal");
    assert!(matches!(
        c.send_text("gamma talking to itself", ferrybeam_core::SendTo::All),
        Err(Error::NoRecipients)
    ));
    b.wait_holds(after).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(a.texts(), vec!["gamma was here", "after the removal"]);
    assert_eq!(b.texts(), a.texts());
    assert_eq!(c.texts(), vec!["gamma was here"]);

    // Leaving voluntarily works the same way from the other side.
    b.leave_circle().await.unwrap();
    let ok = wait_until(LONG, || a.member_count() == 1 && b.member_count() == 1).await;
    assert!(ok, "alpha: {:?}", a.circle());
    // Beta can be paired again later and gets its history back in sync.
    pair(&a, &b).await;
    assert_eq!(a.item_ids(), b.item_ids());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_policy_needs_no_server_at_all() {
    // No relay exists in this test. Pairing uses the direct addresses in
    // the ticket only.
    let a = Peer::start("alpha", Opts::offline()).await;
    let b = Peer::start("beta", Opts::offline()).await;
    assert_eq!(a.settings().relay_policy, RelayPolicy::Offline);
    let ticket = a.create_pairing_ticket().await.unwrap();
    let decoded = ferrybeam_core::ticket::PairingTicket::decode(&ticket).unwrap();
    assert!(decoded.relay_url.is_none());
    assert!(!decoded.direct_addrs.is_empty());
    assert!(a.device().unwrap().relay_url.is_none());

    pair(&a, &b).await;
    assert_eq!(a.peer_state(&b), ConnState::Direct);
    let id = a.say("no internet needed");
    b.wait_holds(id).await;
    assert_eq!(b.texts(), vec!["no internet needed"]);

    let src = a.outside().join("lan.bin");
    make_file(&src, 300 * KB, 7);
    let ids = a
        .send_files(vec![src.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap();
    b.wait_file(ids[0], ferrybeam_core::FileState::Done).await;
    let saved = b.file(ids[0]).local_path.unwrap();
    assert_eq!(hash(&saved), hash(&src));
    assert!(a
        .circle()
        .unwrap()
        .members
        .iter()
        .all(|m| m.relay_url.is_none()));
}

/// Both devices come back on new ports, with no relay and no server: only
/// mDNS can tell them where the other one is now.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mdns_finds_peers_again_on_the_local_network() {
    let opts = Opts {
        mdns: true,
        ..Opts::offline()
    };
    let a = Peer::start("alpha", opts.clone()).await;
    let b = Peer::start("beta", opts).await;
    pair(&a, &b).await;
    let before = a.say("before the restart");
    b.wait_holds(before).await;

    let port_of = |p: &Peer| -> u16 {
        p.device()
            .unwrap()
            .direct_addrs
            .iter()
            .filter_map(|s| s.parse::<std::net::SocketAddr>().ok())
            .find(|s| s.is_ipv4())
            .map(|s| s.port())
            .expect("an IPv4 address")
    };
    let (port_a, port_b) = (port_of(&a), port_of(&b));
    let a_stopped = a.stop().await;
    let b_stopped = b.stop().await;
    // Take their old ports away so the remembered addresses are useless.
    let mut blockers = Vec::new();
    for port in [port_a, port_b] {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            match std::net::UdpSocket::bind(("0.0.0.0", port)) {
                Ok(s) => break blockers.push(s),
                Err(e) if std::time::Instant::now() > deadline => panic!("port {port}: {e}"),
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }
    let a = a_stopped.start().await;
    let b = b_stopped.start().await;
    assert_ne!(port_of(&a), port_a, "alpha had to move to another port");
    assert_ne!(port_of(&b), port_b);

    let after = b.say("after the restart");
    a.wait_holds(after).await;
    assert_eq!(a.texts(), vec!["before the restart", "after the restart"]);
    assert_eq!(a.peer_state(&b), ConnState::Direct);
    drop(blockers);
}

/// Two members remove each other while they cannot hear one another. When
/// they meet again each learns the other's removal through the handshake
/// (it is never part of a log the other side accepts), and everybody ends
/// up with the same member list: both are out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mutual_removal_is_exchanged_in_the_handshake_and_takes_both_out() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let before = a.say("before the quarrel");
    b.wait_holds(before).await;
    c.wait_holds(before).await;
    let circle = c.circle().unwrap().id;
    let (a_id, b_id) = (a.id(), b.id());

    // Alpha is away while beta removes it; gamma hears of it.
    let a_stopped = a.stop().await;
    b.remove_member(a_id).await.unwrap();
    let ok = wait_until(LONG, || c.member_count() == 2).await;
    assert!(ok);
    // Then beta and gamma are away while alpha, unaware, removes beta.
    let b_stopped = b.stop().await;
    let c_stopped = c.stop().await;
    let a = a_stopped.start().await;
    assert_eq!(a.member_count(), 3);
    a.remove_member(b_id).await.unwrap();
    assert_eq!(a.member_count(), 2);

    // Everybody comes back.
    let b = b_stopped.start().await;
    let c = c_stopped.start().await;
    let ok = wait_until(LONG, || {
        a.member_count() == 1 && b.member_count() == 1 && c.member_count() == 1
    })
    .await;
    assert!(
        ok,
        "alpha {:?} beta {:?} gamma {:?}",
        a.circle(),
        b.circle(),
        c.circle()
    );
    // Gamma stays in the circle, alone; the two others each start over.
    assert_eq!(c.circle().unwrap().id, circle);
    assert_ne!(a.circle().unwrap().id, circle);
    assert_ne!(b.circle().unwrap().id, circle);
    // Nobody lost what they had.
    for p in [&a, &b, &c] {
        assert_eq!(p.texts(), vec!["before the quarrel"], "{}", p.name);
    }
}

/// A newly admitted device meets a member that has not heard of the
/// admission (the device that admitted it is gone). It presents the signed
/// admission when it connects: signed under a tag that is live, it counts
/// at once, and the two sync (including the log of the absent device).
/// Messages are not passed on: what the absent device wrote for beta waits
/// for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn new_member_is_recognized_by_the_admission_it_presents() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    b.wait_relay().await;
    let b_id = b.id();
    // Beta's relay must be known to alpha, so the newcomer learns it.
    let ok = wait_until(LONG, || {
        a.circle().is_ok_and(|c| {
            c.members
                .iter()
                .any(|m| m.id == b_id && m.relay_url.is_some())
        })
    })
    .await;
    assert!(ok);
    // Beta is away while gamma is paired by alpha, and alpha leaves the
    // scene before beta returns.
    let b_stopped = b.stop().await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    let for_beta = a.say("alpha, while beta is away");
    pair(&a, &c).await;
    let _a_stopped = a.stop().await;
    let b = b_stopped.start().await;
    assert_eq!(b.member_count(), 2, "beta has not heard of gamma");
    // Gamma finds beta and they end up in sync, although alpha is gone.
    synced(&[&b, &c]).await;
    assert_eq!(b.member_count(), 3);
    // Gamma never held alpha's message for beta, and would not pass it on.
    assert!(!c.holds(for_beta));
    let hello = c.say_to(&[&b], "hello beta, I am new");
    b.wait_holds(hello).await;
    assert_eq!(b.texts(), vec!["hello beta, I am new"]);
}
