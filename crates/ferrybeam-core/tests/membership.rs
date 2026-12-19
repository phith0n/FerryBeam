//! The membership model end to end (`docs/core-api.md` section 13): what
//! must hold for a removed device, and the normal paths that must succeed
//! at the first attempt.

mod common;

use common::*;
use ferrybeam_core::{ConnState, DeliveryState, Error, ErrorCode, Event};

/// A removed device: the others refuse it, it learns that it is out and
/// starts over on its own (keeping its messages), what was waiting for it
/// is cancelled, and it cannot pair again under the same identity, either
/// way round. The device that stays is not affected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_is_out_for_good() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let kept = a.say("before the removal");
    c.wait_holds(kept).await;
    let old_circle = a.circle().unwrap().id;

    // Gamma is switched off: something waits for it.
    let c_dir = c.stop().await;
    let waiting = a.say("gamma never gets this");
    a.remove_member(c_dir_id(&c_dir)).await.unwrap();
    assert_eq!(a.member_count(), 2);
    assert!(wait_until(LONG, || b.member_count() == 2).await);

    // Gamma comes back: it learns from the first member it reaches.
    let c = c_dir.start().await;
    let mut c_events = c.events();
    let told = wait_event(&mut c_events, LONG, |ev| match ev {
        Event::Error { code, .. } if *code == ErrorCode::RemovedFromCircle => Some(()),
        _ => None,
    })
    .await;
    assert!(
        told.is_some() || c.member_count() == 1,
        "gamma learns it is out"
    );
    assert!(wait_until(LONG, || c.member_count() == 1).await);
    assert_ne!(c.circle().unwrap().id, old_circle);
    assert_eq!(a.delivery(waiting, &c), Some(DeliveryState::Cancelled));
    assert!(
        c.texts().contains(&"before the removal".to_string()),
        "nothing deleted"
    );
    assert_eq!(a.peer_state(&c), ConnState::Offline);
    assert!(!c.texts().contains(&"gamma never gets this".to_string()));

    // It cannot come back under this identity: not with alpha's code...
    let ticket = a
        .create_pairing_ticket(ferrybeam_core::TicketKind::Qr)
        .await
        .unwrap();
    let again = c.pair(&ticket).await;
    assert!(matches!(again, Err(Error::DeviceRemoved)), "{again:?}");
    assert_eq!(again.unwrap_err().code().as_str(), "device_removed");
    // ...nor when alpha scans its code.
    let ticket = c
        .create_pairing_ticket(ferrybeam_core::TicketKind::Qr)
        .await
        .unwrap();
    let again = a.pair(&ticket).await;
    assert!(matches!(again, Err(Error::DeviceRemoved)), "{again:?}");
    assert_eq!(a.member_count(), 2);
    assert_eq!(c.member_count(), 1);

    // The others go on as before.
    let after = b.say("beta, after the removal");
    a.wait_holds(after).await;
}

fn c_dir_id(stopped: &Stopped) -> ferrybeam_core::DeviceId {
    ferrybeam_core::DeviceId::from(key_of(&stopped.dir()).public())
}

/// Leaving takes effect at once, on the device that leaves and (when they
/// are connected) on the others; nothing is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_takes_effect_at_once() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let text = a.say("hello");
    b.wait_holds(text).await;
    let old = b.circle().unwrap().id;
    b.leave_circle().await.unwrap();
    assert_eq!(b.member_count(), 1);
    assert_ne!(b.circle().unwrap().id, old);
    assert!(wait_until(LONG, || a.member_count() == 1).await);
    assert_eq!(b.texts(), vec!["hello"]);
}

/// Clearing a device's data makes a new device, which pairs again at the
/// first attempt; the old identity can be removed on the other device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_starts_over_pairs_again() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let old = b.id();
    // "Clear this device's data": everything but the key went (the field
    // report), or everything: either way a new identity.
    let stopped = b.stop().await;
    for entry in std::fs::read_dir(stopped.dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy() != "identity.key" {
            if path.is_dir() {
                std::fs::remove_dir_all(&path).unwrap();
            } else {
                std::fs::remove_file(&path).unwrap();
            }
        }
    }
    let b = stopped.start().await;
    assert_ne!(b.id(), old);
    assert_eq!(b.member_count(), 1);
    // The phone scans the computer's code, and the other way round.
    pair(&a, &b).await;
    assert_eq!(b.member_count(), 3, "alpha still lists the old identity");
    a.remove_member(old).await.unwrap();
    assert_eq!(a.member_count(), 2);
    let text = b.say("from the new identity");
    a.wait_holds(text).await;
}

/// A device whose data directory was restored from an older copy (same
/// identity, shorter log): the others take its word for its own log, and
/// everything goes on working.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_restored_from_an_old_copy_is_believed() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let stopped = b.stop().await;
    let backup = tempfile::tempdir().unwrap();
    copy_dir(&stopped.dir(), backup.path());
    let b = stopped.start().await;
    b.rename("beta renamed").unwrap();
    b.rename("beta renamed again").unwrap();
    assert!(
        wait_until(LONG, || a
            .circle()
            .unwrap()
            .members
            .iter()
            .any(|m| m.name == "beta renamed again"))
        .await
    );
    // Restore the old copy.
    let stopped = b.stop().await;
    std::fs::remove_dir_all(stopped.dir()).unwrap();
    copy_dir(backup.path(), &stopped.dir());
    let b = stopped.start().await;
    synced(&[&a, &b]).await;
    b.rename("beta after the restore").unwrap();
    assert!(
        wait_until(LONG, || a
            .circle()
            .unwrap()
            .members
            .iter()
            .any(|m| m.name == "beta after the restore"))
        .await,
        "{:?}",
        a.circle()
    );
    let text = b.say("still works");
    a.wait_holds(text).await;
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else if entry.file_name() != "lock" {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
