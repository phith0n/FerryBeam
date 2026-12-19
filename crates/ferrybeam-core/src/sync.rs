//! Sync protocol (`ferrybeam/sync/1`).
//!
//! One bidirectional stream per connection, opened by the dialer. Both sides
//! send a `Hello` with their circle id and version vector. Then each side
//! sends what the other lacks (membership operations first, so every author
//! is known before its operations arrive), marks the end of that backlog,
//! and keeps forwarding new operations as they appear. The receiver answers
//! every batch with `Have` (its version vector), which is how a sender knows
//! what has really arrived.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::{
    error::{Error, Result},
    hlc,
    net::{self, Net, SessionHandle},
    node::{lock, Inner},
    op::{Op, OpBody},
    proto::{self, sync_frame::Kind, RejectCode, SyncFrame},
    store::Outcome,
    types::{CircleId, ConnState, DeviceId},
    wire::{
        read_frame, read_frame_timeout, write_frame, ALPN_SYNC, CLOSE_DUPLICATE, CLOSE_NOT_MEMBER,
        CLOSE_OK, CLOSE_PROTOCOL, CLOSE_RETRY, MAX_SYNC_FRAME,
    },
};

/// Most operations accepted in one frame.
const MAX_OPS_PER_FRAME: usize = 5_000;
/// Operations per frame when sending.
const SEND_BATCH_OPS: usize = 500;
/// Approximate payload bytes per frame when sending.
const SEND_BATCH_BYTES: usize = 1024 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Largest hello (or rejection) accepted, read before the other side is
/// authorized. The largest legitimate hello holds 4096 version vector
/// entries (about 46 bytes each, 188 KiB; more are ignored anyway), 32
/// removals with 64 tags each (about 2.4 KiB each, 77 KiB) and one
/// admission (under 1 KiB): about 270 KiB. See the test
/// `largest_hello_fits`.
pub(crate) const MAX_HELLO_FRAME: usize = 320 * 1024;
/// Payload bytes one peer may put into the waiting area for early
/// operations per `STASH_WINDOW`; a session that goes beyond is closed.
const MAX_STASH_PER_PEER: u64 = 16 * 1024 * 1024;
const STASH_WINDOW: Duration = Duration::from_secs(600);
/// How long, and how much, we listen to a device that presents an
/// admission we cannot verify yet.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(60);
const LISTEN_MAX_BYTES: usize = 64 * 1024 * 1024;

/// A peer is reported as "relay" only after its path has stayed on the relay
/// this long; shorter drops from a direct path are not reported at all.
const RELAY_SETTLE: Duration = Duration::from_secs(3);

/// How long an established session may take to answer a liveness probe
/// before a newer connection from the same peer replaces it.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Handle to check whether an established session still answers.
#[derive(Clone)]
pub(crate) struct Liveness {
    tx: mpsc::Sender<WriterCmd>,
    /// Counts frames received on the session.
    frames: Arc<AtomicU64>,
}

impl Liveness {
    /// Sends a ping and reports whether anything came back in time.
    async fn probe(&self, conn: &Connection) -> bool {
        let before = self.frames.load(Ordering::Relaxed);
        let ping = frame(Kind::Ping(proto::SyncPing {
            nonce: rand::random(),
        }));
        if self.tx.send(WriterCmd::Frame(ping)).await.is_err() {
            return false;
        }
        let deadline = tokio::time::Instant::now() + PROBE_TIMEOUT;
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

enum WriterCmd {
    Frame(SyncFrame),
    /// Send everything the peer lacks according to its acknowledged vector.
    Backlog,
}

fn frame(kind: Kind) -> SyncFrame {
    SyncFrame { kind: Some(kind) }
}

fn vv_to_proto(vv: &BTreeMap<DeviceId, u64>) -> Vec<proto::VvEntry> {
    vv.iter()
        .map(|(author, seq)| proto::VvEntry {
            author: author.as_bytes().to_vec(),
            seq: *seq,
        })
        .collect()
}

fn vv_from_proto(entries: &[proto::VvEntry]) -> BTreeMap<DeviceId, u64> {
    entries
        .iter()
        .take(4096)
        .filter_map(|e| Some((DeviceId::from_slice(&e.author).ok()?, e.seq)))
        .collect()
}

fn my_hello(inner: &Inner) -> Result<proto::SyncHello> {
    Ok(proto::SyncHello {
        circle_id: inner.store.circle_id()?.as_bytes().to_vec(),
        vv: vv_to_proto(&inner.store.version_vector()?),
        proof: inner.store.membership_proof()?,
        instance: inner.instance.to_vec(),
        removals: inner
            .store
            .own_removals()?
            .iter()
            .map(Op::to_signed)
            .collect(),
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
    mut carry: Vec<Op>,
) -> Result<Outcome> {
    let inner = inner.clone();
    let rt = inner.rt.clone();
    rt.spawn_blocking(move || {
        for s in &signed {
            carry.push(Op::verify(s)?);
        }
        inner.store.ingest(&carry, hlc::wall_ms())
    })
    .await
    .map_err(|e| Error::Storage(format!("ingest task failed: {e}")))?
}

/// Dials `device`, performs the handshake and starts a session.
pub(crate) async fn dial(inner: &Arc<Inner>, net: &Arc<Net>, device: DeviceId) -> Result<()> {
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
        let reply: SyncFrame =
            read_frame_timeout(&mut recv, MAX_HELLO_FRAME, HANDSHAKE_TIMEOUT).await?;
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
        Ok((send, recv, hello)) => {
            start_session(inner, net, conn, send, recv, device, hello, inner.me)
        }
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

/// A peer refused us and may have attached the removals that explain why
/// (we were removed, or it left the circle).
async fn handle_reject(inner: &Arc<Inner>, peer: &DeviceId, reject: proto::SyncReject) {
    debug!(peer = %peer.short(), code = reject.code, "sync rejected by peer");
    let Ok(circle) = inner.store.circle_id() else {
        return;
    };
    let mut rest = Vec::new();
    for proof in reject.proofs.into_iter().take(16) {
        let Ok(op) = Op::verify(&proof) else {
            continue;
        };
        // A removal of this device signed by a device that is a member in
        // our view: we are out. (Our copy of the signer's log may not reach
        // that far, so this is taken on the signature alone; it only ever
        // affects this device itself.)
        let removes_us = matches!(
            &op.body,
            OpBody::MemberRemove { circle: c, device, .. } if *c == circle && *device == inner.me
        );
        if removes_us && inner.store.is_active_member(&op.author).unwrap_or(false) {
            inner.handle_removed_self();
            return;
        }
        rest.push(proof);
    }
    // Anything else (a removal signed by a device we consider removed: one
    // half of a mutual removal) goes through the normal rules.
    if !rest.is_empty() {
        match verify_and_ingest(inner, rest, Vec::new()).await {
            Ok(outcome) => inner.after_ingest(outcome, Some(*peer)),
            Err(e) => debug!(peer = %peer.short(), "rejection proof not usable: {e}"),
        }
    }
}

enum Verdict {
    /// A member: full session.
    Accept,
    /// Not a member in our view, but it presents an admission signed by a
    /// member whose log we have not caught up with: listen (send nothing)
    /// so it can bring us up to date.
    Listen,
    /// Refused, with the removals that explain it.
    Reject(RejectCode, Vec<Op>),
}

/// Handles an incoming sync connection: authorizes the remote device, then
/// starts a session.
pub(crate) async fn accept(inner: &Arc<Inner>, net: &Arc<Net>, conn: Connection) -> Result<()> {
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

    match authorize(inner, &remote, &hello).await {
        Verdict::Accept => {
            write_frame(&mut send, &frame(Kind::Hello(my_hello(inner)?))).await?;
            start_session(inner, net, conn, send, recv, remote, hello, remote)
        }
        Verdict::Listen => {
            write_frame(&mut send, &frame(Kind::Hello(my_hello(inner)?))).await?;
            listen(inner, &conn, &mut send, &mut recv, remote).await
        }
        Verdict::Reject(code, proofs) => {
            let reject = proto::SyncReject {
                code: code as i32,
                proofs: proofs.iter().map(Op::to_signed).collect(),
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

/// Receives operations from a device that is not a member in our view yet.
/// Operations are self-authenticating (signed and chained), so taking them
/// from anybody is safe; nothing is sent back except what we already hold.
/// Ends as soon as the device turns out to be a member (it reconnects for a
/// full session), or after a while if it does not.
async fn listen(
    inner: &Arc<Inner>,
    conn: &Connection,
    send: &mut SendStream,
    recv: &mut RecvStream,
    remote: DeviceId,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + LISTEN_TIMEOUT;
    let mut budget = LISTEN_MAX_BYTES;
    loop {
        if inner.store.is_active_member(&remote)? {
            conn.close(CLOSE_RETRY.into(), b"");
            return Ok(());
        }
        let next = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => break,
            _ = inner.shutdown.cancelled() => break,
            f = read_frame::<SyncFrame>(recv, MAX_SYNC_FRAME) => f,
        };
        let Ok(Some(SyncFrame {
            kind: Some(Kind::Ops(ops)),
        })) = next
        else {
            if matches!(next, Ok(Some(_))) {
                continue;
            }
            break;
        };
        let size: usize = ops.ops.iter().map(|o| o.payload.len()).sum();
        if ops.ops.len() > MAX_OPS_PER_FRAME || size > budget {
            break;
        }
        budget -= size;
        match verify_and_ingest(inner, ops.ops, Vec::new()).await {
            Ok(outcome) => {
                let stashed = outcome.stashed_bytes;
                inner.after_ingest(outcome, Some(remote));
                if !charge_stash(inner, &remote, stashed) {
                    break;
                }
            }
            Err(_) => break,
        }
        let have = proto::SyncHave {
            vv: vv_to_proto(&inner.store.version_vector()?),
            resync: false,
        };
        write_frame(send, &frame(Kind::Have(have))).await?;
    }
    conn.close(CLOSE_NOT_MEMBER.into(), b"");
    Err(Error::NotMember)
}

/// Decides whether `remote` may sync with us.
async fn authorize(inner: &Arc<Inner>, remote: &DeviceId, hello: &proto::SyncHello) -> Verdict {
    let refuse = |code| Verdict::Reject(code, Vec::new());
    let Ok(mine) = inner.store.circle_id() else {
        return refuse(RejectCode::Unspecified);
    };
    let Ok(theirs) = CircleId::from_slice(&hello.circle_id) else {
        return refuse(RejectCode::CircleMismatch);
    };
    if theirs != mine {
        // If this device left their circle, tell them with the signed
        // removal so they stop considering it a member.
        let proof = inner.store.own_leave_op(&theirs).ok().flatten();
        return Verdict::Reject(RejectCode::CircleMismatch, proof.into_iter().collect());
    }
    // Removals the remote signed itself. If we consider it removed, one of
    // them may be the other half of a mutual removal, which every device
    // has to see to arrive at the same member list.
    let own: Vec<proto::SignedOp> = hello
        .removals
        .iter()
        .take(32)
        .filter(|signed| {
            Op::verify(signed).is_ok_and(|op| {
                op.author == *remote && matches!(op.body, OpBody::MemberRemove { .. })
            })
        })
        .cloned()
        .collect();
    if !own.is_empty() && !inner.store.is_active_member(remote).unwrap_or(false) {
        // The explanation for the remote is collected first: taking in its
        // removals may put this device itself out of the circle.
        let proofs = inner.store.removal_ops_for(remote).unwrap_or_default();
        if let Ok(outcome) = verify_and_ingest(inner, own, Vec::new()).await {
            inner.after_ingest(outcome, Some(*remote));
        }
        if inner.store.circle_id().ok() != Some(mine) {
            return Verdict::Reject(RejectCode::NotMember, proofs);
        }
    }
    if inner.store.is_active_member(remote).unwrap_or(false) {
        return Verdict::Accept;
    }
    // Not a member in our view. A device that was just admitted may know it
    // before we do. Its admission only counts once it is part of the
    // admitting member's verified log, so we do not take it on its own; but
    // if a member in good standing signed it and we simply have not caught
    // up with that member's log, we let the device bring us up to date.
    if let Some(Ok(op)) = hello.proof.as_ref().map(Op::verify) {
        let names_remote = matches!(
            &op.body,
            OpBody::MemberAdd { circle, device, .. } if *circle == mine && device == remote
        );
        let behind = inner.store.is_active_member(&op.author).unwrap_or(false)
            && inner.store.max_seq(&op.author).unwrap_or(u64::MAX) < op.seq;
        if names_remote && behind {
            return Verdict::Listen;
        }
    }
    let proofs = inner.store.removal_ops_for(remote).unwrap_or_default();
    Verdict::Reject(RejectCode::NotMember, proofs)
}

/// A handshaken connection that is about to become the session with `peer`.
struct Candidate {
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
) -> Result<()> {
    let candidate = Candidate {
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
        if incumbent.liveness.probe(&incumbent.conn).await {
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
    let (cmd_tx, cmd_rx) = mpsc::channel::<WriterCmd>(256);
    let liveness = Liveness {
        tx: cmd_tx.clone(),
        frames: Arc::new(AtomicU64::new(0)),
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
            if existing.conn.close_reason().is_none() {
                existing.cancel.cancel();
                existing.conn.close(CLOSE_DUPLICATE.into(), b"");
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
    inner.rt.spawn(run_session(
        inner.clone(),
        Session {
            id,
            conn: candidate.conn,
            peer: candidate.peer,
            cancel,
            acked,
            peer_backlog_done,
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
    cmd_tx: mpsc::Sender<WriterCmd>,
    cmd_rx: mpsc::Receiver<WriterCmd>,
    frames: Arc<AtomicU64>,
}

async fn run_session(inner: Arc<Inner>, s: Session, send: SendStream, mut recv: RecvStream) {
    let peer = s.peer;
    debug!(peer = %peer.short(), session = s.id, "sync session started");

    // Path monitor: reports Relay/Direct and ends the session when the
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
                // A drop from direct to the relay is often over within a
                // moment (path re-selection); report it only if it lasts.
                while state == ConnState::Relay && reported == ConnState::Direct {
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
    ));

    let mut deferred: Vec<Op> = Vec::new();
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
                if !ops.ops.is_empty() || !deferred.is_empty() {
                    let carry = std::mem::take(&mut deferred);
                    match verify_and_ingest(&inner, ops.ops, carry).await {
                        Ok(mut outcome) => {
                            // Operations that cannot be applied yet wait
                            // in the store; nothing to carry here.
                            outcome.deferred.clear();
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
                }
                let have = match inner.store.version_vector() {
                    Ok(vv) => proto::SyncHave {
                        vv: vv_to_proto(&vv),
                        resync: false,
                    },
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
                    for (author, seq) in vv_from_proto(&have.vv) {
                        let entry = acked.entry(author).or_insert(0);
                        *entry = (*entry).max(seq);
                    }
                }
                if have.resync && cmd_tx.send(WriterCmd::Backlog).await.is_err() {
                    break;
                }
                inner.bump_peers();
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

async fn writer_loop(
    inner: Arc<Inner>,
    mut send: SendStream,
    peer: DeviceId,
    mut cmd_rx: mpsc::Receiver<WriterCmd>,
    acked: Arc<Mutex<BTreeMap<DeviceId, u64>>>,
    cancel: CancellationToken,
) {
    // Subscribe before reading the backlog so nothing falls in between.
    let mut forwards = inner.new_ops.subscribe();
    let mut resync = inner.resync.subscribe();
    let result: Result<()> = async {
        send_backlog(&inner, &mut send, &acked, true).await?;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                cmd = cmd_rx.recv() => match cmd {
                    Some(WriterCmd::Frame(f)) => write_frame(&mut send, &f).await?,
                    Some(WriterCmd::Backlog) => send_backlog(&inner, &mut send, &acked, false).await?,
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
                            vv: vv_to_proto(&inner.store.version_vector()?),
                        };
                        write_frame(&mut send, &frame(Kind::Ops(ops))).await?;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        send_backlog(&inner, &mut send, &acked, false).await?;
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                changed = resync.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                    let have = proto::SyncHave {
                        vv: vv_to_proto(&inner.store.version_vector()?),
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
async fn send_backlog(
    inner: &Arc<Inner>,
    send: &mut SendStream,
    acked: &Arc<Mutex<BTreeMap<DeviceId, u64>>>,
    mark_done: bool,
) -> Result<()> {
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
    // For devices that are out, only up to their cut-off.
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
    // Removals signed by devices that are out themselves: not part of any
    // log that is synced, but needed by everyone to see mutual removals.
    for op in &inner.store.membership_tail()? {
        push!(op);
    }
    if !batch.is_empty() || mark_done {
        let ops = proto::SyncOps {
            ops: batch,
            backlog_done: mark_done,
            vv: vv_to_proto(&inner.store.version_vector()?),
        };
        write_frame(send, &frame(Kind::Ops(ops))).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::{OpBody, MAX_DEVICE_NAME_BYTES, MAX_REMOVED_TAGS};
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
        let removal = |i: u64| {
            Op::create(
                &secret,
                u64::MAX - i,
                u64::MAX,
                [0xff; 32],
                OpBody::MemberRemove {
                    circle,
                    device,
                    auth: [0xff; 32],
                    tags: vec![[0xff; 32]; MAX_REMOVED_TAGS],
                    cutoff_seq: u64::MAX,
                    cutoff_hash: [0xff; 32],
                },
            )
            .unwrap()
        };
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
                auth: [0xff; 32],
            },
        )
        .unwrap();
        let hello = proto::SyncHello {
            circle_id: circle.as_bytes().to_vec(),
            vv: (0..4096u32)
                .map(|i| {
                    let mut id = [0xffu8; 32];
                    id[..4].copy_from_slice(&i.to_be_bytes());
                    proto::VvEntry {
                        author: id.to_vec(),
                        seq: u64::MAX,
                    }
                })
                .collect(),
            proof: Some(admission.to_signed()),
            instance: vec![0xff; 16],
            removals: (0..32).map(|i| removal(i).to_signed()).collect(),
        };
        let size = frame(Kind::Hello(hello)).encoded_len();
        assert!(
            size < MAX_HELLO_FRAME,
            "largest hello is {size} bytes, limit {MAX_HELLO_FRAME}"
        );
        const { assert!(MAX_HELLO_FRAME * 16 < MAX_SYNC_FRAME) };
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
