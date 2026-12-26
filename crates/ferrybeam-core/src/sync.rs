//! Sync protocol (`ferrybeam/sync/5`; "Propagation" in
//! `docs/architecture/membership.md`).
//!
//! One bidirectional stream per connection, opened by the dialer. The
//! dialer sends a `Hello` with its whole roster. The acceptor takes that in
//! and then goes by what its roster says about the dialer: a member gets a
//! `Hello` back and the session runs; a removed device gets a `Hello` back
//! (it learns from it that it is out) and the connection is closed; a
//! device that is not known gets nothing (from a device that is itself out
//! of its group: its roster, which says so). The dialer takes the answer in
//! and decides the same way. While the session runs, a side whose roster
//! changes sends all of it again (`Roster`).
//!
//! Each side sends the other the messages it wrote for it that the other
//! has not confirmed (`Msgs`), then new ones as they are written; the
//! receiver answers each with `MsgAcks` after storing it
//! ("Direct connection" in `docs/architecture/messaging.md`). Messages only
//! ever go from their author to a recipient: nothing received is passed on.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::{
    error::{Error, Result},
    hlc,
    msg::Msg,
    net::{self, Net, SessionHandle},
    node::{lock, Inner},
    proto::{self, sync_frame::Kind, MsgAckState, SyncFrame},
    roster::{Hello, Verdict},
    store,
    sys::time,
    types::{ConnState, DeviceId, ItemId},
    wire::{
        read_frame, read_frame_timeout, write_frame, ALPN_SYNC, CLOSE_DUPLICATE, CLOSE_NOT_MEMBER,
        CLOSE_OK, CLOSE_PROTOCOL, CLOSE_UNRESPONSIVE, MAX_SYNC_FRAME,
    },
};

/// Most messages in one `Msgs` frame (both ways).
const MAX_MSGS_PER_FRAME: usize = 1024;
/// Approximate bytes of messages per frame when sending (a text message
/// is at most 1.25 MiB, the frame limit is 8 MiB).
const SEND_MSG_BYTES: usize = 4 * 1024 * 1024;
/// Most answers in one `MsgAcks` frame.
const MAX_ACKS_PER_FRAME: usize = 4096;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Largest hello accepted, read before the other side is authorized: a
/// roster of about two hundred devices with the longest names and relay
/// urls there can be (a few hundred bytes per device normally). See the
/// test `a_large_roster_fits_into_a_hello`.
pub(crate) const MAX_HELLO_FRAME: usize = 192 * 1024;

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
        let deadline = time::Instant::now() + timeout;
        loop {
            if self.frames.load(Ordering::Relaxed) != before {
                return true;
            }
            if conn.close_reason().is_some() || time::Instant::now() >= deadline {
                return false;
            }
            time::sleep(Duration::from_millis(25)).await;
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
        time::sleep(UNANSWERED_CHECK).await;
        if frames.load(Ordering::Relaxed) == before {
            request_check(&inner, &peer, "message unanswered");
        }
    });
}

enum WriterCmd {
    Frame(SyncFrame),
}

/// Sends a `WifiLink` frame on the live session with `peer`. False when
/// there is none, or it is not taking frames right now.
pub(crate) fn send_wifi_link(inner: &Inner, peer: &DeviceId, kind: proto::wifi_link::Kind) -> bool {
    #[cfg(feature = "test-utils")]
    inner.wifi_link.frames_sent.fetch_add(1, Ordering::Relaxed);
    let tx = lock(&inner.peers)
        .get(peer)
        .and_then(|s| s.session.as_ref())
        .filter(|s| s.conn.close_reason().is_none())
        .map(|s| s.liveness.tx.clone());
    let frame = frame(Kind::WifiLink(proto::WifiLink { kind: Some(kind) }));
    tx.is_some_and(|tx| tx.try_send(WriterCmd::Frame(frame)).is_ok())
}

fn frame(kind: Kind) -> SyncFrame {
    SyncFrame { kind: Some(kind) }
}

/// This device's hello, and the roster generation it was read at.
fn my_hello(inner: &Inner) -> (proto::SyncHello, u64) {
    let gen = *inner.roster_gen.borrow();
    let hello = proto::SyncHello {
        roster: Some(inner.store.roster_hello().to_proto()),
        instance: inner.instance.to_vec(),
    };
    (hello, gen)
}

/// Takes in a roster a peer sent (signature checks and SQLite are CPU /
/// disk bound: off the async threads) and acts on what it changed.
async fn take_roster(inner: &Arc<Inner>, roster: Option<proto::RosterHello>) -> Result<()> {
    let Some(roster) = roster else {
        return Ok(());
    };
    let worker = inner.clone();
    let outcome = inner
        .rt
        .spawn_blocking(move || {
            worker
                .store
                .merge_roster(&worker.secret, &Hello::from_proto(&roster), hlc::wall_ms())
        })
        .await
        .map_err(|e| Error::Storage(format!("roster task failed: {e}")))??;
    inner.after_roster(outcome, false);
    Ok(())
}

/// Dials `device`, performs the handshake and starts a session.
pub(crate) async fn dial(inner: &Arc<Inner>, net: &Arc<Net>, device: DeviceId) -> Result<()> {
    let started = time::Instant::now();
    let addr = net.peer_addr(inner, &device)?;
    let conn = time::timeout(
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
        let (hello, gen) = my_hello(inner);
        write_frame(&mut send, &frame(Kind::Hello(hello))).await?;
        // The answer comes from a device this one chose to dial. A device
        // that does not know this one closes without answering.
        let reply: SyncFrame =
            read_frame_timeout(&mut recv, MAX_HELLO_FRAME, HANDSHAKE_TIMEOUT).await?;
        let Some(Kind::Hello(theirs)) = reply.kind else {
            return Err(Error::Protocol("unexpected reply to hello".into()));
        };
        // Its roster first, then what the roster says about it now (this
        // device may have just learned that it, or the peer, is out).
        take_roster(inner, theirs.roster).await?;
        if inner.store.verdict(&device) != Verdict::Member {
            return Err(Error::NotMember);
        }
        Ok((send, recv, theirs.instance, gen))
    }
    .await;
    match result {
        Ok((send, recv, instance, gen)) => start_session(
            inner,
            net,
            Candidate {
                started,
                conn,
                send,
                recv,
                peer: device,
                instance,
                dialer: inner.me,
                hello_gen: gen,
            },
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

/// Handles an incoming sync connection ("Propagation" in
/// `docs/architecture/membership.md`): takes
/// in the dialer's roster, then goes by what the roster says about it.
pub(crate) async fn accept(inner: &Arc<Inner>, net: &Arc<Net>, conn: Connection) -> Result<()> {
    let started = time::Instant::now();
    let remote = DeviceId::from(conn.remote_id());
    let (mut send, mut recv) = time::timeout(HANDSHAKE_TIMEOUT, conn.accept_bi())
        .await
        .map_err(|_| Error::Network("no stream opened".into()))?
        .map_err(|e| Error::Network(e.to_string()))?;
    let first: SyncFrame =
        read_frame_timeout(&mut recv, MAX_HELLO_FRAME, HANDSHAKE_TIMEOUT).await?;
    let Some(Kind::Hello(hello)) = first.kind else {
        conn.close(CLOSE_PROTOCOL.into(), b"");
        return Err(Error::Protocol("expected hello".into()));
    };
    // Records of strangers are dropped by the merge.
    take_roster(inner, hello.roster).await?;
    let (mine, gen) = my_hello(inner);
    let told = match inner.store.verdict(&remote) {
        Verdict::Member => {
            write_frame(&mut send, &frame(Kind::Hello(mine))).await?;
            return start_session(
                inner,
                net,
                Candidate {
                    started,
                    conn,
                    send,
                    recv,
                    peer: remote,
                    instance: hello.instance,
                    dialer: remote,
                    hello_gen: gen,
                },
            );
        }
        // Known and removed: it gets the roster, sees that it is out and
        // goes on by itself.
        Verdict::Removed => Some(mine),
        // Not known. While this device is out of the group it was in (it
        // left, or was removed), it knows nobody: whoever connects gets
        // its roster, which is its profile and its own word that it is
        // out. A former member that had not heard learns it that way.
        Verdict::Unknown => inner.store.own_removal().map(|_| mine),
    };
    if let Some(hello) = told {
        let _ = write_frame(&mut send, &frame(Kind::Hello(hello))).await;
        let _ = send.finish();
        // Let it reach the peer before the connection goes away.
        let _ = time::timeout(Duration::from_secs(2), conn.closed()).await;
    }
    conn.close(CLOSE_NOT_MEMBER.into(), b"");
    Err(Error::NotMember)
}

/// A handshaken connection that is about to become the session with `peer`.
struct Candidate {
    /// When this connection attempt began (before the handshake).
    started: time::Instant,
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    peer: DeviceId,
    /// The peer's instance value from its hello.
    instance: Vec<u8>,
    dialer: DeviceId,
    /// Roster generation this device's hello was read at.
    hello_gen: u64,
}

/// An existing session that has to prove it is alive before a candidate is
/// turned away in its favour.
struct Incumbent {
    id: u64,
    conn: Connection,
    liveness: Liveness,
}

/// Registers a session for the candidate's peer, resolving duplicates, and
/// spawns its tasks.
fn start_session(inner: &Arc<Inner>, net: &Arc<Net>, candidate: Candidate) -> Result<()> {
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
        let peer = candidate.peer;
        debug!(peer = %peer.short(), "replacing an unresponsive sync session");
        match register(&inner, &net, candidate, Some(incumbent.id)) {
            // Yet another session appeared meanwhile and wins: give up.
            Ok(Some((candidate, _))) => candidate.conn.close(CLOSE_DUPLICATE.into(), b""),
            // This connection was made before the old session failed its
            // probe and has waited since: what broke that one (a network
            // that went away) may have broken this one too, unseen.
            Ok(None) => request_check(&inner, &peer, "took over from an unresponsive session"),
            Err(_) => {}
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
    let roster_sent = Arc::new(AtomicU64::new(candidate.hello_gen));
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
                let restarted = !candidate.instance.is_empty()
                    && !existing.peer_instance.is_empty()
                    && candidate.instance != existing.peer_instance;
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
            let restarted = !candidate.instance.is_empty()
                && !existing.peer_instance.is_empty()
                && candidate.instance != existing.peer_instance;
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
            roster_sent: roster_sent.clone(),
            peer_instance: candidate.instance.clone(),
            liveness: liveness.clone(),
        });
    }
    // The peer has this device's roster from the hello: nothing of it has
    // to go through its mailbox.
    let _ = inner.store.outbox_clear(&candidate.peer);
    inner.rt.spawn(run_session(
        inner.clone(),
        Session {
            id,
            conn: candidate.conn,
            peer: candidate.peer,
            cancel,
            roster_sent,
            hello_gen: candidate.hello_gen,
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
    /// Roster generation the peer was last sent.
    roster_sent: Arc<AtomicU64>,
    hello_gen: u64,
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
                        _ = time::sleep(RELAY_SETTLE) => break,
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
        s.cancel.clone(),
        s.roster_sent.clone(),
        s.hello_gen,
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
            Some(Kind::Roster(roster)) => {
                if let Err(e) = take_roster(&inner, Some(roster)).await {
                    warn!(peer = %peer.short(), "cannot store the roster: {e}");
                    break;
                }
                // The peer may have told this device that one of the two
                // is out.
                if inner.store.verdict(&peer) != Verdict::Member {
                    close_code = CLOSE_NOT_MEMBER;
                    break;
                }
                inner.bump_peers();
            }
            Some(Kind::Msgs(msgs)) => {
                // Messages come in frames of limited size.
                if msgs.msgs.len() > MAX_MSGS_PER_FRAME {
                    warn!(peer = %peer.short(), "too many messages in one frame; dropping the session");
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
            Some(Kind::Ping(ping)) => {
                let pong = frame(Kind::Pong(ping));
                if cmd_tx.send(WriterCmd::Frame(pong)).await.is_err() {
                    break;
                }
                // A device asks when something changed on its side or a
                // message got no answer: if it is one within Bluetooth
                // reach, its session may be able to leave Bluetooth now.
                if let Some(net) = inner.net().filter(|_| inner.ble.has_link(&peer)) {
                    net.check_relay_return();
                }
            }
            Some(Kind::WifiLink(link)) => crate::wifi_link_mgr::frame(&inner, peer, link),
            // A pong was already counted above. A second hello or a frame
            // from a newer version is ignored.
            Some(Kind::Pong(_)) | Some(Kind::Hello(_)) | None => {}
        }
    }

    s.cancel.cancel();
    // Let the writer flush what it is in the middle of, briefly.
    let _ = time::timeout(Duration::from_secs(1), writer).await;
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

/// Sends `peer` this device's whole roster and notes the generation it
/// was read at. Returns false when `peer` is not a member any more: it was
/// just told so, and the session ends.
async fn send_roster(
    inner: &Arc<Inner>,
    send: &mut SendStream,
    peer: &DeviceId,
    gen: u64,
    roster_sent: &AtomicU64,
) -> Result<bool> {
    let hello = inner.store.roster_hello().to_proto();
    write_frame(send, &frame(Kind::Roster(hello))).await?;
    roster_sent.store(gen, Ordering::Relaxed);
    inner.bump_peers();
    if inner.store.verdict(peer) == Verdict::Member {
        return Ok(true);
    }
    // Let it arrive before the connection is closed.
    let _ = send.finish();
    let _ = time::timeout(Duration::from_secs(2), send.stopped()).await;
    Ok(false)
}

async fn writer_loop(
    inner: Arc<Inner>,
    mut send: SendStream,
    peer: DeviceId,
    mut cmd_rx: mpsc::Receiver<WriterCmd>,
    cancel: CancellationToken,
    roster_sent: Arc<AtomicU64>,
    hello_gen: u64,
) {
    // Subscribe before reading the backlog so nothing falls in between.
    let mut roster = inner.roster_gen.subscribe();
    let mut new_msgs = inner.new_msgs.subscribe();
    let mut files_done = inner.files_done.subscribe();
    let result: Result<()> = async {
        // The roster changed between the hello and now.
        let gen = *roster.borrow_and_update();
        if gen != hello_gen && !send_roster(&inner, &mut send, &peer, gen, &roster_sent).await? {
            cancel.cancel();
            return Ok(());
        }
        send_msg_backlog(&inner, &mut send, &peer).await?;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                changed = roster.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                    let gen = *roster.borrow_and_update();
                    if !send_roster(&inner, &mut send, &peer, gen, &roster_sent).await? {
                        cancel.cancel();
                        return Ok(());
                    }
                }
                msg = new_msgs.recv() => match msg {
                    Ok(msg) => {
                        if msg.recipients.contains(&peer) {
                            send_msgs(&inner, &mut send, &peer, std::slice::from_ref(&*msg)).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        send_msg_backlog(&inner, &mut send, &peer).await?;
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                done = files_done.recv() => match done {
                    Ok(item) => {
                        if item.author == peer {
                            send_file_done(&inner, &mut send, &peer, &[item.seq]).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let told = inner.store.file_done_untold(&peer)?;
                        for chunk in told.chunks(MAX_ACKS_PER_FRAME) {
                            send_file_done(&inner, &mut send, &peer, chunk).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                cmd = cmd_rx.recv() => match cmd {
                    Some(WriterCmd::Frame(f)) => write_frame(&mut send, &f).await?,
                    None => return Ok(()),
                },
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roster::{Profile, Record, Status, MAX_DEVICE_NAME_BYTES, MAX_URL_BYTES};
    use crate::types::Platform;
    use iroh::SecretKey;
    use prost::Message;

    /// The hello limit is above the hello of a roster far larger than any
    /// person's, and far below the general frame limit.
    #[test]
    fn a_large_roster_fits_into_a_hello() {
        let key = SecretKey::generate();
        let profile = Profile::sign(
            &key,
            &"n".repeat(MAX_DEVICE_NAME_BYTES),
            Platform::Android,
            Some(&"u".repeat(MAX_URL_BYTES)),
            u64::MAX,
        );
        let roster = Hello {
            records: (0..200u32)
                .map(|i| {
                    let mut id = [0xffu8; 32];
                    id[..4].copy_from_slice(&i.to_be_bytes());
                    Record::sign(&key, DeviceId::from_bytes(id), Status::Removed, u64::MAX)
                })
                .collect(),
            profiles: vec![profile; 200],
        };
        let hello = proto::SyncHello {
            roster: Some(roster.to_proto()),
            instance: vec![0xff; 16],
        };
        let len = frame(Kind::Hello(hello)).encode_to_vec().len();
        assert!(len <= MAX_HELLO_FRAME, "{len}");
        const { assert!(MAX_HELLO_FRAME < MAX_SYNC_FRAME) };
    }
}
