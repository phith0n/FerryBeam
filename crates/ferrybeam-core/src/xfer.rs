//! File transfer (`ferrybeam/xfer/3`).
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
    io::SeekFrom,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::{watch, OwnedSemaphorePermit, Semaphore},
};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::SlowFiles;
use crate::{
    disk,
    error::{Error, ErrorCode, Result},
    msg::MsgBody,
    net::{self, Net},
    node::{lock, Inner, MAX_FILES_PER_SEND},
    pair::Busy,
    proto::{self, XferPolicy, XferStatus},
    sanitize,
    store::{FileMeta, FileRow, LocalSource, RelayChoice},
    sys::{
        fs, quarantine, task,
        time::{self, Instant},
    },
    types::{ConnState, DeviceId, Event, FileState, ItemId, RelayPolicy, Upload, UploadState},
    wifi_link_mgr::Usage,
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
/// How long the sending side waits for its path to leave the relay before
/// it tells the receiver to wait.
const SENDER_SETTLE: Duration = Duration::from_secs(2);
/// How often a receiver asks again while the sender holds a file back.
const HOLD_RETRY: Duration = Duration::from_millis(1500);
/// Largest data frame accepted.
const MAX_DATA_FRAME: usize = 1024 * 1024;
/// A download that has to wait for a direct path says so only after this
/// long, so a short hiccup does not flash a waiting state.
const WAIT_NOTICE: Duration = Duration::from_secs(1);
/// Idle transfer connections are closed after this long.
const XFER_IDLE: Duration = Duration::from_secs(30);
/// Stream reset code used when the source changed mid-transfer.
const RESET_SOURCE_CHANGED: u32 = 1;

// ---------------------------------------------------------------- sending

/// What the core records of a file to tell later whether it changed: its
/// modification time where the system keeps one worth comparing.
pub(crate) fn mtime_ns(meta: &fs::Metadata) -> i64 {
    fs::change_stamp(meta)
}

fn file_entry(
    path: PathBuf,
    meta: &fs::Metadata,
    batch_id: Option<Vec<u8>>,
    rel_path: Option<String>,
) -> Result<(MsgBody, Option<LocalSource>)> {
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
    let body = MsgBody::File {
        name,
        size: meta.len(),
        mime,
        batch_id,
        rel_path,
        // Filled in by `collect_files` once the file has been read.
        blake3: [0; 32],
    };
    let source = LocalSource {
        path,
        size: meta.len(),
        mtime_ns: mtime_ns(meta),
    };
    Ok((body, Some(source)))
}

/// Progress of [`collect_files`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Preparing {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// BLAKE3 of a file, read in one pass. `seen` is called with the number of
/// bytes read so far.
///
/// Part of a blocking section (see `sys::task`): reading blocks.
async fn hash_file(
    path: &Path,
    seen: &mut (dyn FnMut(u64) + Send),
) -> std::io::Result<([u8; 32], u64)> {
    use std::io::Read;
    let mut file = fs::open_blocking(path).await?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
        seen(total);
        task::breathe().await;
    }
    Ok((*hasher.finalize().as_bytes(), total))
}

/// Expands the paths given to `send_files` into file messages and reads
/// every file once to compute its content hash (part of the signed message).
/// Folders are walked recursively (symbolic links are skipped); their files
/// carry `rel_path = <folder name>/<sub dirs>/<file name>`.
///
/// A blocking section (see `sys::task`): reading the files blocks.
pub(crate) async fn collect_files(
    paths: &[PathBuf],
    progress: &mut (dyn FnMut(Preparing) + Send),
) -> Result<Vec<(MsgBody, Option<LocalSource>)>> {
    let mut entries = scan_files(paths)?;
    let files_total = entries.len() as u64;
    let bytes_total: u64 = entries
        .iter()
        .filter_map(|(_, source)| source.as_ref().map(|s| s.size))
        .sum();
    let mut bytes_before = 0u64;
    progress(Preparing {
        files_done: 0,
        files_total,
        bytes_done: 0,
        bytes_total,
    });
    for (index, (body, source)) in entries.iter_mut().enumerate() {
        let (Some(source), MsgBody::File { blake3, .. }) = (source.as_ref(), body) else {
            continue;
        };
        let changed = || {
            Error::InvalidArgument(format!(
                "file changed while it was being read: {}",
                source.path.display()
            ))
        };
        let (hash, read) = hash_file(&source.path, &mut |n| {
            progress(Preparing {
                files_done: index as u64,
                files_total,
                bytes_done: (bytes_before + n).min(bytes_total),
                bytes_total,
            })
        })
        .await
        .map_err(|e| Error::Io(format!("cannot read {}: {e}", source.path.display())))?;
        // The entry must describe exactly the bytes that were hashed.
        let meta = fs::metadata(&source.path).map_err(|_| changed())?;
        if read != source.size || meta.len() != source.size || mtime_ns(&meta) != source.mtime_ns {
            return Err(changed());
        }
        *blake3 = hash;
        bytes_before += source.size;
        progress(Preparing {
            files_done: index as u64 + 1,
            files_total,
            bytes_done: bytes_before,
            bytes_total,
        });
    }
    Ok(entries)
}

/// Lists the files `send_files` was asked to send (no content is read).
fn scan_files(paths: &[PathBuf]) -> Result<Vec<(MsgBody, Option<LocalSource>)>> {
    let mut out = Vec::new();
    let mut metas = Vec::with_capacity(paths.len());
    for path in paths {
        let abs = fs::absolute(path)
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

/// This device's rules for file bytes on a slow line.
#[derive(Clone, Copy, Debug)]
struct SlowRule {
    policy: RelayPolicy,
    files: SlowFiles,
    /// Cap for the relay in use (a shared relay), if any.
    relay_cap: Option<u64>,
}

impl SlowRule {
    fn of(inner: &Inner) -> Self {
        let settings = inner.settings();
        Self {
            policy: settings.relay_policy,
            files: settings.slow_files,
            relay_cap: match settings.relay {
                crate::types::RelayChoice::Custom(_) => None,
                _ => inner.cfg.tuning.shared_relay_file_cap,
            },
        }
    }

    /// Nothing of a `size` byte file goes over the slow line `path` here,
    /// whatever the user answers: the setting says never, or `path` is a
    /// relay that is not used (`Offline`; one can still exist for a moment
    /// after the setting was saved) or that the file is too large for.
    fn refuses(&self, path: ConnState, size: u64) -> bool {
        self.files == SlowFiles::Never
            || (path == ConnState::Relay
                && (self.policy == RelayPolicy::Offline
                    || self.relay_cap.is_some_and(|cap| size > cap)))
    }

    /// A `size` byte file may be pulled over the slow line `path`: within
    /// the limit, or the user agreed to that line.
    fn agrees(&self, path: ConnState, size: u64, choice: RelayChoice) -> bool {
        !self.refuses(path, size) && (self.files.within(size) || choice.allows(path))
    }

    /// What this device tells the sender about itself.
    fn wire(&self) -> XferPolicy {
        if self.files == SlowFiles::Never {
            XferPolicy::DirectOnly
        } else if self.policy == RelayPolicy::Offline {
            XferPolicy::NoRelay
        } else {
            XferPolicy::Default
        }
    }
}

/// May the receiver pull bytes of a `size` byte file over `path`?
fn receiver_gate(rule: SlowRule, path: ConnState, size: u64, choice: RelayChoice) -> Gate {
    if !path.is_slow() || rule.agrees(path, size, choice) {
        Gate::Open
    } else if rule.refuses(path, size) || choice == RelayChoice::Wait {
        Gate::WaitDirect
    } else {
        // No answer yet: ask. A yes holds for every slow line
        // (`confirm_relay` stores `AllowBoth`).
        Gate::NeedConfirm
    }
}

/// Decides, on the sending side, whether file bytes may leave over the
/// path the sender is on. The sender's path is the one the bytes actually
/// take, so this is the decision that counts. Either device can refuse the
/// line; otherwise the receiver must have agreed to it (`relay_ok` /
/// `bt_ok`: the file is within the receiver's limit, or its user said
/// yes). The size limit is the receiver's setting, not the sender's.
fn sender_hold(
    own: SlowRule,
    peer: XferPolicy,
    relay_ok: bool,
    bt_ok: bool,
    size: u64,
    path: ConnState,
) -> Option<XferStatus> {
    if !path.is_slow() {
        return None;
    }
    let peer_refuses = match peer {
        XferPolicy::Default => false,
        XferPolicy::DirectOnly => true,
        XferPolicy::NoRelay => path == ConnState::Relay,
    };
    if own.refuses(path, size) || peer_refuses {
        return Some(XferStatus::WaitDirect);
    }
    // The receiver's yes for the line this side is on.
    let agreed = match path {
        ConnState::Bluetooth => bt_ok,
        _ => relay_ok,
    };
    (!agreed).then_some(XferStatus::NeedConfirm)
}

fn path_code(path: ConnState) -> i32 {
    match path {
        ConnState::Relay => proto::XferPath::Relay as i32,
        ConnState::Bluetooth => proto::XferPath::Bluetooth as i32,
        ConnState::Direct => proto::XferPath::Direct as i32,
        ConnState::Offline => proto::XferPath::Unknown as i32,
    }
}

/// Tag of a data frame: the path the sender is on (0 ends the data).
fn path_tag(path: ConnState) -> u8 {
    match path {
        ConnState::Relay => 2,
        ConnState::Bluetooth => 3,
        _ => 1,
    }
}

/// The slow line a sender that holds a file back says it is on, if it
/// names one.
fn slow_path_from_code(code: i32) -> Option<ConnState> {
    match proto::XferPath::try_from(code) {
        Ok(proto::XferPath::Relay) => Some(ConnState::Relay),
        Ok(proto::XferPath::Bluetooth) => Some(ConnState::Bluetooth),
        _ => None,
    }
}

/// Notes that the user is asked about the slow line `line`, and says
/// whether that was already the line last asked about.
fn asked_about(asked: &AtomicU8, line: ConnState) -> bool {
    let atom = path_atom(line);
    asked.swap(atom, Ordering::Relaxed) == atom
}

/// An unknown tag (a newer sender) counts as the relay, the stricter line.
fn path_from_tag(tag: u8) -> ConnState {
    match tag {
        1 => ConnState::Direct,
        3 => ConnState::Bluetooth,
        _ => ConnState::Relay,
    }
}

/// The relay is often a passing state (see `relay_grace`): gives the path a
/// moment to leave it before the sender tells the receiver to wait.
async fn settled_hold(
    watch: &mut PolicyWatch,
    hold: &(dyn Fn(&PolicyWatch) -> Option<XferStatus> + Sync),
) -> Option<XferStatus> {
    hold(watch)?;
    let deadline = time::Instant::now() + SENDER_SETTLE;
    loop {
        tokio::select! {
            _ = time::sleep_until(deadline) => return hold(watch),
            _ = watch.changed() => {
                hold(watch)?;
            }
        }
    }
}

/// Receivers for everything a policy decision depends on.
struct PolicyWatch {
    path: watch::Receiver<ConnState>,
    policy: watch::Receiver<u64>,
    path_override: watch::Receiver<Option<ConnState>>,
    /// Since when the path has been the relay without interruption, as seen
    /// by [`PolicyWatch::observe`].
    slow_since: Option<Instant>,
}

impl PolicyWatch {
    fn new(inner: &Inner, path: watch::Receiver<ConnState>) -> Self {
        Self {
            path,
            policy: inner.policy_gen.subscribe(),
            path_override: inner.path_override.subscribe(),
            slow_since: None,
        }
    }

    fn path(&self, inner: &Inner) -> ConnState {
        effective_path(inner, *self.path.borrow())
    }

    /// Like [`PolicyWatch::path`], and keeps track of how long the path has
    /// been the relay.
    fn observe(&mut self, inner: &Inner) -> ConnState {
        let path = self.path(inner);
        if path.is_slow() {
            self.slow_since.get_or_insert_with(Instant::now);
        } else {
            self.slow_since = None;
        }
        path
    }

    /// How long the path has been the relay without interruption.
    fn on_slow_for(&self) -> Duration {
        self.slow_since.map(|t| t.elapsed()).unwrap_or_default()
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
    usage: Arc<Usage>,
    /// The Wi-Fi link it is on (0: none, the main endpoint).
    pub route: u64,
}

impl std::fmt::Debug for XferConn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XferConn")
            .field("route", &self.route)
            .finish_non_exhaustive()
    }
}

impl XferConn {
    pub fn new(rt: &task::Spawner, conn: Connection, usage: Arc<Usage>, route: u64) -> Self {
        Self {
            path: net::watch_paths(rt, &conn),
            conn,
            usage,
            route,
        }
    }
}

/// Returns the transfer connection to `peer`: that of the Wi-Fi link while
/// one is ready, otherwise one on the main endpoint, dialed if necessary.
async fn xfer_conn(inner: &Arc<Inner>, net: &Arc<Net>, peer: &DeviceId) -> Result<XferConn> {
    loop {
        if let Some(x) = inner.wifi_link.conn(peer) {
            return Ok(x);
        }
        tokio::select! {
            x = main_conn(inner, net, peer) => {
                // A link may have become ready in the meantime.
                if x.is_err() || inner.wifi_link.conn(peer).is_none() {
                    return x;
                }
            }
            _ = inner.wifi_link.wait_ready(peer) => {}
        }
    }
}

/// Closes the transfer connection this device made to `peer` on the main
/// endpoint. Downloads on it carry on over the connection they get next.
pub(crate) async fn drop_connection(inner: &Inner, peer: &DeviceId) {
    let cell = lock(&inner.peers).get(peer).map(|s| s.xfer.clone());
    if let Some(cell) = cell {
        if let Some(x) = cell.lock().await.take() {
            x.conn.close(CLOSE_OK.into(), b"");
        }
    }
}

/// The transfer connection to `peer` on the main endpoint.
async fn main_conn(inner: &Arc<Inner>, net: &Arc<Net>, peer: &DeviceId) -> Result<XferConn> {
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
    let conn = time::timeout(
        inner.cfg.tuning.dial_timeout,
        net.endpoint.connect(addr, ALPN_XFER),
    )
    .await
    .map_err(|_| Error::Network("connection attempt timed out".into()))?
    .map_err(|e| Error::Network(e.to_string()))?;
    let x = XferConn::new(&inner.rt, conn, Usage::new(), 0);
    *guard = Some(x.clone());
    Ok(x)
}

/// Closes outgoing transfer connections nobody has used for a while and
/// forgets incoming ones that are closed.
pub(crate) async fn idle_janitor(weak: Weak<Inner>, cancel: CancellationToken) {
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = time::sleep(XFER_IDLE / 2) => {}
        }
        let Some(inner) = weak.upgrade() else {
            return;
        };
        for slot in lock(&inner.peers).values_mut() {
            slot.incoming.retain(|(_, c)| c.close_reason().is_none());
            if let Ok(mut guard) = slot.xfer.try_lock() {
                let idle = guard
                    .as_ref()
                    .is_some_and(|x| x.usage.idle().is_some_and(|t| t > XFER_IDLE));
                if idle {
                    if let Some(x) = guard.take() {
                        x.conn.close(CLOSE_OK.into(), b"idle");
                    }
                }
            }
        }
    }
}

/// Test hook: asks `source` for the file of `item` (from the start) and
/// returns its answer, without downloading anything.
#[cfg(feature = "test-utils")]
pub(crate) async fn debug_request(
    inner: &Arc<Inner>,
    source: DeviceId,
    item: ItemId,
) -> Result<XferStatus> {
    let net = inner.net().ok_or(Error::Shutdown)?;
    let x = xfer_conn(inner, &net, &source).await?;
    let _in_use = x.usage.hold();
    let (mut send, mut recv) = x
        .conn
        .open_bi()
        .await
        .map_err(|e| Error::Network(e.to_string()))?;
    let request = proto::XferRequest {
        author: item.author.as_bytes().to_vec(),
        seq: item.seq,
        offset: 0,
        policy: XferPolicy::Default as i32,
        relay_ok: true,
        bt_ok: true,
    };
    write_frame(&mut send, &request).await?;
    let _ = send.finish();
    let header: proto::XferHeader =
        read_frame_timeout(&mut recv, MAX_XFER_FRAME, HEADER_TIMEOUT).await?;
    let _ = recv.stop(0u32.into());
    Ok(XferStatus::try_from(header.status).unwrap_or(XferStatus::Unspecified))
}

/// Accept side of a transfer connection: serves file requests of a member.
pub(crate) async fn serve_connection(inner: Arc<Inner>, net: Arc<Net>, conn: Connection) {
    let remote = DeviceId::from(conn.remote_id());
    let registered = match inner.store.is_active_member(&remote) {
        Ok(true) => {
            let mut peers = lock(&inner.peers);
            match peers.get_mut(&remote) {
                Some(slot) => {
                    slot.incoming.push((Instant::now(), conn.clone()));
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
    serve_streams(inner, net.cancel.clone(), conn, None).await;
}

/// Serves the file requests the other side of a transfer connection makes
/// on it, until the connection ends or `cancel`. Which side dialed makes no
/// difference. Every request counts as a user in `usage`.
pub(crate) async fn serve_streams(
    inner: Arc<Inner>,
    cancel: CancellationToken,
    conn: Connection,
    usage: Option<Arc<Usage>>,
) {
    let remote = DeviceId::from(conn.remote_id());
    let path = net::watch_paths(&inner.rt, &conn);
    let rt = inner.rt.clone();
    let slots = Arc::new(Semaphore::new(MAX_STREAMS_PER_CONN));
    loop {
        let accepted = tokio::select! {
            _ = cancel.cancelled() => break,
            s = conn.accept_bi() => s,
        };
        let Ok((send, recv)) = accepted else {
            break;
        };
        let permit = slots.clone().try_acquire_owned().ok();
        let inner = inner.clone();
        let path = path.clone();
        let in_use = usage.as_ref().map(|u| u.hold());
        rt.spawn(async move {
            let _in_use = in_use;
            if let Err(e) = serve_stream(&inner, remote, send, recv, path, permit).await {
                debug!(peer = %remote.short(), "file request ended: {e}");
            }
        });
    }
}

/// Decides whether this device can serve `id` to `remote` (an active
/// member), and from which file ("Where the bytes come from" in
/// `docs/architecture/file-transfer.md`): the message is
/// held here (not deleted), `remote` is one of its recipients, and this
/// device is its author with a valid source or holds a complete, verified,
/// unchanged copy. Whatever fails, the answer is the same `NotFound`: a
/// device that is not a recipient cannot tell whether the message exists.
fn servable(
    inner: &Inner,
    id: &ItemId,
    remote: &DeviceId,
) -> Result<std::result::Result<(PathBuf, FileRow, u64), XferStatus>> {
    let Some(meta) = inner.store.file_meta(id)? else {
        return Ok(Err(XferStatus::NotFound));
    };
    let recipients = inner.store.file_recipients(id)?.unwrap_or_default();
    if !recipients.contains(remote) {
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
    info!(item = %id.short(), "source file changed or missing; marking unavailable");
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
        path: proto::XferPath::Unknown as i32,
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
    let (path, row, size) = match servable(inner, &id, &remote)? {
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
    // Content is always checked against the hash in the signed entry.
    let Some(content_hash) = inner.store.file_meta(&id)?.and_then(|m| m.blake3) else {
        write_frame(&mut send, &reply(XferStatus::NotFound, 0)).await?;
        let _ = send.finish();
        return Ok(());
    };
    let mut watch = PolicyWatch::new(inner, path_rx);
    // An unknown policy value (newer peer) is treated as the strictest.
    let peer_policy = XferPolicy::try_from(request.policy).unwrap_or(XferPolicy::DirectOnly);
    let hold = |watch: &PolicyWatch| {
        sender_hold(
            SlowRule::of(inner),
            peer_policy,
            request.relay_ok,
            request.bt_ok,
            size,
            watch.path(inner),
        )
    };
    if let Some(status) = settled_hold(&mut watch, &hold).await {
        let mut header = reply(status, size);
        header.path = path_code(watch.path(inner));
        write_frame(&mut send, &header).await?;
        let _ = send.finish();
        return Ok(());
    }
    let mut file = match fs::File::open(&path).await {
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
    let mut header = reply(XferStatus::Ok, size);
    header.path = path_code(watch.path(inner));
    write_frame(&mut send, &header).await?;
    if request.offset > 0 {
        file.seek(SeekFrom::Start(request.offset)).await?;
    }

    // Data frames: one byte naming the path this chunk leaves on, a length,
    // the bytes. A zero byte ends the data; the trailer follows.
    let mut buf = vec![0u8; CHUNK];
    let mut left = size - request.offset;
    let mut upload =
        UploadTracker::start(inner, id, remote, request.offset, size, watch.path(inner));
    let mut held = None;
    while left > 0 {
        // Deleted or withdrawn here meanwhile: nothing more of it goes out.
        if upload.stopped() {
            let _ = send.reset(RESET_SOURCE_CHANGED.into());
            return Err(Error::NotFound(format!("file item {id} was deleted")));
        }
        // The policy is checked for every chunk against the path the bytes
        // would leave on now.
        if hold(&watch).is_some() {
            if let Some(status) = settled_hold(&mut watch, &hold).await {
                held = Some(status);
                break;
            }
        }
        let want = left.min(CHUNK as u64) as usize;
        #[cfg(feature = "test-utils")]
        if let Some(limit) = &inner.cfg.test.send_limit {
            let end = size - left + want as u64;
            while end > limit.load(Ordering::Relaxed) && !upload.stopped() {
                tokio::select! {
                    _ = inner.shutdown.cancelled() => return Err(Error::Shutdown),
                    _ = time::sleep(Duration::from_millis(10)) => {}
                }
            }
            if upload.stopped() {
                continue;
            }
        }
        let n = file.read(&mut buf[..want]).await?;
        if n == 0 {
            break;
        }
        let path_now = watch.path(inner);
        let mut head = [0u8; 5];
        head[0] = path_tag(path_now);
        head[1..].copy_from_slice(&(n as u32).to_be_bytes());
        let net = |e: iroh::endpoint::WriteError| Error::Network(e.to_string());
        send.write_all(&head).await.map_err(net)?;
        send.write_all(&buf[..n]).await.map_err(net)?;
        left -= n as u64;
        inner.bytes_served.fetch_add(n as u64, Ordering::Relaxed);
        upload.progress(size - left, path_now);
        #[cfg(feature = "test-utils")]
        if let Some(delay) = inner.cfg.test.send_chunk_delay {
            time::sleep(delay).await;
        }
    }
    send.write_all(&[0u8])
        .await
        .map_err(|e| Error::Network(e.to_string()))?;
    if let Some(status) = held {
        // Stopped by the relay policy: the receiver keeps what it has and
        // asks again (with the user's consent, or once the path is direct).
        write_frame(
            &mut send,
            &proto::XferTrailer {
                blake3: Vec::new(),
                status: status as i32,
                path: path_code(watch.path(inner)),
            },
        )
        .await?;
        let _ = send.finish();
        let _ = time::timeout(Duration::from_secs(5), send.stopped()).await;
        return Ok(());
    }
    // The file must still be what was announced.
    let still_same = left == 0
        && fs::metadata_async(&path)
            .await
            .is_ok_and(|m| m.len() == size && Some(mtime_ns(&m)) == row.src_mtime_ns);
    if !still_same {
        let _ = send.reset(RESET_SOURCE_CHANGED.into());
        if row.state == FileState::Local {
            mark_source_unavailable(inner, &id);
        }
        return Err(Error::SourceUnavailable);
    }
    write_frame(
        &mut send,
        &proto::XferTrailer {
            blake3: content_hash.to_vec(),
            status: XferStatus::Ok as i32,
            path: proto::XferPath::Unknown as i32,
        },
    )
    .await?;
    let _ = send.finish();
    // Keep the stream alive until the receiver has everything.
    let _ = time::timeout(TRAILER_TIMEOUT, send.stopped()).await;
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
    /// Set when the message was deleted or withdrawn here: stop serving.
    stop: Arc<AtomicBool>,
    last_event: Instant,
    finished: bool,
    /// For the log line: where this stream started, when, when it sent
    /// its last byte, and the [`path_bit`]s it sent on.
    offset: u64,
    started: Instant,
    last_byte: Instant,
    paths: u8,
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
        let stop = Arc::new(AtomicBool::new(false));
        lock(&inner.upload_stops).insert(info.upload_id, (item, stop.clone()));
        let now = Instant::now();
        let tracker = Self {
            inner: inner.clone(),
            info,
            stop,
            last_event: now,
            finished: false,
            offset,
            started: now,
            last_byte: now,
            paths: 0,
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
        self.last_byte = Instant::now();
        self.paths |= path_bit(path);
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

    /// The message was deleted or withdrawn here while this upload ran.
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Stops the uploads of `item` that are running (the message was deleted
/// or withdrawn here: nothing of it is served any more).
pub(crate) fn stop_uploads(inner: &Inner, item: &ItemId) {
    for (it, stop) in lock(&inner.upload_stops).values() {
        if it == item {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for UploadTracker {
    fn drop(&mut self) {
        lock(&self.inner.uploads).remove(&self.info.upload_id);
        lock(&self.inner.upload_stops).remove(&self.info.upload_id);
        let sent = self.info.bytes_sent - self.offset;
        info!(
            dir = "send",
            item = %self.info.item.short(),
            peer = %self.info.peer.short(),
            size = %human_bytes(self.info.total as f64),
            result = if self.finished { "done" } else { "interrupted" },
            took = ?Duration::from_millis(self.started.elapsed().as_millis() as u64),
            sent = %human_bytes(sent as f64),
            speed = %rate(sent, self.last_byte - self.started),
            paths = paths_str(self.paths),
            resumed_from = self.offset,
            "transfer ended"
        );
        if self.finished && self.info.item.author == self.inner.me {
            // The recipient has the whole file of this device's message.
            match self
                .inner
                .store
                .mark_file_done(&self.info.peer, self.info.item.seq)
            {
                Ok(changed) => self.inner.deliveries_changed(&changed),
                Err(e) => warn!("cannot record a delivered file: {e}"),
            }
        }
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
    /// Current transfer path, see [`path_atom`].
    path: Arc<AtomicU8>,
    /// The slow line the download was last held on (asked about, or shown
    /// as waiting), see [`path_atom`]; 0 before the first hold. A yes from
    /// the user is for this line.
    held_on: Arc<AtomicU8>,
    fetching: Arc<Mutex<Fetching>>,
}

/// What a download is getting, or waiting to get.
#[derive(Default)]
struct Fetching {
    source: Option<DeviceId>,
    /// Bytes of the file it still lacks.
    left: u64,
}

/// The members from whom at least `min` bytes of one file are still to come
/// over a slow line (running, or held back on one).
pub(crate) fn slow_sources(inner: &Inner, min: u64) -> std::collections::BTreeSet<DeviceId> {
    lock(&inner.downloads)
        .values()
        .filter(|d| d.current_path().is_slow())
        .filter_map(|d| {
            let f = lock(&d.fetching);
            f.source.filter(|_| f.left >= min)
        })
        .collect()
}

fn path_atom(state: ConnState) -> u8 {
    match state {
        ConnState::Offline => 0,
        ConnState::Relay => 1,
        ConnState::Direct => 2,
        ConnState::Bluetooth => 3,
    }
}

fn path_from_atom(atom: u8) -> ConnState {
    match atom {
        1 => ConnState::Relay,
        2 => ConnState::Direct,
        3 => ConnState::Bluetooth,
        _ => ConnState::Offline,
    }
}

impl DownloadHandle {
    /// Path the download's transfer connection uses right now.
    pub fn current_path(&self) -> ConnState {
        path_from_atom(self.path.load(Ordering::Relaxed))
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

/// Why a file cannot be had any more.
const NO_SOURCE: &str =
    "neither the author nor another recipient of this file is a member any more";

/// Whether a device that may serve `item` is still a member here: its
/// author, or another of its recipients. When none is, the file can never
/// be fetched.
fn has_source(inner: &Inner, item: &ItemId) -> Result<bool> {
    let Some(recipients) = inner.store.file_recipients(item)? else {
        return Ok(false);
    };
    let possible: std::collections::BTreeSet<DeviceId> = inner
        .store
        .active_members()?
        .into_iter()
        .map(|m| m.device)
        .collect();
    Ok(std::iter::once(&item.author)
        .chain(recipients.iter())
        .any(|device| *device != inner.me && possible.contains(device)))
}

/// After the members changed (or this device changed circles): file
/// downloads that nobody can serve any more become `SourceUnavailable`
/// (`not_member`). Running tasks find out themselves on their next round;
/// they are woken up. Partial files stay.
pub(crate) fn recheck_sources(inner: &Arc<Inner>) {
    let items = match inner.store.active_files() {
        Ok(items) => items,
        Err(e) => {
            warn!("cannot list unfinished downloads: {e}");
            return;
        }
    };
    let mut running = false;
    for item in items {
        if lock(&inner.downloads).contains_key(&item) {
            running = true;
            continue;
        }
        if has_source(inner, &item).unwrap_or(true) {
            continue;
        }
        let total = inner
            .store
            .file_meta(&item)
            .ok()
            .flatten()
            .map(|m| m.size)
            .unwrap_or(0);
        let done = inner
            .store
            .file(&item)
            .ok()
            .flatten()
            .map(|r| r.bytes_done)
            .unwrap_or(0);
        set_state(
            inner,
            &item,
            FileState::SourceUnavailable,
            Some((ErrorCode::NotMember, NO_SOURCE)),
            done,
            total,
        );
    }
    if running {
        inner.bump_conns();
    }
}

/// Starts a download task for `item` unless one is already running.
pub(crate) fn start_download(inner: &Arc<Inner>, item: ItemId) -> Result<()> {
    if inner.shutdown.is_cancelled() {
        return Err(Error::Shutdown);
    }
    let meta = inner
        .store
        .file_meta(&item)?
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
            let present = row.local_path.as_ref().is_some_and(fs::is_file);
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
    if lock(&inner.downloads).contains_key(&item) {
        return Ok(());
    }
    // Nobody left who could serve it: say so instead of waiting for ever.
    if !has_source(inner, &item)? {
        set_state(
            inner,
            &item,
            FileState::SourceUnavailable,
            Some((ErrorCode::NotMember, NO_SOURCE)),
            row.bytes_done,
            meta.size,
        );
        return Err(Error::NotMember);
    }
    if let Err(e) = check_limits(inner, &meta, &row) {
        set_state(
            inner,
            &item,
            FileState::Failed,
            Some((e.code(), &e.to_string())),
            row.bytes_done,
            meta.size,
        );
        inner.emit_error(e.code(), e.to_string(), Some(item));
        return Err(e);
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
        held_on: Arc::new(AtomicU8::new(0)),
        fetching: Arc::default(),
    };
    let task = DownloadTask {
        inner: inner.clone(),
        item,
        meta,
        handle_id: handle.id,
        cancel: handle.cancel.clone(),
        discard: handle.discard.clone(),
        path: handle.path.clone(),
        held_on: handle.held_on.clone(),
        fetching: handle.fetching.clone(),
        route: AtomicU64::new(0),
        held_since: Mutex::new(None),
        asked: AtomicU8::new(0),
        started: Instant::now(),
        stats: Mutex::new(XferStats::default()),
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
    info!(
        item = %item.short(),
        size = %human_bytes(task.meta.size as f64),
        have = %human_bytes(row.bytes_done as f64),
        "download queued"
    );
    inner.rt.spawn(task.run());
    Ok(())
}

/// Size limit and free space check done before a download (or a resumed
/// one) starts. A partial file already present counts as received.
fn check_limits(inner: &Inner, meta: &FileMeta, row: &FileRow) -> Result<()> {
    let tuning = &inner.cfg.tuning;
    if meta.size > tuning.max_file_size {
        return Err(Error::TooLarge(format!(
            "the file is {} bytes, this device accepts at most {}",
            meta.size, tuning.max_file_size
        )));
    }
    let have = row
        .part_path
        .as_ref()
        .and_then(|p| fs::symlink_metadata(p).ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .unwrap_or(0)
        .min(meta.size);
    ensure_space(inner, inner.store.root(), meta.size - have)
}

/// Free space of the volume holding `dir` (test override first).
pub(crate) fn volume_space(inner: &Inner, dir: &Path) -> Option<disk::Space> {
    #[cfg(feature = "test-utils")]
    if let Some(free) = &inner.cfg.test.free_space {
        let free = free.load(Ordering::Relaxed);
        return Some(disk::Space {
            free,
            // Large enough that the configured reserve applies as is.
            total: u64::MAX,
        });
    }
    #[cfg(not(feature = "test-utils"))]
    let _ = inner;
    disk::space(dir)
}

/// Fails with `InsufficientSpace` unless `needed` more bytes fit into the
/// volume of `dir` while leaving the reserve free. When the system cannot
/// tell, the download goes ahead (a full disk still ends it cleanly).
fn ensure_space(inner: &Inner, dir: &Path, needed: u64) -> Result<()> {
    let Some(space) = volume_space(inner, dir) else {
        return Ok(());
    };
    if disk::fits(space, needed, inner.cfg.tuning.min_free_space) {
        return Ok(());
    }
    Err(Error::InsufficientSpace(format!(
        "{needed} bytes are needed but only {} are free (keeping {} in reserve)",
        space.free,
        disk::reserve(inner.cfg.tuning.min_free_space, space.total)
    )))
}

/// While writing: fails once other writers (or this download) pushed the
/// free space below half of the reserve.
fn ensure_reserve_left(inner: &Inner, dir: &Path) -> Result<()> {
    let Some(space) = volume_space(inner, dir) else {
        return Ok(());
    };
    let reserve = disk::reserve(inner.cfg.tuning.min_free_space, space.total);
    if space.free >= reserve / 2 {
        return Ok(());
    }
    Err(Error::InsufficientSpace(format!(
        "the volume is running full ({} bytes free)",
        space.free
    )))
}

/// Removes the partial file of an item that has no running download (it
/// was deleted, cancelled after a failure, ...).
pub(crate) fn discard_part(inner: &Inner, item: &ItemId) {
    let Ok(Some(row)) = inner.store.file(item) else {
        return;
    };
    if let Some(part) = row.part_path {
        if part.extension().is_some_and(|e| e == PART_EXTENSION) {
            let _ = fs::remove_file(&part);
        }
        let _ = inner.store.set_file_part(item, None, 0);
    }
}

/// Removes partial files that have not changed for `stale_part_after`
/// (run at start, before downloads resume). An item whose download is
/// still wanted starts over.
pub(crate) fn sweep_stale_parts(inner: &Inner) {
    let max_age = inner.cfg.tuning.stale_part_after;
    let parts = match inner.store.partial_files() {
        Ok(p) => p,
        Err(e) => {
            warn!("cannot list partial files: {e}");
            return;
        }
    };
    let now = time::wall_now();
    for (item, part) in parts {
        let stale = match fs::symlink_metadata(&part) {
            Ok(m) => m
                .modified()
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age >= max_age),
            // Gone already: forget it.
            Err(_) => true,
        };
        if stale {
            info!(item = %item.short(), "removing a partial download that did not change for a long time");
            if part.extension().is_some_and(|e| e == PART_EXTENSION) {
                let _ = fs::remove_file(&part);
            }
            let _ = inner.store.set_file_part(&item, None, 0);
        }
    }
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
            info!(item = %item.short(), "download not resumed: {e}");
            if !matches!(
                e,
                Error::TooLarge(_) | Error::InsufficientSpace(_) | Error::NotMember
            ) {
                // (A limit failure, or a file nobody can serve any more,
                // has already recorded its own state.)
                let _ = inner
                    .store
                    .set_file_state(&item, FileState::Remote, None, None);
            }
        }
    }
}

/// Records the answer to "send this file over the slow line?" and wakes
/// the download. It is asked once per file: a yes holds for every slow
/// line.
pub(crate) fn confirm_relay(inner: &Inner, item: ItemId, allow: bool) -> Result<()> {
    if inner.store.file(&item)?.is_none() {
        return Err(Error::NotFound(format!("file item {item}")));
    }
    let choice = if allow {
        RelayChoice::AllowBoth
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
    /// The sender holds the file back because of the relay policy; ask
    /// again (the waiting has already been done).
    Held,
    /// Connection level trouble; trying again later can work.
    Transient(String),
    /// Local failure (disk full, permissions): retrying will not help.
    Fatal(Error),
}

impl From<std::io::Error> for FetchError {
    fn from(e: std::io::Error) -> Self {
        // A full disk becomes `InsufficientSpace`.
        FetchError::Fatal(Error::from(e))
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

/// Creates `dir` (the received-files root plus the sanitized folders of a
/// received file's `rel_path`) folder by folder. Each folder this call
/// creates is marked like a received file (macOS quarantine, see
/// `quarantine`; Windows marks files only): a received folder gets the same system
/// check as the files in it. Folders that already exist and the
/// received-files root itself are never marked. Marking failures are only logged.
pub(crate) fn create_received_dirs(received_root: &Path, dir: &Path) -> Result<()> {
    fs::create_dir_all(received_root)?;
    let rel = dir
        .strip_prefix(received_root)
        .map_err(|_| Error::Io("refusing to write outside the received-files root".into()))?;
    let mut current = received_root.to_path_buf();
    for component in rel.components() {
        current.push(component);
        match fs::create_dir(&current) {
            Ok(()) => quarantine::mark(&current),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && fs::is_dir(&current) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Picks a free target name inside the received-files root and reserves it
/// by creating `<target>.fbpart`.
fn allocate_part(received_root: &Path, meta: &FileMeta) -> Result<PathBuf> {
    let dir = sanitize::target_dir(received_root, meta.rel_path.as_deref());
    let name = sanitize::sanitize_file_name(&meta.name);
    if !sanitize::is_inside(received_root, &dir.join(&name)) {
        return Err(Error::Io(
            "refusing to write outside the received-files root".into(),
        ));
    }
    create_received_dirs(received_root, &dir)?;
    for index in 0..10_000u32 {
        let candidate = dir.join(sanitize::numbered_name(&name, index));
        if fs::symlink_metadata(&candidate).is_ok() {
            continue;
        }
        let part = part_path_for(&candidate);
        match fs::create_new(&part) {
            Ok(()) => return Ok(part),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io("no free file name in the received folder".into()))
}

/// Moves a verified partial file to its final name without ever replacing
/// an existing file: the final name is claimed with `create_new` first.
/// The file is marked for the system's check of downloaded files on the way
/// (macOS quarantine, Windows Zone.Identifier; see `quarantine`).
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
        match fs::create_new(&candidate) {
            Ok(()) => {
                // Marked before the rename, so the final name never holds
                // the content without the mark (macOS quarantine, Windows
                // Zone.Identifier; a no-op elsewhere).
                // The empty placeholder is marked too.
                quarantine::mark(&candidate);
                quarantine::mark(part);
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
    Err(Error::Io("no free file name in the received folder".into()))
}

struct DownloadTask {
    inner: Arc<Inner>,
    item: ItemId,
    meta: FileMeta,
    handle_id: u64,
    cancel: CancellationToken,
    discard: Arc<AtomicBool>,
    path: Arc<AtomicU8>,
    held_on: Arc<AtomicU8>,
    fetching: Arc<Mutex<Fetching>>,
    /// What the current attempt goes over ([`XferConn::route`]).
    route: AtomicU64,
    /// Since when the sending side has been holding the file back because
    /// its path is the relay.
    held_since: Mutex<Option<Instant>>,
    /// The slow line the user was asked about during this hold by the
    /// sender ([`path_atom`]); 0 when not asked yet.
    asked: AtomicU8,
    started: Instant,
    stats: Mutex<XferStats>,
}

/// What a download did, for the line logged when it ends.
#[derive(Default)]
struct XferStats {
    /// Bytes already on disk when data first arrived: a resumed download.
    resumed_from: Option<u64>,
    bytes: u64,
    /// Time spent receiving data (not waiting for a peer or a hold).
    active: Duration,
    /// Data streams started; more than one means it was interrupted.
    streams: u32,
    /// [`path_bit`]s of the paths data arrived on.
    paths: u8,
    source: Option<DeviceId>,
}

/// One data stream of a download; adds itself to the task's stats when it
/// ends, however it ends.
struct StreamStats<'a> {
    stats: &'a Mutex<XferStats>,
    started: Instant,
    bytes: u64,
    paths: u8,
}

impl<'a> StreamStats<'a> {
    fn start(stats: &'a Mutex<XferStats>, source: DeviceId, offset: u64) -> Self {
        let mut s = lock(stats);
        s.resumed_from.get_or_insert(offset);
        s.streams += 1;
        s.source = Some(source);
        Self {
            stats,
            started: Instant::now(),
            bytes: 0,
            paths: 0,
        }
    }
}

impl Drop for StreamStats<'_> {
    fn drop(&mut self) {
        let mut s = lock(self.stats);
        s.bytes += self.bytes;
        s.active += self.started.elapsed();
        s.paths |= self.paths;
    }
}

fn path_bit(state: ConnState) -> u8 {
    match state {
        ConnState::Direct => 1,
        ConnState::Relay => 2,
        ConnState::Bluetooth => 4,
        ConnState::Offline => 0,
    }
}

fn paths_str(bits: u8) -> &'static str {
    match bits {
        1 => "direct",
        2 => "relay",
        3 => "direct+relay",
        4 => "bluetooth",
        5 => "direct+bluetooth",
        6 => "relay+bluetooth",
        7 => "direct+relay+bluetooth",
        _ => "-",
    }
}

/// `1.5 MB`, `830 KB`: decimal units, as the app shows sizes.
fn human_bytes(bytes: f64) -> String {
    match bytes {
        b if b >= 1e9 => format!("{:.2} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.1} MB", b / 1e6),
        b if b >= 1e3 => format!("{:.0} KB", b / 1e3),
        b => format!("{b:.0} B"),
    }
}

fn rate(bytes: u64, time: Duration) -> String {
    let secs = time.as_secs_f64();
    if secs <= 0.0 {
        return "-".into();
    }
    format!("{}/s", human_bytes(bytes as f64 / secs))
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
        self.log_end(&end);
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
                if code == ErrorCode::InsufficientSpace {
                    // Give the space back; keeping a partial file on a full
                    // volume helps nobody.
                    discard_part(inner, &self.item);
                }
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

    /// One line per download that moved data or failed: what happened,
    /// how fast, on which paths, and whether it was interrupted.
    fn log_end(&self, end: &End) {
        let s = lock(&self.stats);
        let result = match end {
            End::Done => "done",
            End::Stopped if self.discard.load(Ordering::Relaxed) => "cancelled",
            // Shut down or paused; it resumes later.
            End::Stopped => "stopped",
            End::Failed(_, _, code) => code.as_str(),
        };
        if s.streams == 0 && !matches!(end, End::Failed(..)) {
            return;
        }
        info!(
            dir = "receive",
            item = %self.item.short(),
            peer = %s.source.map(|d| d.short()).unwrap_or_default(),
            size = %human_bytes(self.meta.size as f64),
            result,
            took = ?Duration::from_millis(self.started.elapsed().as_millis() as u64),
            received = %human_bytes(s.bytes as f64),
            speed = %rate(s.bytes, s.active),
            paths = paths_str(s.paths),
            resumed_from = s.resumed_from.unwrap_or(0),
            interruptions = s.streams.saturating_sub(1),
            "transfer ended"
        );
    }

    fn set_path(&self, path: ConnState) {
        let atom = path_atom(path);
        if self.path.swap(atom, Ordering::Relaxed) != atom {
            crate::wifi_link_mgr::poke(&self.inner);
        }
    }

    /// The download is held on the slow line `line`: shown as its path,
    /// and the line a yes from the user will be for.
    fn hold_on(&self, line: ConnState) {
        self.set_path(line);
        self.held_on.store(path_atom(line), Ordering::Relaxed);
    }

    fn current_path(&self) -> ConnState {
        path_from_atom(self.path.load(Ordering::Relaxed))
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
                && fs::symlink_metadata(&part).is_ok_and(|m| m.is_file());
            if usable {
                return Ok(part);
            }
        }
        // Inside FerryBeam: one folder per item, the sanitized name inside
        // it (the folder structure of `rel_path` is only rebuilt on export).
        let dir = crate::storage::received_dir(inner, &self.item);
        fs::create_dir_all(&dir)?;
        let meta = FileMeta {
            rel_path: None,
            ..self.meta.clone()
        };
        let part = allocate_part(&dir, &meta)?;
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
                    _ = time::sleep(Duration::from_millis(300)) => continue,
                }
            };
            // Nobody left who could serve it (the author and the other
            // recipients are all out): stop, keeping the partial file.
            match has_source(inner, &item) {
                Ok(true) => {}
                Ok(false) => {
                    return End::Failed(
                        FileState::SourceUnavailable,
                        Some(NO_SOURCE.into()),
                        ErrorCode::NotMember,
                    )
                }
                Err(e) => return Self::fail(e),
            }
            // The author first, then the other recipients of the message
            // that are members and connected (they are meant to hold it
            // too); nobody else is asked.
            let recipients = match inner.store.file_recipients(&item) {
                Ok(Some(r)) => r,
                Ok(None) => return End::Stopped,
                Err(e) => return Self::fail(e),
            };
            let mut sources: Vec<DeviceId> = Vec::new();
            for device in std::iter::once(&item.author).chain(recipients.iter()) {
                if *device != inner.me
                    && !sources.contains(device)
                    && inner.peer_state(device) != ConnState::Offline
                    && inner.store.is_active_member(device).unwrap_or(false)
                {
                    sources.push(*device);
                }
            }
            let mut author_unavailable = false;
            let mut retry_now = false;
            for source in sources {
                match self.fetch_from(&net, source, &part).await {
                    Ok(()) => return self.complete(&part).await,
                    Err(FetchError::Cancelled) => return End::Stopped,
                    Err(FetchError::NotFound) => {}
                    Err(FetchError::SourceUnavailable) => {
                        author_unavailable |= source == item.author;
                    }
                    Err(FetchError::HashMismatch) => {
                        warn!(item = %item.short(), "received file failed the integrity check");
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
                    Err(FetchError::Held) => {
                        retry_now = true;
                        break;
                    }
                    Err(FetchError::Transient(reason)) => {
                        debug!(item = %item.short(), peer = %source.short(), "transfer interrupted: {reason}");
                        // A Wi-Fi link to it came or went: go on at once
                        // over what there is now.
                        if inner.wifi_link.route(&source) != self.route.load(Ordering::Relaxed) {
                            retry_now = true;
                            break;
                        }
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
            // Neither the author nor another recipient is reachable: wait
            // for a peer to change state, with a slow poll as a safety net.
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
                    time::sleep(Duration::from_millis(200)).await;
                    backoff = Duration::from_secs(1);
                }
                _ = time::sleep(backoff) => {
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
    }

    async fn complete(&self, part: &Path) -> End {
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
        // The file has its final name before the database says so.
        fs::settle().await;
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
        info!(item = %self.item.short(), "download complete");
        inner.file_completed(self.item);
        crate::storage::check_warning(inner);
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

    /// The sender says it will not send over the relay it is on. Shows the
    /// right waiting state (asking the user only when the relay has lasted
    /// `relay_grace`), waits a moment, and lets the caller ask again.
    async fn wait_remote_hold(
        &self,
        status: XferStatus,
        sender_path: i32,
        watch: &mut PolicyWatch,
        permit: &mut Option<OwnedSemaphorePermit>,
        done: u64,
    ) -> FetchError {
        let inner = &self.inner;
        let total = self.meta.size;
        permit.take();
        // The sender holds the file back on the line it is on, and wants
        // the yes for that line, so that is the line to ask about (the two
        // ends can be on different lines). This device's own view only
        // when the sender names no slow line.
        let own = watch.path(inner);
        let line = slow_path_from_code(sender_path).unwrap_or(if own.is_slow() {
            own
        } else {
            ConnState::Relay
        });
        self.hold_on(line);
        let since = *lock(&self.held_since).get_or_insert_with(Instant::now);
        let held = since.elapsed();
        let ask = status == XferStatus::NeedConfirm
            && !SlowRule::of(inner).refuses(line, total)
            && self.relay_choice().open_for(line)
            && held >= inner.cfg.tuning.relay_grace;
        let state = inner.store.file(&self.item).ok().flatten().map(|r| r.state);
        if ask {
            // Once per hold and line: the sender moving to the other slow
            // line is a new question.
            if !asked_about(&self.asked, line) || state != Some(FileState::NeedRelayConfirm) {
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
                    path: self.current_path(),
                });
            }
        } else if held >= WAIT_NOTICE.min(inner.cfg.tuning.relay_grace)
            && state != Some(FileState::WaitingDirect)
        {
            set_state(
                inner,
                &self.item,
                FileState::WaitingDirect,
                None,
                done,
                total,
            );
        }
        tokio::select! {
            _ = self.cancel.cancelled() => FetchError::Cancelled,
            _ = watch.changed() => FetchError::Held,
            _ = time::sleep(HOLD_RETRY) => FetchError::Held,
        }
    }

    fn gate(&self, watch: &mut PolicyWatch) -> Gate {
        let inner = &self.inner;
        let path = watch.observe(inner);
        receiver_gate(
            SlowRule::of(inner),
            path,
            self.meta.size,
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
            let waited = watch.on_slow_for();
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
                    _ = time::sleep(notice - waited) => {}
                }
                continue;
            }
            // Which slow line it is may change while waiting (the relay
            // gives way to Bluetooth, or the other way round): show again.
            let line = watch.path(inner);
            let moved = line.is_slow() && line != self.current_path();
            if line.is_slow() {
                self.hold_on(line);
            }
            if shown != Some(show) || moved {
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
                            path: self.current_path(),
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
                _ = time::sleep(recheck.unwrap_or(Duration::MAX)), if recheck.is_some() => {}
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
        self.route.store(0, Ordering::Relaxed);
        let x = tokio::select! {
            _ = self.cancel.cancelled() => return Err(FetchError::Cancelled),
            r = xfer_conn(inner, net, &source) => r.map_err(transient)?,
        };
        self.route.store(x.route, Ordering::Relaxed);
        let _in_use = x.usage.hold();
        let mut watch = PolicyWatch::new(inner, x.path.clone());
        // While the sender holds the file back, the line it holds it on
        // stays the path shown until it answers this request (asking again
        // does not make the path this device sees the one the bytes take).
        if lock(&self.held_since).is_none() {
            self.set_path(watch.path(inner));
        }

        // What we already have decides the offset; it is hashed again so the
        // final check covers the whole file.
        let mut file = fs::OpenOptions::new()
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
        *lock(&self.fetching) = Fetching {
            source: Some(source),
            left: total - offset,
        };
        crate::wifi_link_mgr::poke(inner);

        self.wait_for_gate(&mut watch, &mut permit, done).await?;

        let (mut send, mut recv) = x
            .conn
            .open_bi()
            .await
            .map_err(|e| FetchError::Transient(e.to_string()))?;
        let rule = SlowRule::of(inner);
        let choice = self.relay_choice();
        let request = proto::XferRequest {
            author: item.author.as_bytes().to_vec(),
            seq: item.seq,
            offset,
            policy: rule.wire() as i32,
            relay_ok: rule.agrees(ConnState::Relay, total, choice),
            bt_ok: rule.agrees(ConnState::Bluetooth, total, choice),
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
            status @ (XferStatus::WaitDirect | XferStatus::NeedConfirm) => {
                return Err(self
                    .wait_remote_hold(status, header.path, &mut watch, &mut permit, done)
                    .await);
            }
            XferStatus::Busy | XferStatus::Unspecified => {
                return Err(FetchError::Transient("peer is busy".into()))
            }
        }
        if header.size != total {
            // The file no longer matches what was announced.
            return Err(FetchError::SourceUnavailable);
        }
        // From here on the path shown is the one the sender reports: that
        // is the path the bytes really travel on.
        self.set_path(match proto::XferPath::try_from(header.path) {
            Ok(proto::XferPath::Direct) => ConnState::Direct,
            Ok(proto::XferPath::Bluetooth) => ConnState::Bluetooth,
            _ => ConnState::Relay,
        });
        *lock(&self.held_since) = None;
        self.asked.store(0, Ordering::Relaxed);
        if permit.is_none() {
            permit = Some(self.acquire_slot().await?);
        }

        let part_dir = part.parent().unwrap_or(part).to_path_buf();
        ensure_space(inner, &part_dir, total - offset).map_err(FetchError::Fatal)?;
        set_state(inner, &item, FileState::Downloading, None, done, total);
        let mut stream = StreamStats::start(&self.stats, source, offset);
        let mut last_event = Instant::now();
        let mut last_save = Instant::now();
        let mut left = total - offset;
        let net = |e: &dyn std::fmt::Display| FetchError::Transient(e.to_string());
        let trailer: proto::XferTrailer = loop {
            if self.gate(&mut watch) != Gate::Open {
                // This device's own view says "relay" and its policy does
                // not allow that: stop reading (flow control pauses the
                // sender) until the gate opens again.
                let _ = inner.store.set_file_progress(&item, done);
                self.set_path(watch.path(inner));
                self.wait_for_gate(&mut watch, &mut permit, done).await?;
                set_state(inner, &item, FileState::Downloading, None, done, total);
            }
            // Frame head: path tag, then (for data) the length.
            let mut tag = [0u8; 1];
            let read_head = async {
                recv.read_exact(&mut tag).await.map_err(|e| net(&e))?;
                if tag[0] == 0 {
                    return Ok(None);
                }
                let mut len = [0u8; 4];
                recv.read_exact(&mut len).await.map_err(|e| net(&e))?;
                Ok::<_, FetchError>(Some(u32::from_be_bytes(len) as usize))
            };
            let head = tokio::select! {
                _ = self.cancel.cancelled() => Err(FetchError::Cancelled),
                h = read_head => h,
            };
            let len = match head {
                Ok(Some(len)) => len,
                Ok(None) => {
                    break tokio::select! {
                        _ = self.cancel.cancelled() => return Err(FetchError::Cancelled),
                        t = read_frame_timeout(&mut recv, MAX_XFER_FRAME, TRAILER_TIMEOUT) => t.map_err(transient)?,
                    };
                }
                Err(e) => {
                    let _ = file.flush().await;
                    let _ = inner.store.set_file_progress(&item, done);
                    return Err(e);
                }
            };
            if len == 0 || len > MAX_DATA_FRAME || len as u64 > left {
                return Err(FetchError::Transient("malformed data frame".into()));
            }
            self.set_path(path_from_tag(tag[0]));
            let body = tokio::select! {
                _ = self.cancel.cancelled() => Err(FetchError::Cancelled),
                r = recv.read_exact(&mut buf[..len]) => r.map_err(|e| net(&e)),
            };
            if let Err(e) = body {
                let _ = file.flush().await;
                let _ = inner.store.set_file_progress(&item, done);
                return Err(e);
            }
            file.write_all(&buf[..len]).await?;
            hasher.update(&buf[..len]);
            left -= len as u64;
            done += len as u64;
            lock(&self.fetching).left = left;
            stream.bytes += len as u64;
            stream.paths |= path_bit(self.current_path());
            if last_event.elapsed() >= PROGRESS_EVENT_INTERVAL {
                last_event = Instant::now();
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
                ensure_reserve_left(inner, &part_dir).map_err(FetchError::Fatal)?;
            }
        };
        drop(stream);
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        let _ = inner.store.set_file_progress(&item, done);
        let _ = recv.stop(0u32.into());
        match XferStatus::try_from(trailer.status).unwrap_or(XferStatus::Unspecified) {
            XferStatus::Ok => {}
            status @ (XferStatus::WaitDirect | XferStatus::NeedConfirm) => {
                return Err(self
                    .wait_remote_hold(status, trailer.path, &mut watch, &mut permit, done)
                    .await);
            }
            _ => return Err(FetchError::Transient("transfer ended early".into())),
        }
        if left != 0 {
            return Err(FetchError::Transient("transfer ended early".into()));
        }
        // The content must be exactly what the author of the entry signed,
        // whoever served it.
        let hash = *hasher.finalize().as_bytes();
        if self.meta.blake3 != Some(hash) {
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

    fn rule(policy: RelayPolicy, files: SlowFiles) -> SlowRule {
        SlowRule {
            policy,
            files,
            relay_cap: None,
        }
    }

    #[test]
    fn receiver_gate_follows_the_design_table() {
        use ConnState::{Bluetooth, Direct, Relay};
        use RelayChoice::{AllowBluetooth, AllowRelay, Unset, Wait};
        use RelayPolicy::{Default, Offline};
        let t = 10 * MB;
        let ask = SlowFiles::AskAbove(t);
        let gate = receiver_gate;
        // A direct path is never limited.
        for files in [ask, SlowFiles::Unlimited, SlowFiles::Never] {
            for policy in [Default, Offline] {
                let r = rule(policy, files);
                assert_eq!(gate(r, Direct, 100 * MB, Unset), Gate::Open);
            }
        }
        for (line, yes, other_yes) in [
            (Relay, AllowRelay, AllowBluetooth),
            (Bluetooth, AllowBluetooth, AllowRelay),
        ] {
            // Up to the limit files go, larger ones ask first.
            let r = rule(Default, ask);
            assert_eq!(gate(r, line, t, Unset), Gate::Open);
            assert_eq!(gate(r, line, t + 1, Unset), Gate::NeedConfirm);
            assert_eq!(gate(r, line, t + 1, yes), Gate::Open);
            assert_eq!(gate(r, line, t + 1, Wait), Gate::WaitDirect);
            // One answer per file: a yes holds for every slow line.
            assert_eq!(gate(r, line, t + 1, other_yes), Gate::Open);
            // Unlimited: nothing asks.
            let r = rule(Default, SlowFiles::Unlimited);
            assert_eq!(gate(r, line, 100 * MB, Unset), Gate::Open);
            // Never: whatever the size or answer.
            let r = rule(Default, SlowFiles::Never);
            assert_eq!(gate(r, line, 1, Unset), Gate::WaitDirect);
            assert_eq!(gate(r, line, 1, yes), Gate::WaitDirect);
        }
        // `Offline`: nothing over a relay; Bluetooth by the same rule.
        let r = rule(Offline, ask);
        assert_eq!(gate(r, Relay, 1, AllowRelay), Gate::WaitDirect);
        assert_eq!(gate(r, Bluetooth, t, Unset), Gate::Open);
        assert_eq!(gate(r, Bluetooth, t + 1, Unset), Gate::NeedConfirm);
        assert_eq!(gate(r, Bluetooth, t + 1, AllowBluetooth), Gate::Open);
        let r = rule(Offline, SlowFiles::Never);
        assert_eq!(gate(r, Bluetooth, 1, AllowBluetooth), Gate::WaitDirect);
        // A lost connection is not held at the gate; the read fails instead.
        let r = rule(Default, SlowFiles::Never);
        assert_eq!(gate(r, ConnState::Offline, t, Unset), Gate::Open);
    }

    #[test]
    fn a_shared_relay_has_a_cap_no_answer_lifts() {
        use ConnState::{Bluetooth, Direct, Relay};
        let cap = 100 * MB;
        for files in [SlowFiles::AskAbove(10 * MB), SlowFiles::Unlimited] {
            let r = SlowRule {
                policy: RelayPolicy::Default,
                files,
                relay_cap: Some(cap),
            };
            let yes = RelayChoice::AllowBoth;
            assert_eq!(receiver_gate(r, Relay, cap, yes), Gate::Open);
            assert_eq!(receiver_gate(r, Relay, cap + 1, yes), Gate::WaitDirect);
            assert!(!r.agrees(Relay, cap + 1, yes));
            // Bluetooth and a direct path have no cap.
            assert_eq!(receiver_gate(r, Bluetooth, cap + 1, yes), Gate::Open);
            assert_eq!(receiver_gate(r, Direct, cap + 1, yes), Gate::Open);
            // The sender keeps to its own cap too, whatever the receiver
            // says.
            let pd = XferPolicy::Default;
            let wait = Some(XferStatus::WaitDirect);
            assert_eq!(sender_hold(r, pd, true, true, cap + 1, Relay), wait);
            assert_eq!(sender_hold(r, pd, true, true, cap, Relay), None);
            assert_eq!(sender_hold(r, pd, true, true, cap + 1, Bluetooth), None);
        }
    }

    #[test]
    fn what_the_receiver_tells_the_sender() {
        use ConnState::{Bluetooth, Relay};
        let t = 10 * MB;
        let r = rule(RelayPolicy::Default, SlowFiles::AskAbove(t));
        assert_eq!(r.wire(), XferPolicy::Default);
        assert!(r.agrees(Relay, t, RelayChoice::Unset));
        assert!(!r.agrees(Relay, t + 1, RelayChoice::Unset));
        assert!(r.agrees(Relay, t + 1, RelayChoice::AllowBluetooth));
        assert!(r.agrees(Bluetooth, t + 1, RelayChoice::AllowBluetooth));
        let r = rule(RelayPolicy::Offline, SlowFiles::Unlimited);
        assert_eq!(r.wire(), XferPolicy::NoRelay);
        assert!(!r.agrees(Relay, 1, RelayChoice::AllowRelay));
        assert!(r.agrees(Bluetooth, 100 * MB, RelayChoice::Unset));
        for policy in [RelayPolicy::Default, RelayPolicy::Offline] {
            let r = rule(policy, SlowFiles::Never);
            assert_eq!(r.wire(), XferPolicy::DirectOnly);
            assert!(!r.agrees(Bluetooth, 1, RelayChoice::AllowBoth));
        }
    }

    #[test]
    fn sender_applies_both_devices_rules_to_its_own_path() {
        use ConnState::{Bluetooth, Direct, Relay};
        let d = rule(RelayPolicy::Default, SlowFiles::AskAbove(10 * MB));
        let never = rule(RelayPolicy::Default, SlowFiles::Never);
        let off = rule(RelayPolicy::Offline, SlowFiles::Unlimited);
        let pd = XferPolicy::Default;
        let po = XferPolicy::DirectOnly;
        let pn = XferPolicy::NoRelay;
        let wait = Some(XferStatus::WaitDirect);
        let ask = Some(XferStatus::NeedConfirm);
        // A direct path never holds anything back.
        for own in [d, never, off] {
            for peer in [pd, po, pn] {
                let held = sender_hold(own, peer, false, false, 100 * MB, Direct);
                assert_eq!(held, None);
            }
        }
        // Either side's "never" wins on both slow lines, whatever was
        // agreed.
        for line in [Relay, Bluetooth] {
            assert_eq!(sender_hold(never, pd, true, true, 1, line), wait);
            assert_eq!(sender_hold(d, po, true, true, 1, line), wait);
        }
        // Nothing over a relay when either side uses none.
        assert_eq!(sender_hold(off, pd, true, true, 1, Relay), wait);
        assert_eq!(sender_hold(d, pn, true, true, 1, Relay), wait);
        // Otherwise the receiver must have agreed to the line the sender
        // is on (the sender's own limit plays no part); a yes for the
        // other slow line does not count.
        assert_eq!(sender_hold(d, pd, false, true, 1, Relay), ask);
        assert_eq!(sender_hold(d, pd, true, false, 100 * MB, Relay), None);
        for (own, peer) in [(d, pd), (off, pd), (d, pn), (off, pn)] {
            assert_eq!(sender_hold(own, peer, true, false, 1, Bluetooth), ask);
            let held = sender_hold(own, peer, false, true, 100 * MB, Bluetooth);
            assert_eq!(held, None);
        }
    }

    #[test]
    fn an_unknown_path_tag_counts_as_the_relay() {
        assert_eq!(path_from_tag(1), ConnState::Direct);
        assert_eq!(path_from_tag(2), ConnState::Relay);
        assert_eq!(path_from_tag(3), ConnState::Bluetooth);
        for tag in [4u8, 200, 255] {
            assert_eq!(path_from_tag(tag), ConnState::Relay);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn received_folders_are_marked_but_not_the_received_root() {
        use crate::sys::quarantine::read_mark;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("received");
        fs::create_dir_all(root.join("existing")).unwrap();
        allocate_part(&root, &meta("a.txt", Some("existing/new/deeper/a.txt"))).unwrap();
        assert_eq!(
            read_mark(&root),
            None,
            "the received-files root is not marked"
        );
        assert_eq!(
            read_mark(&root.join("existing")),
            None,
            "existing folder is left alone"
        );
        for folder in ["existing/new", "existing/new/deeper"] {
            let mark = read_mark(&root.join(folder)).unwrap_or_default();
            assert!(
                mark.starts_with("0081;") && mark.ends_with(";FerryBeam;"),
                "{folder}: {mark:?}"
            );
        }
        // A received-files root created on the way is not marked either.
        let fresh = tmp.path().join("fresh-received");
        allocate_part(&fresh, &meta("b.txt", Some("x/b.txt"))).unwrap();
        assert_eq!(read_mark(&fresh), None);
        assert!(read_mark(&fresh.join("x")).is_some());
    }

    fn meta(name: &str, rel: Option<&str>) -> FileMeta {
        FileMeta {
            name: name.into(),
            size: 3,
            rel_path: rel.map(str::to_owned),
            blake3: None,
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
    fn hostile_names_stay_inside_the_received_root() {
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
        // Nothing was created next to the received-files root.
        let siblings: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(siblings, vec![std::ffi::OsString::from("dl")]);
    }

    #[tokio::test]
    async fn collect_expands_folders_with_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("album");
        fs::create_dir_all(root.join("sub/deep")).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join("sub/b.jpg"), b"bb").unwrap();
        fs::write(root.join("sub/deep/c.bin"), b"ccc").unwrap();
        let single = dir.path().join("single.pdf");
        fs::write(&single, b"dddd").unwrap();

        let entries = collect_files(&[root.clone(), single.clone()], &mut |_| {})
            .await
            .unwrap();
        let mut seen: Vec<(String, u64, Option<String>, String)> = entries
            .iter()
            .map(|(body, _)| match body {
                MsgBody::File {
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
                MsgBody::File { batch_id, .. } => batch_id.clone(),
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
        let one = collect_files(&[single], &mut |_| {}).await.unwrap();
        assert!(matches!(
            &one[0].0,
            MsgBody::File {
                batch_id: None,
                rel_path: None,
                ..
            }
        ));
        assert!(collect_files(&[dir.path().join("missing")], &mut |_| {})
            .await
            .is_err());
    }
}
