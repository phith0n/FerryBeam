//! The process-wide shared instance, driven from plain threads without any
//! async runtime of their own (the way JNI code calls it).

mod common;

use std::{sync::Arc, time::Duration};

use common::{config, Opts};
use ferrybeam_core::{ConnState, Error, Node};

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !cond() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn shared_instance_is_idempotent_and_usable_without_a_runtime() {
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let a = Node::start_shared_blocking(config(dir_a.path(), "alpha", &Opts::offline())).unwrap();
    // Same data directory (even spelled differently, with another name in
    // the config): the very same instance.
    let again =
        Node::start_shared_blocking(config(&dir_a.path().join("."), "ignored", &Opts::offline()))
            .unwrap();
    assert!(Arc::ptr_eq(&a, &again));
    assert_eq!(a.device().unwrap().name, "alpha");
    // A second, independent instance for another directory.
    let b = Node::start_shared_blocking(config(dir_b.path(), "beta", &Opts::offline())).unwrap();
    assert!(!Arc::ptr_eq(&a, &b));
    // A non-shared start on a directory that is in use is refused.
    let clash = a.block_on(Node::start(config(dir_a.path(), "x", &Opts::offline())));
    assert!(matches!(clash, Err(Error::DataDirLocked)));

    // Pairing driven from two plain threads. The host does not listen to
    // events at all: it polls the pending requests, as a UI that starts late
    // would.
    // From a plain thread, the way the app's bridge calls it.
    let ticket = a.block_on(a.create_pairing_ticket()).unwrap();
    let joiner = {
        let b = b.clone();
        std::thread::spawn(move || b.block_on(b.join(&ticket)))
    };
    wait_for("a pending pairing request", || {
        !a.pending_pairing_requests().is_empty()
    });
    let pending = a.pending_pairing_requests();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].name, "beta");
    assert_eq!(pending[0].device, b.device().unwrap().id);
    a.respond_pairing(pending[0].request_id, true).unwrap();
    joiner.join().unwrap().expect("join succeeds");
    assert!(a.pending_pairing_requests().is_empty());

    // Synchronous calls from threads without a runtime start background
    // work (sync, downloads) on the node's own runtime.
    // (Outside the data directory: nothing in it can be sent.)
    let outside = tempfile::tempdir().unwrap();
    let src = outside.path().join("from-a-thread.bin");
    common::make_file(&src, 200 * common::KB, 5);
    let text_thread = {
        let a = a.clone();
        std::thread::spawn(move || {
            a.send_text("sent from a plain thread", ferrybeam_core::SendTo::All)
                .unwrap()
        })
    };
    let text_id = text_thread.join().unwrap();
    let ids = a
        .block_on(a.send_files(vec![src.clone()], ferrybeam_core::SendTo::All))
        .unwrap();
    wait_for("text and file on beta", || {
        common::texts(&b) == vec!["sent from a plain thread"]
            && b.item(ids[0]).ok().flatten().is_some_and(|i| {
                matches!(
                    i.content,
                    ferrybeam_core::ItemContent::File(ref f)
                        if f.state == ferrybeam_core::FileState::Done
                )
            })
    });
    assert!(a.block_on(a.wait_synced(Duration::from_secs(30))));
    let mut mine = ids.clone();
    mine.push(text_id);
    assert!(a.block_on(a.wait_delivered(mine, Duration::from_secs(30))));
    let circle = a.circle().unwrap();
    assert_eq!(circle.members.len(), 2);
    assert_eq!(circle.members[1].state, ConnState::Direct);
    // The Android hook for network changes is callable the same way.
    a.block_on(a.network_changed());

    // After shutdown the next call starts a fresh instance on the same data.
    a.block_on(a.shutdown());
    let reopened =
        Node::start_shared_blocking(config(dir_a.path(), "alpha", &Opts::offline())).unwrap();
    assert!(!Arc::ptr_eq(&a, &reopened));
    assert_eq!(reopened.circle().unwrap().members.len(), 2);
    assert_eq!(common::texts(&reopened), vec!["sent from a plain thread"]);
    wait_for("reconnect after reopening", || {
        reopened
            .circle()
            .is_ok_and(|c| c.members[1].state == ConnState::Direct)
    });
    reopened.block_on(reopened.shutdown());
    b.block_on(b.shutdown());
}
