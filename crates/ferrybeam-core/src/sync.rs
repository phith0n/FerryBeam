//! Sync protocol (`ferrybeam/sync/4`).
//!
//! One bidirectional stream per connection, opened by the dialer. Both sides
//! send a `Hello` with their circle id and version vector. Then each side
//! sends what the other lacks of the ledger, marks the end of that backlog,
//! and keeps forwarding new ledger operations as they appear. The receiver answers every batch with `Have` (its version
//! vector), which is how a sender knows what has really arrived.
//!
//! Once both sides sent their backlog, each sends the other the messages it
//! wrote for it that the other has not confirmed (`Msgs`), then new ones as
//! they are written; the receiver answers each with `MsgAcks` after storing
//! it (`docs/p2p-design.md` 6.2). Messages only ever go from their author
//! to a recipient: nothing received is passed on.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::sync::{broadcast, mpsc, Notify};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::{
    error::{Error, Result},
    hlc,
    msg::Msg,
    net::{self, Net, SessionHandle},
    node::{lock, Inner},
    op::{Op, OpBody},
    proto::{self, sync_frame::Kind, MsgAckState, RejectCode, SyncFrame},
    store::{self, Outcome},
    types::{CircleId, ConnState, DeviceId, ItemId},
    wire::{
        read_frame, read_frame_timeout, write_frame, ALPN_SYNC, CLOSE_DUPLICATE, CLOSE_NOT_MEMBER,
        CLOSE_OK, CLOSE_PROTOCOL, CLOSE_UNRESPONSIVE, MAX_SYNC_FRAME,
    },
};

/// Most operations accepted in one frame.
const MAX_OPS_PER_FRAME: usize = 5_000;
/// Operations per frame when sending.
const SEND_BATCH_OPS: usize = 500;
/// Approximate payload bytes per frame when sending.
const SEND_BATCH_BYTES: usize = 1024 * 1024;
/// Most messages in one `Msgs` frame (both ways).
const MAX_MSGS_PER_FRAME: usize = 1024;
/// Approximate bytes of messages per frame when sending (a text message
/// is at most 1.25 MiB, the frame limit is 8 MiB).
const SEND_MSG_BYTES: usize = 4 * 1024 * 1024;
/// Most answers in one `MsgAcks` frame.
const MAX_ACKS_PER_FRAME: usize = 4096;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Largest hello accepted, read before the other side is authorized. The
/// largest legitimate hello holds 2048 version vector entries (about 80
/// bytes each, 160 KiB; more are ignored anyway) and one admission (under
/// 1 KiB). See the test `largest_hello_fits`.
pub(crate) const MAX_HELLO_FRAME: usize = 192 * 1024;
/// Payload bytes one peer may put into the waiting area for early
/// operations per `STASH_WINDOW`; a session that goes beyond is closed.
const MAX_STASH_PER_PEER: u64 = 16 * 1024 * 1024;
const STASH_WINDOW: Duration = Duration::from_secs(600);

/// A peer is reported as "relay" only after its path has stayed on the relay
/// this long; shorter drops from a direct path are not reported at all.
const RELAY_SETTLE: Duration = Duration::from_secs(3);

/// Shortest time a session may take to answer a liveness probe. Slow
/// paths get longer: see [`probe_timeout`].
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Longest wait for a probe's answer, whatever the path's round trip.
const PROBE_TIMEOUT_MAX: Duration = Duration::from_secs(15);

/// A message sent on a session that brought nothing back from the peer in
/// this long asks for a liveness check.
const UNANSWERED_CHECK: Duration = Duration::from_secs(4);

/// How long to wait for a probe's answer on `conn`: four round trips of
/// its current path (a busy Bluetooth link can take seconds), at least
/// [`PROBE_TIMEOUT`].
fn probe_timeout(conn: &Connection) -> Duration {
    let rtt = crate::net::selected_path(conn)
        .map(|(_, rtt)| rtt)
        .unwrap_or_default();
    (rtt * 4).clamp(PROBE_TIMEOUT, PROBE_TIMEOUT_MAX)
}

/// Handle to check whether an established session still answers.
///
/// Presence has one authority: whether the session answers. A probe that
/// gets no answer closes the connection, which reports the peer offline
/// (and the dial loop tries again). Events that make it worth asking (a
/// message nobody answered, a network change, the app coming back) only
/// request a check ([`request_check`]); they decide nothing themselves.
#[derive(Clone)]
pub(crate) struct Liveness {
    tx: mpsc::Sender<WriterCmd>,
    /// Counts frames received on the session.
    frames: Arc<AtomicU64>,
    /// A check is running: further requests join it.
    checking: Arc<AtomicBool>,
}

impl Liveness {
    /// Sends a ping and reports whether anything came back within
    /// `timeout` (see [`probe_timeout`]).
    async fn probe_for(&self, conn: &Connection, timeout: Duration) -> bool {
        let before = self.frames.load(Ordering::Relaxed);
        let ping = frame(Kind::Ping(proto::SyncPing {
            nonce: rand::random(),
        }));
        if self.tx.send(WriterCmd::Frame(ping)).await.is_err() {
            return false;
        }
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.frames.load(Ordering::Relaxed) != before {
                return true;
            }
            if conn.close_reason().is_some() || tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

/// Checks now whether `peer`'s session still answers; one that does not is
/// closed (the peer goes offline, the dial loop takes over). A check
/// already running for that session is joined. No session: nothing to do.
pub(crate) fn request_check(inner: &Arc<Inner>, peer: &DeviceId, why: &'static str) {
    let session = {
        let peers = lock(&inner.peers);
        peers
            .get(peer)
            .and_then(|s| s.session.as_ref())
            .filter(|s| s.conn.close_reason().is_none())
            .map(|s| (s.conn.clone(), s.liveness.clone()))
    };
    let Some((conn, liveness)) = session else {
        return;
    };
    if liveness.checking.swap(true, Ordering::AcqRel) {
        return;
    }
    let peer = *peer;
    inner.rt.spawn(async move {
        let timeout = probe_timeout(&conn);
        let alive = liveness.probe_for(&conn, timeout).await;
        liveness.checking.store(false, Ordering::Release);
        if !alive && conn.close_reason().is_none() {
            info!(
                peer = %peer.short(),
                why,
                timeout_ms = timeout.as_millis() as u64,
                "session did not answer a liveness check; closing it"
            );
            conn.close(CLOSE_UNRESPONSIVE.into(), b"");
        }
    });
}

/// [`request_check`] for every peer with a session.
pub(crate) fn request_check_all(inner: &Arc<Inner>, why: &'static str) {
    let peers: Vec<DeviceId> = lock(&inner.peers)
        .iter()
        .filter(|(_, s)| s.session.is_some())
        .map(|(d, _)| *d)
        .collect();
    for peer in peers {
        request_check(inner, &peer, why);
    }
}

/// After messages went to `peer`: if nothing at all comes back from it
/// within [`UNANSWERED_CHECK`] (not even the acknowledgement), ask for a
/// liveness check.
fn check_if_unanswered(inner: &Arc<Inner>, peer: &DeviceId) {
    let frames = {
        let peers = lock(&inner.peers);
        peers
            .get(peer)
            .and_then(|s| s.session.as_ref())
            .map(|s| s.liveness.frames.clone())
    };
    let Some(frames) = frames else {
        return;
    };
    let before = frames.load(Ordering::Relaxed);
    let inner = inner.clone();
    let peer = *peer;
    inner.rt.clone().spawn(async move {
        tokio::time::sleep(UNANSWERED_CHECK).await;
        if frames.load(Ordering::Relaxed) == before {
            request_check(&inner, &peer, "message unanswered");
        }
    });
}

enum WriterCmd {
    Frame(SyncFrame),
    /// Send everything the peer lacks according to its acknowledged vector.
    Backlog,
}

fn frame(kind: Kind) -> SyncFrame {
    SyncFrame { kind: Some(kind) }
}

/// This device's version vector, with the hash each log has there.
fn my_vv(inner: &Inner) -> Result<Vec<proto::VvEntry>> {
    Ok(inner
        .store
        .version_tips()?
        .into_iter()
        .map(|(author, seq, tip)| proto::VvEntry {
            author: author.as_bytes().to_vec(),
            seq,
            tip: if seq == 0 { Vec::new() } else { tip.to_vec() },
        })
        .collect())
}

/// Most entries taken from a peer's version vector.
const MAX_VV_ENTRIES: usize = 2048;

fn vv_from_proto(entries: &[proto::VvEntry]) -> BTreeMap<DeviceId, u64> {
    entries
        .iter()
        .take(MAX_VV_ENTRIES)
        .filter_map(|e| Some((DeviceId::from_slice(&e.author).ok()?, e.seq)))
        .collect()
}

fn my_hello(inner: &Inner) -> Result<proto::SyncHello> {
    Ok(proto::SyncHello {
        circle_id: inner.store.circle_id()?.as_bytes().to_vec(),
        vv: my_vv(inner)?,
        proof: inner.store.membership_proof()?,
        instance: inner.instance.to_vec(),
    })
}

/// Counts `bytes` that `peer` just put into the waiting area for early
/// operations (see `store::stash`). Returns false once the peer used up its
/// budget for the current window: the caller ends the session. Together
/// with the global limit of the waiting area (oldest authors dropped first)
/// this keeps one connected device from flooding it with operations that
/// never become applicable.
fn charge_stash(inner: &Inner, peer: &DeviceId, bytes: u64) -> bool {
    charge(&inner.stash_budget, peer, bytes, std::time::Instant::now())
}

fn charge(
    budget: &Mutex<HashMap<DeviceId, (std::time::Instant, u64)>>,
    peer: &DeviceId,
    bytes: u64,
    now: std::time::Instant,
) -> bool {
    if bytes == 0 {
        return true;
    }
    let mut map = lock(budget);
    if map.len() > 256 {
        map.retain(|_, (since, _)| now.duration_since(*since) < STASH_WINDOW);
    }
    let entry = map.entry(*peer).or_insert((now, 0));
    if now.duration_since(entry.0) >= STASH_WINDOW {
        *entry = (now, 0);
    }
    entry.1 = entry.1.saturating_add(bytes);
    if entry.1 > MAX_STASH_PER_PEER {
        warn!(
            peer = %peer.short(),
            bytes = entry.1,
            "peer keeps sending operations that cannot be applied; closing the session"
        );
        return false;
    }
    true
}

/// Verifies and stores operations off the async threads (signature checks
/// and SQLite are CPU / disk bound).
async fn verify_and_ingest(
    inner: &Arc<Inner>,
    signed: Vec<proto::SignedOp>,
    from: DeviceId,
) -> Result<Outcome> {
    let inner = inner.clone();
    let rt = inner.rt.clone();
    rt.spawn_blocking(move || {
        let mut ops = Vec::with_capacity(signed.len());
        for s in &signed {
            ops.push(Op::verify(s)?);
        }
        inner.store.ingest(&ops, Some(from), hlc::wall_ms())
    })
    .await
    .map_err(|e| Error::Storage(format!("ingest task failed: {e}")))?
}

/// Dials `device`, performs the handshake and starts a session.
pub(crate) async fn dial(inner: &Arc<Inner>, net: &Arc<Net>, device: DeviceId) -> Result<()> {
    let started = std::time::Instant::now();
    let addr = net.peer_addr(inner, &device)?;
    let conn = tokio::time::timeout(
        inner.cfg.tuning.dial_timeout,
        net.endpoint.connect(addr, ALPN_SYNC),
    )
    .await
    .map_err(|_| Error::Network("connection attempt timed out".into()))?
    .map_err(|e| Error::Network(e.to_string()))?;

    let result = async {
        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        write_frame(&mut send, &frame(Kind::Hello(my_hello(inner)?))).await?;
        // The answer comes from a device this one chose to dial.
        let reply: SyncFrame =
            read_frame_timeout(&mut recv, MAX_SYNC_FRAME, HANDSHAKE_TIMEOUT).await?;
        match reply.kind {
            Some(Kind::Hello(hello)) => {
                let theirs = CircleId::from_slice(&hello.circle_id)?;
                if theirs != inner.store.circle_id()? || !inner.store.is_active_member(&device)? {
                    return Err(Error::NotMember);
                }
                Ok((send, recv, hello))
            }
            Some(Kind::Reject(reject)) => {
                handle_reject(inner, &device, reject).await;
                Err(Error::NotMember)
            }
            _ => Err(Error::Protocol("unexpected reply to hello".into())),
        }
    }
    .await;
    match result {
        Ok((send, recv, hello)) => start_session(
            inner, net, conn, send, recv, device, hello, inner.me, started,
        ),
        Err(e) => {
            let code = if matches!(e, Error::NotMember) {
                CLOSE_NOT_MEMBER
            } else {
                CLOSE_PROTOCOL
            };
            conn.close(code.into(), b"");
            Err(e)
        }
    }
}

/// A peer refused us and may have attached what explains it: the removal
/// of this device (then this device is out, once it sees that the remover
/// is a member), or, from a device in another circle, its removal of
/// itself from ours (it left). Nothing else happens: a member that does not
/// know this device yet will once it syncs.
async fn handle_reject(inner: &Arc<Inner>, peer: &DeviceId, reject: proto::SyncReject) {
    debug!(peer = %peer.short(), code = reject.code, "sync rejected by peer");
    let Some(op) = reject.removal.as_ref().and_then(|s| Op::verify(s).ok()) else {
        return;
    };
    let circle = inner.store.circle_id().ok();
    let relevant = circle.is_some_and(|c| {
        op.as_member_op(&c).is_some_and(|m| {
            m.removal && (m.device == inner.me || (m.device == *peer && m.author == *peer))
        })
    });
    if !relevant {
        return;
    }
    match inner.store.accept_member_ops(std::slice::from_ref(&op)) {
        Ok(outcome) => inner.after_ingest(outcome, Some(*peer)),
        Err(e) => debug!(peer = %peer.short(), "removal not usable: {e}"),
    }
}

enum Verdict {
    /// A member: full session.
    Accept,
    /// Refused, with the removal that explains it, if any.
    Reject(RejectCode, Option<Box<Op>>),
}

/// Handles an incoming sync connection: authorizes the remote device, then
/// starts a session.
pub(crate) async fn accept(inner: &Arc<Inner>, net: &Arc<Net>, conn: Connection) -> Result<()> {
    let started = std::time::Instant::now();
    let remote = DeviceId::from(conn.remote_id());
    let (mut send, mut recv) = tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.accept_bi())
        .await
        .map_err(|_| Error::Network("no stream opened".into()))?
        .map_err(|e| Error::Network(e.to_string()))?;
    let first: SyncFrame =
        read_frame_timeout(&mut recv, MAX_HELLO_FRAME, HANDSHAKE_TIMEOUT).await?;
    let Some(Kind::Hello(hello)) = first.kind else {
        conn.close(CLOSE_PROTOCOL.into(), b"");
        return Err(Error::Protocol("expected hello".into()));
    };

    match authorize(inner, &remote, &hello) {
        Verdict::Accept => {
            write_frame(&mut send, &frame(Kind::Hello(my_hello(inner)?))).await?;
            start_session(inner, net, conn, send, recv, remote, hello, remote, started)
        }
        Verdict::Reject(code, removal) => {
            let reject = proto::SyncReject {
                code: code as i32,
                removal: removal.map(|op| op.to_signed()),
            };
            let _ = write_frame(&mut send, &frame(Kind::Reject(reject))).await;
            let _ = send.finish();
            // Let the rejection reach the peer before the connection goes away.
            let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
            conn.close(CLOSE_NOT_MEMBER.into(), b"");
            Err(Error::NotMember)
        }
    }
}

/// Decides whether `remote` may sync with us.
fn authorize(inner: &Arc<Inner>, remote: &DeviceId, hello: &proto::SyncHello) -> Verdict {
    let refuse = |code| Verdict::Reject(code, None);
    let Ok(mine) = inner.store.circle_id() else {
        return refuse(RejectCode::Unspecified);
    };
    let Ok(theirs) = CircleId::from_slice(&hello.circle_id) else {
        return refuse(RejectCode::CircleMismatch);
    };
    if theirs != mine {
        // If this device was in their circle, tell them how it went out
        // (its removal of itself, or the removal that took it out), so they
        // stop counting it as a member.
        let farewell = inner.store.farewell_for(&theirs).ok().flatten();
        return Verdict::Reject(RejectCode::CircleMismatch, farewell.map(Box::new));
    }
    if inner.store.is_removed(remote).unwrap_or(false) {
        // For good: it is shown the removal, and learns it is out.
        let removal = inner.store.removal_of(remote).ok().flatten();
        return Verdict::Reject(RejectCode::NotMember, removal.map(Box::new));
    }
    if inner.store.is_active_member(remote).unwrap_or(false) {
        return Verdict::Accept;
    }
    // Not known as a member yet: an admission signed by a member counts
    // (the logs that hold it may simply not have arrived here yet).
    let proof = hello.proof.as_ref().and_then(|p| Op::verify(p).ok()).filter(|op| {
        matches!(&op.body, OpBody::MemberAdd { circle, device, .. } if *circle == mine && device == remote)
    });
    if let Some(op) = proof {
        if let Ok(outcome) = inner.store.accept_member_ops(std::slice::from_ref(&op)) {
            inner.after_ingest(outcome, None);
        }
        if inner.store.is_active_member(remote).unwrap_or(false) {
            return Verdict::Accept;
        }
    }
    refuse(RejectCode::NotMember)
}

/// A handshaken connection that is about to become the session with `peer`.
struct Candidate {
    /// When this connection attempt began (before the handshake).
    started: std::time::Instant,
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    peer: DeviceId,
    hello: proto::SyncHello,
    dialer: DeviceId,
}

/// An existing session that has to prove it is alive before a candidate is
/// turned away in its favour.
struct Incumbent {
    id: u64,
    conn: Connection,
    liveness: Liveness,
}

/// Registers a session for `peer`, resolving duplicates, and spawns its
/// tasks.
#[allow(clippy::too_many_arguments)]
fn start_session(
    inner: &Arc<Inner>,
    net: &Arc<Net>,
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    peer: DeviceId,
    hello: proto::SyncHello,
    dialer: DeviceId,
    started: std::time::Instant,
) -> Result<()> {
    let candidate = Candidate {
        started,
        conn,
        send,
        recv,
        peer,
        hello,
        dialer,
    };
    let Some((candidate, incumbent)) = register(inner, net, candidate, None)? else {
        return Ok(());
    };
    // The existing session would win the tie. That is only right if it is
    // still alive: after a crash or a network switch on the peer's side this
    // device may be holding a dead connection without knowing it yet (QUIC
    // notices only after its idle timeout). Ask the old session to answer;
    // if it does not, the new connection takes over.
    let inner = inner.clone();
    let net = net.clone();
    inner.rt.clone().spawn(async move {
        // As long as its path needs (seconds on a busy Bluetooth link).
        let timeout = probe_timeout(&incumbent.conn);
        if incumbent.liveness.probe_for(&incumbent.conn, timeout).await {
            candidate.conn.close(CLOSE_DUPLICATE.into(), b"");
            return;
        }
        debug!(peer = %candidate.peer.short(), "replacing an unresponsive sync session");
        // If yet another session appeared meanwhile and wins, give up.
        if let Ok(Some((candidate, _))) = register(&inner, &net, candidate, Some(incumbent.id)) {
            candidate.conn.close(CLOSE_DUPLICATE.into(), b"");
        }
    });
    Ok(())
}

/// Makes `candidate` the session of its peer, unless a live session has
/// precedence; in that case the candidate is handed back together with the
/// session that must be probed. `dead` names a session known to be
/// unresponsive.
fn register(
    inner: &Arc<Inner>,
    net: &Arc<Net>,
    candidate: Candidate,
    dead: Option<u64>,
) -> Result<Option<(Candidate, Incumbent)>> {
    let id = inner.next_id();
    let cancel = net.cancel.child_token();
    let acked = Arc::new(Mutex::new(vv_from_proto(&candidate.hello.vv)));
    let peer_backlog_done = Arc::new(AtomicBool::new(false));
    let peer_ready = Arc::new(Notify::new());
    let own_backlog_done = Arc::new(AtomicBool::new(false));
    let (cmd_tx, cmd_rx) = mpsc::channel::<WriterCmd>(256);
    let liveness = Liveness {
        tx: cmd_tx.clone(),
        frames: Arc::new(AtomicU64::new(0)),
        checking: Arc::new(AtomicBool::new(false)),
    };
    {
        let mut peers = lock(&inner.peers);
        let Some(slot) = peers.get_mut(&candidate.peer) else {
            candidate.conn.close(CLOSE_NOT_MEMBER.into(), b"");
            return Err(Error::NotMember);
        };
        if let Some(existing) = &slot.session {
            if existing.conn.close_reason().is_none() && dead != Some(existing.id) {
                // A different instance value means the peer's node was
                // restarted: whatever we still hold is a leftover.
                let restarted = !candidate.hello.instance.is_empty()
                    && !existing.peer_instance.is_empty()
                    && candidate.hello.instance != existing.peer_instance;
                // Otherwise two connections between the same pair (both
                // dialed at once): both sides keep the one dialed by the
                // smaller id. With the same dialer the newer one wins.
                if !restarted && candidate.dialer > existing.dialer {
                    let incumbent = Incumbent {
                        id: existing.id,
                        conn: existing.conn.clone(),
                        liveness: existing.liveness.clone(),
                    };
                    return Ok(Some((candidate, incumbent)));
                }
            }
            let restarted = !candidate.hello.instance.is_empty()
                && !existing.peer_instance.is_empty()
                && candidate.hello.instance != existing.peer_instance;
            if existing.conn.close_reason().is_none() {
                existing.cancel.cancel();
                existing.conn.close(CLOSE_DUPLICATE.into(), b"");
            }
            if restarted {
                // Transfer connections from before the restart are dead
                // too; while they linger they pin iroh's path selection to
                // the peer's old address.
                slot.close_leftovers(candidate.started, CLOSE_DUPLICATE);
            }
        }
        slot.session = Some(SessionHandle {
            id,
            conn: candidate.conn.clone(),
            dialer: candidate.dialer,
            cancel: cancel.clone(),
            acked: acked.clone(),
            peer_backlog_done: peer_backlog_done.clone(),
            peer_instance: candidate.hello.instance.clone(),
            liveness: liveness.clone(),
        });
    }
    // The peer is the authority on its own log: if the copy held here does
    // not agree with what it says it holds, the copy goes, and the peer is
    // asked to send its log again (from what is held now).
    let (seq, tip) = candidate
        .hello
        .vv
        .iter()
        .find(|e| e.author == candidate.peer.as_bytes())
        .map(|e| {
            (
                e.seq,
                <[u8; 32]>::try_from(e.tip.as_slice()).unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    if inner
        .store
        .drop_divergent_log(&candidate.peer, seq, &tip)
        .unwrap_or(false)
    {
        debug!(peer = %candidate.peer.short(), "the peer holds another log of its own; fetching it again");
        let have = proto::SyncHave {
            vv: my_vv(inner)?,
            resync: true,
        };
        let _ = cmd_tx.try_send(WriterCmd::Frame(frame(Kind::Have(have))));
    }
    inner.rt.spawn(run_session(
        inner.clone(),
        Session {
            id,
            conn: candidate.conn,
            peer: candidate.peer,
            cancel,
            acked,
            peer_backlog_done,
            peer_ready,
            own_backlog_done,
            cmd_tx,
            cmd_rx,
            frames: liveness.frames,
        },
        candidate.send,
        candidate.recv,
    ));
    Ok(None)
}

struct Session {
    id: u64,
    conn: Connection,
    peer: DeviceId,
    cancel: CancellationToken,
    acked: Arc<Mutex<BTreeMap<DeviceId, u64>>>,
    peer_backlog_done: Arc<AtomicBool>,
    /// Signalled when the peer's backlog is done (messages may go).
    peer_ready: Arc<Notify>,
    /// This side sent the frame that ends its backlog.
    own_backlog_done: Arc<AtomicBool>,
    cmd_tx: mpsc::Sender<WriterCmd>,
    cmd_rx: mpsc::Receiver<WriterCmd>,
    frames: Arc<AtomicU64>,
}

async fn run_session(inner: Arc<Inner>, s: Session, send: SendStream, mut recv: RecvStream) {
    let peer = s.peer;
    debug!(peer = %peer.short(), session = s.id, "sync session started");

    // Path monitor: reports Relay/Bluetooth/Direct and ends the session when the
    // connection dies.
    let mut path_rx = net::watch_paths(&inner.rt, &s.conn);
    let mut reported = *path_rx.borrow();
    net::set_peer_state(&inner, &peer, s.id, reported);
    net::remember_addrs(&inner, &peer, &s.conn);
    let monitor = {
        let inner = inner.clone();
        let cancel = s.cancel.clone();
        let weak = s.conn.weak_handle();
        let id = s.id;
        let rt = inner.rt.clone();
        rt.spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    r = path_rx.changed() => if r.is_err() { break },
                }
                let mut state = *path_rx.borrow_and_update();
                // A drop from direct to a slow line is often over within a
                // moment (path re-selection); report it only if it lasts.
                while state.is_slow() && reported == ConnState::Direct {
                    tokio::select! {
                        _ = cancel.cancelled() => return,
                        _ = tokio::time::sleep(RELAY_SETTLE) => break,
                        r = path_rx.changed() => {
                            if r.is_err() {
                                state = ConnState::Offline;
                            } else {
                                state = *path_rx.borrow_and_update();
                            }
                        }
                    }
                }
                if state == ConnState::Offline {
                    break;
                }
                reported = state;
                net::set_peer_state(&inner, &peer, id, state);
                if state == ConnState::Direct {
                    if let Some(conn) = weak.upgrade() {
                        net::remember_addrs(&inner, &peer, &conn);
                    }
                }
            }
            cancel.cancel();
        })
    };

    let cmd_tx = s.cmd_tx;
    let writer = inner.rt.spawn(writer_loop(
        inner.clone(),
        send,
        peer,
        s.cmd_rx,
        s.acked.clone(),
        s.cancel.clone(),
        MsgGate {
            peer_backlog_done: s.peer_backlog_done.clone(),
            peer_ready: s.peer_ready.clone(),
            own_backlog_done: s.own_backlog_done.clone(),
        },
    ));

    let mut close_code = CLOSE_OK;
    loop {
        // Not cancel safe, which is fine: the session ends on cancellation.
        let next = tokio::select! {
            _ = s.cancel.cancelled() => break,
            f = read_frame::<SyncFrame>(&mut recv, MAX_SYNC_FRAME) => f,
        };
        let kind = match next {
            Ok(Some(f)) => {
                // Any frame proves that the peer is still there.
                s.frames.fetch_add(1, Ordering::Relaxed);
                f.kind
            }
            Ok(None) => break,
            Err(e) => {
                debug!(peer = %peer.short(), "sync read ended: {e}");
                break;
            }
        };
        match kind {
            Some(Kind::Ops(ops)) => {
                if ops.ops.len() > MAX_OPS_PER_FRAME {
                    close_code = CLOSE_PROTOCOL;
                    break;
                }
                let backlog_done = ops.backlog_done;
                let sender_vv = vv_from_proto(&ops.vv);
                let mut resync = false;
                if !ops.ops.is_empty() {
                    match verify_and_ingest(&inner, ops.ops, peer).await {
                        Ok(outcome) => {
                            // The peer showed its own log, and the copy
                            // held here was dropped: it sends it again.
                            resync = !outcome.rewound.is_empty();
                            let stashed = outcome.stashed_bytes;
                            inner.after_ingest(outcome, Some(peer));
                            if !charge_stash(&inner, &peer, stashed) {
                                close_code = CLOSE_PROTOCOL;
                                break;
                            }
                        }
                        Err(e) => {
                            // A bad signature or malformed operation: this
                            // peer is not following the protocol.
                            warn!(peer = %peer.short(), "dropping sync session: {e}");
                            close_code = CLOSE_PROTOCOL;
                            break;
                        }
                    }
                }
                if !sender_vv.is_empty() {
                    let mut acked = lock(&s.acked);
                    for (author, seq) in sender_vv {
                        let entry = acked.entry(author).or_insert(0);
                        *entry = (*entry).max(seq);
                    }
                }
                if backlog_done {
                    s.peer_backlog_done.store(true, Ordering::Relaxed);
                    s.peer_ready.notify_one();
                }
                let have = match my_vv(&inner) {
                    Ok(vv) => proto::SyncHave { vv, resync },
                    Err(e) => {
                        warn!("cannot read version vector: {e}");
                        break;
                    }
                };
                if cmd_tx
                    .send(WriterCmd::Frame(frame(Kind::Have(have))))
                    .await
                    .is_err()
                {
                    break;
                }
                inner.bump_peers();
            }
            Some(Kind::Have(have)) => {
                {
                    let mut acked = lock(&s.acked);
                    if have.resync {
                        // What the peer holds now, also where it is less
                        // than before (it dropped a log it got wrong).
                        *acked = vv_from_proto(&have.vv);
                    } else {
                        for (author, seq) in vv_from_proto(&have.vv) {
                            let entry = acked.entry(author).or_insert(0);
                            *entry = (*entry).max(seq);
                        }
                    }
                }
                if have.resync && cmd_tx.send(WriterCmd::Backlog).await.is_err() {
                    break;
                }
                inner.bump_peers();
            }
            Some(Kind::Msgs(msgs)) => {
                // Messages come only after both backlogs, and in frames of
                // limited size.
                if !s.peer_backlog_done.load(Ordering::Relaxed)
                    || !s.own_backlog_done.load(Ordering::Relaxed)
                    || msgs.msgs.len() > MAX_MSGS_PER_FRAME
                {
                    warn!(peer = %peer.short(), "messages before the backlogs ended, or too many; dropping the session");
                    close_code = CLOSE_PROTOCOL;
                    break;
                }
                let acks = match take_msgs(&inner, peer, msgs.msgs).await {
                    Ok(acks) => acks,
                    Err(e) => {
                        warn!(peer = %peer.short(), "cannot store messages: {e}");
                        break;
                    }
                };
                if !acks.is_empty() {
                    let frame = frame(Kind::MsgAcks(proto::SyncMsgAcks { acks }));
                    if cmd_tx.send(WriterCmd::Frame(frame)).await.is_err() {
                        break;
                    }
                }
            }
            Some(Kind::MsgAcks(acks)) => {
                if acks.acks.len() > MAX_ACKS_PER_FRAME {
                    close_code = CLOSE_PROTOCOL;
                    break;
                }
                let answers: Vec<(ItemId, MsgAckState)> = acks
                    .acks
                    .iter()
                    .filter_map(|a| {
                        let author = DeviceId::from_slice(&a.author).ok()?;
                        let state = MsgAckState::try_from(a.state).ok()?;
                        Some((ItemId::new(author, a.stamp), state))
                    })
                    .collect();
                match inner.store.apply_acks(&peer, &answers) {
                    Ok(changed) => inner.deliveries_changed(&changed),
                    Err(e) => {
                        warn!("cannot record delivery answers: {e}");
                        break;
                    }
                }
            }
            Some(Kind::Reject(reject)) => {
                handle_reject(&inner, &peer, reject).await;
                break;
            }
            Some(Kind::Ping(ping)) => {
                let pong = frame(Kind::Pong(ping));
                if cmd_tx.send(WriterCmd::Frame(pong)).await.is_err() {
                    break;
                }
            }
            // A pong was already counted above. A second hello or a frame
            // from a newer version is ignored.
            Some(Kind::Pong(_)) | Some(Kind::Hello(_)) | None => {}
        }
    }

    s.cancel.cancel();
    // Let the writer flush what it is in the middle of, briefly.
    let _ = tokio::time::timeout(Duration::from_secs(1), writer).await;
    monitor.abort();
    s.conn.close(close_code.into(), b"");
    net::session_ended(&inner, &peer, s.id);
    debug!(peer = %peer.short(), session = s.id, "sync session ended");
}

/// Verifies and stores messages that came on the session with `peer`;
/// returns the answers to send back (after storing, as the design wants).
async fn take_msgs(
    inner: &Arc<Inner>,
    peer: DeviceId,
    signed: Vec<proto::SignedMsg>,
) -> Result<Vec<proto::MsgAck>> {
    let worker = inner.clone();
    let rt = inner.rt.clone();
    let (outcome, refused) = rt
        .spawn_blocking(move || -> Result<_> {
            let mut ok = Vec::with_capacity(signed.len());
            let mut refused = Vec::new();
            for s in &signed {
                match Msg::verify(s) {
                    Ok(msg) => ok.push(msg),
                    Err(e) => {
                        debug!(peer = %peer.short(), "message refused: {e}");
                        // Answered when it can be named at all.
                        refused.extend(Msg::peek_id(&s.payload));
                    }
                }
            }
            let outcome = worker.store.receive_msgs(&ok, Some(peer), hlc::wall_ms())?;
            Ok((outcome, refused))
        })
        .await
        .map_err(|e| Error::Storage(format!("message task failed: {e}")))??;
    inner.after_msgs(&outcome, Some(peer));
    let ack = |id: &ItemId, state: MsgAckState| proto::MsgAck {
        author: id.author.as_bytes().to_vec(),
        stamp: id.seq,
        state: state as i32,
    };
    // Put off for a passing reason: no answer, the author tries again on a
    // later connection.
    let mut acks: Vec<proto::MsgAck> = outcome
        .verdicts
        .iter()
        .filter_map(|(id, verdict)| match verdict {
            store::Verdict::Received => Some(ack(id, MsgAckState::Received)),
            store::Verdict::Refused => Some(ack(id, MsgAckState::Refused)),
            store::Verdict::Later => None,
        })
        .collect();
    acks.extend(refused.iter().map(|id| ack(id, MsgAckState::Refused)));
    Ok(acks)
}

/// What the writer needs to know to start sending messages: both backlogs
/// have to be done.
struct MsgGate {
    peer_backlog_done: Arc<AtomicBool>,
    peer_ready: Arc<Notify>,
    own_backlog_done: Arc<AtomicBool>,
}

/// Sends `peer` every message of this device it has not confirmed yet, and
/// the `file_done` answers it is owed as the author of files completed
/// here.
async fn send_msg_backlog(
    inner: &Arc<Inner>,
    send: &mut SendStream,
    peer: &DeviceId,
) -> Result<()> {
    // Given-up deliveries are not tried again.
    if let Ok(changed) = inner
        .store
        .expire_deliveries(hlc::wall_ms(), inner.cfg.tuning.delivery_ttl)
    {
        inner.deliveries_changed(&changed);
    }
    let msgs = inner.store.outgoing_to(peer)?;
    send_msgs(inner, send, peer, &msgs).await?;
    let told = inner.store.file_done_untold(peer)?;
    for chunk in told.chunks(MAX_ACKS_PER_FRAME) {
        send_file_done(inner, send, peer, chunk).await?;
    }
    Ok(())
}

/// Sends `peer` messages in frames of limited size. Right before each
/// frame goes out it is checked again that `peer` is still a member and
/// that each message is still owed to it (`waiting` or `mailed`: not
/// cancelled, deleted or withdrawn meanwhile).
async fn send_msgs(
    inner: &Arc<Inner>,
    send: &mut SendStream,
    peer: &DeviceId,
    msgs: &[Msg],
) -> Result<()> {
    for chunk in frames_of(msgs) {
        if !inner.store.is_active_member(peer)? {
            return Ok(());
        }
        let mut owed = Vec::with_capacity(chunk.len());
        for msg in chunk {
            if inner.store.owes(peer, msg.stamp)? {
                owed.push(msg.to_signed());
            }
        }
        if !owed.is_empty() {
            write_frame(send, &frame(Kind::Msgs(proto::SyncMsgs { msgs: owed }))).await?;
            check_if_unanswered(inner, peer);
        }
    }
    Ok(())
}

/// Splits messages into frames: at most `MAX_MSGS_PER_FRAME` and about
/// `SEND_MSG_BYTES` each.
fn frames_of(msgs: &[Msg]) -> Vec<&[Msg]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut bytes = 0usize;
    for (i, msg) in msgs.iter().enumerate() {
        if i > start && (i - start >= MAX_MSGS_PER_FRAME || bytes + msg.wire_len() > SEND_MSG_BYTES)
        {
            out.push(&msgs[start..i]);
            start = i;
            bytes = 0;
        }
        bytes += msg.wire_len();
    }
    if start < msgs.len() {
        out.push(&msgs[start..]);
    }
    out
}

/// Tells `author` that the files of its messages `stamps` are complete
/// here, and notes that it was told.
async fn send_file_done(
    inner: &Arc<Inner>,
    send: &mut SendStream,
    author: &DeviceId,
    stamps: &[u64],
) -> Result<()> {
    if stamps.is_empty() {
        return Ok(());
    }
    let acks = stamps
        .iter()
        .map(|stamp| proto::MsgAck {
            author: author.as_bytes().to_vec(),
            stamp: *stamp,
            state: MsgAckState::FileDone as i32,
        })
        .collect();
    write_frame(send, &frame(Kind::MsgAcks(proto::SyncMsgAcks { acks }))).await?;
    for stamp in stamps {
        inner.store.set_done_told(&ItemId::new(*author, *stamp))?;
    }
    Ok(())
}

async fn writer_loop(
    inner: Arc<Inner>,
    mut send: SendStream,
    peer: DeviceId,
    mut cmd_rx: mpsc::Receiver<WriterCmd>,
    acked: Arc<Mutex<BTreeMap<DeviceId, u64>>>,
    cancel: CancellationToken,
    gate: MsgGate,
) {
    // Subscribe before reading the backlog so nothing falls in between.
    let mut forwards = inner.new_ops.subscribe();
    let mut resync = inner.resync.subscribe();
    let mut new_msgs = inner.new_msgs.subscribe();
    let mut files_done = inner.files_done.subscribe();
    // Messages go once both sides sent their backlog.
    let mut msgs_on = false;
    let result: Result<()> = async {
        send_backlog(&inner, &mut send, &acked, true, Some(&gate.own_backlog_done)).await?;
        loop {
            if !msgs_on && gate.peer_backlog_done.load(Ordering::Relaxed) {
                msgs_on = true;
                send_msg_backlog(&inner, &mut send, &peer).await?;
            }
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                _ = gate.peer_ready.notified(), if !msgs_on => {}
                msg = new_msgs.recv() => match msg {
                    Ok(msg) => {
                        if msgs_on && msg.recipients.contains(&peer) {
                            send_msgs(&inner, &mut send, &peer, std::slice::from_ref(&*msg)).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if msgs_on {
                            send_msg_backlog(&inner, &mut send, &peer).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                done = files_done.recv() => match done {
                    Ok(item) => {
                        if msgs_on && item.author == peer {
                            send_file_done(&inner, &mut send, &peer, &[item.seq]).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if msgs_on {
                            let told = inner.store.file_done_untold(&peer)?;
                            for chunk in told.chunks(MAX_ACKS_PER_FRAME) {
                                send_file_done(&inner, &mut send, &peer, chunk).await?;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                cmd = cmd_rx.recv() => match cmd {
                    Some(WriterCmd::Frame(f)) => write_frame(&mut send, &f).await?,
                    Some(WriterCmd::Backlog) => send_backlog(&inner, &mut send, &acked, false, None).await?,
                    None => return Ok(()),
                },
                fwd = forwards.recv() => match fwd {
                    Ok(fwd) => {
                        if fwd.origin == Some(peer) {
                            continue;
                        }
                        let known = lock(&acked).get(&fwd.op.author).copied().unwrap_or(0);
                        if known >= fwd.op.seq {
                            continue;
                        }
                        let ops = proto::SyncOps {
                            ops: vec![fwd.op.to_signed()],
                            backlog_done: false,
                            vv: my_vv(&inner)?,
                        };
                        write_frame(&mut send, &frame(Kind::Ops(ops))).await?;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        send_backlog(&inner, &mut send, &acked, false, None).await?;
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                changed = resync.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                    let have = proto::SyncHave {
                        vv: my_vv(&inner)?,
                        resync: true,
                    };
                    write_frame(&mut send, &frame(Kind::Have(have))).await?;
                }
            }
        }
    }
    .await;
    if let Err(e) = result {
        debug!(peer = %peer.short(), "sync writer ended: {e}");
        cancel.cancel();
    }
    let _ = send.finish();
}

/// Sends every stored operation above the peer's acknowledged vector.
/// With `mark_done`, ends with the frame that ends the backlog; `done` is
/// set just before that frame goes out.
pub(crate) async fn send_backlog(
    inner: &Arc<Inner>,
    send: &mut SendStream,
    acked: &Arc<Mutex<BTreeMap<DeviceId, u64>>>,
    mark_done: bool,
    done: Option<&AtomicBool>,
) -> Result<()> {
    inner.backlogs_sent.fetch_add(1, Ordering::Relaxed);
    let peer_vv = lock(acked).clone();
    let mut batch: Vec<proto::SignedOp> = Vec::new();
    let mut batch_bytes = 0usize;
    macro_rules! push {
        ($op:expr) => {{
            let op: &Op = $op;
            batch_bytes += op.wire_len();
            batch.push(op.to_signed());
            if batch.len() >= SEND_BATCH_OPS || batch_bytes >= SEND_BATCH_BYTES {
                let ops = proto::SyncOps {
                    ops: std::mem::take(&mut batch),
                    backlog_done: false,
                    vv: Vec::new(),
                };
                batch_bytes = 0;
                write_frame(send, &frame(Kind::Ops(ops))).await?;
            }
        }};
    }

    // Each log in order (the receiver verifies the hash chain as it goes).
    for (author, limit) in inner.store.authors()? {
        let mut cursor = peer_vv.get(&author).copied().unwrap_or(0);
        while cursor < limit {
            let ops =
                inner
                    .store
                    .ops_after(&author, cursor, limit, SEND_BATCH_OPS, SEND_BATCH_BYTES)?;
            let Some(last) = ops.last() else {
                break;
            };
            cursor = last.seq;
            for op in &ops {
                push!(op);
            }
        }
    }
    if !batch.is_empty() {
        let ops = proto::SyncOps {
            ops: std::mem::take(&mut batch),
            backlog_done: false,
            vv: Vec::new(),
        };
        write_frame(send, &frame(Kind::Ops(ops))).await?;
    }
    if mark_done {
        if let Some(done) = done {
            done.store(true, Ordering::Relaxed);
        }
        let ops = proto::SyncOps {
            ops: batch,
            backlog_done: mark_done,
            vv: my_vv(inner)?,
        };
        write_frame(send, &frame(Kind::Ops(ops))).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::{OpBody, MAX_DEVICE_NAME_BYTES};
    use crate::types::Platform;
    use iroh::SecretKey;
    use prost::Message;

    /// Review finding C: the hello limit is above the largest hello a
    /// legitimate device sends, and far below the general frame limit.
    #[test]
    fn largest_hello_fits() {
        let secret = SecretKey::generate();
        let circle = CircleId::random();
        let device = DeviceId::from_bytes([7; 32]);
        let admission = Op::create(
            &secret,
            u64::MAX,
            u64::MAX,
            [0xff; 32],
            OpBody::MemberAdd {
                circle,
                device,
                name: "n".repeat(MAX_DEVICE_NAME_BYTES),
                platform: Platform::Android,
            },
        )
        .unwrap();
        let hello = proto::SyncHello {
            circle_id: circle.as_bytes().to_vec(),
            vv: (0..MAX_VV_ENTRIES as u32)
                .map(|i| {
                    let mut id = [0xffu8; 32];
                    id[..4].copy_from_slice(&i.to_be_bytes());
                    proto::VvEntry {
                        author: id.to_vec(),
                        seq: u64::MAX,
                        tip: vec![0xff; 32],
                    }
                })
                .collect(),
            proof: Some(admission.to_signed()),
            instance: vec![0xff; 16],
        };
        let len = frame(Kind::Hello(hello)).encode_to_vec().len();
        assert!(len <= MAX_HELLO_FRAME, "{len}");
    }

    /// Review finding B: one peer can only put a bounded amount into the
    /// waiting area per window; others are not affected.
    #[test]
    fn stash_budget_is_per_peer_and_per_window() {
        let budget = Mutex::new(HashMap::new());
        let a = DeviceId::from_bytes([1; 32]);
        let b = DeviceId::from_bytes([2; 32]);
        let t0 = std::time::Instant::now();
        assert!(charge(&budget, &a, MAX_STASH_PER_PEER, t0));
        assert!(!charge(&budget, &a, 1, t0));
        assert!(charge(&budget, &b, MAX_STASH_PER_PEER, t0));
        // Nothing stashed costs nothing.
        assert!(charge(&budget, &a, 0, t0));
        // A new window starts over.
        assert!(charge(&budget, &a, 1, t0 + STASH_WINDOW));
    }
}
