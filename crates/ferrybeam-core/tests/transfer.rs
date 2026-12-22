//! Integration tests: file transfer, resume, source selection.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use common::*;
use ferrybeam_core::{ConnState, DeliveryState, Error, Event, FileState, SendTo, Settings};

async fn no_auto_download(p: &Peer) {
    p.set_settings(Settings {
        auto_download_limit: Some(0),
        ..p.settings()
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_arrive_intact_with_safe_unique_names() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_unlimited()).await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;

    let src = a.outside().join("outbox").join("report.bin");
    make_file(&src, 3 * MB + 12_345, 1);
    let mut b_events = b.events();
    let ids = a.send_files(vec![src.clone()], SendTo::All).await.unwrap();
    assert_eq!(ids.len(), 1);
    let id = ids[0];
    // The sender only references the file.
    let mine = a.file(id);
    assert_eq!(mine.state, FileState::Local);
    assert_eq!(mine.local_path.as_deref(), Some(src.as_path()));
    assert_eq!(mine.size, (3 * MB + 12_345) as u64);
    assert_eq!(mine.batch_id, None);

    // Downloaded automatically, with progress events ending in Done.
    b.wait_file(id, FileState::Done).await;
    let done = wait_event(&mut b_events, LONG, |ev| match ev {
        Event::TransferProgress {
            item,
            state: FileState::Done,
            bytes_done,
            total,
            path,
        } if *item == id => Some((*bytes_done, *total, *path)),
        _ => None,
    })
    .await
    .expect("a final progress event");
    assert_eq!(done.0, done.1);
    assert_eq!(
        done.2,
        ConnState::Direct,
        "the event names the path that was used"
    );
    let got = b.file(id);
    let saved = got.local_path.clone().unwrap();
    assert_eq!(saved, b.received(id).join("report.bin"));
    assert!(got.internal);
    assert!(got.stored_at_ms.is_some());
    assert_eq!(got.exported_at_ms, None);
    assert!(!mine.internal, "a file sent by reference stays outside");
    assert_eq!(hash(&saved), hash(&src));
    assert_eq!(got.bytes_done, got.size);
    assert!(part_files(&b.received_dir()).is_empty());
    assert!(matches!(b.download(id), Err(Error::InvalidState(_))));
    assert!(matches!(a.download(id), Err(Error::InvalidState(_))));

    // The same name again does not overwrite: a number is appended.
    let src2 = a.outside().join("other").join("report.bin");
    make_file(&src2, 200 * KB, 2);
    let id2 = a.send_files(vec![src2.clone()], SendTo::All).await.unwrap()[0];
    b.wait_file(id2, FileState::Done).await;
    let saved2 = b.file(id2).local_path.unwrap();
    assert_eq!(saved2, b.received(id2).join("report.bin"));
    assert_eq!(hash(&saved2), hash(&src2));
    assert_eq!(hash(&saved), hash(&src), "the first file is untouched");

    // Empty files work too.
    let empty = a.outside().join("empty.txt");
    make_file(&empty, 0, 3);
    let id3 = a.send_files(vec![empty], SendTo::All).await.unwrap()[0];
    b.wait_file(id3, FileState::Done).await;
    assert_eq!(
        std::fs::metadata(b.file(id3).local_path.unwrap())
            .unwrap()
            .len(),
        0
    );

    // And the other direction.
    let back = b.outside().join("from-beta.dat");
    make_file(&back, 500 * KB, 4);
    let id4 = b.send_files(vec![back.clone()], SendTo::All).await.unwrap()[0];
    a.wait_file(id4, FileState::Done).await;
    assert_eq!(hash(&a.file(id4).local_path.unwrap()), hash(&back));

    assert!(matches!(
        a.send_files(vec![a.outside().join("does-not-exist")], SendTo::All)
            .await,
        Err(Error::InvalidArgument(_))
    ));
    assert!(matches!(
        a.send_files(vec![], SendTo::All).await,
        Err(Error::InvalidArgument(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folders_and_many_files_transfer_concurrently() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(2)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;

    let root = a.outside().join("album");
    let layout = [
        ("cover.jpg", 40 * KB),
        ("2024/a.png", 300 * KB),
        ("2024/b.png", 310 * KB),
        ("2024/raw/c.dng", 900 * KB),
        ("notes/readme.txt", 2 * KB),
        ("notes/deep/er/still.txt", KB),
    ];
    for (i, (rel, size)) in layout.iter().enumerate() {
        make_file(&root.join(rel), *size, 100 + i as u64);
    }
    let loose: Vec<_> = (0..6)
        .map(|i| {
            let p = a.outside().join(format!("loose-{i}.bin"));
            make_file(&p, 400 * KB, 200 + i);
            p
        })
        .collect();
    let mut paths = vec![root.clone()];
    paths.extend(loose.iter().cloned());

    let mut b_events = b.events();
    let ids = a.send_files(paths, SendTo::All).await.unwrap();
    assert_eq!(ids.len(), layout.len() + loose.len());
    for id in &ids {
        b.wait_file(*id, FileState::Done).await;
    }
    // Several downloads were in flight at once.
    let mut downloading = std::collections::HashSet::new();
    let mut peak = 0;
    while let Some(ev) = b_events.try_recv() {
        if let Event::TransferProgress { item, state, .. } = ev {
            match state {
                FileState::Downloading => {
                    downloading.insert(item);
                }
                FileState::Done => {
                    downloading.remove(&item);
                }
                _ => {}
            }
            peak = peak.max(downloading.len());
        }
    }
    assert!(peak >= 2, "expected concurrent downloads, peak was {peak}");

    // Kept inside one folder per item; the folder structure is rebuilt
    // on export.
    let out = b.outside().join("exported");
    let exported = b.export(ids.clone(), out.clone()).await.unwrap();
    assert_eq!(exported.len(), ids.len());
    for (rel, _) in &layout {
        let saved = out.join("album").join(rel);
        assert_eq!(hash(&saved), hash(&root.join(rel)), "{rel}");
    }
    for p in &loose {
        let saved = out.join(p.file_name().unwrap());
        assert_eq!(hash(&saved), hash(p));
    }
    for id in &ids {
        let f = b.file(*id);
        assert!(f.exported_at_ms.is_some());
        assert!(f.local_path.unwrap().starts_with(b.received(*id)));
    }
    // One batch id for the whole send; folder files carry their path.
    let batch = b.file(ids[0]).batch_id;
    assert!(batch.is_some());
    let mut rel_paths = Vec::new();
    for id in &ids {
        let f = b.file(*id);
        assert_eq!(f.batch_id, batch);
        rel_paths.extend(f.rel_path);
    }
    rel_paths.sort();
    assert_eq!(rel_paths.len(), layout.len());
    assert!(rel_paths.contains(&"album/2024/raw/c.dng".to_string()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn manual_download_cancel_and_delete() {
    let relay = relay().await;
    // Slow enough that the 12 MB file takes about two seconds: the saved
    // progress the test polls is only refreshed once per second.
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(40).slow_unlimited()).await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    // Auto download only up to 100 KB.
    b.set_settings(Settings {
        auto_download_limit: Some(100 * KB as u64),
        ..b.settings()
    })
    .await
    .unwrap();

    let small = a.outside().join("small.bin");
    let big = a.outside().join("big.bin");
    make_file(&small, 50 * KB, 1);
    make_file(&big, 12 * MB, 2);
    let ids = a
        .send_files(vec![small, big.clone()], SendTo::All)
        .await
        .unwrap();
    b.wait_file(ids[0], FileState::Done).await;
    synced(&[&a, &b]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        b.file_state(ids[1]),
        Some(FileState::Remote),
        "above the limit"
    );

    // Start by hand, cancel half way: the partial file is discarded.
    b.download(ids[1]).unwrap();
    b.wait_bytes(ids[1], 512 * KB as u64, &a).await;
    assert_eq!(part_files(&b.received_dir()).len(), 1);
    b.cancel(ids[1]).unwrap();
    b.wait_file(ids[1], FileState::Remote).await;
    let ok = wait_until(LONG, || part_files(&b.received_dir()).is_empty()).await;
    assert!(ok, "partial file removed after cancel");
    assert_eq!(b.file(ids[1]).bytes_done, 0);

    // Download again, then delete it on beta only while it is running.
    b.download(ids[1]).unwrap();
    b.wait_bytes(ids[1], 256 * KB as u64, &a).await;
    b.delete(ids[1]).unwrap();
    assert!(b.item(ids[1]).unwrap().is_none());
    let ok = wait_until(LONG, || part_files(&b.received_dir()).is_empty()).await;
    assert!(ok, "partial file removed after delete");
    assert!(matches!(b.download(ids[1]), Err(Error::NotFound(_))));
    assert!(a.holds(ids[1]), "the sender keeps it");
    // The small one is deleted everywhere by its author: beta's copy goes.
    a.delete_everywhere(ids[0]).unwrap();
    let ok = wait_until(LONG, || !b.holds(ids[0])).await;
    assert!(ok, "the item disappears on the recipient");
    let ok = wait_until(LONG, || !b.received(ids[0]).join("small.bin").exists()).await;
    assert!(ok, "the kept copy goes with it");
    assert!(!a.holds(ids[0]));
    // The source file is never touched.
    assert!(big.is_file());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn download_resumes_after_the_receiver_restarts() {
    let relay = relay().await;
    let total = 8 * MB;
    // 256 KiB per 40 ms: the whole file takes more than a second.
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(40).slow_unlimited()).await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    let src = a.outside().join("video.mp4");
    make_file(&src, total, 42);
    let id = a.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];

    b.wait_bytes(id, 3 * MB as u64, &a).await;
    // The receiving process dies.
    let b_stopped = b.stop().await;
    let parts = part_files(&b_stopped.dir().join("files"));
    assert_eq!(parts.len(), 1, "partial file is kept: {parts:?}");
    assert!(parts[0].ends_with("video.mp4.fbpart"));
    let kept = std::fs::metadata(&parts[0]).unwrap().len();
    assert!(kept >= 3 * MB as u64 && kept < total as u64, "kept {kept}");
    assert!(!parts[0].with_extension("").exists());
    let served_before = a.debug_bytes_served();

    // It comes back and continues without being asked.
    let b = b_stopped.start().await;
    let item = b.file(id);
    assert!(item.state.is_active(), "{item:?}");
    assert!(item.bytes_done > 0);
    b.wait_file(id, FileState::Done).await;
    let saved = b.file(id).local_path.unwrap();
    assert_eq!(saved, b.received(id).join("video.mp4"));
    assert_eq!(hash(&saved), hash(&src));
    assert!(part_files(&b.received_dir()).is_empty());

    // Only the missing part was sent again.
    let resent = a.debug_bytes_served() - served_before;
    assert_eq!(
        resent,
        total as u64 - kept,
        "sender served {resent} bytes after the restart"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn download_resumes_after_the_sender_restarts() {
    let relay = relay().await;
    let total = 6 * MB;
    // The sender serves the first 3 MiB only, whatever the machine's speed,
    // and is stopped while it waits to go on.
    let limit = Arc::new(AtomicU64::new(3 * MB as u64));
    let a = Peer::start(
        "alpha",
        Opts::relay(&relay).send_limit(&limit).slow_unlimited(),
    )
    .await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    let src = a.outside().join("backup.tar");
    make_file(&src, total, 43);
    let id = a.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];

    // The receiver records its progress only while bytes flow, so look at
    // the partial file itself.
    let ok = wait_until(LONG, || {
        part_files(&b.received_dir())
            .first()
            .and_then(|p| std::fs::metadata(p).ok())
            .is_some_and(|m| m.len() >= 2 * MB as u64)
    })
    .await;
    assert!(
        ok,
        "download did not get going: {} | {}",
        b.report(id),
        a.report(id)
    );
    let a_stopped = a.stop().await;
    // After its restart the sender serves the rest.
    limit.store(u64::MAX, Ordering::Relaxed);
    // The receiver notices, keeps what it has and waits.
    b.wait_file(id, FileState::WaitingPeer).await;
    let parts = part_files(&b.received_dir());
    assert_eq!(parts.len(), 1);
    let kept = std::fs::metadata(&parts[0]).unwrap().len();
    assert!(kept >= 2 * MB as u64 && kept < total as u64);

    let a = a_stopped.start().await;
    b.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&b.file(id).local_path.unwrap()), hash(&src));
    assert_eq!(a.debug_bytes_served(), total as u64 - kept);
    assert_eq!(a.file(id).state, FileState::Local);
}

/// Property 3 (listed in `src/store_tests.rs`): a file sent to
/// beta and gamma comes to gamma from beta when the author is away (and is
/// checked against the author's hash); delta, which joined later and is
/// not on the list, is refused by beta exactly as if the message did not
/// exist.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p3_file_comes_from_another_recipient_when_the_author_is_away() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_unlimited()).await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    let c = Peer::start("gamma", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    no_auto_download(&c).await;

    let src = a.outside().join("shared.zip");
    make_file(&src, MB, 5);
    let expected = hash(&src);
    let id = a
        .send_files(vec![src], SendTo::Devices(vec![b.id(), c.id()]))
        .await
        .unwrap()[0];
    b.wait_file(id, FileState::Done).await;
    c.wait_holds(id).await;
    assert_eq!(c.file_state(id), Some(FileState::Remote));
    // The author learns that beta has the whole file.
    a.wait_delivery(id, &b, DeliveryState::Delivered).await;
    // Gamma has only the entry: to the user the file is still on its way.
    a.wait_delivery(id, &c, DeliveryState::Sent).await;

    // Delta joins later: not a recipient.
    let d = Peer::start("delta", Opts::relay(&relay)).await;
    pair(&a, &d).await;
    synced(&[&a, &b, &d]).await;
    assert!(!d.holds(id));
    assert!(matches!(d.download(id), Err(Error::NotFound(_))));
    // Asking beta (which holds it) and the author directly: the same answer
    // as for a message that does not exist.
    assert_eq!(d.debug_request_file(b.id(), id).await.unwrap(), "NotFound");
    assert_eq!(d.debug_request_file(a.id(), id).await.unwrap(), "NotFound");
    let made_up = ferrybeam_core::ItemId::new(a.id(), id.seq + 1);
    assert_eq!(
        d.debug_request_file(b.id(), made_up).await.unwrap(),
        "NotFound"
    );
    // A recipient is served.
    assert_eq!(c.debug_request_file(b.id(), id).await.unwrap(), "Ok");
    let served = b.debug_bytes_served();

    // The author leaves; gamma still gets the file, from beta, and tells
    // the author once it is back.
    let a_stopped = a.stop().await;
    let ok = wait_until(LONG, || c.peer_state(&b) != ConnState::Offline).await;
    assert!(ok);
    c.download(id).unwrap();
    c.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&c.file(id).local_path.unwrap()), expected);
    assert!(b.debug_bytes_served() - served >= MB as u64);
    let a = a_stopped.start().await;
    a.wait_delivery(id, &c, DeliveryState::Delivered).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changed_or_missing_source_is_reported() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    no_auto_download(&b).await;

    let edited = a.outside().join("edited.txt");
    let removed = a.outside().join("removed.txt");
    make_file(&edited, 10 * KB, 1);
    make_file(&removed, 10 * KB, 2);
    let ids = a
        .send_files(vec![edited.clone(), removed.clone()], SendTo::All)
        .await
        .unwrap();
    synced(&[&a, &b]).await;
    // The files change after they were announced.
    tokio::time::sleep(Duration::from_millis(50)).await;
    make_file(&edited, 10 * KB, 99);
    std::fs::remove_file(&removed).unwrap();

    let mut a_events = a.events();
    for id in &ids {
        b.download(*id).unwrap();
        b.wait_file(*id, FileState::SourceUnavailable).await;
        assert_eq!(
            b.file(*id).error_code,
            Some(ferrybeam_core::ErrorCode::SourceUnavailable),
            "the item carries a machine readable reason"
        );
        // The sender marks its own entry as well.
        a.wait_file(*id, FileState::SourceUnavailable).await;
    }
    let told = wait_event(&mut a_events, LONG, |ev| match ev {
        Event::Error { code, item, .. }
            if *code == ferrybeam_core::ErrorCode::SourceUnavailable =>
        {
            *item
        }
        _ => None,
    })
    .await;
    assert!(told.is_some());
    // Nothing half-written is left behind as a finished file.
    assert!(!b.received(ids[0]).join("edited.txt").exists());
    assert!(!b.received(ids[1]).join("removed.txt").exists());

    // The failed downloads kept their (empty) partial files. Cancelling one
    // and deleting the other removes them although no task is running.
    assert_eq!(part_files(&b.received_dir()).len(), 2);
    b.cancel(ids[0]).unwrap();
    assert_eq!(b.file_state(ids[0]), Some(FileState::Remote));
    a.delete_everywhere(ids[1]).unwrap();
    let ok = wait_until(LONG, || part_files(&b.received_dir()).is_empty()).await;
    assert!(
        ok,
        "partial files left: {:?}",
        part_files(&b.received_dir())
    );
}

/// Review finding A: a member cannot fill this device's disk. Files above
/// the size limit are refused, a download that would eat into the free
/// space reserve does not start, and one that runs while the volume fills
/// up stops and gives its space back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_respect_the_size_limit_and_the_free_space() {
    use ferrybeam_core::ErrorCode;
    use std::sync::{atomic::AtomicU64, atomic::Ordering, Arc};

    let relay = relay().await;
    let free = Arc::new(AtomicU64::new(64 * MB as u64));
    // About five seconds for the 15 MB file below.
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(80).slow_unlimited()).await;
    let b = Peer::start(
        "beta",
        Opts {
            free_space: Some(free.clone()),
            // Reserve: 1 MB.
            min_free_space: Some(MB as u64),
            max_file_size: Some(16 * MB as u64),
            ..Opts::relay(&relay).slow_unlimited()
        },
    )
    .await;
    pair(&a, &b).await;
    let mut b_events = b.events();

    // Above the size limit: refused, even though automatic downloads have
    // no size limit on this (desktop) device.
    assert_eq!(b.settings().auto_download_limit, None);
    let huge = a.outside().join("huge.bin");
    make_file(&huge, 17 * MB, 1);
    let huge_id = a.send_files(vec![huge], SendTo::All).await.unwrap()[0];
    b.wait_file(huge_id, FileState::Failed).await;
    assert_eq!(b.file(huge_id).error_code, Some(ErrorCode::TooLarge));
    assert!(matches!(b.download(huge_id), Err(Error::TooLarge(_))));

    // Not enough room (15 MB needed + 1 MB reserve, 4 MB free).
    free.store(4 * MB as u64, Ordering::Relaxed);
    let big = a.outside().join("big.bin");
    make_file(&big, 15 * MB, 2);
    let big_id = a.send_files(vec![big], SendTo::All).await.unwrap()[0];
    b.wait_file(big_id, FileState::Failed).await;
    assert_eq!(
        b.file(big_id).error_code,
        Some(ErrorCode::InsufficientSpace)
    );
    let told = wait_event(&mut b_events, LONG, |ev| match ev {
        Event::Error { code, item, .. } if *code == ErrorCode::InsufficientSpace => *item,
        _ => None,
    })
    .await;
    assert_eq!(told, Some(big_id), "the user is told why");
    assert!(matches!(
        b.download(big_id),
        Err(Error::InsufficientSpace(_))
    ));
    assert!(part_files(&b.received_dir()).is_empty());

    // Room again: a manual retry works.
    free.store(64 * MB as u64, Ordering::Relaxed);
    b.download(big_id).unwrap();
    b.wait_bytes(big_id, MB as u64, &a).await;
    // The volume fills up while it runs (somebody else writes to it): the
    // download stops and its partial file is removed.
    free.store(100 * KB as u64, Ordering::Relaxed);
    b.wait_file(big_id, FileState::Failed).await;
    assert_eq!(
        b.file(big_id).error_code,
        Some(ErrorCode::InsufficientSpace)
    );
    let ok = wait_until(LONG, || part_files(&b.received_dir()).is_empty()).await;
    assert!(ok, "partial file kept on a full volume");
    assert_eq!(b.file(big_id).bytes_done, 0);
}

/// Review finding A: partial files that have not changed for a long time
/// are removed at start; the download starts over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_partial_files_are_removed_at_start() {
    let relay = relay().await;
    let total = 8 * MB;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(40).slow_unlimited()).await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    let src = a.outside().join("old.bin");
    make_file(&src, total, 7);
    let id = a.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];
    b.wait_bytes(id, 2 * MB as u64, &a).await;
    let mut b_stopped = b.stop().await;
    assert_eq!(part_files(&b_stopped.dir().join("files")).len(), 1);
    let served_before = a.debug_bytes_served();

    // Every partial file counts as stale now.
    b_stopped.opts.stale_part_after = Some(Duration::ZERO);
    let b = b_stopped.start().await;
    b.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&b.file(id).local_path.unwrap()), hash(&src));
    assert!(part_files(&b.received_dir()).is_empty());
    assert_eq!(
        a.debug_bytes_served() - served_before,
        total as u64,
        "the whole file was sent again"
    );
}

/// Property 4 (listed in `src/store_tests.rs`; and review finding 5): a file
/// message carries the hash of its content, signed
/// by its author. A member that serves something else (here: a copy that
/// was altered after it was downloaded, same size, same modification time)
/// is found out, and the altered content is neither kept nor passed on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn content_from_any_source_is_checked_against_the_signed_hash() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    no_auto_download(&c).await;

    let src = a.outside().join("contract.pdf");
    make_file(&src, 400 * KB, 11);
    let mut a_events = a.events();
    let id = a.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];
    // Hashing is reported while the entry is being prepared.
    let prepared = wait_event(&mut a_events, LONG, |ev| match ev {
        Event::SendPreparing {
            files_done,
            files_total,
            bytes_done,
            bytes_total,
            ..
        } if files_done == files_total => Some((*files_total, *bytes_done, *bytes_total)),
        _ => None,
    })
    .await;
    assert_eq!(prepared, Some((1, 400 * KB as u64, 400 * KB as u64)));
    b.wait_file(id, FileState::Done).await;
    synced(&[&a, &b, &c]).await;

    // Beta's copy is altered behind the application's back.
    let copy = b.file(id).local_path.unwrap();
    let modified = std::fs::metadata(&copy).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&copy).unwrap();
    bytes[1000] ^= 0xFF;
    std::fs::write(&copy, &bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(modified)
        .unwrap();

    // The author goes away; gamma can only get the file from beta (the
    // other recipient).
    let a_stopped = a.stop().await;
    c.download(id).unwrap();
    c.wait_file(id, FileState::Failed).await;
    let item = c.file(id);
    assert_eq!(
        item.error_code,
        Some(ferrybeam_core::ErrorCode::HashMismatch)
    );
    assert!(item.local_path.is_none());
    assert!(!c.received(id).join("contract.pdf").exists());

    // With the author back, a retry gets the real content.
    let a = a_stopped.start().await;
    synced(&[&a, &c]).await;
    c.download(id).unwrap();
    c.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&c.file(id).local_path.unwrap()), hash(&src));
}

/// macOS: a received file carries the quarantine mark (so the system checks
/// it before it is opened, as for browser downloads); the sender's own file
/// and the node's data files do not.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn received_files_are_quarantined_on_macos() {
    fn quarantine(path: &std::path::Path) -> Option<String> {
        let out = std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(path)
            .output()
            .expect("run xattr");
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let src = a.outside().join("Installer.pkg");
    make_file(&src, 300 * KB, 77);
    let id = a.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];
    b.wait_file(id, FileState::Done).await;
    let got = b.file(id).local_path.unwrap();
    let mark = quarantine(&got).expect("received file is quarantined");
    let fields: Vec<&str> = mark.split(';').collect();
    assert_eq!(fields.len(), 4, "{mark}");
    assert_eq!(fields[0], "0081");
    assert!(u64::from_str_radix(fields[1], 16).is_ok(), "{mark}");
    assert_eq!(fields[2], "FerryBeam");
    assert_eq!(quarantine(&src), None, "the sender's file is left alone");
    assert_eq!(quarantine(&b.dir().join("ferrybeam.db")), None);
    // An exported copy carries the mark too; the sender exporting its own
    // file does not add one.
    let out = b.outside().join("saved");
    let copy = b.export(vec![id], out.clone()).await.unwrap().remove(0);
    assert_eq!(copy, out.join("Installer.pkg"));
    let mark = quarantine(&copy).expect("exported copy is quarantined");
    assert!(
        mark.starts_with("0081;") && mark.ends_with(";FerryBeam;"),
        "{mark}"
    );
    let own = a
        .export(vec![id], a.outside().join("mine"))
        .await
        .unwrap()
        .remove(0);
    assert_eq!(quarantine(&own), None);
}

/// Windows: a received file and an exported copy carry the "Mark of the
/// Web" (`Zone.Identifier` stream, `ZoneId=3`), so SmartScreen and Office's
/// Protected View treat them like downloads; the sender's own file, the
/// node's data files and the folders made for a received folder do not.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn received_files_carry_the_mark_of_the_web_on_windows() {
    fn zone(path: &std::path::Path) -> Option<String> {
        let mut stream = path.as_os_str().to_os_string();
        stream.push(":Zone.Identifier");
        std::fs::read_to_string(stream).ok()
    }
    const MARK: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let src = a.outside().join("setup.exe");
    make_file(&src, 300 * KB, 77);
    let folder = a.outside().join("album");
    make_file(&folder.join("deep").join("x.txt"), 10 * KB, 78);
    let id = a.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];
    let in_folder = a
        .send_files(vec![folder.clone()], SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(id, FileState::Done).await;
    b.wait_file(in_folder, FileState::Done).await;
    let got = b.file(id).local_path.unwrap();
    assert_eq!(zone(&got).as_deref(), Some(MARK), "received file is marked");
    let nested = b.file(in_folder).local_path.unwrap();
    assert_eq!(zone(&nested).as_deref(), Some(MARK));
    assert_eq!(
        zone(nested.parent().unwrap()),
        None,
        "folders are not marked"
    );
    assert_eq!(zone(&src), None, "the sender's file is left alone");
    assert_eq!(zone(&b.dir().join("ferrybeam.db")), None);
    // An exported copy carries the mark too; the sender exporting its own
    // file does not add one.
    let out = b.outside().join("saved");
    let copy = b.export(vec![id], out.clone()).await.unwrap().remove(0);
    assert_eq!(copy, out.join("setup.exe"));
    assert_eq!(
        zone(&copy).as_deref(),
        Some(MARK),
        "exported copy is marked"
    );
    assert_eq!(hash(&copy), hash(&src));
    let own = a
        .export(vec![id], a.outside().join("mine"))
        .await
        .unwrap()
        .remove(0);
    assert_eq!(zone(&own), None);
}

/// A file sent to beta only: gamma never hears of it, cannot download it,
/// and the author refuses gamma's request for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p3_files_sent_to_one_device_reach_only_that_device() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;

    let src = a.outside().join("movie.bin");
    make_file(&src, 200 * KB, 7);
    // Only this device named: nobody to send to.
    assert!(matches!(
        a.send_files(vec![src.clone()], SendTo::Devices(vec![a.id()]))
            .await,
        Err(Error::NoRecipients)
    ));

    let ids = a
        .send_files(vec![src], SendTo::Devices(vec![b.id()]))
        .await
        .unwrap();
    let mine = a.node.item(ids[0]).unwrap().unwrap();
    assert!(!mine.to_all);
    assert_eq!(mine.recipients.len(), 1);
    assert_eq!(mine.recipients[0].device, b.id());
    b.wait_file(ids[0], FileState::Done).await;
    a.wait_delivery(ids[0], &b, DeliveryState::Delivered).await;
    synced(&[&a, &b, &c]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!c.holds(ids[0]), "gamma never hears of it");
    assert!(matches!(c.download(ids[0]), Err(Error::NotFound(_))));
    assert_eq!(
        c.debug_request_file(a.id(), ids[0]).await.unwrap(),
        "NotFound"
    );
    assert_eq!(
        c.debug_request_file(b.id(), ids[0]).await.unwrap(),
        "NotFound"
    );

    // Sent to all devices, every device downloads on its own.
    let all = a.outside().join("all.bin");
    make_file(&all, 50 * KB, 8);
    let ids = a.send_files(vec![all], SendTo::All).await.unwrap();
    assert!(a.node.item(ids[0]).unwrap().unwrap().to_all);
    b.wait_file(ids[0], FileState::Done).await;
    c.wait_file(ids[0], FileState::Done).await;
}

/// No source left: once neither the author nor
/// another recipient is a member, a file that is not complete cannot be
/// had any more: the download stops (the partial file stays), the entry is
/// `SourceUnavailable` with `not_member`, and asking again gives the same.
/// While another recipient is still a member, the file comes from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_nobody_can_serve_any_more_becomes_unavailable() {
    use ferrybeam_core::ErrorCode;
    let relay = relay().await;
    // Alpha serves the first megabyte only, then waits.
    let limit = Arc::new(AtomicU64::new(MB as u64));
    let a = Peer::start(
        "alpha",
        Opts::relay(&relay).send_limit(&limit).slow_unlimited(),
    )
    .await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    let c = Peer::start("gamma", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    no_auto_download(&b).await;

    let only_b = a.outside().join("only-beta.bin");
    make_file(&only_b, 3 * MB, 21);
    let shared = a.outside().join("shared.bin");
    make_file(&shared, 200 * KB, 22);
    let lone = a
        .send_files(vec![only_b], SendTo::Devices(vec![b.id()]))
        .await
        .unwrap()[0];
    let both = a
        .send_files(vec![shared.clone()], SendTo::Devices(vec![b.id(), c.id()]))
        .await
        .unwrap()[0];
    c.wait_file(both, FileState::Done).await;
    b.wait_holds(lone).await;
    b.wait_holds(both).await;

    // Beta starts the big one; alpha stops after the first megabyte.
    b.download(lone).unwrap();
    let ok = wait_until(LONG, || {
        part_files(&b.received_dir())
            .first()
            .and_then(|p| std::fs::metadata(p).ok())
            .is_some_and(|m| m.len() >= 512 * KB as u64)
    })
    .await;
    assert!(
        ok,
        "the download did not get going: {} | {}",
        b.report(lone),
        a.report(lone)
    );

    // Beta removes alpha: nobody else holds the big file.
    b.remove_member(a.id()).await.unwrap();
    b.wait_file(lone, FileState::SourceUnavailable).await;
    assert_eq!(b.file(lone).error_code, Some(ErrorCode::NotMember));
    assert_eq!(
        part_files(&b.received_dir()).len(),
        1,
        "the partial file stays"
    );
    assert!(matches!(b.download(lone), Err(Error::NotMember)));
    assert_eq!(b.file_state(lone), Some(FileState::SourceUnavailable));
    assert_eq!(b.file(lone).error_code, Some(ErrorCode::NotMember));

    // The shared one: gamma is still a member and has it.
    b.download(both).unwrap();
    b.wait_file(both, FileState::Done).await;
    assert_eq!(hash(&b.file(both).local_path.unwrap()), hash(&shared));
    limit.store(u64::MAX, Ordering::Relaxed);
}

/// Security review finding H5: deleting a message stops
/// the uploads of its file that are running; nothing more of it goes out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_a_message_stops_its_running_uploads() {
    let relay = relay().await;
    let limit = Arc::new(AtomicU64::new(MB as u64));
    let a = Peer::start(
        "alpha",
        Opts::relay(&relay).send_limit(&limit).slow_unlimited(),
    )
    .await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    let src = a.outside().join("big.bin");
    make_file(&src, 4 * MB, 31);
    let id = a.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];
    let ok = wait_until(LONG, || a.debug_bytes_served() >= MB as u64).await;
    assert!(
        ok,
        "beta is not downloading up to alpha's stop at 1 MiB: {} | {}",
        b.report(id),
        a.report(id)
    );
    a.delete(id).unwrap();
    let ok = wait_until(LONG, || a.uploads().is_empty()).await;
    assert!(ok, "the upload stopped");
    limit.store(u64::MAX, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        a.debug_bytes_served() < 2 * MB as u64,
        "nothing more was served: {}",
        a.debug_bytes_served()
    );
    assert_ne!(b.file_state(id), Some(FileState::Done));
    assert!(src.is_file(), "the user's own file stays");
}
