//! Integration tests of the point-to-point message model
//! (`docs/p2p-design.md`): messages go from their author to the devices it
//! names, directly or through the mailbox, with a delivery state per
//! recipient; deleting is per device, withdrawing reaches every party.
//!
//! Tests named `pN_...` check property N of `docs/p2p-design.md` 14.1 over
//! real connections (the store-level tests in `store_tests.rs` cover all
//! eight as well). File-specific properties are in `transfer.rs`
//! (`p3_...`), the mailbox in `server_mailbox.rs` and `policy_security.rs`.

mod common;

use std::time::Duration;

use common::*;
use ferrybeam_core::{
    msg::{Msg, MsgBody},
    store::Verdict,
    DeliveryState, Error, Scope, SendTo,
};

/// Three devices that know each other.
async fn trio(relay: &Relay) -> (Peer, Peer, Peer) {
    let a = Peer::start("alpha", Opts::relay(relay)).await;
    let b = Peer::start("beta", Opts::relay(relay)).await;
    let c = Peer::start("gamma", Opts::relay(relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    (a, b, c)
}

/// The retraction `peer` wrote last.
fn last_retraction(peer: &Peer) -> Msg {
    peer.debug_messages()
        .into_iter()
        .rev()
        .find(|m| matches!(m.body, MsgBody::Retract { .. }) && m.author == peer.id())
        .expect("a retraction")
}

/// Property 1: a message sent to beta only reaches beta; gamma never hears
/// of it. Every party sees who else it went to.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p1_a_message_reaches_only_the_devices_it_names() {
    let relay = relay().await;
    let (a, b, c) = trio(&relay).await;
    let mut b_events = b.events();
    let id = a.say_to(&[&b], "for beta only");
    b.wait_holds(id).await;
    let event = wait_event(&mut b_events, LONG, |ev| match ev {
        ferrybeam_core::Event::TimelineChanged { item: Some(i) } if *i == id => Some(()),
        _ => None,
    })
    .await;
    assert!(event.is_some(), "beta is told about the new message");
    a.wait_delivery(id, &b, DeliveryState::Delivered).await;
    // Both ends know the message by the same id, and who it went to.
    let on_b = b.node.item(id).unwrap().unwrap();
    assert!(!on_b.is_mine && !on_b.to_all);
    assert_eq!(on_b.author_name, "alpha");
    assert_eq!(on_b.recipients.len(), 1);
    assert!(on_b.recipients[0].is_self);
    assert!(
        on_b.deliveries.is_empty(),
        "only the author tracks deliveries"
    );
    let on_a = a.node.item(id).unwrap().unwrap();
    assert_eq!(on_a.recipients[0].device, b.id());
    assert_eq!(on_a.recipients[0].name, "beta");
    assert_eq!(
        on_a.recipients[0].platform,
        Some(ferrybeam_core::Platform::Cli)
    );
    // Gamma: nothing, ever.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!c.holds(id));
    assert!(c.texts().is_empty());
    // It shows in the conversation with beta (on both ends), not in "all
    // devices".
    assert_eq!(
        a.node.timeline(Scope::With(b.id()), None, 10).unwrap()[0].id,
        id
    );
    assert_eq!(
        b.node.timeline(Scope::With(a.id()), None, 10).unwrap()[0].id,
        id
    );
    assert!(a.node.timeline(Scope::All, None, 10).unwrap().is_empty());
    assert!(a
        .node
        .timeline(Scope::With(c.id()), None, 10)
        .unwrap()
        .is_empty());
    // Several named devices: both get it, and each sees the other.
    let both = a.say_to(&[&b, &c], "for beta and gamma");
    b.wait_holds(both).await;
    c.wait_holds(both).await;
    assert_eq!(c.node.item(both).unwrap().unwrap().recipients.len(), 2);
    assert!(
        a.node
            .wait_delivered(vec![id, both], Duration::from_secs(30))
            .await
    );
}

/// "All devices" is the members at the moment of sending: a device that
/// joins later does not get what was sent before. A device alone has
/// nobody to send to.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_devices_means_the_members_of_the_moment() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    assert!(matches!(
        a.send_text("alone", SendTo::All),
        Err(Error::NoRecipients)
    ));
    assert!(matches!(
        a.send_text("to myself", SendTo::Devices(vec![a.id()])),
        Err(Error::NoRecipients)
    ));
    assert!(a.texts().is_empty(), "nothing was written");
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let before = a.say("before gamma");
    b.wait_holds(before).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let after = a.say("after gamma");
    b.wait_holds(after).await;
    c.wait_holds(after).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!c.holds(before), "gamma joined later");
    assert_eq!(c.texts(), vec!["after gamma"]);
    let item = a.node.item(after).unwrap().unwrap();
    assert!(item.to_all);
    assert_eq!(item.recipients.len(), 2);
    assert_eq!(a.node.item(before).unwrap().unwrap().recipients.len(), 1);
    // A device that is not a member cannot be named.
    let stranger = Peer::start("stranger", Opts::relay(&relay)).await;
    assert!(matches!(
        a.send_text("x", SendTo::Devices(vec![stranger.id()])),
        Err(Error::NotMember)
    ));
    // The conversation list: "all devices", beta, gamma.
    let list = a.node.conversations().unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].scope, Scope::All);
    assert_eq!(list[0].platform, None);
    assert!(list[1..]
        .iter()
        .all(|c| c.platform == Some(ferrybeam_core::Platform::Cli)));
    assert_eq!(list[0].last.as_ref().unwrap().id, after);
}

/// A recipient that is away: the message waits, and goes out as soon as it
/// is back; its delivery moves from `waiting` to `delivered` (no server
/// here, so no `mailed`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_waits_for_a_recipient_that_is_away() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let b_stopped = b.stop().await;
    let ok = wait_until(LONG, || {
        a.circle().unwrap().members[1].state == ferrybeam_core::ConnState::Offline
    })
    .await;
    assert!(ok);
    let id = a.say("while beta is away");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let item = a.node.item(id).unwrap().unwrap();
    assert_eq!(item.deliveries[0].state, DeliveryState::Waiting);
    assert!(
        !a.node
            .wait_delivered(vec![id], Duration::from_millis(300))
            .await
    );
    let b = b_stopped.start().await;
    b.wait_holds(id).await;
    a.wait_delivery(id, &b, DeliveryState::Delivered).await;
    assert!(
        a.node
            .wait_delivered(vec![id], Duration::from_secs(1))
            .await
    );
}

/// A delivery that cannot be made for `Tuning::delivery_ttl` is given up:
/// `expired`, and not sent when the recipient comes back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_that_cannot_be_delivered_expires() {
    let relay = relay().await;
    let a = Peer::start(
        "alpha",
        Opts {
            delivery_ttl: Some(Duration::from_secs(1)),
            ..Opts::relay(&relay)
        },
    )
    .await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let b_stopped = b.stop().await;
    let ok = wait_until(LONG, || {
        a.circle().unwrap().members[1].state == ferrybeam_core::ConnState::Offline
    })
    .await;
    assert!(ok);
    let mut a_events = a.events();
    let id = a.say("never delivered");
    let ok = wait_until(LONG, || {
        a.node.item(id).unwrap().unwrap().deliveries[0].state == DeliveryState::Expired
    })
    .await;
    assert!(ok, "the delivery expired");
    let told = wait_event(&mut a_events, LONG, |ev| match ev {
        ferrybeam_core::Event::TimelineChanged { item: Some(i) } if *i == id => Some(()),
        _ => None,
    })
    .await;
    assert!(told.is_some(), "the interface is told about the change");
    // Given up: nothing waits any more, and it is not sent later.
    assert!(
        a.node
            .wait_delivered(vec![id], Duration::from_millis(100))
            .await
    );
    let b = b_stopped.start().await;
    synced(&[&a, &b]).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(!b.holds(id));
    assert_eq!(
        a.node.item(id).unwrap().unwrap().deliveries[0].state,
        DeliveryState::Expired
    );
    // A new message gets through.
    let next = a.say("this one");
    b.wait_holds(next).await;
}

/// Properties 5 and 6, over real connections: "delete" is for this device
/// only and a deleted message never comes back; "delete everywhere" removes
/// it from every party (also one that gets the retraction before the
/// message); a retraction by a device that is not a party does nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p5_p6_deleting_here_and_everywhere() {
    let relay = relay().await;
    let (a, b, c) = trio(&relay).await;

    // "Delete" on beta: alpha and gamma keep it.
    let id = a.say("delete me on beta");
    b.wait_holds(id).await;
    c.wait_holds(id).await;
    let original = a.debug_message(id).expect("alpha holds its message");
    b.node.delete(id).unwrap();
    assert!(!b.holds(id));
    assert!(matches!(b.node.delete(id), Err(Error::NotFound(_))));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(a.holds(id) && c.holds(id));
    // Replayed directly and from the mailbox: answered, not stored.
    let answers = b
        .debug_receive_msgs(&[original.clone(), original.clone()], Some(a.id()))
        .unwrap();
    assert_eq!(answers, vec![Verdict::Received, Verdict::Received]);
    assert_eq!(
        b.debug_receive_msgs(std::slice::from_ref(&original), None)
            .unwrap(),
        vec![Verdict::Received]
    );
    assert!(!b.holds(id));

    // Property 6: gamma is a member, but not a party to a private message
    // of alpha and beta; its retraction does nothing.
    let private = a.say_to(&[&b], "alpha and beta only");
    b.wait_holds(private).await;
    let c_key = key_of(&c.dir());
    let forged = Msg::create(
        &c_key,
        a.circle().unwrap().id,
        private.seq + 1,
        vec![b.id()],
        false,
        MsgBody::Retract { target: private },
    )
    .unwrap();
    assert_eq!(
        b.debug_receive_msgs(&[forged], Some(c.id())).unwrap(),
        vec![Verdict::Received]
    );
    assert!(b.holds(private), "gamma cannot withdraw it");
    assert!(matches!(
        c.node.delete_everywhere(private),
        Err(Error::NotFound(_))
    ));

    // "Delete everywhere" by a recipient: gone on every party, including
    // gamma, which gets the retraction before the message.
    let (a_id, c_id) = (a.id(), c.id());
    let c_stopped = c.stop().await;
    let early = a
        .send_text(
            "withdrawn before gamma sees it",
            SendTo::Devices(vec![b.id(), c_id]),
        )
        .unwrap();
    b.wait_holds(early).await;
    let a_stopped = a.stop().await;
    let told = b.node.delete_everywhere(early).unwrap();
    assert!(!b.holds(early));
    let retraction = last_retraction(&b);
    assert_eq!(told, Some(retraction.id()), "the id of the retraction");
    let mut both = vec![a_id, c_id];
    both.sort();
    assert_eq!(retraction.recipients, both);
    // Gamma comes back while alpha is away: only beta's retraction reaches
    // it, and is kept.
    let c = c_stopped.start().await;
    let ok = wait_until(LONG, || c.debug_saved_retracts() == 1).await;
    assert!(ok, "gamma keeps the retraction for later");
    // Alpha comes back while beta is away: its message reaches gamma and is
    // dropped there (gamma confirms it all the same).
    let b_stopped = b.stop().await;
    let a = a_stopped.start().await;
    synced(&[&a, &c]).await;
    a.wait_delivery(early, &c, DeliveryState::Delivered).await;
    assert!(!c.holds(early), "the message never shows on gamma");
    assert_eq!(c.debug_saved_retracts(), 0);
    // Beta comes back: its retraction reaches alpha.
    let b = b_stopped.start().await;
    synced(&[&a, &b, &c]).await;
    let ok = wait_until(LONG, || !a.holds(early)).await;
    assert!(ok, "alpha's copy is withdrawn");
    // (A retraction is not a timeline item; its deliveries are tracked all
    // the same.)
    assert!(b.node.item(retraction.id()).unwrap().is_none());
    assert!(
        b.node.wait_delivered(vec![retraction.id()], LONG).await,
        "the retraction reached both"
    );
    // The retraction once more: nothing.
    assert!(
        a.debug_message(early).is_none(),
        "alpha holds nothing of it"
    );
    assert_eq!(
        c.debug_receive_msgs(std::slice::from_ref(&retraction), Some(b.id()))
            .unwrap(),
        vec![Verdict::Received]
    );
    assert!(!c.holds(early));
    // Retractions are not shown anywhere.
    for p in [&a, &b, &c] {
        assert!(p
            .node
            .timeline(Scope::Everything, None, 500)
            .unwrap()
            .iter()
            .all(|i| i.id != retraction.id() && i.id != early));
    }
    // "Delete everywhere" of alpha's own message: gone everywhere.
    let mine = a.say("alpha withdraws this");
    b.wait_holds(mine).await;
    c.wait_holds(mine).await;
    a.node.delete_everywhere(mine).unwrap();
    let ok = wait_until(LONG, || !b.holds(mine) && !c.holds(mine)).await;
    assert!(ok, "withdrawn on beta and gamma");
}

/// Properties 2 and 7: once a device is removed, nothing more goes to it
/// (what waited for it is cancelled) and nothing it sends is taken in,
/// directly or from the mailbox.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p2_p7_a_removed_device_gets_nothing_and_is_not_heard() {
    let relay = relay().await;
    let (a, b, c) = trio(&relay).await;
    let c_id = c.id();
    let circle = a.circle().unwrap().id;
    let c_stopped = c.stop().await;
    let ok = wait_until(LONG, || {
        a.peer_state(&b) != ferrybeam_core::ConnState::Offline
    })
    .await;
    assert!(ok);
    let waiting = a.say("gamma is away");
    b.wait_holds(waiting).await;
    let on_c = || {
        a.node
            .item(waiting)
            .unwrap()
            .unwrap()
            .deliveries
            .into_iter()
            .find(|d| d.device == c_id)
            .map(|d| d.state)
    };
    assert_eq!(on_c(), Some(DeliveryState::Waiting));
    a.remove_member(c_id).await.unwrap();
    assert_eq!(on_c(), Some(DeliveryState::Cancelled));
    let ok = wait_until(LONG, || b.member_count() == 2).await;
    assert!(ok);
    // New messages to all devices do not name it; it cannot be named.
    let after = a.say("after the removal");
    assert_eq!(a.node.item(after).unwrap().unwrap().recipients.len(), 1);
    assert!(matches!(
        a.send_text("x", SendTo::Devices(vec![c_id])),
        Err(Error::NotMember)
    ));
    // What its key signs is not taken in: directly or from the mailbox.
    let c_key = key_of(&c_stopped.dir());
    let from_c = Msg::create(
        &c_key,
        circle,
        after.seq + 10,
        {
            let mut to = vec![a.id(), b.id()];
            to.sort();
            to
        },
        false,
        MsgBody::Text {
            text: "from the removed device".into(),
        },
    )
    .unwrap();
    for target in [&a, &b] {
        assert_eq!(
            target
                .debug_receive_msgs(std::slice::from_ref(&from_c), Some(c_id))
                .unwrap(),
            vec![Verdict::Refused]
        );
        assert_eq!(
            target
                .debug_receive_msgs(std::slice::from_ref(&from_c), None)
                .unwrap(),
            vec![Verdict::Refused]
        );
        assert!(!target.holds(from_c.id()));
    }
    // Gamma comes back, learns it is out, and gets nothing.
    let c = c_stopped.start().await;
    let ok = wait_until(LONG, || c.member_count() == 1).await;
    assert!(ok, "gamma: {:?}", c.circle());
    assert!(!c.holds(waiting) && !c.holds(after));
}

/// Property 8 and the change of circles: what a device held stays, what
/// it had not delivered is cancelled, and a message of the old circle
/// replayed in the new one does nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p8_changing_circles_keeps_messages_and_old_ones_do_not_travel() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let kept = a.say("in the first circle");
    b.wait_holds(kept).await;
    let b_stopped = b.stop().await;
    let ok = wait_until(LONG, || {
        a.circle().unwrap().members[1].state == ferrybeam_core::ConnState::Offline
    })
    .await;
    assert!(ok);
    let pending = a.say("beta never got this");
    let old = a.debug_message(pending).unwrap();
    // Alpha leaves the circle (nobody to confirm: it goes on alone after a
    // moment) and starts over.
    a.leave_circle().await.unwrap();
    assert_eq!(
        a.node.item(pending).unwrap().unwrap().deliveries[0].state,
        DeliveryState::Cancelled
    );
    let b = b_stopped.start().await;
    let ok = wait_until(LONG, || a.member_count() == 1 && b.member_count() == 1).await;
    assert!(ok, "alpha {:?} beta {:?}", a.circle(), b.circle());
    // Both kept their messages.
    assert_eq!(
        a.texts(),
        vec!["in the first circle", "beta never got this"]
    );
    assert_eq!(b.texts(), vec!["in the first circle"]);
    // They pair again: a new circle.
    pair(&a, &b).await;
    assert_ne!(a.circle().unwrap().id, old.circle);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!b.holds(pending), "cancelled deliveries do not come back");
    // The old message replayed in the new circle: refused.
    assert_eq!(
        b.debug_receive_msgs(std::slice::from_ref(&old), Some(a.id()))
            .unwrap(),
        vec![Verdict::Refused]
    );
    assert_eq!(
        b.debug_receive_msgs(&[old], None).unwrap(),
        vec![Verdict::Refused]
    );
    assert!(!b.holds(pending));
    // New messages go through.
    let new = a.say("in the second circle");
    b.wait_holds(new).await;
}

/// Review finding H1 (`docs/p2p-design.md` 18.1): `delete_everywhere`
/// returns the retraction, whose deliveries `wait_delivered` follows; with
/// nobody else to tell it returns `None`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delete_everywhere_returns_the_retraction_to_wait_for() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let first = a.say_to(&[&b], "withdrawn");
    b.wait_holds(first).await;
    let retraction = a
        .node
        .delete_everywhere(first)
        .unwrap()
        .expect("beta to tell");
    assert!(
        a.node.item(retraction).unwrap().is_none(),
        "not in the timeline"
    );
    assert!(a.node.wait_delivered(vec![retraction], LONG).await);
    let ok = wait_until(LONG, || !b.holds(first)).await;
    assert!(ok, "beta dropped it");
    // Beta is removed: nobody is left to tell.
    let second = a.say_to(&[&b], "kept by beta");
    b.wait_holds(second).await;
    a.node.remove_member(b.id()).await.unwrap();
    assert_eq!(a.node.delete_everywhere(second).unwrap(), None);
    assert!(!a.holds(second));
}
