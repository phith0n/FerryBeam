//! Pairing protocol (`ferrybeam/pair/3`).
//!
//! The joiner dials the host with the addresses from the ticket and sends
//! the one-time secret together with its name and platform. The host checks
//! the secret, asks its user, and on acceptance writes the `MemberAdd`
//! operation and returns the circle snapshot.

use std::{collections::HashMap, sync::Arc, time::Duration};

use iroh::{
    endpoint::{Connection, ConnectionError},
    RelayUrl,
};
use tokio::sync::{oneshot, watch};
use tracing::{debug, info, warn};

use crate::{
    error::{Error, Result},
    hlc, net,
    node::{lock, Inner, PairingRequestInfo},
    op::{Op, OpBody, MAX_DEVICE_NAME_BYTES},
    proto::{self, PairStatus},
    store::Snapshot,
    ticket::{PairingTicket, SECRET_LEN},
    types::{CircleId, DeviceId, Event, Platform},
    wire::{
        read_frame_timeout, write_frame, ALPN_PAIR, CLOSE_OK, CLOSE_PROTOCOL, MAX_PAIR_FRAME,
        MAX_PAIR_REQUEST_FRAME,
    },
};

/// Tickets that can be outstanding at once; older ones are dropped.
const MAX_ACTIVE_TICKETS: usize = 8;
/// Join requests that can wait for an answer at once.
const MAX_PENDING_REQUESTS: usize = 8;
/// Members accepted in a snapshot.
const MAX_SNAPSHOT_MEMBERS: usize = 256;
/// How long a pairing connection may take to send its request.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
/// Bytes the host accepts on the joiner's stream after the request (the
/// confirmation is its end, with no data).
const MAX_CONFIRM_BYTES: usize = 64;
/// Pairing connections one device may hold at a time.
const MAX_PAIR_PER_SOURCE: u32 = 2;

/// Gives a device's pairing slot back when its connection is done.
struct SourceSlot(Arc<Inner>, DeviceId);

impl Drop for SourceSlot {
    fn drop(&mut self) {
        let mut held = lock(&self.0.pair_sources);
        if let Some(count) = held.get_mut(&self.1) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                held.remove(&self.1);
            }
        }
    }
}

/// Pairing connections handled at the same time; more are closed at once.
/// (At most `MAX_PENDING_REQUESTS` of them can be waiting for the user.)
pub(crate) const MAX_PAIR_CONNECTIONS: usize = 16;
/// The first bytes of a ticket secret select the ticket a presented secret
/// is meant for, so wrong guesses count against that ticket only. The
/// remaining 12 bytes (96 bits) still have to match.
const TAG_LEN: usize = 4;
/// Wrong secrets that match no ticket are counted per remote device: after
/// `SOURCE_MAX_FAILURES` of them within `SOURCE_WINDOW_MS` that device is
/// refused until the window has passed.
const SOURCE_MAX_FAILURES: u32 = 5;
const SOURCE_WINDOW_MS: u64 = 10 * 60 * 1000;
const MAX_TRACKED_SOURCES: usize = 1024;
/// A refused secret is answered after this pause (while holding one of the
/// `MAX_PAIR_CONNECTIONS` slots), which bounds the guessing rate.
const REFUSE_DELAY: Duration = Duration::from_millis(500);

struct TicketEntry {
    secret: [u8; SECRET_LEN],
    expires_at_ms: u64,
    failures: u32,
}

/// Counts a pairing answer as "in flight" for as long as it is alive.
pub(crate) struct Busy(watch::Sender<usize>);

impl Busy {
    pub(crate) fn new(counter: &watch::Sender<usize>) -> Self {
        counter.send_modify(|n| *n += 1);
        Self(counter.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n = n.saturating_sub(1));
    }
}

/// The user's answer to a join request.
struct Answer {
    accept: bool,
    /// Told how delivering the answer went, if somebody waits for it.
    done: Option<oneshot::Sender<Result<()>>>,
    _busy: Busy,
}

struct PendingRequest {
    device: DeviceId,
    name: String,
    platform: Platform,
    answer: oneshot::Sender<Answer>,
}

/// Result of presenting a secret.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SecretCheck {
    /// The secret matched a live ticket, which is now consumed.
    Ok,
    /// The secret matched a ticket that is past its expiry.
    Expired,
    /// No ticket matches (wrong secret, used ticket, voided ticket).
    Refused,
}

/// Outstanding tickets and join requests of a host.
pub(crate) struct PairingState {
    tickets: Vec<TicketEntry>,
    pending: HashMap<u64, PendingRequest>,
    max_failures: u32,
    /// Wrong secrets per remote device: (start of the window, count).
    source_failures: HashMap<DeviceId, (u64, u32)>,
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl PairingState {
    pub fn new(max_failures: u32) -> Self {
        Self {
            tickets: Vec::new(),
            pending: HashMap::new(),
            max_failures: max_failures.max(1),
            source_failures: HashMap::new(),
        }
    }

    pub fn add_ticket(&mut self, secret: [u8; SECRET_LEN], expires_at_ms: u64) {
        if self.tickets.len() >= MAX_ACTIVE_TICKETS {
            self.tickets.remove(0);
        }
        self.tickets.push(TicketEntry {
            secret,
            expires_at_ms,
            failures: 0,
        });
    }

    /// Whether a ticket that has not expired is out (Bluetooth accepts a
    /// device that introduces itself only then).
    pub fn has_live_ticket(&self, now_ms: u64) -> bool {
        self.tickets.iter().any(|t| now_ms < t.expires_at_ms)
    }

    /// The secrets of the tickets that have not expired (Bluetooth links
    /// show a tag derived from them, see `docs/ble-design.md` 3.3).
    pub fn live_secrets(&self, now_ms: u64) -> Vec<[u8; SECRET_LEN]> {
        self.tickets
            .iter()
            .filter(|t| now_ms < t.expires_at_ms)
            .map(|t| t.secret)
            .collect()
    }

    /// Whether `source` presented too many secrets that matched no ticket
    /// recently.
    fn source_blocked(&self, source: &DeviceId, now_ms: u64) -> bool {
        self.source_failures.get(source).is_some_and(|(since, n)| {
            now_ms.saturating_sub(*since) < SOURCE_WINDOW_MS && *n >= SOURCE_MAX_FAILURES
        })
    }

    fn note_source_failure(&mut self, source: &DeviceId, now_ms: u64) {
        if self.source_failures.len() >= MAX_TRACKED_SOURCES {
            self.source_failures
                .retain(|_, (since, _)| now_ms.saturating_sub(*since) < SOURCE_WINDOW_MS);
            if self.source_failures.len() >= MAX_TRACKED_SOURCES {
                // Flooded with fresh identities: start over rather than grow.
                self.source_failures.clear();
            }
        }
        let entry = self.source_failures.entry(*source).or_insert((now_ms, 0));
        if now_ms.saturating_sub(entry.0) >= SOURCE_WINDOW_MS {
            *entry = (now_ms, 0);
        }
        entry.1 += 1;
    }

    /// Checks a secret presented by `source`. A match consumes the ticket
    /// (single use).
    ///
    /// A miss counts against the ticket(s) whose first `TAG_LEN` bytes it
    /// shares; a ticket that collected `max_failures` misses is voided. A
    /// miss that shares them with no ticket cannot be told apart from noise
    /// and voids nothing; it counts against `source`, which is refused for
    /// a while after `SOURCE_MAX_FAILURES` of them.
    pub fn check_secret(
        &mut self,
        presented: &[u8],
        now_ms: u64,
        source: &DeviceId,
    ) -> SecretCheck {
        self.tickets.retain(|t| {
            // Long expired tickets are of no use; recently expired ones are
            // kept so the joiner can be told "expired".
            now_ms < t.expires_at_ms.saturating_add(SOURCE_WINDOW_MS)
        });
        if self.source_blocked(source, now_ms) {
            debug!(peer = %source.short(), "pairing attempt from a device with too many wrong secrets");
            return SecretCheck::Refused;
        }
        // Compare against every ticket so timing does not reveal which one
        // (if any) matched.
        let mut matched = None;
        for (i, t) in self.tickets.iter().enumerate() {
            if ct_eq(&t.secret, presented) {
                matched = Some(i);
            }
        }
        if let Some(i) = matched {
            let ticket = self.tickets.remove(i);
            return if now_ms >= ticket.expires_at_ms {
                SecretCheck::Expired
            } else {
                SecretCheck::Ok
            };
        }
        let tag = (presented.len() == SECRET_LEN).then(|| &presented[..TAG_LEN]);
        let mut attributed = false;
        for t in &mut self.tickets {
            if tag.is_some_and(|tag| ct_eq(&t.secret[..TAG_LEN], tag)) {
                t.failures += 1;
                attributed = true;
            }
        }
        if attributed {
            let max = self.max_failures;
            let before = self.tickets.len();
            self.tickets.retain(|t| t.failures < max);
            if self.tickets.len() != before {
                warn!("pairing ticket voided after repeated wrong secrets");
            }
        }
        self.note_source_failure(source, now_ms);
        SecretCheck::Refused
    }

    fn add_request(
        &mut self,
        id: u64,
        device: DeviceId,
        name: String,
        platform: Platform,
    ) -> Option<oneshot::Receiver<Answer>> {
        if self.pending.len() >= MAX_PENDING_REQUESTS {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        self.pending.insert(
            id,
            PendingRequest {
                device,
                name,
                platform,
                answer: tx,
            },
        );
        Some(rx)
    }

    fn drop_request(&mut self, id: u64) {
        self.pending.remove(&id);
    }

    pub fn respond(
        &mut self,
        id: u64,
        accept: bool,
        busy: &watch::Sender<usize>,
        done: Option<oneshot::Sender<Result<()>>>,
    ) -> Result<()> {
        let request = self
            .pending
            .remove(&id)
            .ok_or_else(|| Error::NotFound(format!("pairing request {id}")))?;
        request
            .answer
            .send(Answer {
                accept,
                done,
                _busy: Busy::new(busy),
            })
            .map_err(|_| Error::NotFound(format!("pairing request {id} is no longer waiting")))
    }

    pub fn pending(&self) -> Vec<PairingRequestInfo> {
        let mut list: Vec<PairingRequestInfo> = self
            .pending
            .iter()
            .map(|(id, r)| PairingRequestInfo {
                request_id: *id,
                device: r.device,
                name: r.name.clone(),
                platform: r.platform,
            })
            .collect();
        list.sort_by_key(|r| r.request_id);
        list
    }

    #[cfg(test)]
    fn ticket_count(&self) -> usize {
        self.tickets.len()
    }
}

fn clean_name(raw: &str, fallback: &DeviceId) -> String {
    let name: String = raw.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    if name.is_empty() {
        return fallback.short();
    }
    let mut end = name.len().min(MAX_DEVICE_NAME_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].to_string()
}

fn response(status: PairStatus) -> proto::PairResponse {
    proto::PairResponse {
        status: status as i32,
        circle_id: Vec::new(),
        members: Vec::new(),
        add_op: None,
        founder: Vec::new(),
    }
}

/// Sends a final status, waits briefly for the joiner to read it, closes.
async fn finish(send: &mut iroh::endpoint::SendStream, conn: &Connection, status: PairStatus) {
    let _ = write_frame(send, &response(status)).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
    conn.close(CLOSE_OK.into(), b"");
}

/// Host side: handles one pairing connection.
pub(crate) async fn serve(inner: &Arc<Inner>, conn: &Connection) -> Result<()> {
    let remote = DeviceId::from(conn.remote_id());
    // One device holds at most `MAX_PAIR_PER_SOURCE` of the slots, and a
    // connection that says nothing gives its slot back after
    // `FIRST_FRAME_TIMEOUT`: the slots cannot be kept busy by one device
    // opening connections and staying silent.
    let source = DeviceId::from(conn.remote_id());
    let _source_slot = {
        let mut held = lock(&inner.pair_sources);
        let count = held.entry(source).or_insert(0);
        if *count >= MAX_PAIR_PER_SOURCE {
            conn.close(CLOSE_PROTOCOL.into(), b"");
            return Err(Error::InvalidState(
                "too many pairing connections from one device".into(),
            ));
        }
        *count += 1;
        SourceSlot(inner.clone(), source)
    };
    let Ok(_slot) = inner.pair_slots.clone().try_acquire_owned() else {
        debug!(peer = %remote.short(), "too many pairing connections; refusing one");
        conn.close(CLOSE_PROTOCOL.into(), b"busy");
        return Err(Error::InvalidState("too many pairing connections".into()));
    };
    let (mut send, mut recv) = tokio::time::timeout(FIRST_FRAME_TIMEOUT, conn.accept_bi())
        .await
        .map_err(|_| Error::Network("no stream opened".into()))?
        .map_err(|e| Error::Network(e.to_string()))?;
    let request: proto::PairRequest =
        read_frame_timeout(&mut recv, MAX_PAIR_REQUEST_FRAME, FIRST_FRAME_TIMEOUT).await?;

    let check = lock(&inner.pairing).check_secret(&request.secret, hlc::wall_ms(), &remote);
    match check {
        SecretCheck::Ok => {}
        SecretCheck::Expired => {
            finish(&mut send, conn, PairStatus::Expired).await;
            return Err(Error::TicketExpired);
        }
        SecretCheck::Refused => {
            info!(peer = %remote.short(), "pairing attempt with an invalid ticket");
            tokio::time::sleep(REFUSE_DELAY).await;
            finish(&mut send, conn, PairStatus::Refused).await;
            return Err(Error::TicketRefused);
        }
    }

    let name = clean_name(&request.name, &remote);
    let platform = Platform::parse_lossy(&request.platform);
    let request_id = inner.next_id();
    let answer = lock(&inner.pairing).add_request(request_id, remote, name.clone(), platform);
    let Some(answer) = answer else {
        finish(&mut send, conn, PairStatus::Refused).await;
        return Err(Error::InvalidState(
            "too many pending pairing requests".into(),
        ));
    };
    info!(peer = %remote.short(), name = %name, "pairing: request received");
    inner.emit(Event::PairingRequest {
        request_id,
        device: remote,
        name: name.clone(),
        platform,
    });

    let answer = tokio::select! {
        // An answer that was already given always wins over a shutdown.
        biased;
        a = answer => a.ok(),
        _ = conn.closed() => {
            lock(&inner.pairing).drop_request(request_id);
            return Err(Error::Network("joiner disconnected".into()));
        }
        _ = tokio::time::sleep(inner.cfg.tuning.pairing_response_timeout) => None,
        _ = inner.shutdown.cancelled() => None,
    };
    lock(&inner.pairing).drop_request(request_id);
    let Some(answer) = answer else {
        finish(&mut send, conn, PairStatus::Timeout).await;
        return Err(Error::PairingTimeout);
    };
    // `answer` (and with it the in-flight marker `Node::shutdown` waits
    // for) stays alive until the reply has been dealt with.
    let result = if answer.accept {
        admit(inner, conn, &mut send, &mut recv, remote, name, platform).await
    } else {
        finish(&mut send, conn, PairStatus::Rejected).await;
        Ok(())
    };
    if let Some(done) = answer.done {
        let _ = done.send(result.clone());
    }
    match (answer.accept, result) {
        (true, Ok(())) => Ok(()),
        (false, Ok(())) => Err(Error::PairingRejected),
        (_, Err(e)) => Err(e),
    }
}

/// Host side, after the user accepted: records the new member and hands it
/// the circle snapshot. `Ok` means the joiner confirmed that it adopted the
/// circle.
async fn admit(
    inner: &Arc<Inner>,
    conn: &Connection,
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    remote: DeviceId,
    name: String,
    platform: Platform,
) -> Result<()> {
    // Remember how to reach the new member before it becomes one, so the
    // dial loop started by the membership change has an address to try.
    net::remember_addrs(inner, &remote, conn);
    let (add_op, outcome) =
        inner
            .store
            .append_member_add(&inner.secret, remote, &name, platform)?;
    inner.after_ingest(outcome, None);
    // The joiner is told the circle and its founder. Who is a member it
    // works out itself, from the logs it syncs right after.
    let snapshot = inner.store.snapshot()?;
    let reply = proto::PairResponse {
        status: PairStatus::Accepted as i32,
        circle_id: snapshot.circle.as_bytes().to_vec(),
        members: snapshot
            .names
            .iter()
            .map(|(device, name, platform, relay_url)| proto::MemberEntry {
                device: device.as_bytes().to_vec(),
                name: name.clone(),
                platform: platform.as_str().to_string(),
                relay_url: relay_url.clone().unwrap_or_default(),
            })
            .collect(),
        add_op: Some(add_op.to_signed()),
        founder: snapshot.founder.as_bytes().to_vec(),
    };
    let mut sent = write_frame(send, &reply).await;
    if sent.is_ok() {
        // Then the logs: the joiner is a member in its own view (and can
        // show its admission to others) once it holds them.
        let nothing = Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new()));
        sent = crate::sync::send_backlog(inner, send, &nothing, true, None).await;
    }
    let _ = send.finish();
    // The joiner ends its side of the stream once it has stored what it
    // was sent; that is its confirmation. It travels as stream data, which
    // QUIC delivers reliably, and the joiner closes the connection only
    // after this side acknowledged it. (A close alone is a single packet
    // that is never sent again: lost on a path that works one way only,
    // the confirmation never came.) A close with code 0 also counts: the
    // joiner sends it only after the end of the stream got here.
    let confirmed = sent.is_ok()
        && match tokio::time::timeout(
            inner.cfg.tuning.join_sync_timeout,
            recv.read_to_end(MAX_CONFIRM_BYTES),
        )
        .await
        {
            Ok(Ok(_)) => true,
            Ok(Err(_)) => matches!(
                conn.close_reason(),
                Some(ConnectionError::ApplicationClosed(close))
                    if close.error_code.into_inner() == u64::from(CLOSE_OK)
            ),
            Err(_) => false,
        };
    conn.close(CLOSE_OK.into(), b"");
    if confirmed {
        info!(peer = %remote.short(), "pairing: device joined the circle");
        return Ok(());
    }
    // The member was recorded but may not know it. Pairing it again or
    // removing it puts things right; tell the user.
    warn!(peer = %remote.short(), "accepted device did not confirm that it joined");
    let error =
        Error::PairingInterrupted("the accepted device did not confirm that it joined".into());
    inner.emit_error(error.code(), error.to_string(), None);
    Err(error)
}

/// Joiner side.
pub(crate) async fn join(inner: &Arc<Inner>, ticket: &str) -> Result<()> {
    let ticket = PairingTicket::decode(ticket)?;
    if ticket.is_expired(hlc::wall_ms()) {
        return Err(Error::TicketExpired);
    }
    if ticket.host == inner.me {
        return Err(Error::InvalidArgument(
            "this ticket was created by this device".into(),
        ));
    }
    // A leave that no member has confirmed yet goes on until the host has
    // accepted this device (see `join_on`): a pairing that fails must not
    // cost the undelivered removal.
    if !inner.store.leaving()? && inner.store.active_members()?.len() > 1 {
        return Err(Error::AlreadyInCircle);
    }
    let net = inner.net().ok_or(Error::Shutdown)?;
    let me = inner
        .store
        .member(&inner.me)?
        .ok_or_else(|| Error::Storage("own member row is missing".into()))?;

    // A ticket without a relay comes from a device that had none (no
    // internet access): only its direct addresses are worth trying. With
    // one, the host may have moved to another of the configured relays
    // since (see `Net::relays_for`).
    let relays = match ticket.relay_url.as_deref() {
        Some(url) if url.parse::<RelayUrl>().is_ok() => net.relays_for(Some(url)),
        _ => Vec::new(),
    };
    // Bluetooth: the host is recognized on a link by the key in the ticket.
    let ble = inner.ble.active();
    if relays.is_empty() && ticket.direct_addrs.is_empty() && !ble {
        return Err(Error::PairingUnreachable(
            "the ticket has no address usable with the current relay policy".into(),
        ));
    }
    let _ble_join = ble.then(|| crate::ble_mgr::JoinGuard::new(inner, ticket.host, &ticket.secret));
    // Just back online, this device may not be on its own relay yet (iroh
    // can take tens of seconds to redial it): give the relay path that much
    // longer instead of failing as unreachable. Direct addresses are still
    // tried after the head start, so the same network is not slowed down.
    let dial_timeout = inner.cfg.tuning.dial_timeout
        + if relays.is_empty() {
            Duration::ZERO
        } else {
            net.relay_wait_left(inner.cfg.tuning.pairing_relay_wait)
        };
    // The relay goes first: a direct address that reaches the host but
    // cannot be answered on would otherwise hold the handshake until the
    // timeout (see `Net::connect_relay_first`).
    let host_key = ticket.host.to_public()?;
    let network = async {
        if relays.is_empty() && ticket.direct_addrs.is_empty() {
            return Err(String::new());
        }
        net.connect_relay_first(
            host_key,
            relays,
            ticket.direct_addrs.clone(),
            ALPN_PAIR,
            inner.cfg.tuning.pairing_relay_head_start,
            dial_timeout,
        )
        .await
    };
    // Over Bluetooth once a link to the host is recognized, at the same
    // time; whichever connects first is used.
    let bluetooth = async {
        if !ble {
            return Err(String::new());
        }
        let deadline = tokio::time::Instant::now() + dial_timeout + BLE_JOIN_EXTRA;
        tokio::time::timeout_at(deadline, async {
            crate::ble_mgr::wait_for_link(inner, &ticket.host).await;
            let addr = iroh::EndpointAddr::from_parts(
                host_key,
                [iroh::TransportAddr::Custom(crate::ble_mgr::ble_addr(
                    &ticket.host,
                ))],
            );
            net.endpoint
                .connect(addr, ALPN_PAIR)
                .await
                .map_err(|e| e.to_string())
        })
        .await
        .unwrap_or_else(|_| Err("no bluetooth link to the other device".into()))
    };
    let conn = first_connection(network, bluetooth)
        .await
        .map_err(Error::PairingUnreachable)?;

    let result = join_on(inner, &ticket, &conn, me.name, me.platform).await;
    // Code 0 tells the host that the circle was adopted.
    let code = if result.is_ok() {
        CLOSE_OK
    } else {
        CLOSE_PROTOCOL
    };
    conn.close(code.into(), b"");
    result?;
    watch_join(inner, ticket.host).await
}

/// Bluetooth needs longer than a network to find the other device (scan,
/// connect, recognize): the join waits this much longer for it.
const BLE_JOIN_EXTRA: Duration = Duration::from_secs(10);

/// The first of two connection attempts that succeeds; the error of the
/// first one (or the second's, when the first was not tried) when neither
/// does.
async fn first_connection(
    a: impl std::future::Future<Output = std::result::Result<Connection, String>>,
    b: impl std::future::Future<Output = std::result::Result<Connection, String>>,
) -> std::result::Result<Connection, String> {
    tokio::pin!(a);
    tokio::pin!(b);
    let (mut a_err, mut b_err) = (None, None);
    loop {
        tokio::select! {
            r = &mut a, if a_err.is_none() => match r {
                Ok(conn) => return Ok(conn),
                Err(e) => a_err = Some(e),
            },
            r = &mut b, if b_err.is_none() => match r {
                Ok(conn) => return Ok(conn),
                Err(e) => b_err = Some(e),
            },
        }
        if let (Some(a), Some(b)) = (&a_err, &b_err) {
            // An attempt that was not made has an empty error.
            return Err(if a.is_empty() { b.clone() } else { a.clone() });
        }
    }
}

/// Waits until this device is a member in its own view: admissions count
/// only on the logs of their signers, so that is once it has fetched the
/// logs that show its admission (from the host, which it treats as
/// connected meanwhile). After `join_sync_timeout` the join is given up:
/// what it brought in is dropped and the device is on its own again. Also
/// run at start when a join was under way.
pub(crate) async fn watch_join(inner: &Arc<Inner>, host: DeviceId) -> Result<()> {
    let deadline = tokio::time::Instant::now() + inner.cfg.tuning.join_sync_timeout;
    let mut changed = inner.peer_gen.subscribe();
    loop {
        if inner.store.joining()?.is_none() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline || inner.shutdown.is_cancelled() {
            break;
        }
        net::kick(inner, &host);
        let _ = tokio::time::timeout(Duration::from_millis(300), changed.changed()).await;
    }
    if inner.shutdown.is_cancelled() {
        // Not given up: it goes on at the next start.
        return Err(Error::Shutdown);
    }
    warn!("joined, but could not fetch the logs of the circle; giving up the join");
    inner.handle_join_failed();
    Err(Error::PairingInterrupted(
        "the other device went away before the circle could be fetched".into(),
    ))
}

async fn join_on(
    inner: &Arc<Inner>,
    ticket: &PairingTicket,
    conn: &Connection,
    name: String,
    platform: Platform,
) -> Result<()> {
    // The host was reached; whatever fails from here on is an interruption.
    let interrupted = |e: Error| Error::PairingInterrupted(e.to_string());
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| Error::PairingInterrupted(e.to_string()))?;
    let request = proto::PairRequest {
        secret: ticket.secret.to_vec(),
        name,
        platform: platform.as_str().to_string(),
    };
    write_frame(&mut send, &request)
        .await
        .map_err(interrupted)?;
    // The stream stays open: its end is the confirmation (see below).

    // The host waits for its user; allow a little more than it does.
    let wait = inner.cfg.tuning.pairing_response_timeout + Duration::from_secs(20);
    let reply: proto::PairResponse = match read_frame_timeout(&mut recv, MAX_PAIR_FRAME, wait).await
    {
        Ok(r) => r,
        Err(Error::Network(m)) if m.contains("timed out") => return Err(Error::PairingTimeout),
        Err(e) => return Err(interrupted(e)),
    };
    match PairStatus::try_from(reply.status).unwrap_or(PairStatus::Unspecified) {
        PairStatus::Accepted => {}
        PairStatus::Rejected => return Err(Error::PairingRejected),
        PairStatus::Expired => return Err(Error::TicketExpired),
        PairStatus::Timeout => return Err(Error::PairingTimeout),
        PairStatus::Refused | PairStatus::Unspecified => return Err(Error::TicketRefused),
    }

    // Everything below comes from the host we authenticated by its key (the
    // one in the ticket), but is still validated.
    let circle = CircleId::from_slice(&reply.circle_id)?;
    let add_op = Op::verify(
        reply
            .add_op
            .as_ref()
            .ok_or_else(|| Error::Protocol("snapshot lacks the membership operation".into()))?,
    )?;
    let proves_us = matches!(
        &add_op.body,
        OpBody::MemberAdd { circle: c, device, .. } if *c == circle && *device == inner.me
    );
    if !proves_us || add_op.author != ticket.host {
        return Err(Error::Protocol(
            "snapshot membership operation does not match".into(),
        ));
    }
    if reply.members.len() > MAX_SNAPSHOT_MEMBERS {
        return Err(Error::Protocol("snapshot has too many members".into()));
    }
    let mut members = Vec::with_capacity(reply.members.len());
    for m in &reply.members {
        let device = DeviceId::from_slice(&m.device)
            .map_err(|_| Error::Protocol("snapshot member id is malformed".into()))?;
        if device.to_public().is_err() {
            return Err(Error::Protocol("snapshot member id is not a key".into()));
        }
        members.push((
            device,
            clean_name(&m.name, &device),
            Platform::parse_lossy(&m.platform),
            (!m.relay_url.is_empty() && m.relay_url.len() <= crate::op::MAX_URL_BYTES)
                .then(|| m.relay_url.clone()),
        ));
    }
    if !members.iter().any(|(d, ..)| *d == ticket.host) {
        return Err(Error::Protocol("snapshot does not list the host".into()));
    }
    let snapshot = Snapshot {
        circle,
        founder: DeviceId::from_slice(&reply.founder)
            .map_err(|_| Error::Protocol("snapshot lacks the founder".into()))?,
        names: members.clone(),
    };

    // The host accepted. A leave that is still under way ends here.
    inner.finish_leave();
    // Running downloads belong to the circle that is being left; what
    // they fetched so far stays on disk.
    crate::xfer::stop_all_downloads(inner);
    let outcome = inner
        .store
        .begin_join(&snapshot, &add_op, ticket.host, hlc::wall_ms())?;
    let now = hlc::wall_ms();
    for addr in net::direct_remote_addrs(conn) {
        let _ = inner
            .store
            .remember_peer_addr(&ticket.host, &addr.to_string(), now);
    }
    // The ticket's direct addresses are not remembered: only addresses
    // of paths that worked both ways are. One that merely reaches the host
    // would stall every later dial that offers it to iroh (see
    // `Net::connect_relay_first`).
    debug!(
        members = members.len(),
        "adopted circle from pairing snapshot"
    );
    inner.emit(Event::CircleChanged);
    inner.emit(Event::TimelineChanged { item: None });
    inner.after_ingest(outcome, Some(ticket.host));
    // The host sends its logs on this connection. If that breaks off, the
    // sync session with the host has to bring them (see `join`).
    if let Err(e) = crate::sync::receive_backlog(
        inner,
        &mut recv,
        ticket.host,
        inner.cfg.tuning.join_sync_timeout,
    )
    .await
    {
        debug!("logs not received on the pairing connection: {e}");
    }
    net::reconcile_peers(inner);
    // Confirm: end the stream and wait until the host acknowledged that
    // (`stopped` resolves once all stream data, the end included, is
    // acknowledged). Only then may the connection be closed; see `admit`.
    let _ = send.finish();
    match tokio::time::timeout(inner.cfg.tuning.join_sync_timeout, send.stopped()).await {
        Ok(Ok(None)) => {}
        other => debug!("the host did not acknowledge the confirmation: {other:?}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// A secret that shares its first `TAG_LEN` bytes with `[base; ..]`.
    fn same_tag(base: u8, rest: u8) -> [u8; SECRET_LEN] {
        let mut s = [rest; SECRET_LEN];
        s[..TAG_LEN].fill(base);
        s
    }

    #[test]
    fn ticket_is_single_use() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], 1000);
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 10, &src(1)),
            SecretCheck::Ok
        );
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 11, &src(1)),
            SecretCheck::Refused
        );
    }

    #[test]
    fn expired_ticket_is_reported_and_consumed() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], 1000);
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 1000, &src(1)),
            SecretCheck::Expired
        );
        assert_eq!(state.ticket_count(), 0);
    }

    #[test]
    fn wrong_secrets_void_the_ticket() {
        let mut state = PairingState::new(3);
        state.add_ticket([1; SECRET_LEN], 1000);
        state.add_ticket([2; SECRET_LEN], 1000);
        // Misses aimed at ticket 1 (same tag), from different devices.
        assert_eq!(
            state.check_secret(&same_tag(1, 9), 10, &src(9)),
            SecretCheck::Refused
        );
        assert_eq!(
            state.check_secret(&same_tag(1, 8), 10, &src(8)),
            SecretCheck::Refused
        );
        assert_eq!(state.ticket_count(), 2);
        assert_eq!(
            state.check_secret(&same_tag(1, 7), 10, &src(7)),
            SecretCheck::Refused
        );
        assert_eq!(state.ticket_count(), 1);
        // The right secret no longer works ...
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 10, &src(1)),
            SecretCheck::Refused
        );
        // ... but the other ticket is untouched.
        assert_eq!(
            state.check_secret(&[2; SECRET_LEN], 10, &src(2)),
            SecretCheck::Ok
        );
    }

    /// Review finding D: wrong secrets that belong to no ticket (a stranger
    /// guessing) void nothing; the guessing device is refused after a few.
    #[test]
    fn unattributable_misses_void_nothing_and_block_the_source() {
        let mut state = PairingState::new(3);
        state.add_ticket([1; SECRET_LEN], 1_000_000);
        // Many strangers, a few guesses each.
        for n in 10..60u8 {
            for g in 0..3u8 {
                assert_eq!(
                    state.check_secret(&[n.wrapping_add(g); SECRET_LEN], 10, &src(n)),
                    SecretCheck::Refused
                );
            }
        }
        assert_eq!(state.ticket_count(), 1, "no ticket voided");
        // One device that keeps guessing gets blocked, even with the right
        // secret, for the rest of the window.
        let pest = src(200);
        for g in 0..SOURCE_MAX_FAILURES as u8 {
            state.check_secret(&[100 + g; SECRET_LEN], 10, &pest);
        }
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 11, &pest),
            SecretCheck::Refused
        );
        assert_eq!(state.ticket_count(), 1);
        // Everybody else can still pair.
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 12, &src(3)),
            SecretCheck::Ok
        );
        // After the window the blocked device may try again.
        state.add_ticket([5; SECRET_LEN], 10 * SOURCE_WINDOW_MS);
        assert_eq!(
            state.check_secret(&[5; SECRET_LEN], 11 + SOURCE_WINDOW_MS, &pest),
            SecretCheck::Ok
        );
    }

    #[test]
    fn tracked_sources_stay_bounded() {
        let mut state = PairingState::new(3);
        for i in 0..(MAX_TRACKED_SOURCES as u32 * 3) {
            let mut id = [0u8; 32];
            id[..4].copy_from_slice(&i.to_be_bytes());
            state.check_secret(&[0; SECRET_LEN], 10, &DeviceId::from_bytes(id));
        }
        assert!(state.source_failures.len() <= MAX_TRACKED_SOURCES);
    }

    #[test]
    fn wrong_length_secret_is_refused() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], 1000);
        assert_eq!(
            state.check_secret(&[1; 4], 10, &src(1)),
            SecretCheck::Refused
        );
        assert_eq!(state.check_secret(&[], 10, &src(2)), SecretCheck::Refused);
        assert_eq!(state.ticket_count(), 1);
    }

    #[test]
    fn old_tickets_are_dropped_when_too_many() {
        let mut state = PairingState::new(5);
        for i in 0..(MAX_ACTIVE_TICKETS as u8 + 2) {
            state.add_ticket([i; SECRET_LEN], 1000);
        }
        assert_eq!(state.ticket_count(), MAX_ACTIVE_TICKETS);
        assert_eq!(
            state.check_secret(&[0; SECRET_LEN], 10, &src(1)),
            SecretCheck::Refused
        );
    }

    #[test]
    fn respond_resolves_the_request_once() {
        let mut state = PairingState::new(5);
        let device = DeviceId::from_bytes([3; 32]);
        let mut rx = state
            .add_request(7, device, "phone".into(), Platform::Android)
            .unwrap();
        assert_eq!(state.pending().len(), 1);
        let busy = watch::channel(0usize).0;
        state.respond(7, true, &busy, None).unwrap();
        // The answer counts as in flight until the serving task is done.
        assert_eq!(*busy.borrow(), 1);
        let answer = rx.try_recv().unwrap();
        assert!(answer.accept);
        drop(answer);
        assert_eq!(*busy.borrow(), 0);
        assert!(matches!(
            state.respond(7, true, &busy, None),
            Err(Error::NotFound(_))
        ));
        assert!(state.pending().is_empty());
    }

    #[test]
    fn names_are_cleaned() {
        let id = DeviceId::from_bytes([3; 32]);
        assert_eq!(clean_name("  My\u{0007} Phone\n", &id), "My Phone");
        assert_eq!(clean_name("", &id), id.short());
        assert!(clean_name(&"é".repeat(500), &id).len() <= MAX_DEVICE_NAME_BYTES);
    }
}
