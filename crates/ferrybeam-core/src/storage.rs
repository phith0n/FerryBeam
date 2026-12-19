//! Files FerryBeam keeps inside the data directory ("Storage of received
//! files" in `docs/architecture/file-transfer.md`).
//!
//! ```text
//! <data_dir>/files/received/<first 16 hex digits of the author>-<stamp>/<name> received files (+ .fbpart)
//! <data_dir>/files/sent/<16 random hex digits>/<name or folder>                files handed over for sending
//! ```
//!
//! The database records these files relative to the data directory (see
//! `store::PathCodec`), so they are found again after the data directory
//! moved. This module exports them, deletes them (on request, by rule, with
//! their item, or as orphans) and measures the space they take.

use std::{
    collections::{BTreeSet, HashSet},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use tracing::{debug, info, warn};

use crate::{
    error::{Error, Result},
    hlc,
    node::{lock, Inner},
    sanitize,
    store::{StoredFile, FILES_DIR},
    sys::{fs, quarantine, task, time},
    types::{CleanupReport, CleanupRule, Event, FileState, ItemId, StorageUsage},
    xfer::{self, PART_EXTENSION},
};

/// Folder of `files/` for received files.
pub(crate) const RECEIVED: &str = "received";
/// Folder of `files/` for files handed over for sending.
pub(crate) const SENT: &str = "sent";

/// `<data_dir>/files`.
pub(crate) fn files_root(inner: &Inner) -> PathBuf {
    inner.store.root().join(FILES_DIR)
}

/// Folder a received file is kept in. The author part has 64 bits: forging
/// a key that shares them with a member's key is not feasible, and even a
/// collision only means two files in one folder (names never overwrite).
pub(crate) fn received_dir(inner: &Inner, item: &ItemId) -> PathBuf {
    let author = item.author.to_string();
    files_root(inner)
        .join(RECEIVED)
        .join(format!("{}-{}", &author[..16], item.seq))
}

fn canonical(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

/// Checks the paths given to `send_files`: nothing inside the data
/// directory may be sent except files FerryBeam keeps (`files/`), which
/// are rewritten to their location under the data directory as the node
/// knows it (so they are recorded relative to it).
pub(crate) fn check_send_paths(inner: &Inner, paths: &mut [PathBuf]) -> Result<()> {
    let Some(root) = canonical(inner.store.root()) else {
        return Ok(());
    };
    let files = root.join(FILES_DIR);
    for path in paths.iter_mut() {
        let Some(real) = canonical(path) else {
            // Missing paths are reported by the scan.
            continue;
        };
        if root.starts_with(&real) {
            // A folder holding the data directory would send it along.
            return Err(Error::InvalidArgument(
                "a folder that contains the FerryBeam data directory cannot be sent".into(),
            ));
        }
        if !real.starts_with(&root) {
            continue;
        }
        match real.strip_prefix(&files) {
            Ok(rel) if !rel.as_os_str().is_empty() => {
                *path = files_root(inner).join(rel);
            }
            _ => {
                return Err(Error::InvalidArgument(
                    "files inside the FerryBeam data directory cannot be sent".into(),
                ))
            }
        }
    }
    Ok(())
}

/// A new, not yet created folder under `files/sent/` for one hand-over.
pub(crate) fn new_sent_dir(inner: &Inner) -> PathBuf {
    files_root(inner).join(SENT).join(random_hex())
}

/// Keeps the orphan sweep away from a folder while files are moved into it
/// and their entries are not written yet (moved files keep their old
/// modification time, so the grace period does not protect them).
pub(crate) struct MovingIn {
    inner: Arc<Inner>,
    dir: PathBuf,
}

impl MovingIn {
    pub(crate) fn new(inner: &Arc<Inner>, dir: PathBuf) -> Self {
        lock(&inner.moving_in).insert(dir.clone());
        Self {
            inner: inner.clone(),
            dir,
        }
    }
}

impl Drop for MovingIn {
    fn drop(&mut self) {
        lock(&self.inner.moving_in).remove(&self.dir);
    }
}

fn is_moving_in(inner: &Inner, path: &Path) -> bool {
    lock(&inner.moving_in).iter().any(|d| path.starts_with(d))
}

/// Moves `paths` (files or folders) into `dir` (from [`new_sent_dir`],
/// guarded by [`MovingIn`]) and returns their new locations, in order. A
/// rename where possible, otherwise copy and delete. Paths inside the data
/// directory, or containing it, are refused.
///
/// A blocking section (see `sys::task`): copying blocks.
pub(crate) async fn move_in(inner: &Inner, paths: &[PathBuf], dir: &Path) -> Result<Vec<PathBuf>> {
    check_hand_over(inner, paths)?;
    fs::create_dir_all(dir)?;
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let mut target = None;
        for index in 0..10_000u32 {
            let candidate = dir.join(sanitize::numbered_name(&name, index));
            if fs::symlink_metadata(&candidate).is_err() {
                target = Some(candidate);
                break;
            }
        }
        let target = target.ok_or_else(|| Error::Io("no free file name".into()))?;
        move_path(path, &target).await?;
        out.push(target);
    }
    Ok(out)
}

/// Checks what `send_files_moving` was given, before anything is moved:
/// existing files or folders, not inside the data directory and not
/// containing it, with usable names.
pub(crate) fn check_hand_over(inner: &Inner, paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Err(Error::InvalidArgument("no files given".into()));
    }
    let root = canonical(inner.store.root());
    for path in paths {
        let meta = fs::symlink_metadata(path).map_err(|_| {
            Error::InvalidArgument(format!("path does not exist: {}", path.display()))
        })?;
        if !(meta.is_file() || meta.is_dir()) {
            return Err(Error::InvalidArgument(format!(
                "not a file or folder: {}",
                path.display()
            )));
        }
        if let (Some(root), Some(real)) = (&root, canonical(path)) {
            if real.starts_with(root) || root.starts_with(&real) {
                return Err(Error::InvalidArgument(
                    "files inside the FerryBeam data directory cannot be handed over".into(),
                ));
            }
        }
        if path.file_name().and_then(|n| n.to_str()).is_none() {
            return Err(Error::InvalidArgument(format!(
                "file name is not valid Unicode: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn random_hex() -> String {
    let bytes: [u8; 8] = rand::random();
    data_encoding::HEXLOWER.encode(&bytes)
}

/// Renames `from` to `to`; across volumes copies (folders recursively,
/// symbolic links skipped) and then deletes the original.
async fn move_path(from: &Path, to: &Path) -> Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let copied = copy_tree(from, to).await;
    if let Err(e) = copied {
        let _ = remove_tree(to);
        return Err(e.into());
    }
    if let Err(e) = remove_tree(from) {
        // The copy is complete; a leftover temporary file is the app's to
        // clean up, not a reason to fail the send.
        warn!("handed-over file copied but the original could not be removed: {e}");
    }
    Ok(())
}

async fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            Box::pin(copy_tree(&entry.path(), &to.join(entry.file_name()))).await?;
        }
        Ok(())
    } else if meta.is_file() {
        let mut src = fs::open_blocking(from).await?;
        let mut dst = fs::create_new_blocking(to).await?;
        fs::copy_blocking(&mut src, &mut dst).await?;
        dst.sync_all()
    } else {
        Ok(())
    }
}

fn remove_tree(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------- export

/// Copies the local copy of each item into `dest_dir` (folders of the
/// item's `rel_path` recreated), never replacing an existing file, and
/// records the export. A blocking section (see `sys::task`): copying blocks.
pub(crate) async fn export(
    inner: &Inner,
    items: &[ItemId],
    dest_dir: &Path,
) -> Result<Vec<PathBuf>> {
    if items.is_empty() {
        return Err(Error::InvalidArgument("no items given".into()));
    }
    if !dest_dir.is_absolute() {
        return Err(Error::InvalidArgument(
            "the destination must be an absolute path".into(),
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    for id in items {
        let meta = inner
            .store
            .file_meta(id)?
            .ok_or_else(|| Error::NotFound(format!("file item {id}")))?;
        let row = inner
            .store
            .file(id)?
            .ok_or_else(|| Error::NotFound(format!("file item {id}")))?;
        let source = match (&row.state, &row.local_path) {
            (FileState::Done | FileState::Local, Some(p)) => p.clone(),
            _ => {
                return Err(Error::InvalidState(
                    "this device does not hold the file".into(),
                ))
            }
        };
        let unchanged = |p: &Path| {
            fs::metadata(p).is_ok_and(|m| {
                m.is_file()
                    && Some(m.len()) == row.src_size
                    && Some(xfer::mtime_ns(&m)) == row.src_mtime_ns
            })
        };
        if !unchanged(&source) {
            return Err(Error::InvalidState(
                "the local copy of the file is missing or was changed".into(),
            ));
        }
        let dir = sanitize::target_dir(dest_dir, meta.rel_path.as_deref());
        let name = sanitize::sanitize_file_name(&meta.name);
        if !sanitize::is_inside(dest_dir, &dir.join(&name)) {
            return Err(Error::Io(
                "refusing to write outside the destination".into(),
            ));
        }
        let size = row.src_size.unwrap_or(0);
        if let Some(space) = crate::disk::space(dest_dir) {
            if space.free < size {
                return Err(Error::InsufficientSpace(format!(
                    "{size} bytes are needed but only {} are free",
                    space.free
                )));
            }
        }
        xfer::create_received_dirs(dest_dir, &dir)?;
        let received = id.author != inner.me;
        let target = copy_new(&source, &dir, &name, received).await?;
        if !unchanged(&source) {
            let _ = fs::remove_file(&target);
            return Err(Error::InvalidState(
                "the file changed while it was copied".into(),
            ));
        }
        inner.store.set_exported(&[*id], hlc::wall_ms())?;
        inner.emit(Event::TimelineChanged { item: Some(*id) });
        out.push(target);
    }
    Ok(out)
}

/// Copies `source` to a free name `dir/name` (numbered when taken). The
/// name is claimed with `create_new`, so nothing is ever replaced; a
/// failed copy removes its incomplete target. Received files get the
/// macOS quarantine mark or the Windows Zone.Identifier (a no-op elsewhere).
async fn copy_new(source: &Path, dir: &Path, name: &str, received: bool) -> Result<PathBuf> {
    for index in 0..10_000u32 {
        let candidate = dir.join(sanitize::numbered_name(name, index));
        let mut dst = match fs::create_new_blocking(&candidate).await {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        if received {
            quarantine::mark(&candidate);
        }
        let copied: io::Result<()> = async {
            let mut src = fs::open_blocking(source).await?;
            let mut buf = vec![0u8; 1024 * 1024];
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                dst.write_all(&buf[..n])?;
                task::breathe().await;
            }
            dst.sync_all()
        }
        .await;
        drop(dst);
        if let Err(e) = copied {
            let _ = fs::remove_file(&candidate);
            return Err(e.into());
        }
        return Ok(candidate);
    }
    Err(Error::Io("no free file name in the destination".into()))
}

/// Records exports done by the application itself.
pub(crate) fn mark_exported(inner: &Inner, items: &[ItemId]) -> Result<()> {
    for id in items {
        if inner.store.item(id)?.is_none() {
            return Err(Error::NotFound(format!("timeline item {id}")));
        }
    }
    let done = inner.store.set_exported(items, hlc::wall_ms())?;
    emit_changed(inner, &done);
    Ok(())
}

fn emit_changed(inner: &Inner, items: &[ItemId]) {
    match items {
        [] => {}
        [one] => inner.emit(Event::TimelineChanged { item: Some(*one) }),
        _ => inner.emit(Event::TimelineChanged { item: None }),
    }
}

// ---------------------------------------------------------------- deleting

/// Items with a running download or upload.
fn busy_items(inner: &Inner) -> HashSet<ItemId> {
    let mut busy: HashSet<ItemId> = lock(&inner.downloads).keys().copied().collect();
    busy.extend(lock(&inner.uploads).values().map(|u| u.item));
    busy
}

/// Forgets the local copy of `file` and deletes it unless another live
/// item still refers to the same file. Returns the bytes freed.
fn remove_copy(inner: &Inner, file: &StoredFile, all: &mut [StoredFile]) -> u64 {
    let state = if file.id.author == inner.me {
        FileState::SourceUnavailable
    } else {
        FileState::Remote
    };
    if let Err(e) = inner.store.clear_local_copy(&file.id, state) {
        warn!(item = %file.id.short(), "cannot update file state: {e}");
        return 0;
    }
    for other in all.iter_mut() {
        if other.id == file.id {
            other.path = None;
        }
    }
    let Some(path) = &file.path else { return 0 };
    let shared = all
        .iter()
        .any(|o| o.id != file.id && !o.deleted && o.path.as_ref() == Some(path));
    if shared || !path.starts_with(files_root(inner)) {
        return 0;
    }
    match fs::remove_file(path) {
        Ok(()) => {
            remove_empty_parents(inner, path);
            file.size
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        Err(e) => {
            // Still open (Windows): the orphan sweep removes it later.
            debug!(item = %file.id.short(), "cannot delete a kept file now: {e}");
            0
        }
    }
}

/// Removes the empty folders between `path` and `files/<kind>/`.
fn remove_empty_parents(inner: &Inner, path: &Path) {
    let root = files_root(inner);
    let stop = [root.join(RECEIVED), root.join(SENT), root.clone()];
    let mut dir = path.parent();
    while let Some(d) = dir {
        if !d.starts_with(&root) || stop.iter().any(|s| s == d) {
            break;
        }
        if fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// "Delete from FerryBeam": removes the internal copies of `items`; the
/// timeline entries stay.
pub(crate) fn delete_stored(inner: &Inner, items: &[ItemId]) -> Result<CleanupReport> {
    for id in items {
        if inner.store.item(id)?.is_none() {
            return Err(Error::NotFound(format!("timeline item {id}")));
        }
    }
    let mut all = inner.store.stored_files()?;
    let busy = busy_items(inner);
    let wanted: BTreeSet<ItemId> = items.iter().copied().collect();
    let targets: Vec<StoredFile> = all
        .iter()
        .filter(|f| f.internal && wanted.contains(&f.id))
        .cloned()
        .collect();
    let mut report = CleanupReport::default();
    let mut changed = Vec::new();
    for file in targets {
        if busy.contains(&file.id) {
            report.busy += 1;
            continue;
        }
        report.bytes += remove_copy(inner, &file, &mut all);
        report.files += 1;
        changed.push(file.id);
    }
    emit_changed(inner, &changed);
    if !changed.is_empty() {
        check_warning(inner);
    }
    Ok(report)
}

/// Deletes internal copies by rule ("Deleting and cleanup" in
/// `docs/architecture/file-transfer.md`).
pub(crate) fn cleanup(inner: &Inner, rule: CleanupRule, dry_run: bool) -> Result<CleanupReport> {
    let now = hlc::wall_ms();
    let mut all = inner.store.stored_files()?;
    let busy = busy_items(inner);
    let ttl = inner.cfg.tuning.delivery_ttl;
    let candidates: Vec<StoredFile> = all
        .iter()
        .filter(|f| f.internal && !f.deleted && f.path.is_some())
        .filter(|f| match rule.older_than {
            Some(age) => f
                .stored_ms
                .is_some_and(|t| Duration::from_millis(now.saturating_sub(t)) >= age),
            None => true,
        })
        .filter(|f| !rule.exported_only || f.exported_ms.is_some())
        .cloned()
        .collect();
    let mut report = CleanupReport::default();
    let mut changed = Vec::new();
    for file in candidates {
        if busy.contains(&file.id) {
            report.busy += 1;
            continue;
        }
        // A file this device sent stays while a recipient may still fetch
        // it: a delivery is not finished and the message is younger than
        // `Tuning::delivery_ttl`.
        if file.id.author == inner.me && inner.store.file_still_wanted(file.id.seq, now, ttl)? {
            report.kept_for_peers += 1;
            continue;
        }
        report.files += 1;
        if dry_run {
            report.bytes += file.size;
        } else {
            report.bytes += remove_copy(inner, &file, &mut all);
            changed.push(file.id);
        }
    }
    if !dry_run {
        info!(
            files = report.files,
            bytes = report.bytes,
            "cleaned up kept files"
        );
        emit_changed(inner, &changed);
        sweep_orphans(inner);
        check_warning(inner);
    }
    Ok(report)
}

/// The message was deleted here: its internal copy goes too (nobody could
/// see or export it any more). Files outside FerryBeam stay.
pub(crate) fn drop_deleted(inner: &Inner, item: &ItemId) {
    let mut all = match inner.store.stored_files() {
        Ok(all) => all,
        Err(e) => {
            warn!("cannot list kept files: {e}");
            return;
        }
    };
    let Some(file) = all.iter().find(|f| f.id == *item && f.internal).cloned() else {
        return;
    };
    remove_copy(inner, &file, &mut all);
}

/// Deletes files under `files/` that no item that is not deleted refers to
/// and that did not change for `Tuning::orphan_grace`, then empty folders
/// (same grace). Covers deletions that failed (file still open), copies of
/// deleted items, crashes between moving a file in and writing its entry.
pub(crate) fn sweep_orphans(inner: &Inner) {
    let root = files_root(inner);
    if !fs::is_dir(&root) {
        return;
    }
    let live: HashSet<PathBuf> = match inner.store.live_paths() {
        Ok(p) => p.into_iter().collect(),
        Err(e) => {
            warn!("cannot list kept files: {e}");
            return;
        }
    };
    let grace = inner.cfg.tuning.orphan_grace;
    let now = time::wall_now();
    let old = |m: &fs::Metadata| {
        m.modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age >= grace)
    };
    let keep = [root.join(RECEIVED), root.join(SENT)];
    let mut removed = 0u64;
    let skip = |p: &Path| is_moving_in(inner, p);
    sweep_dir(&root, &live, &old, &skip, &keep, &mut removed);
    if removed > 0 {
        info!(files = removed, "removed files no item refers to");
    }
}

/// Returns true when `dir` is empty afterwards.
fn sweep_dir(
    dir: &Path,
    live: &HashSet<PathBuf>,
    old: &dyn Fn(&fs::Metadata) -> bool,
    skip: &dyn Fn(&Path) -> bool,
    keep: &[PathBuf],
    removed: &mut u64,
) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut empty = true;
    for entry in entries.flatten() {
        let path = entry.path();
        if skip(&path) {
            empty = false;
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            empty = false;
            continue;
        };
        if meta.is_dir() {
            if sweep_dir(&path, live, old, skip, keep, removed)
                && !keep.contains(&path)
                && old(&meta)
                && fs::remove_dir(&path).is_ok()
            {
                continue;
            }
            empty = false;
        } else if !live.contains(&path) && old(&meta) && fs::remove_file(&path).is_ok() {
            *removed += 1;
        } else {
            empty = false;
        }
    }
    empty
}

// ---------------------------------------------------------------- usage

fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(path)
            .map(|entries| entries.flatten().map(|e| tree_size(&e.path())).sum())
            .unwrap_or(0)
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

/// Space used by FerryBeam.
pub(crate) fn usage(inner: &Inner) -> Result<StorageUsage> {
    let mut u = StorageUsage::default();
    for f in inner.store.stored_files()? {
        if !f.internal || f.deleted {
            continue;
        }
        if f.id.author == inner.me {
            u.sent_files += 1;
            u.sent_bytes += f.size;
        } else {
            u.received_files += 1;
            u.received_bytes += f.size;
        }
        if f.exported_ms.is_some() {
            u.exported_files += 1;
            u.exported_bytes += f.size;
        }
    }
    for (_, part) in inner.store.partial_files()? {
        if part.extension().is_some_and(|e| e == PART_EXTENSION) {
            u.partial_bytes += fs::symlink_metadata(&part).map(|m| m.len()).unwrap_or(0);
        }
    }
    u.total_bytes = tree_size(inner.store.root());
    if let Some(space) = xfer::volume_space(inner, inner.store.root()) {
        u.volume_free = Some(space.free);
        u.volume_total = Some(space.total);
        let percent = u128::from(inner.cfg.tuning.storage_warn_free_percent);
        u.low_space = u128::from(space.free) * 100 < u128::from(space.total) * percent;
    }
    u.over_limit = u.total_bytes > inner.cfg.tuning.storage_warn_used;
    Ok(u)
}

/// Emits `storage_warning` when a warning condition became true.
pub(crate) fn check_warning(inner: &Inner) {
    let u = match usage(inner) {
        Ok(u) => u,
        Err(e) => {
            debug!("cannot measure storage: {e}");
            return;
        }
    };
    let newly = {
        let mut warned = lock(&inner.storage_warned);
        let newly = (u.over_limit && !warned.0) || (u.low_space && !warned.1);
        *warned = (u.over_limit, u.low_space);
        newly
    };
    if newly {
        inner.emit(Event::StorageWarning {
            total_bytes: u.total_bytes,
            volume_free: u.volume_free,
            over_limit: u.over_limit,
            low_space: u.low_space,
        });
    }
}
