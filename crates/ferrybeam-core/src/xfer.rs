//! File transfer (`ferrybeam/xfer/1`).
//!
//! The receiver pulls. For every file it opens one bidirectional stream on
//! the transfer connection to a device that holds the file and sends
//! `XferRequest { item, offset }`. The holder answers with
//! `XferHeader { status, size }`, the raw bytes from `offset` to the end and
//! `XferTrailer { blake3 of the whole file }`.
//!
//! The receiver writes into `<target>.fbpart`. After an interruption it asks
//! again with `offset = length of the partial file`. Only when the whole
//! file hashes to the announced value is it renamed to its final name.
//!
//! Both sides apply the relay policy to every chunk, so a path change during
//! a transfer takes effect immediately without interrupting the stream.

use std::{
    fs,
    io::SeekFrom,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::{watch, OwnedSemaphorePermit, Semaphore},
};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::{
    error::{Error, ErrorCode, Result},
    net::{self, Net},
    node::{lock, Inner, MAX_FILES_PER_SEND},
    op::OpBody,
    pair::Busy,
    proto::{self, XferStatus},
    sanitize,
    store::{FileMeta, FileRow, LocalSource, RelayChoice},
    types::{ConnState, DeviceId, Event, FileState, ItemId, RelayPolicy, Upload, UploadState},
    wire::{
        read_frame_timeout, write_frame, ALPN_XFER, CLOSE_NOT_MEMBER, CLOSE_OK, MAX_XFER_FRAME,
    },
};

/// Extension of partial downloads.
pub const PART_EXTENSION: &str = "fbpart";
const CHUNK: usize = 256 * 1024;
/// Streams served at once on one incoming transfer connection.
const MAX_STREAMS_PER_CONN: usize = 16;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const TRAILER_TIMEOUT: Duration = Duration::from_secs(60);
const PROGRESS_EVENT_INTERVAL: Duration = Duration::from_millis(200);
const PROGRESS_SAVE_INTERVAL: Duration = Duration::from_secs(1);
const UPLOAD_EVENT_INTERVAL: Duration = Duration::from_millis(500);
/// A download that has to wait for a direct path says so only after this
/// long, so a short hiccup does not flash a waiting state.
const WAIT_NOTICE: Duration = Duration::from_secs(1);
/// Idle transfer connections are closed after this long.
const XFER_IDLE: Duration = Duration::from_secs(30);
/// Stream reset code used when the source changed mid-transfer.
const RESET_SOURCE_CHANGED: u32 = 1;

// ---------------------------------------------------------------- sending

fn mtime_ns(meta: &fs::Metadata) -> i64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
        },
        Err(_) => 0,
    }
}

fn file_entry(
    path: PathBuf,
    meta: &fs::Metadata,
    batch_id: Option<Vec<u8>>,
    rel_path: Option<String>,
) -> Result<(OpBody, Option<LocalSource>)> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            Error::InvalidArgument(format!(
                "file name is not valid Unicode: {}",
                path.display()
            ))
        })?
        .to_string();
    if path.to_str().is_none() {
        return Err(Error::InvalidArgument(format!(
            "path is not valid Unicode: {}",
            path.display()
        )));
    }
    let mime = mime_guess::from_path(&path)
        .first_or_octet_stream()
        .essence_str()
        .to_string();
    let body = OpBody::File {
        name,
        size: meta.len(),
        mime,
        batch_id,
        rel_path,
    };
    let source = LocalSource {
        path,
        size: meta.len(),
        mtime_ns: mtime_ns(meta),
    };
    Ok((body, Some(source)))
}

/// Expands the paths given to `send_files` into file operations. Folders
/// are walked recursively (symbolic links are skipped); their files carry
/// `rel_path = <folder name>/<sub dirs>/<file name>`.
pub(crate) fn collect_files(paths: &[PathBuf]) -> Result<Vec<(OpBody, Option<LocalSource>)>> {
    let mut out = Vec::new();
    let mut metas = Vec::with_capacity(paths.len());
    for path in paths {
        let abs = std::path::absolute(path)
            .map_err(|e| Error::InvalidArgument(format!("{}: {e}", path.display())))?;
        let meta = fs::metadata(&abs)
            .map_err(|e| Error::InvalidArgument(format!("cannot read {}: {e}", abs.display())))?;
        metas.push((abs, meta));
    }
    let needs_batch = metas.len() > 1 || metas.iter().any(|(_, m)| m.is_dir());
    let batch_id = needs_batch.then(|| rand::random::<[u8; 16]>().to_vec());
    let too_many = || Error::TooLarge(format!("more than {MAX_FILES_PER_SEND} files in one send"));
    for (abs, meta) in metas {
        if meta.is_file() {
            out.push(file_entry(abs, &meta, batch_id.clone(), None)?);
        } else if meta.is_dir() {
            let root = abs
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| {
                    Error::InvalidArgument(format!("folder name is not usable: {}", abs.display()))
                })?
                .to_string();
            let mut stack = vec![(abs, root)];
            while let Some((dir, rel)) = stack.pop() {
                let mut entries: Vec<fs::DirEntry> = fs::read_dir(&dir)
                    .map_err(|e| Error::Io(format!("cannot list {}: {e}", dir.display())))?
                    .collect::<std::io::Result<_>>()?;
                entries.sort_by_key(|e| e.file_name());
                for entry in entries {
                    let file_type = entry.file_type()?;
                    if file_type.is_symlink() {
                        continue;
                    }
                    let name = entry.file_name();
                    let name = name.to_str().ok_or_else(|| {
                        Error::InvalidArgument(format!(
                            "file name is not valid Unicode in {}",
                            dir.display()
                        ))
                    })?;
                    let child_rel = format!("{rel}/{name}");
                    if file_type.is_dir() {
                        stack.push((entry.path(), child_rel));
                    } else if file_type.is_file() {
                        let meta = entry.metadata()?;
                        out.push(file_entry(
                            entry.path(),
                            &meta,
                            batch_id.clone(),
                            Some(child_rel),
                        )?);
                        if out.len() > MAX_FILES_PER_SEND {
                            return Err(too_many());
                        }
                    }
                }
            }
        } else {
            return Err(Error::InvalidArgument(format!(
                "not a file or folder: {}",
                abs.display()
            )));
        }
        if out.len() > MAX_FILES_PER_SEND {
            return Err(too_many());
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- policy

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Open,
    WaitDirect,
    NeedConfirm,
}

/// The path kind policy decisions are based on (honours the test override).
fn effective_path(inner: &Inner, actual: ConnState) -> ConnState {
    if actual == ConnState::Offline {
        return actual;
    }
    inner.path_override.borrow().unwrap_or(actual)
}

/// May the receiver pull bytes of a `size` byte file over `path`?
fn receiver_gate(
    policy: RelayPolicy,
    path: ConnState,
    size: u64,
    threshold: u64,
    choice: RelayChoice,
) -> Gate {
    if path != ConnState::Relay {
        return Gate::Open;
    }
    match policy {
        RelayPolicy::DirectOnly => Gate::WaitDirect,
        // No relay is configured under `Offline`; nothing to hold back.
        RelayPolicy::Offline => Gate::Open,
        RelayPolicy::Default => {
            if size < threshold {
                Gate::Open
            } else {
                match choice {
                    RelayChoice::Allow => Gate::Open,
                    RelayChoice::Wait => Gate::WaitDirect,
                    RelayChoice::Unset => Gate::NeedConfirm,
                }
            }
        }
    }
}

/// May the sender push file bytes over `path`?
fn sender_gate(policy: RelayPolicy, path: ConnState) -> Gate {
    if path == ConnState::Relay && policy == RelayPolicy::DirectOnly {
        Gate::WaitDirect
    } else {
        Gate::Open
    }
}

/// Receivers for everything a policy decision depends on.
struct PolicyWatch {
    path: watch::Receiver<ConnState>,
    policy: watch::Receiver<u64>,
    path_override: watch::Receiver<Option<ConnState>>,
    /// Since when the path has been the relay without interruption, as seen
    /// by [`PolicyWatch::observe`].
    relay_since: Option<Instant>,
}

impl PolicyWatch {
    fn new(inner: &Inner, path: watch::Receiver<ConnState>) -> Self {
        Self {
            path,
            policy: inner.policy_gen.subscribe(),
            path_override: inner.path_override.subscribe(),
            relay_since: None,
        }
    }

    fn path(&self, inner: &Inner) -> ConnState {
        effective_path(inner, *self.path.borrow())
    }

    /// Like [`PolicyWatch::path`], and keeps track of how long the path has
    /// been the relay.
    fn observe(&mut self, inner: &Inner) -> ConnState {
        let path = self.path(inner);
        if path == ConnState::Relay {
            self.relay_since.get_or_insert_with(Instant::now);
        } else {
            self.relay_since = None;
        }
        path
    }

    /// How long the path has been the relay without interruption.
    fn on_relay_for(&self) -> Duration {
        self.relay_since.map(|t| t.elapsed()).unwrap_or_default()
    }

    /// Resolves when the path, the settings, a relay answer or the test
    /// override changed.
    async fn changed(&mut self) {
        tokio::select! {
            r = self.path.changed() => {
                if r.is_err() {
                    // Connection gone; the value is already `Offline`.
                    std::future::pending::<()>().await;
                }
            }
            _ = self.policy.changed() => {}
            _ = self.path_override.changed() => {}
        }
    }
}

// ---------------------------------------------------------------- serving

/// A cached outgoing transfer connection.
#[derive(Clone)]
pub(crate) struct XferConn {
    pub conn: Connection,
    path: watch::Receiver<ConnState>,
    users: Arc<AtomicUsize>,
    last_used: Arc<Mutex<Instant>>,
}

struct XferUse {
    users: Arc<AtomicUsize>,
    last_used: Arc<Mutex<Instant>>,
}

impl Drop for XferUse {
    fn drop(&mut self) {
        self.users.fetch_sub(1, Ordering::Relaxed);
        *lock(&self.last_used) = Instant::now();
    }
}

impl XferConn {
    fn hold(&self) -> XferUse {
        self.users.fetch_add(1, Ordering::Relaxed);
        XferUse {
            users: self.users.clone(),
            last_used: self.last_used.clone(),
        }
    }
}

/// Returns the transfer connection to `peer`, dialing it if necessary.
async fn xfer_conn(inner: &Arc<Inner>, net: &Arc<Net>, peer: &DeviceId) -> Result<XferConn> {
    let cell = lock(&inner.peers)
        .get(peer)
        .map(|s| s.xfer.clone())
        .ok_or(Error::NotMember)?;
    let mut guard = cell.lock().await;
    if let Some(existing) = guard.as_ref() {
        if existing.conn.close_reason().is_none() {
            return Ok(existing.clone());
        }
    }
    let addr = net.peer_addr(inner, peer)?;
    let conn = tokio::time::timeout(
        inner.cfg.tuning.dial_timeout,
        net.endpoint.connect(addr, ALPN_XFER),
    )
    .await
    .map_err(|_| Error::Network("connection attempt timed out".into()))?
    .map_err(|e| Error::Network(e.to_string()))?;
    let x = XferConn {
        path: net::watch_paths(&inner.rt, &conn),
        conn,
        users: Arc::new(AtomicUsize::new(0)),
        last_used: Arc::new(Mutex::new(Instant::now())),
    };
    *guard = Some(x.clone());
    Ok(x)
}

/// Closes outgoing transfer connections nobody has used for a while and
/// forgets incoming ones that are closed.
pub(crate) async fn idle_janitor(weak: Weak<Inner>, cancel: CancellationToken) {
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(XFER_IDLE / 2) => {}
        }
        let Some(inner) = weak.upgrade() else {
            return;
        };
        for slot in lock(&inner.peers).values_mut() {
            slot.incoming.retain(|c| c.close_reason().is_none());
            if let Ok(mut guard) = slot.xfer.try_lock() {
                let idle = guard.as_ref().is_some_and(|x| {
                    x.users.load(Ordering::Relaxed) == 0 && lock(&x.last_used).elapsed() > XFER_IDLE
                });
                if idle {
                    if let Some(x) = guard.take() {
                        x.conn.close(CLOSE_OK.into(), b"idle");
                    }
                }
            }
        }
    }
}

/// Accept side of a transfer connection: serves file requests of a member.
pub(crate) async fn serve_connection(inner: Arc<Inner>, net: Arc<Net>, conn: Connection) {
    let remote = DeviceId::from(conn.remote_id());
    let registered = match inner.store.is_active_member(&remote) {
        Ok(true) => {
            let mut peers = lock(&inner.peers);
            match peers.get_mut(&remote) {
                Some(slot) => {
                    slot.incoming.push(conn.clone());
                    true
                }
                None => false,
            }
        }
        _ => false,
    };
    if !registered {
        debug!(peer = %remote.short(), "transfer connection from a non-member refused");
        conn.close(CLOSE_NOT_MEMBER.into(), b"");
        return;
    }
    let path = net::watch_paths(&inner.rt, &conn);
    let rt = inner.rt.clone();
    let slots = Arc::new(Semaphore::new(MAX_STREAMS_PER_CONN));
    loop {
        let accepted = tokio::select! {
            _ = net.cancel.cancelled() => break,
            s = conn.accept_bi() => s,
        };
        let Ok((send, recv)) = accepted else {
            break;
        };
        let permit = slots.clone().try_acquire_owned().ok();
        let inner = inner.clone();
        let path = path.clone();
        rt.spawn(async move {
            if let Err(e) = serve_stream(&inner, remote, send, recv, path, permit).await {
                debug!(peer = %remote.short(), "file request ended: {e}");
            }
        });
    }
}

/// Decides whether this device can serve `id` and from which file.
fn servable(
    inner: &Inner,
    id: &ItemId,
) -> Result<std::result::Result<(PathBuf, FileRow, u64), XferStatus>> {
    let Some(meta) = inner.store.file_meta(id)? else {
        return Ok(Err(XferStatus::NotFound));
    };
    if meta.deleted {
        return Ok(Err(XferStatus::NotFound));
    }
    let Some(row) = inner.store.file(id)? else {
        return Ok(Err(XferStatus::NotFound));
    };
    let is_source = row.state == FileState::Local;
    if row.state == FileState::SourceUnavailable {
        return Ok(Err(XferStatus::SourceUnavailable));
    }
    if !is_source && row.state != FileState::Done {
        return Ok(Err(XferStatus::NotFound));
    }
    let Some(path) = row.local_path.clone() else {
        return Ok(Err(XferStatus::NotFound));
    };
    // The file must be exactly what was announced / verified: same size and
    // modification time as recorded.
    let unchanged = fs::metadata(&path).is_ok_and(|m| {
        m.is_file()
            && m.len() == meta.size
            && Some(m.len()) == row.src_size
            && Some(mtime_ns(&m)) == row.src_mtime_ns
    });
    if unchanged {
        return Ok(Ok((path, row, meta.size)));
    }
    if is_source {
        mark_source_unavailable(inner, id);
        Ok(Err(XferStatus::SourceUnavailable))
    } else {
        // Our downloaded copy was moved or edited: we no longer hold it.
        inner
            .store
            .set_file_state(id, FileState::Remote, None, None)?;
        inner.emit(Event::TimelineChanged { item: Some(*id) });
        Ok(Err(XferStatus::NotFound))
    }
}

fn mark_source_unavailable(inner: &Inner, id: &ItemId) {
    info!(item = %id, "source file changed or missing; marking unavailable");
    if let Err(e) = inner.store.set_file_state(
        id,
        FileState::SourceUnavailable,
        Some(ErrorCode::SourceUnavailable),
        None,
    ) {
        warn!("cannot update file state: {e}");
    }
    inner.emit(Event::TimelineChanged { item: Some(*id) });
    inner.emit_error(
        ErrorCode::SourceUnavailable,
        "the source file was changed or removed",
        Some(*id),
    );
}

async fn serve_stream(
    inner: &Arc<Inner>,
    remote: DeviceId,
    mut send: SendStream,
    mut recv: RecvStream,
    path_rx: watch::Receiver<ConnState>,
    permit: Option<OwnedSemaphorePermit>,
) -> Result<()> {
    // Counted until this task has let go of the file (see shutdown).
    let _io = Busy::new(&inner.io_busy);
    let request: proto::XferRequest =
        read_frame_timeout(&mut recv, MAX_XFER_FRAME, REQUEST_TIMEOUT).await?;
    let reply = |status: XferStatus, size: u64| proto::XferHeader {
        status: status as i32,
        size,
    };
    if permit.is_none() {
        write_frame(&mut send, &reply(XferStatus::Busy, 0)).await?;
        let _ = send.finish();
        return Ok(());
    }
    // Membership may have changed since the connection was accepted.
    if !inner.store.is_active_member(&remote)? {
        return Err(Error::NotMember);
    }
    let id = ItemId::new(
        DeviceId::from_slice(&request.author)
            .map_err(|_| Error::Protocol("malformed item id".into()))?,
        request.seq,
    );
    let (path, row, size) = match servable(inner, &id)? {
        Ok(found) => found,
        Err(status) => {
            write_frame(&mut send, &reply(status, 0)).await?;
            let _ = send.finish();
            return Ok(());
        }
    };
    if request.offset > size {
        write_frame(&mut send, &reply(XferStatus::BadOffset, size)).await?;
        let _ = send.finish();
        return Ok(());
    }
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => {
            if row.state == FileState::Local {
                mark_source_unavailable(inner, &id);
            }
            write_frame(&mut send, &reply(XferStatus::SourceUnavailable, 0)).await?;
            let _ = send.finish();
            return Ok(());
        }
    };
    write_frame(&mut send, &reply(XferStatus::Ok, size)).await?;

    let mut buf = vec![0u8; CHUNK];
    // The trailer needs the hash of the whole file. Reuse a cached one, or
    // hash while streaming (and hash the skipped prefix first on a resume).
    let mut hasher = match row.hash {
        Some(_) => None,
        None => Some(blake3::Hasher::new()),
    };
    if request.offset > 0 {
        match hasher.as_mut() {
            Some(h) => {
                let mut left = request.offset;
                while left > 0 {
                    let want = left.min(CHUNK as u64) as usize;
                    let n = file.read(&mut buf[..want]).await?;
                    if n == 0 {
                        break;
                    }
                    h.update(&buf[..n]);
                    left -= n as u64;
                }
                if left > 0 {
                    let _ = send.reset(RESET_SOURCE_CHANGED.into());
                    mark_source_unavailable(inner, &id);
                    return Err(Error::SourceUnavailable);
                }
            }
            None => {
                file.seek(SeekFrom::Start(request.offset)).await?;
            }
        }
    }

    let mut watch = PolicyWatch::new(inner, path_rx);
    let mut left = size - request.offset;
    let mut upload =
        UploadTracker::start(inner, id, remote, request.offset, size, watch.path(inner));
    while left > 0 {
        // Policy is checked for every chunk, so a path change mid-transfer
        // pauses or resumes the stream without breaking it.
        loop {
            let policy = inner.settings().relay_policy;
            if sender_gate(policy, watch.path(inner)) == Gate::Open {
                break;
            }
            tokio::select! {
                _ = watch.changed() => {}
                _ = send.stopped() => return Ok(()),
            }
        }
        let want = left.min(CHUNK as u64) as usize;
        let n = file.read(&mut buf[..want]).await?;
        if n == 0 {
            break;
        }
        if let Some(h) = hasher.as_mut() {
            h.update(&buf[..n]);
        }
        send.write_all(&buf[..n])
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        left -= n as u64;
        inner.bytes_served.fetch_add(n as u64, Ordering::Relaxed);
        upload.progress(size - left, watch.path(inner));
        #[cfg(feature = "test-utils")]
        if let Some(delay) = inner.cfg.test.send_chunk_delay {
            tokio::time::sleep(delay).await;
        }
    }
    // The file must still be what we started with.
    let still_same = left == 0
        && tokio::fs::metadata(&path)
            .await
            .is_ok_and(|m| m.len() == size && Some(mtime_ns(&m)) == row.src_mtime_ns);
    if !still_same {
        let _ = send.reset(RESET_SOURCE_CHANGED.into());
        if row.state == FileState::Local {
            mark_source_unavailable(inner, &id);
        }
        return Err(Error::SourceUnavailable);
    }
    let hash: [u8; 32] = match (row.hash, hasher) {
        (Some(h), _) => h,
        (None, Some(h)) => {
            let hash = *h.finalize().as_bytes();
            if let Err(e) = inner.store.set_file_hash(&id, &hash) {
                debug!("cannot cache file hash: {e}");
            }
            hash
        }
        (None, None) => return Err(Error::Storage("file hash is missing".into())),
    };
    write_frame(
        &mut send,
        &proto::XferTrailer {
            blake3: hash.to_vec(),
        },
    )
    .await?;
    let _ = send.finish();
    // Keep the stream alive until the receiver has everything.
    let _ = tokio::time::timeout(TRAILER_TIMEOUT, send.stopped()).await;
    upload.finish();
    drop(permit);
    Ok(())
}

/// Publishes one running upload: keeps `Inner::uploads` current and emits
/// [`Event::UploadProgress`]. Dropping it without `finish` reports the
/// upload as aborted.
struct UploadTracker {
    inner: Arc<Inner>,
    info: Upload,
    last_event: Instant,
    finished: bool,
}

impl UploadTracker {
    fn start(
        inner: &Arc<Inner>,
        item: ItemId,
        peer: DeviceId,
        offset: u64,
        total: u64,
        path: ConnState,
    ) -> Self {
        let info = Upload {
            upload_id: inner.next_id(),
            item,
            peer,
            bytes_sent: offset,
            total,
            path,
        };
        lock(&inner.uploads).insert(info.upload_id, info.clone());
        let tracker = Self {
            inner: inner.clone(),
            info,
            last_event: Instant::now(),
            finished: false,
        };
        tracker.emit(UploadState::Sending);
        tracker
    }

    fn emit(&self, state: UploadState) {
        self.inner.emit(Event::UploadProgress {
            upload_id: self.info.upload_id,
            item: self.info.item,
            peer: self.info.peer,
            state,
            bytes_sent: self.info.bytes_sent,
            total: self.info.total,
            path: self.info.path,
        });
    }

    fn progress(&mut self, bytes_sent: u64, path: ConnState) {
        self.info.bytes_sent = bytes_sent;
        self.info.path = path;
        if let Some(entry) = lock(&self.inner.uploads).get_mut(&self.info.upload_id) {
            entry.bytes_sent = bytes_sent;
            entry.path = path;
        }
        if self.last_event.elapsed() >= UPLOAD_EVENT_INTERVAL {
            self.last_event = Instant::now();
            self.emit(UploadState::Sending);
        }
    }

    fn finish(mut self) {
        self.finished = true;
    }
}

impl Drop for UploadTracker {
    fn drop(&mut self) {
        lock(&self.inner.uploads).remove(&self.info.upload_id);
        self.emit(if self.finished {
            UploadState::Done
        } else {
            UploadState::Aborted
        });
    }
}

// ---------------------------------------------------------------- receiving

/// A running download task.
pub(crate) struct DownloadHandle {
    id: u64,
    cancel: CancellationToken,
    /// Set when the user cancelled: discard the partial file and go back to
    /// `Remote`. Otherwise (shutdown) everything is left for a later resume.
    discard: Arc<AtomicBool>,
    /// Current transfer path, see [`path_code`].
    path: Arc<AtomicU8>,
}

fn path_code(state: ConnState) -> u8 {
    match state {
        ConnState::Offline => 0,
        ConnState::Relay => 1,
        ConnState::Direct => 2,
    }
}

impl DownloadHandle {
    /// Path the download's transfer connection uses right now.
    pub fn current_path(&self) -> ConnState {
        match self.path.load(Ordering::Relaxed) {
            1 => ConnState::Relay,
            2 => ConnState::Direct,
            _ => ConnState::Offline,
        }
    }
}

/// Path of the running download of `item`, `Offline` if there is none.
fn download_path(inner: &Inner, item: &ItemId) -> ConnState {
    lock(&inner.downloads)
        .get(item)
        .map(DownloadHandle::current_path)
        .unwrap_or(ConnState::Offline)
}

fn set_state(
    inner: &Inner,
    item: &ItemId,
    state: FileState,
    error: Option<(ErrorCode, &str)>,
    done: u64,
    total: u64,
) {
    let (code, message) = match error {
        Some((code, message)) => (Some(code), (!message.is_empty()).then_some(message)),
        None => (None, None),
    };
    if let Err(e) = inner.store.set_file_state(item, state, code, message) {
        warn!("cannot update file state: {e}");
    }
    inner.emit(Event::TransferProgress {
        item: *item,
        state,
        bytes_done: done,
        total,
        path: download_path(inner, item),
    });
    inner.emit(Event::TimelineChanged { item: Some(*item) });
}

/// Starts a download task for `item` unless one is already running.
pub(crate) fn start_download(inner: &Arc<Inner>, item: ItemId) -> Result<()> {
    if inner.shutdown.is_cancelled() {
        return Err(Error::Shutdown);
    }
    let meta = inner
        .store
        .file_meta(&item)?
        .filter(|m| !m.deleted)
        .ok_or_else(|| Error::NotFound(format!("file item {item}")))?;
    let row = inner
        .store
        .file(&item)?
        .ok_or_else(|| Error::NotFound(format!("file item {item}")))?;
    match row.state {
        FileState::Local => {
            return Err(Error::InvalidState(
                "this device is the source of the file".into(),
            ))
        }
        FileState::Done => {
            let present = row.local_path.as_ref().is_some_and(|p| p.is_file());
            if present {
                return Err(Error::InvalidState("the file is already downloaded".into()));
            }
        }
        _ => {}
    }
    if item.author == inner.me {
        return Err(Error::InvalidState(
            "this device is the source of the file".into(),
        ));
    }
    let mut downloads = lock(&inner.downloads);
    if downloads.contains_key(&item) {
        return Ok(());
    }
    let handle = DownloadHandle {
        id: inner.next_id(),
        cancel: inner.shutdown.child_token(),
        discard: Arc::new(AtomicBool::new(false)),
        path: Arc::new(AtomicU8::new(0)),
    };
    let task = DownloadTask {
        inner: inner.clone(),
        item,
        meta,
        handle_id: handle.id,
        cancel: handle.cancel.clone(),
        discard: handle.discard.clone(),
        path: handle.path.clone(),
    };
    downloads.insert(item, handle);
    drop(downloads);
    // A new attempt starts with a clean slate regarding earlier answers only
    // if the previous run ended; a pending "wait for direct" stays.
    set_state(
        inner,
        &item,
        FileState::Queued,
        None,
        row.bytes_done,
        task.meta.size,
    );
    inner.rt.spawn(task.run());
    Ok(())
}

/// Stops the download of `item` (cancelled by the user, or the item was
/// deleted): the partial file is discarded and the item returns to
/// `Remote`. Returns whether a task was running.
pub(crate) fn cancel_download(inner: &Inner, item: &ItemId) -> bool {
    match lock(&inner.downloads).remove(item) {
        Some(handle) => {
            handle.discard.store(true, Ordering::Relaxed);
            handle.cancel.cancel();
            true
        }
        None => false,
    }
}

/// Discards every running download (the circle changed).
pub(crate) fn cancel_all_downloads(inner: &Inner) {
    for (_, handle) in lock(&inner.downloads).drain() {
        handle.discard.store(true, Ordering::Relaxed);
        handle.cancel.cancel();
    }
}

/// Stops every download task but keeps partial files and states, so the
/// downloads continue at the next start.
pub(crate) fn stop_all_downloads(inner: &Inner) {
    for (_, handle) in lock(&inner.downloads).drain() {
        handle.cancel.cancel();
    }
}

/// Restarts downloads that were running when the node last stopped.
pub(crate) fn resume_downloads(inner: &Arc<Inner>) {
    let items = match inner.store.active_files() {
        Ok(items) => items,
        Err(e) => {
            warn!("cannot list unfinished downloads: {e}");
            return;
        }
    };
    for item in items {
        if let Err(e) = start_download(inner, item) {
            debug!(item = %item, "download not resumed: {e}");
            let _ = inner
                .store
                .set_file_state(&item, FileState::Remote, None, None);
        }
    }
}

/// Records the answer to a relay confirmation and wakes the download.
pub(crate) fn confirm_relay(inner: &Inner, item: ItemId, allow: bool) -> Result<()> {
    if inner.store.file(&item)?.is_none() {
        return Err(Error::NotFound(format!("file item {item}")));
    }
    let choice = if allow {
        RelayChoice::Allow
    } else {
        RelayChoice::Wait
    };
    inner.store.set_relay_choice(&item, choice)?;
    inner.bump_policy();
    Ok(())
}

enum FetchError {
    /// This peer does not hold the file.
    NotFound,
    /// The source says the file changed or is gone.
    SourceUnavailable,
    Cancelled,
    HashMismatch,
    /// Connection level trouble; trying again later can work.
    Transient(String),
    /// Local failure (disk full, permissions): retrying will not help.
    Fatal(Error),
}

impl From<std::io::Error> for FetchError {
    fn from(e: std::io::Error) -> Self {
        FetchError::Fatal(Error::Io(e.to_string()))
    }
}

fn part_path_for(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".");
    name.push(PART_EXTENSION);
    target.with_file_name(name)
}

/// Picks a free target name inside the download directory and reserves it
/// by creating `<target>.fbpart`.
fn allocate_part(download_dir: &Path, meta: &FileMeta) -> Result<PathBuf> {
    let dir = sanitize::target_dir(download_dir, meta.rel_path.as_deref());
    let name = sanitize::sanitize_file_name(&meta.name);
    if !sanitize::is_inside(download_dir, &dir.join(&name)) {
        return Err(Error::Io(
            "refusing to write outside the download directory".into(),
        ));
    }
    fs::create_dir_all(&dir)?;
    for index in 0..10_000u32 {
        let candidate = dir.join(sanitize::numbered_name(&name, index));
        if candidate.symlink_metadata().is_ok() {
            continue;
        }
        let part = part_path_for(&candidate);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
        {
            Ok(_) => return Ok(part),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(
        "no free file name in the download directory".into(),
    ))
}

/// Moves a verified partial file to its final name without ever replacing
/// an existing file: the final name is claimed with `create_new` first.
fn finalize_part(part: &Path) -> Result<PathBuf> {
    let dir = part
        .parent()
        .ok_or_else(|| Error::Io("partial file has no directory".into()))?;
    let base = part
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::Io("partial file has no usable name".into()))?
        .to_string();
    for index in 0..10_000u32 {
        let candidate = dir.join(sanitize::numbered_name(&base, index));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(placeholder) => {
                drop(placeholder);
                if let Err(e) = fs::rename(part, &candidate) {
                    let _ = fs::remove_file(&candidate);
                    return Err(e.into());
                }
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(
        "no free file name in the download directory".into(),
    ))
}

struct DownloadTask {
    inner: Arc<Inner>,
    item: ItemId,
    meta: FileMeta,
    handle_id: u64,
    cancel: CancellationToken,
    discard: Arc<AtomicBool>,
    path: Arc<AtomicU8>,
}

enum End {
    Done,
    Stopped,
    Failed(FileState, Option<String>, ErrorCode),
}

impl DownloadTask {
    async fn run(self) {
        // Counted until the task has let go of its files (see shutdown).
        let _io = Busy::new(&self.inner.io_busy);
        let end = self.drive().await;
        let inner = &self.inner;
        let total = self.meta.size;
        // Only clean up the registry entry if it is still ours.
        {
            let mut downloads = lock(&inner.downloads);
            if downloads
                .get(&self.item)
                .is_some_and(|h| h.id == self.handle_id)
            {
                downloads.remove(&self.item);
            }
        }
        match end {
            End::Done => {}
            End::Stopped => {
                if self.discard.load(Ordering::Relaxed) {
                    if let Ok(Some(row)) = inner.store.file(&self.item) {
                        if let Some(part) = row.part_path {
                            let _ = fs::remove_file(part);
                        }
                        let _ = inner.store.set_file_part(&self.item, None, 0);
                        let _ = inner.store.set_relay_choice(&self.item, RelayChoice::Unset);
                        set_state(inner, &self.item, FileState::Remote, None, 0, total);
                    }
                }
            }
            End::Failed(state, message, code) => {
                let done = inner
                    .store
                    .file(&self.item)
                    .ok()
                    .flatten()
                    .map(|r| r.bytes_done)
                    .unwrap_or(0);
                set_state(
                    inner,
                    &self.item,
                    state,
                    Some((code, message.as_deref().unwrap_or(""))),
                    done,
                    total,
                );
                inner.emit_error(
                    code,
                    message.unwrap_or_else(|| "download failed".into()),
                    Some(self.item),
                );
            }
        }
    }

    fn set_path(&self, path: ConnState) {
        self.path.store(path_code(path), Ordering::Relaxed);
    }

    fn current_path(&self) -> ConnState {
        match self.path.load(Ordering::Relaxed) {
            1 => ConnState::Relay,
            2 => ConnState::Direct,
            _ => ConnState::Offline,
        }
    }

    fn fail(e: Error) -> End {
        End::Failed(FileState::Failed, Some(e.to_string()), e.code())
    }

    /// Finds or creates the partial file.
    fn prepare_part(&self) -> Result<PathBuf> {
        let inner = &self.inner;
        let row = inner
            .store
            .file(&self.item)?
            .ok_or_else(|| Error::NotFound(format!("file item {}", self.item)))?;
        if let Some(part) = row.part_path {
            let usable = part.extension().is_some_and(|e| e == PART_EXTENSION)
                && part.symlink_metadata().is_ok_and(|m| m.is_file());
            if usable {
                return Ok(part);
            }
        }
        let download_dir = inner.settings().download_dir;
        fs::create_dir_all(&download_dir)?;
        let part = allocate_part(&download_dir, &self.meta)?;
        inner.store.set_file_part(&self.item, Some(&part), 0)?;
        Ok(part)
    }

    async fn drive(&self) -> End {
        let inner = &self.inner;
        let item = self.item;
        let total = self.meta.size;
        let part = match self.prepare_part() {
            Ok(p) => p,
            Err(e) => return Self::fail(e),
        };
        let mut conn_gen = inner.conn_gen.subscribe();
        let mut hash_failures = 0u32;
        let mut backoff = Duration::from_secs(1);
        loop {
            if self.cancel.is_cancelled() {
                return End::Stopped;
            }
            let Some(net) = inner.net() else {
                // The endpoint is restarting.
                tokio::select! {
                    _ = self.cancel.cancelled() => return End::Stopped,
                    _ = tokio::time::sleep(Duration::from_millis(300)) => continue,
                }
            };
            // The author first, then every other member that is connected
            // and may hold a complete copy.
            let members = match inner.store.active_members() {
                Ok(m) => m,
                Err(e) => return Self::fail(e),
            };
            let mut sources: Vec<DeviceId> = Vec::new();
            for m in &members {
                if m.device != inner.me && inner.peer_state(&m.device) != ConnState::Offline {
                    if m.device == item.author {
                        sources.insert(0, m.device);
                    } else {
                        sources.push(m.device);
                    }
                }
            }
            let mut author_unavailable = false;
            let mut retry_now = false;
            for source in sources {
                match self.fetch_from(&net, source, &part).await {
                    Ok(()) => return self.complete(&part),
                    Err(FetchError::Cancelled) => return End::Stopped,
                    Err(FetchError::NotFound) => {}
                    Err(FetchError::SourceUnavailable) => {
                        author_unavailable |= source == item.author;
                    }
                    Err(FetchError::HashMismatch) => {
                        warn!(item = %item, "received file failed the integrity check");
                        hash_failures += 1;
                        let _ = fs::write(&part, b"");
                        let _ = inner.store.set_file_progress(&item, 0);
                        if hash_failures >= 2 {
                            return End::Failed(
                                FileState::Failed,
                                Some(Error::HashMismatch.to_string()),
                                ErrorCode::HashMismatch,
                            );
                        }
                        retry_now = true;
                        break;
                    }
                    Err(FetchError::Transient(reason)) => {
                        debug!(item = %item, peer = %source.short(), "transfer interrupted: {reason}");
                    }
                    Err(FetchError::Fatal(e)) => return Self::fail(e),
                }
            }
            if retry_now {
                continue;
            }
            self.set_path(ConnState::Offline);
            if author_unavailable {
                return End::Failed(
                    FileState::SourceUnavailable,
                    None,
                    ErrorCode::SourceUnavailable,
                );
            }
            // Nobody reachable holds the file: wait for a peer to change
            // state, with a slow poll as a safety net.
            let done = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            if inner.store.file(&item).ok().flatten().map(|r| r.state)
                != Some(FileState::WaitingPeer)
            {
                set_state(inner, &item, FileState::WaitingPeer, None, done, total);
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return End::Stopped,
                _ = conn_gen.changed() => {
                    // Let the session settle (handshake, backlog) first.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    backoff = Duration::from_secs(1);
                }
                _ = tokio::time::sleep(backoff) => {
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
    }

    fn complete(&self, part: &Path) -> End {
        let inner = &self.inner;
        let total = self.meta.size;
        let hash = match inner.store.file(&self.item) {
            Ok(Some(row)) => row.hash,
            _ => None,
        };
        let Some(hash) = hash else {
            return Self::fail(Error::Storage("verified hash is missing".into()));
        };
        let final_path = match finalize_part(part) {
            Ok(p) => p,
            Err(e) => return Self::fail(e),
        };
        let mtime = fs::metadata(&final_path).map(|m| mtime_ns(&m)).unwrap_or(0);
        if let Err(e) = inner.store.set_file_done(
            &self.item,
            &final_path,
            total,
            mtime,
            &hash,
            self.current_path(),
        ) {
            return Self::fail(e);
        }
        info!(item = %self.item, "download complete");
        inner.emit(Event::TransferProgress {
            item: self.item,
            state: FileState::Done,
            bytes_done: total,
            total,
            path: self.current_path(),
        });
        inner.emit(Event::TimelineChanged {
            item: Some(self.item),
        });
        End::Done
    }

    fn relay_choice(&self) -> RelayChoice {
        self.inner
            .store
            .file(&self.item)
            .ok()
            .flatten()
            .map(|r| r.relay_choice)
            .unwrap_or(RelayChoice::Unset)
    }

    fn gate(&self, watch: &mut PolicyWatch) -> Gate {
        let inner = &self.inner;
        let path = watch.observe(inner);
        self.set_path(path);
        receiver_gate(
            inner.settings().relay_policy,
            path,
            self.meta.size,
            inner.cfg.tuning.relay_confirm_threshold,
            self.relay_choice(),
        )
    }

    /// Blocks until the policy allows pulling bytes. Releases the download
    /// slot while waiting so other downloads are not held up.
    ///
    /// The relay is often a passing state: a fresh connection starts on it
    /// and upgrades within moments, and an established one can drop to it
    /// briefly. While waiting nothing is read, so no file byte crosses the
    /// relay; the user is only asked once the path has stayed on the relay
    /// for `relay_grace`, and a waiting state is only shown once the wait
    /// becomes noticeable.
    async fn wait_for_gate(
        &self,
        watch: &mut PolicyWatch,
        permit: &mut Option<OwnedSemaphorePermit>,
        done: u64,
    ) -> std::result::Result<(), FetchError> {
        let inner = &self.inner;
        let total = self.meta.size;
        let grace = inner.cfg.tuning.relay_grace;
        let mut shown: Option<Gate> = None;
        loop {
            let gate = self.gate(watch);
            if gate == Gate::Open {
                break;
            }
            let waited = watch.on_relay_for();
            // What to show now, and when to look again at the latest.
            let (show, recheck) = if gate == Gate::NeedConfirm && waited < grace {
                (Gate::WaitDirect, Some(grace - waited))
            } else {
                (gate, None)
            };
            let notice = WAIT_NOTICE.min(grace);
            if show == Gate::WaitDirect && shown.is_none() && waited < notice {
                // Too short to mention yet.
                tokio::select! {
                    _ = self.cancel.cancelled() => return Err(FetchError::Cancelled),
                    _ = watch.changed() => {}
                    _ = tokio::time::sleep(notice - waited) => {}
                }
                continue;
            }
            if shown != Some(show) {
                shown = Some(show);
                permit.take();
                match show {
                    Gate::NeedConfirm => {
                        set_state(
                            inner,
                            &self.item,
                            FileState::NeedRelayConfirm,
                            None,
                            done,
                            total,
                        );
                        inner.emit(Event::RelayConfirmNeeded {
                            item: self.item,
                            size: total,
                        });
                    }
                    _ => set_state(
                        inner,
                        &self.item,
                        FileState::WaitingDirect,
                        None,
                        done,
                        total,
                    ),
                }
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return Err(FetchError::Cancelled),
                _ = watch.changed() => {}
                _ = tokio::time::sleep(recheck.unwrap_or(Duration::MAX)), if recheck.is_some() => {}
            }
            if *watch.path.borrow() == ConnState::Offline {
                return Err(FetchError::Transient(
                    "connection lost while waiting".into(),
                ));
            }
        }
        if permit.is_none() {
            *permit = Some(self.acquire_slot().await?);
        }
        Ok(())
    }

    async fn acquire_slot(&self) -> std::result::Result<OwnedSemaphorePermit, FetchError> {
        tokio::select! {
            _ = self.cancel.cancelled() => Err(FetchError::Cancelled),
            p = self.inner.download_slots.clone().acquire_owned() => {
                p.map_err(|_| FetchError::Cancelled)
            }
        }
    }

    /// One attempt to get the rest of the file from `source`.
    async fn fetch_from(
        &self,
        net: &Arc<Net>,
        source: DeviceId,
        part: &Path,
    ) -> std::result::Result<(), FetchError> {
        let inner = &self.inner;
        let item = self.item;
        let total = self.meta.size;
        let transient = |e: Error| FetchError::Transient(e.to_string());

        let mut permit = Some(self.acquire_slot().await?);
        let x = tokio::select! {
            _ = self.cancel.cancelled() => return Err(FetchError::Cancelled),
            r = xfer_conn(inner, net, &source) => r.map_err(transient)?,
        };
        let _in_use = x.hold();
        let mut watch = PolicyWatch::new(inner, x.path.clone());
        self.set_path(watch.path(inner));

        // What we already have decides the offset; it is hashed again so the
        // final check covers the whole file.
        let mut file = tokio::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(part)
            .await?;
        let mut offset = file.metadata().await?.len();
        if offset > total {
            file.set_len(0).await?;
            offset = 0;
        }
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0u8; CHUNK];
        {
            let mut left = offset;
            file.seek(SeekFrom::Start(0)).await?;
            while left > 0 {
                let want = left.min(CHUNK as u64) as usize;
                let n = file.read(&mut buf[..want]).await?;
                if n == 0 {
                    return Err(FetchError::Fatal(Error::Io(
                        "partial file is shorter than expected".into(),
                    )));
                }
                hasher.update(&buf[..n]);
                left -= n as u64;
            }
        }
        let mut done = offset;

        self.wait_for_gate(&mut watch, &mut permit, done).await?;

        let (mut send, mut recv) = x
            .conn
            .open_bi()
            .await
            .map_err(|e| FetchError::Transient(e.to_string()))?;
        let request = proto::XferRequest {
            author: item.author.as_bytes().to_vec(),
            seq: item.seq,
            offset,
        };
        write_frame(&mut send, &request).await.map_err(transient)?;
        let _ = send.finish();
        let header: proto::XferHeader = tokio::select! {
            _ = self.cancel.cancelled() => return Err(FetchError::Cancelled),
            h = read_frame_timeout(&mut recv, MAX_XFER_FRAME, HEADER_TIMEOUT) => h.map_err(transient)?,
        };
        match XferStatus::try_from(header.status).unwrap_or(XferStatus::Unspecified) {
            XferStatus::Ok => {}
            XferStatus::NotFound => return Err(FetchError::NotFound),
            XferStatus::SourceUnavailable => return Err(FetchError::SourceUnavailable),
            XferStatus::BadOffset => {
                file.set_len(0).await?;
                return Err(FetchError::Transient("offset refused; restarting".into()));
            }
            XferStatus::Busy | XferStatus::Unspecified => {
                return Err(FetchError::Transient("peer is busy".into()))
            }
        }
        if header.size != total {
            // The file no longer matches what was announced.
            return Err(FetchError::SourceUnavailable);
        }

        set_state(inner, &item, FileState::Downloading, None, done, total);
        let mut last_event = Instant::now();
        let mut last_save = Instant::now();
        let mut left = total - offset;
        while left > 0 {
            if self.gate(&mut watch) != Gate::Open {
                // Stop reading: flow control pauses the sender. The stream
                // stays open and continues when the gate opens again.
                let _ = inner.store.set_file_progress(&item, done);
                self.wait_for_gate(&mut watch, &mut permit, done).await?;
                set_state(inner, &item, FileState::Downloading, None, done, total);
            }
            let want = left.min(CHUNK as u64) as usize;
            let n = tokio::select! {
                _ = self.cancel.cancelled() => {
                    let _ = file.flush().await;
                    let _ = inner.store.set_file_progress(&item, done);
                    return Err(FetchError::Cancelled);
                }
                r = recv.read(&mut buf[..want]) => r,
            };
            let n = match n {
                Ok(Some(n)) => n,
                Ok(None) => {
                    let _ = file.flush().await;
                    let _ = inner.store.set_file_progress(&item, done);
                    return Err(FetchError::Transient("stream ended early".into()));
                }
                Err(e) => {
                    let _ = file.flush().await;
                    let _ = inner.store.set_file_progress(&item, done);
                    return Err(FetchError::Transient(e.to_string()));
                }
            };
            file.write_all(&buf[..n]).await?;
            hasher.update(&buf[..n]);
            left -= n as u64;
            done += n as u64;
            if last_event.elapsed() >= PROGRESS_EVENT_INTERVAL {
                last_event = Instant::now();
                self.set_path(watch.path(inner));
                inner.emit(Event::TransferProgress {
                    item,
                    state: FileState::Downloading,
                    bytes_done: done,
                    total,
                    path: self.current_path(),
                });
            }
            if last_save.elapsed() >= PROGRESS_SAVE_INTERVAL {
                last_save = Instant::now();
                // Make the bytes durable before recording them as received.
                file.flush().await?;
                let _ = inner.store.set_file_progress(&item, done);
            }
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        let _ = inner.store.set_file_progress(&item, done);

        let trailer: proto::XferTrailer = tokio::select! {
            _ = self.cancel.cancelled() => return Err(FetchError::Cancelled),
            t = read_frame_timeout(&mut recv, MAX_XFER_FRAME, TRAILER_TIMEOUT) => t.map_err(transient)?,
        };
        let _ = recv.stop(0u32.into());
        let hash = *hasher.finalize().as_bytes();
        if trailer.blake3.as_slice() != hash.as_slice() {
            return Err(FetchError::HashMismatch);
        }
        inner
            .store
            .set_file_hash(&item, &hash)
            .map_err(FetchError::Fatal)?;
        drop(permit);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn receiver_gate_follows_the_design_table() {
        use ConnState::{Direct, Relay};
        use RelayChoice::{Allow, Unset, Wait};
        use RelayPolicy::{Default, DirectOnly};
        let t = 20 * MB;
        // A direct path is always fine.
        for policy in [Default, DirectOnly, RelayPolicy::Offline] {
            assert_eq!(
                receiver_gate(policy, Direct, 100 * MB, t, Unset),
                Gate::Open
            );
        }
        // Default: small files use the relay, large ones ask first.
        assert_eq!(receiver_gate(Default, Relay, t - 1, t, Unset), Gate::Open);
        assert_eq!(
            receiver_gate(Default, Relay, t, t, Unset),
            Gate::NeedConfirm
        );
        assert_eq!(receiver_gate(Default, Relay, t, t, Allow), Gate::Open);
        assert_eq!(receiver_gate(Default, Relay, t, t, Wait), Gate::WaitDirect);
        // DirectOnly: never over the relay, whatever the size or answer.
        assert_eq!(
            receiver_gate(DirectOnly, Relay, 1, t, Unset),
            Gate::WaitDirect
        );
        assert_eq!(
            receiver_gate(DirectOnly, Relay, 1, t, Allow),
            Gate::WaitDirect
        );
        // A lost connection is not held at the gate; the read fails instead.
        assert_eq!(
            receiver_gate(DirectOnly, ConnState::Offline, t, t, Unset),
            Gate::Open
        );
    }

    #[test]
    fn sender_gate_only_blocks_direct_only_on_relay() {
        use ConnState::{Direct, Relay};
        assert_eq!(
            sender_gate(RelayPolicy::DirectOnly, Relay),
            Gate::WaitDirect
        );
        assert_eq!(sender_gate(RelayPolicy::DirectOnly, Direct), Gate::Open);
        assert_eq!(sender_gate(RelayPolicy::Default, Relay), Gate::Open);
        assert_eq!(sender_gate(RelayPolicy::Offline, Relay), Gate::Open);
    }

    fn meta(name: &str, rel: Option<&str>) -> FileMeta {
        FileMeta {
            name: name.into(),
            size: 3,
            rel_path: rel.map(str::to_owned),
            deleted: false,
        }
    }

    #[test]
    fn part_files_get_unique_names_and_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.txt"), b"existing").unwrap();

        let p1 = allocate_part(root, &meta("a.txt", None)).unwrap();
        assert_eq!(p1, root.join("a (1).txt.fbpart"));
        // A second download of the same name while the first is running.
        let p2 = allocate_part(root, &meta("a.txt", None)).unwrap();
        assert_eq!(p2, root.join("a (2).txt.fbpart"));

        fs::write(&p1, b"one").unwrap();
        let f1 = finalize_part(&p1).unwrap();
        assert_eq!(f1, root.join("a (1).txt"));
        assert!(!p1.exists());

        // Somebody created the target of p2 in the meantime.
        fs::write(root.join("a (2).txt"), b"other").unwrap();
        fs::write(&p2, b"two").unwrap();
        let f2 = finalize_part(&p2).unwrap();
        assert_eq!(f2, root.join("a (2) (1).txt"));
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"existing");
        assert_eq!(fs::read(root.join("a (2).txt")).unwrap(), b"other");
        assert_eq!(fs::read(&f1).unwrap(), b"one");
        assert_eq!(fs::read(&f2).unwrap(), b"two");
    }

    #[test]
    fn hostile_names_stay_inside_the_download_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dl");
        fs::create_dir_all(&root).unwrap();
        for (name, rel) in [
            ("../../escape.txt", None),
            ("..\\..\\escape.txt", None),
            ("/etc/passwd", None),
            ("C:\\Windows\\win.ini", None),
            ("x.txt", Some("../../../outside/x.txt")),
            ("x.txt", Some("/abs/dir/x.txt")),
            ("x.txt", Some("..\\..\\outside\\x.txt")),
            ("NUL", None),
            ("..", None),
            ("", Some("")),
        ] {
            let part = allocate_part(&root, &meta(name, rel)).unwrap();
            assert!(part.starts_with(&root), "{name:?} {rel:?} -> {part:?}");
            assert!(part.extension().is_some_and(|e| e == PART_EXTENSION));
            let done = finalize_part(&part).unwrap();
            assert!(done.starts_with(&root), "{name:?} {rel:?} -> {done:?}");
        }
        // Nothing was created next to the download directory.
        let siblings: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(siblings, vec![std::ffi::OsString::from("dl")]);
    }

    #[test]
    fn folder_structure_is_recreated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let part = allocate_part(root, &meta("c.bin", Some("photos/2024/c.bin"))).unwrap();
        assert_eq!(part, root.join("photos").join("2024").join("c.bin.fbpart"));
    }

    #[test]
    fn collect_expands_folders_with_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("album");
        fs::create_dir_all(root.join("sub/deep")).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join("sub/b.jpg"), b"bb").unwrap();
        fs::write(root.join("sub/deep/c.bin"), b"ccc").unwrap();
        let single = dir.path().join("single.pdf");
        fs::write(&single, b"dddd").unwrap();

        let entries = collect_files(&[root.clone(), single.clone()]).unwrap();
        let mut seen: Vec<(String, u64, Option<String>, String)> = entries
            .iter()
            .map(|(body, _)| match body {
                OpBody::File {
                    name,
                    size,
                    rel_path,
                    mime,
                    ..
                } => (name.clone(), *size, rel_path.clone(), mime.clone()),
                other => panic!("unexpected body {other:?}"),
            })
            .collect();
        seen.sort();
        assert_eq!(
            seen,
            vec![
                (
                    "a.txt".into(),
                    1,
                    Some("album/a.txt".into()),
                    "text/plain".into()
                ),
                (
                    "b.jpg".into(),
                    2,
                    Some("album/sub/b.jpg".into()),
                    "image/jpeg".into()
                ),
                (
                    "c.bin".into(),
                    3,
                    Some("album/sub/deep/c.bin".into()),
                    "application/octet-stream".into()
                ),
                ("single.pdf".into(), 4, None, "application/pdf".into()),
            ]
        );
        // All four share one batch id; sources point at the real files.
        let batches: std::collections::BTreeSet<_> = entries
            .iter()
            .map(|(body, _)| match body {
                OpBody::File { batch_id, .. } => batch_id.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(batches.len(), 1);
        assert!(batches.iter().next().unwrap().is_some());
        for (_, source) in &entries {
            let source = source.as_ref().unwrap();
            assert!(source.path.is_absolute());
            assert_eq!(fs::metadata(&source.path).unwrap().len(), source.size);
        }

        // A single file has neither batch nor relative path.
        let one = collect_files(&[single]).unwrap();
        assert!(matches!(
            &one[0].0,
            OpBody::File {
                batch_id: None,
                rel_path: None,
                ..
            }
        ));
        assert!(collect_files(&[dir.path().join("missing")]).is_err());
    }
}
