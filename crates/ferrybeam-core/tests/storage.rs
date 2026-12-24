//! Integration tests: files kept inside the data directory
//! (`docs/architecture/file-transfer.md`): relocation of the data directory, export,
//! cleanup rules, files handed over for sending, orphans, warnings.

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
use ferrybeam_core::{
    CleanupRule, DeliveryState, Error, Event, FileState, Scope, SendTo, Settings,
};

async fn no_auto_download(p: &Peer) {
    p.set_settings(Settings {
        auto_download_limit: Some(0),
        ..p.settings()
    })
    .await
    .unwrap();
}

const DAY: Duration = Duration::from_secs(24 * 3600);

fn exported_only() -> CleanupRule {
    CleanupRule {
        older_than: None,
        exported_only: true,
    }
}

fn any_age() -> CleanupRule {
    CleanupRule {
        older_than: Some(Duration::ZERO),
        exported_only: false,
    }
}

/// The iOS case: an app update moves the whole data container. Completed
/// files, a partial download and a file handed over for sending are all
/// found at the new place, and the download resumes where it stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn everything_is_found_after_the_data_directory_moved() {
    let relay = relay().await;
    let total = 6 * MB;
    let limit = Arc::new(AtomicU64::new(3 * MB as u64));
    let a = Peer::start(
        "alpha",
        Opts::relay(&relay).send_limit(&limit).slow_unlimited(),
    )
    .await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    no_auto_download(&a).await;

    let small = a.outside().join("small.txt");
    make_file(&small, 50 * KB, 1);
    let big = a.outside().join("big.mov");
    make_file(&big, total, 2);
    let ids = a
        .send_files(vec![small.clone()], SendTo::All)
        .await
        .unwrap();
    let small_id = ids[0];
    b.wait_file(small_id, FileState::Done).await;
    let big_id = a.send_files(vec![big.clone()], SendTo::All).await.unwrap()[0];

    // Beta hands a picked photo over for sending (phone).
    let photo = b.outside().join("picked").join("IMG_0001.jpg");
    make_file(&photo, 700 * KB, 3);
    let photo_hash = hash(&photo);
    let photo_id = b
        .send_files_moving(vec![photo.clone()], SendTo::All)
        .await
        .unwrap()[0];
    assert!(!photo.exists(), "the temporary copy was moved in");
    let kept = b.file(photo_id);
    assert!(kept.internal);
    assert_eq!(kept.state, FileState::Local);
    assert!(kept
        .local_path
        .unwrap()
        .starts_with(b.dir().join("files").join("sent")));

    let ok = wait_until(LONG, || {
        part_files(&b.received_dir())
            .first()
            .and_then(|p| std::fs::metadata(p).ok())
            .is_some_and(|m| m.len() >= 2 * MB as u64)
    })
    .await;
    assert!(
        ok,
        "the big download did not get going: {} | {}",
        b.report(big_id),
        a.report(big_id)
    );
    let old_dir = b.dir();
    let b_stopped = b.stop().await;
    let parts = part_files(&old_dir);
    assert_eq!(parts.len(), 1);
    let kept_bytes = std::fs::metadata(&parts[0]).unwrap().len();

    // The container moves; the old path no longer exists.
    let b_stopped = b_stopped.relocate("container-after-update");
    assert!(!old_dir.exists());
    let served_before = a.debug_bytes_served();
    limit.store(u64::MAX, Ordering::Relaxed);
    let b = b_stopped.start().await;
    let new_dir = b.dir();
    assert_ne!(new_dir, old_dir);

    // The completed file.
    let done = b.file(small_id);
    assert_eq!(done.state, FileState::Done);
    let path = done.local_path.unwrap();
    assert!(path.starts_with(&new_dir), "{path:?}");
    assert_eq!(hash(&path), hash(&small));

    // The partial download continues from the moved .fbpart.
    b.wait_file(big_id, FileState::Done).await;
    let path = b.file(big_id).local_path.unwrap();
    assert!(path.starts_with(&new_dir), "{path:?}");
    assert_eq!(hash(&path), hash(&big));
    assert_eq!(
        a.debug_bytes_served() - served_before,
        total as u64 - kept_bytes,
        "only the missing part was sent again"
    );

    // The handed-over photo is still served from its new place.
    let kept = b.file(photo_id);
    assert_eq!(kept.state, FileState::Local);
    assert!(kept.local_path.unwrap().starts_with(&new_dir));
    a.download(photo_id).unwrap();
    a.wait_file(photo_id, FileState::Done).await;
    assert_eq!(hash(&a.file(photo_id).local_path.unwrap()), photo_hash);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn export_cleanup_and_delete_from_ferrybeam() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let f1 = a.outside().join("f1.bin");
    let f2 = a.outside().join("f2.bin");
    make_file(&f1, 100 * KB, 1);
    make_file(&f2, 200 * KB, 2);
    let ids = a
        .send_files(vec![f1.clone(), f2.clone()], SendTo::All)
        .await
        .unwrap();
    for id in &ids {
        b.wait_file(*id, FileState::Done).await;
    }
    let (id1, id2) = (ids[0], ids[1]);

    let usage = b.storage_usage().unwrap();
    assert_eq!(usage.received_files, 2);
    assert_eq!(usage.received_bytes, 300 * KB as u64);
    assert_eq!((usage.sent_files, usage.exported_files), (0, 0));
    assert!(usage.total_bytes >= usage.received_bytes);
    assert!(usage.volume_free.is_some());
    // The sender's own files are referenced, not kept.
    assert_eq!(a.storage_usage().unwrap().sent_files, 0);

    // Export: copies, never overwrites, records the export.
    let out = b.outside().join("Downloads");
    let first = b.export(vec![id1], out.clone()).await.unwrap();
    assert_eq!(first, vec![out.join("f1.bin")]);
    let second = b.export(vec![id1], out.clone()).await.unwrap();
    assert_eq!(second, vec![out.join("f1 (1).bin")]);
    assert_eq!(hash(&second[0]), hash(&f1));
    assert!(b.file(id1).exported_at_ms.is_some());
    assert!(
        b.file(id1).local_path.unwrap().is_file(),
        "the kept copy stays"
    );
    assert!(matches!(
        b.export(vec![id1], "relative/dir".into()).await,
        Err(Error::InvalidArgument(_))
    ));
    let usage = b.storage_usage().unwrap();
    assert_eq!(
        (usage.exported_files, usage.exported_bytes),
        (1, 100 * KB as u64)
    );

    // Dry runs count, nothing more.
    let dry = b.cleanup(exported_only(), true).unwrap();
    assert_eq!((dry.files, dry.bytes), (1, 100 * KB as u64));
    assert!(b.file(id1).local_path.unwrap().is_file());
    let none = b
        .cleanup(
            CleanupRule {
                older_than: Some(30 * DAY),
                exported_only: false,
            },
            false,
        )
        .unwrap();
    assert_eq!(none.files, 0, "nothing is 30 days old");

    // "Clean up saved files" removes the exported one only.
    let kept_copy = b.file(id1).local_path.unwrap();
    let report = b.cleanup(exported_only(), false).unwrap();
    assert_eq!((report.files, report.bytes), (1, 100 * KB as u64));
    assert!(!kept_copy.exists());
    assert!(!b.received(id1).exists(), "its folder went too");
    let gone = b.file(id1);
    assert_eq!(gone.state, FileState::Remote, "can be downloaded again");
    assert!(gone.local_path.is_none() && !gone.internal);
    assert!(b.item(id1).unwrap().is_some(), "the entry stays");
    assert!(out.join("f1.bin").is_file(), "exported copies stay");
    assert_eq!(b.file(id2).state, FileState::Done);
    assert_eq!(b.storage_usage().unwrap().received_files, 1);
    b.download(id1).unwrap();
    b.wait_file(id1, FileState::Done).await;
    assert_eq!(hash(&b.file(id1).local_path.unwrap()), hash(&f1));
    assert_eq!(b.file(id1).exported_at_ms, None);

    // "Delete from FerryBeam" for one item.
    let copy2 = b.file(id2).local_path.unwrap();
    let report = b.delete_stored(vec![id2]).unwrap();
    assert_eq!((report.files, report.bytes), (1, 200 * KB as u64));
    assert!(!copy2.exists());
    assert_eq!(b.file(id2).state, FileState::Remote);
    assert!(matches!(
        b.export(vec![id2], out.clone()).await,
        Err(Error::InvalidState(_))
    ));

    // Deleting the entry everywhere (from another device) deletes the kept
    // copy.
    let copy1 = b.file(id1).local_path.unwrap();
    a.delete_everywhere(id1).unwrap();
    let ok = wait_until(LONG, || !copy1.exists()).await;
    assert!(ok, "the kept copy of a deleted entry is removed");
    // Files outside FerryBeam are never touched.
    assert!(f1.is_file() && f2.is_file());
    assert!(out.join("f1.bin").is_file());
}

/// Phones hand picked files over; cleanup keeps them while a recipient may
/// still fetch them (a delivery not finished), and never while they are
/// being sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn handed_over_files_are_kept_until_every_member_has_them() {
    let relay = relay().await;
    let a = Peer::start("phone", Opts::relay(&relay).slow_send(40).slow_unlimited()).await;
    let b = Peer::start("desktop", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    no_auto_download(&b).await;

    // Refused: anything of the data directory outside `files/`.
    for inside in [a.dir().join("identity.key"), a.dir().join("ferrybeam.db")] {
        assert!(matches!(
            a.send_files(vec![inside.clone()], SendTo::All).await,
            Err(Error::InvalidArgument(_))
        ));
        assert!(matches!(
            a.send_files_moving(vec![inside.clone()], SendTo::All).await,
            Err(Error::InvalidArgument(_))
        ));
        assert!(inside.is_file(), "nothing was moved");
    }

    let picked = a.outside().join("cache");
    let video = picked.join("video.mp4");
    let note = picked.join("note.txt");
    make_file(&video, 4 * MB, 1);
    make_file(&note, 10 * KB, 2);
    let album = picked.join("album");
    make_file(&album.join("x.jpg"), 30 * KB, 3);
    make_file(&album.join("deep/y.jpg"), 40 * KB, 4);
    let video_hash = hash(&video);
    let ids = a
        .send_files_moving(
            vec![video.clone(), note.clone(), album.clone()],
            SendTo::All,
        )
        .await
        .unwrap();
    assert_eq!(ids.len(), 4);
    assert!(!video.exists() && !note.exists() && !album.exists());
    let mut rels: Vec<String> = ids.iter().filter_map(|id| a.file(*id).rel_path).collect();
    rels.sort();
    assert_eq!(rels, vec!["album/deep/y.jpg", "album/x.jpg"]);
    let usage = a.storage_usage().unwrap();
    assert_eq!(usage.sent_files, 4);
    let (video_id, note_id) = (ids[0], ids[1]);

    // Nobody has fetched anything yet.
    let report = a.cleanup(any_age(), false).unwrap();
    assert_eq!((report.files, report.kept_for_peers), (0, 4));

    // While the video is being sent it is busy. (The entry reaches the
    // receiver a moment after `send_files_moving` returned.)
    let ok = wait_until(LONG, || b.item(video_id).unwrap().is_some()).await;
    assert!(ok, "the entry arrived");
    b.download(video_id).unwrap();
    let ok = wait_until(LONG, || !a.uploads().is_empty()).await;
    assert!(
        ok,
        "upload did not start: {} | {}",
        a.report(video_id),
        b.report(video_id)
    );
    let report = a.cleanup(any_age(), true).unwrap();
    assert_eq!(report.busy, 1);
    assert_eq!(report.files, 0);
    b.wait_file(video_id, FileState::Done).await;
    assert_eq!(hash(&b.file(video_id).local_path.unwrap()), video_hash);
    let ok = wait_until(LONG, || a.uploads().is_empty()).await;
    assert!(ok);

    // Fetched by every recipient: now it goes.
    a.wait_delivery(video_id, &b, DeliveryState::Delivered)
        .await;
    let copy = a.file(video_id).local_path.unwrap();
    let report = a.cleanup(any_age(), false).unwrap();
    assert_eq!((report.files, report.kept_for_peers), (1, 3));
    assert!(!copy.exists());
    assert_eq!(a.file(video_id).state, FileState::SourceUnavailable);
    assert_eq!(
        b.file(video_id).state,
        FileState::Done,
        "the receiver keeps its copy"
    );

    // "Delete from FerryBeam" is the user's explicit choice: no protection.
    let report = a.delete_stored(vec![note_id]).unwrap();
    assert_eq!((report.files, report.kept_for_peers), (1, 0));
    assert_eq!(a.file(note_id).state, FileState::SourceUnavailable);
    b.download(note_id).unwrap();
    b.wait_file(note_id, FileState::SourceUnavailable).await;

    // Forwarding a received file refers to the kept copy.
    let received = b.file(video_id).local_path.unwrap();
    let fwd = b
        .send_files(vec![received.clone()], SendTo::All)
        .await
        .unwrap()[0];
    let item = b.file(fwd);
    assert!(item.internal);
    assert_eq!(item.local_path.unwrap(), received);
    // Removing one of the two entries keeps the shared file.
    b.delete_stored(vec![video_id]).unwrap();
    assert!(received.is_file(), "still used by the forwarded entry");
}

/// A received file that was forwarded stays while the forwarded entry needs
/// it, when the original message goes: deleted here, or by its author from
/// every device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forwarded_file_outlives_the_original_message() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    no_auto_download(&c).await;

    for (seed, by_author) in [(1, false), (2, true)] {
        let src = a.outside().join(format!("report-{seed}.pdf"));
        make_file(&src, 300 * KB, seed);
        let original = a
            .send_files(vec![src.clone()], SendTo::Devices(vec![b.id()]))
            .await
            .unwrap()[0];
        b.wait_file(original, FileState::Done).await;
        let kept = b.file(original).local_path.unwrap();
        let forwarded = b
            .send_files(vec![kept.clone()], SendTo::Devices(vec![c.id()]))
            .await
            .unwrap()[0];
        c.wait_file(forwarded, FileState::Remote).await;

        if by_author {
            a.delete_everywhere(original).unwrap();
        } else {
            b.delete(original).unwrap();
        }
        let gone = wait_until(LONG, || !b.holds(original)).await;
        assert!(gone, "the original is still there (by author: {by_author})");
        c.download(forwarded).unwrap();
        c.wait_file(forwarded, FileState::Done).await;
        assert_eq!(hash(&c.file(forwarded).local_path.unwrap()), hash(&src));
        assert!(kept.is_file());

        // The last entry that refers to it takes the file along.
        b.delete(forwarded).unwrap();
        assert!(!kept.exists(), "nothing refers to it any more");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn orphans_are_swept_and_storage_warnings_are_sent_once() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let mut opts = Opts::relay(&relay);
    opts.orphan_grace = Some(Duration::ZERO);
    opts.storage_warn_used = Some(1);
    // The free space is the test's, not the host volume's: with the real
    // one, a volume near `storage_warn_free_percent` (10 %) could cross it
    // between two downloads, and that warning would be a new one.
    // (`volume_space` reports a total of u64::MAX under this override: all
    // of it free is plenty; a twentieth of it is "low".)
    let free = Arc::new(AtomicU64::new(u64::MAX));
    opts.free_space = Some(free.clone());
    let b = Peer::start("beta", opts).await;
    pair(&a, &b).await;
    let usage = b.storage_usage().unwrap();
    assert!(usage.over_limit && !usage.low_space);

    let mut events = b.events();
    let f1 = a.outside().join("one.bin");
    make_file(&f1, 20 * KB, 1);
    let id1 = a.send_files(vec![f1], SendTo::All).await.unwrap()[0];
    b.wait_file(id1, FileState::Done).await;
    let warned = wait_event(&mut events, LONG, |ev| match ev {
        Event::StorageWarning {
            over_limit,
            low_space,
            ..
        } => Some((*over_limit, *low_space)),
        _ => None,
    })
    .await;
    assert_eq!(warned, Some((true, false)));
    let f2 = a.outside().join("two.bin");
    make_file(&f2, 20 * KB, 2);
    let id2 = a.send_files(vec![f2], SendTo::All).await.unwrap()[0];
    b.wait_file(id2, FileState::Done).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut again = false;
    while let Some(ev) = events.try_recv() {
        again |= matches!(ev, Event::StorageWarning { .. });
    }
    assert!(!again, "the warning is not repeated while it holds");

    // Free space runs low as well: that is a new reason, so a new warning
    // (with both conditions), and again only once.
    free.store(u64::MAX / 20, Ordering::Relaxed);
    let f3 = a.outside().join("three.bin");
    make_file(&f3, 20 * KB, 3);
    let id3 = a.send_files(vec![f3], SendTo::All).await.unwrap()[0];
    b.wait_file(id3, FileState::Done).await;
    let warned = wait_event(&mut events, LONG, |ev| match ev {
        Event::StorageWarning {
            over_limit,
            low_space,
            ..
        } => Some((*over_limit, *low_space)),
        _ => None,
    })
    .await;
    assert_eq!(warned, Some((true, true)));
    let f4 = a.outside().join("four.bin");
    make_file(&f4, 20 * KB, 4);
    let id4 = a.send_files(vec![f4], SendTo::All).await.unwrap()[0];
    b.wait_file(id4, FileState::Done).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut again = false;
    while let Some(ev) = events.try_recv() {
        again |= matches!(ev, Event::StorageWarning { .. });
    }
    assert!(!again, "nor is the new one");

    // Stray files under files/ (a crash, a file that could not be deleted)
    // go at the next start; kept files stay.
    let stray_dir = b.received_dir().join("0000000000000000-1");
    make_file(&stray_dir.join("stray.bin"), KB, 9);
    let stray_sent = b.dir().join("files").join("sent").join("abcdef0123456789");
    make_file(&stray_sent.join("half-moved.jpg"), KB, 10);
    let kept = b.file(id1).local_path.unwrap();
    let b = b.stop().await.start().await;
    assert!(!stray_dir.exists() && !stray_sent.exists());
    assert!(kept.is_file());
    assert_eq!(b.file(id1).state, FileState::Done);
    assert!(b.received_dir().is_dir());
}

/// Review finding: a folder that contains the data directory would send
/// (or, handed over, move) the device key and the database along.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folders_containing_the_data_directory_are_refused() {
    let a = Peer::start("alpha", Opts::offline()).await;
    make_file(&a.outside().join("x.txt"), 10, 1);
    let parent = a.dir().parent().unwrap().to_path_buf();
    for path in [parent.clone(), a.dir()] {
        assert!(matches!(
            a.send_files(vec![path.clone()], SendTo::All).await,
            Err(Error::InvalidArgument(_))
        ));
        assert!(matches!(
            a.send_files_moving(vec![path.clone()], SendTo::All).await,
            Err(Error::InvalidArgument(_))
        ));
    }
    assert!(a.dir().join("identity.key").is_file());
    assert!(a.outside().join("x.txt").is_file(), "nothing was moved");
    assert!(a.timeline(Scope::Everything, None, 10).unwrap().is_empty());
    // Alone, there is nobody to send to: refused before anything moves.
    assert!(matches!(
        a.send_files_moving(vec![a.outside().join("x.txt")], SendTo::All)
            .await,
        Err(Error::NoRecipients)
    ));
    assert!(a.outside().join("x.txt").is_file());
}

/// Review finding: a handed-over file keeps its old modification time, so
/// the orphan sweep of a cleanup running while the file is still being
/// hashed (no entry yet) must not take it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_being_handed_over_survive_a_concurrent_cleanup() {
    let mut opts = Opts::offline();
    opts.orphan_grace = Some(Duration::ZERO);
    let a = Arc::new(Peer::start("alpha", opts).await);
    // Somebody to send to (sending needs a recipient).
    let b = Peer::start("beta", Opts::offline()).await;
    no_auto_download(&b).await;
    pair(&a, &b).await;
    let big = a.outside().join("video.mov");
    make_file(&big, 96 * MB, 7);
    let digest = hash(&big);
    let old = std::time::SystemTime::now() - 3 * DAY;
    std::fs::File::options()
        .write(true)
        .open(&big)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let a2 = a.clone();
    let send = tokio::spawn(async move { a2.send_files_moving(vec![big], SendTo::All).await });
    // Sweep over and over while the send runs (from the moment the file is
    // inside FerryBeam until its entry exists).
    let sent = a.dir().join("files").join("sent");
    let mut sweeps_while_moving = 0;
    while !send.is_finished() {
        let moved = std::fs::read_dir(&sent)
            .map(|rd| rd.flatten().count() > 0)
            .unwrap_or(false);
        if moved {
            a.cleanup(
                CleanupRule {
                    older_than: Some(365 * DAY),
                    exported_only: false,
                },
                false,
            )
            .unwrap();
            sweeps_while_moving += 1;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(sweeps_while_moving > 0, "no sweep ran during the hand-over");
    let id = send.await.unwrap().unwrap()[0];
    let kept = a.file(id).local_path.unwrap();
    assert_eq!(hash(&kept), digest);
    // Afterwards the entry protects it.
    a.cleanup(
        CleanupRule {
            older_than: Some(365 * DAY),
            exported_only: false,
        },
        false,
    )
    .unwrap();
    assert!(kept.is_file());
}
