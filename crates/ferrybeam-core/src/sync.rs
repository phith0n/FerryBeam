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
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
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
    op::{Op, OpBody, OpKind},
    proto::{self, sync_frame::Kind, RejectCode, SyncFrame},
    store::Outcome,
    types::{CircleId, ConnState, DeviceId},
    wire::{
        read_frame, read_frame_timeout, write_frame, ALPN_SYNC, CLOSE_DUPLICATE, CLOSE_NOT_MEMBER,
        CLOSE_OK, CLOSE_PROTOCOL, MAX_SYNC_FRAME,
    },
};

/// Most operations accepted in one frame.
const MAX_OPS_PER_FRAME: usize = 5_000;
/// Operations per frame when sending.
const SEND_BATCH_OPS: usize = 500;
/// Approximate payload bytes per frame when sending.
const SEND_BATCH_BYTES: usize = 1024 * 1024;
/// Operations from not-yet-known authors kept for a retry.
const MAX_DEFERRED: usize = 5_000;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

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
    })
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

/// A peer refused us and may have attached the operation that explains why
/// (we were removed, or it left the circle).
async fn handle_reject(inner: &Arc<Inner>, peer: &DeviceId, reject: proto::SyncReject) {
    debug!(peer = %peer.short(), code = reject.code, "sync rejected by peer");
    let Some(proof) = reject.proof else {
        return;
    };
    match verify_and_ingest(inner, vec![proof], Vec::new()).await {
        Ok(outcome) => inner.after_ingest(outcome, Some(*peer)),
        Err(e) => debug!(peer = %peer.short(), "rejection proof not usable: {e}"),
    }
}

/// Handles an incoming sync connection: authorizes the remote device, then
/// starts a session.
pub(crate) async fn accept(inner: &Arc<Inner>, net: &Arc<Net>, conn: Connection) -> Result<()> {
    let remote = DeviceId::from(conn.remote_id());
    let (mut send, mut recv) = tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.accept_bi())
        .await
        .map_err(|_| Error::Network("no stream opened".into()))?
        .map_err(|e| Error::Network(e.to_string()))?;
    let first: SyncFrame = read_frame_timeout(&mut recv, MAX_SYNC_FRAME, HANDSHAKE_TIMEOUT).await?;
    let Some(Kind::Hello(hello)) = first.kind else {
        conn.close(CLOSE_PROTOCOL.into(), b"");
        return Err(Error::Protocol("expected hello".into()));
    };

    let verdict = authorize(inner, &remote, &hello).await;
    if let Err((code, proof)) = verdict {
        let reject = proto::SyncReject {
            code: code as i32,
            proof: proof.map(|op| op.to_signed()),
        };
        let _ = write_frame(&mut send, &frame(Kind::Reject(reject))).await;
        let _ = send.finish();
        // Let the rejection reach the peer before the connection goes away.
        let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
        conn.close(CLOSE_NOT_MEMBER.into(), b"");
        return Err(Error::NotMember);
    }

    write_frame(&mut send, &frame(Kind::Hello(my_hello(inner)?))).await?;
    start_session(inner, net, conn, send, recv, remote, hello, remote)
}

/// Decides whether `remote` may sync with us.
async fn authorize(
    inner: &Arc<Inner>,
    remote: &DeviceId,
    hello: &proto::SyncHello,
) -> std::result::Result<(), (RejectCode, Option<Box<Op>>)> {
    let internal = |e: Error| {
        warn!("cannot authorize peer: {e}");
        (RejectCode::Unspecified, None)
    };
    let mine = inner.store.circle_id().map_err(internal)?;
    let theirs =
        CircleId::from_slice(&hello.circle_id).map_err(|_| (RejectCode::CircleMismatch, None))?;
    if theirs != mine {
        // If this device left their circle, tell them with the signed
        // removal so they stop considering it a member.
        let proof = inner.store.own_leave_op(&theirs).map_err(internal)?;
        return Err((RejectCode::CircleMismatch, proof.map(Box::new)));
    }
    if inner.store.is_active_member(remote).map_err(internal)? {
        return Ok(());
    }
    // Not a member in our view. A device that was just added may know it
    // before we do: accept the signed `MemberAdd` it presents.
    if let Some(proof) = &hello.proof {
        if let Ok(op) = Op::verify(proof) {
            let names_remote = matches!(
                &op.body,
                OpBody::MemberAdd { circle, device, .. } if *circle == mine && device == remote
            );
            if names_remote {
                match verify_and_ingest(inner, vec![proof.clone()], Vec::new()).await {
                    Ok(outcome) => inner.after_ingest(outcome, Some(*remote)),
                    Err(e) => debug!("membership proof not stored: {e}"),
                }
            }
        }
    }
    if inner.store.is_active_member(remote).map_err(internal)? {
        return Ok(());
    }
    let proof = inner.store.removal_op_for(remote).map_err(internal)?;
    Err((RejectCode::NotMember, proof.map(Box::new)))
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
    let id = inner.next_id();
    let cancel = net.cancel.child_token();
    let acked = Arc::new(Mutex::new(vv_from_proto(&hello.vv)));
    let peer_backlog_done = Arc::new(AtomicBool::new(false));
    {
        let mut peers = lock(&inner.peers);
        let Some(slot) = peers.get_mut(&peer) else {
            conn.close(CLOSE_NOT_MEMBER.into(), b"");
            return Err(Error::NotMember);
        };
        if let Some(existing) = &slot.session {
            if existing.conn.close_reason().is_none() {
                // Two connections between the same pair (both dialed at
                // once): both sides keep the one dialed by the smaller id.
                // With the same dialer the newer one wins (the old one is
                // most likely dead on the dialer's side).
                if dialer > existing.dialer {
                    conn.close(CLOSE_DUPLICATE.into(), b"");
                    return Ok(());
                }
                existing.cancel.cancel();
                existing.conn.close(CLOSE_DUPLICATE.into(), b"");
            }
        }
        slot.session = Some(SessionHandle {
            id,
            conn: conn.clone(),
            dialer,
            cancel: cancel.clone(),
            acked: acked.clone(),
            peer_backlog_done: peer_backlog_done.clone(),
        });
    }
    inner.rt.spawn(run_session(
        inner.clone(),
        Session {
            id,
            conn,
            peer,
            cancel,
            acked,
            peer_backlog_done,
        },
        send,
        recv,
    ));
    Ok(())
}

struct Session {
    id: u64,
    conn: Connection,
    peer: DeviceId,
    cancel: CancellationToken,
    acked: Arc<Mutex<BTreeMap<DeviceId, u64>>>,
    peer_backlog_done: Arc<AtomicBool>,
}

async fn run_session(inner: Arc<Inner>, s: Session, send: SendStream, mut recv: RecvStream) {
    let peer = s.peer;
    debug!(peer = %peer.short(), session = s.id, "sync session started");

    // Path monitor: reports Relay/Direct and ends the session when the
    // connection dies.
    let mut path_rx = net::watch_paths(&inner.rt, &s.conn);
    net::set_peer_state(&inner, &peer, s.id, *path_rx.borrow());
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
                let state = *path_rx.borrow_and_update();
                if state == ConnState::Offline {
                    break;
                }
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

    let (cmd_tx, cmd_rx) = mpsc::channel::<WriterCmd>(256);
    let writer = inner.rt.spawn(writer_loop(
        inner.clone(),
        send,
        peer,
        cmd_rx,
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
            Ok(Some(f)) => f.kind,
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
                            deferred = std::mem::take(&mut outcome.deferred);
                            deferred.truncate(MAX_DEFERRED);
                            inner.after_ingest(outcome, Some(peer));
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
            // A second hello or a frame from a newer version: ignore.
            Some(Kind::Hello(_)) | None => {}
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
    let above = |op: &Op| op.seq > peer_vv.get(&op.author).copied().unwrap_or(0);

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

    // Membership first: the receiver must know an author before it accepts
    // that author's operations.
    for op in inner.store.membership_ops()?.iter().filter(|op| above(op)) {
        push!(op);
    }
    for (author, max) in inner.store.authors()? {
        let mut cursor = peer_vv.get(&author).copied().unwrap_or(0);
        while cursor < max {
            let ops = inner
                .store
                .ops_after(&author, cursor, SEND_BATCH_OPS, SEND_BATCH_BYTES)?;
            let Some(last) = ops.last() else {
                break;
            };
            cursor = last.seq;
            for op in &ops {
                let already_sent = matches!(
                    op.kind(),
                    OpKind::MemberAdd | OpKind::MemberRemove | OpKind::DeviceInfo
                );
                if !already_sent {
                    push!(op);
                }
            }
        }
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
