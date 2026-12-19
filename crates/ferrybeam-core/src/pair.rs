//! Pairing protocol (`ferrybeam/pair/6`; "Pairing" in
//! `docs/architecture/membership.md`).
//!
//! One device shows a code (a ticket), the other one uses it (scans or
//! pastes it, [`pair`]). The device that used the code dials the one that
//! showed it and presents the ticket's one time secret, followed by its
//! whole roster. The device that showed the code ([`serve`]) asks its user
//! where [`needs_confirmation`] says so, takes that roster into a copy of
//! its own, writes "the other device is present" (`E1`) and answers with
//! both. The device that used the code takes them in, writes "the host is
//! present" (`E2`), stores everything (it is paired now) and sends `E2`
//! back; with that the host stores its side.
//!
//! The two records are written after both rosters were exchanged, so they
//! are newer than anything either device had seen: pairing wins over
//! whatever happened before (removals, leaving), and two groups simply
//! become one. Every decision about the roster is made in
//! [`crate::roster`]; this module carries the frames.

use std::{collections::HashMap, sync::Arc, time::Duration};

use iroh::{endpoint::Connection, RelayUrl};
use tokio::sync::{oneshot, watch};
use tracing::{debug, info, warn};

use crate::{
    error::{Error, Result},
    hlc, net,
    node::{lock, Inner, PairingRequestInfo},
    proto::{self, PairStatus},
    roster::{Hello, Record, Status, MAX_DEVICE_NAME_BYTES},
    ticket::{PairingTicket, TicketKind, SECRET_LEN},
    types::{DeviceId, Event, Platform},
    wire::{
        read_frame_timeout, write_frame_timeout, ALPN_PAIR, CLOSE_OK, CLOSE_PROTOCOL,
        MAX_PAIR_FRAME, MAX_PAIR_REQUEST_FRAME,
    },
};

/// Tickets of one kind that can be outstanding at once; older ones of that
/// kind are dropped. (Counted per kind: the QR code is replaced every half
/// minute and must not push out the text code, which lives ten minutes.)
const MAX_ACTIVE_TICKETS: usize = 8;
/// A ticket is refused without dialing only when it is this far past its
/// expiry by the clock of this device. Whether it has expired is for the
/// device that made it to say (by its own clock): QR tickets live for a
/// minute, less than the clocks of two devices may differ.
const LOCAL_EXPIRY_SLACK_MS: u64 = 10 * 60 * 1000;
/// How long a device gives the other one to take a request it sends (open
/// a stream, write the frames).
const REQUEST_WAIT: Duration = Duration::from_secs(10);
/// How long a final status may take to be written.
const STATUS_WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// Join requests that can wait for an answer at once.
const MAX_PENDING_REQUESTS: usize = 8;
/// How long a pairing connection may take to send its request (and its
/// roster after it).
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// The same over Bluetooth: a link that has just come up can take seconds
/// per packet (2026-11-24, Pixel 8: the request did not arrive within 5 s
/// and the pairing failed; the retry took under a second). Only a device
/// that showed a valid code gets a Bluetooth connection this far.
const FIRST_FRAME_TIMEOUT_BLE: Duration = Duration::from_secs(15);

/// How long the host waits for each of the joiner's first frames.
fn first_frame_timeout(conn: &Connection) -> Duration {
    if crate::ble_mgr::uses_ble(conn) {
        FIRST_FRAME_TIMEOUT_BLE
    } else {
        FIRST_FRAME_TIMEOUT
    }
}
/// Pairing connections one device may hold at a time.
const MAX_PAIR_PER_SOURCE: u32 = 2;
/// While a device waits for the answer to its request: how long the other
/// device may stay silent before the connection counts as lost. Both sides
/// send something at least every 5 s (iroh's keep-alive), so this is two
/// of them missed, with room for a slow Bluetooth link. Without it a dead
/// connection is only noticed at QUIC's idle timeout (30 s).
const SILENCE_LOST: Duration = Duration::from_secs(12);
/// The same when the connection goes over Bluetooth alone and the link to
/// the other device is gone (out of range, dropped by the other side).
const SILENCE_LOST_NO_LINK: Duration = Duration::from_secs(4);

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
    kind: TicketKind,
    expires_at_ms: u64,
    failures: u32,
}

/// A ticket that a matching secret took out of the list.
pub(crate) struct Spent {
    entry: TicketEntry,
    /// `PairingState::epoch` when it was taken.
    epoch: u64,
}

impl Spent {
    /// Which of this device's codes was used.
    pub fn kind(&self) -> TicketKind {
        self.entry.kind
    }
}

// The secret must never end up in logs.
impl std::fmt::Debug for Spent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spent")
            .field("kind", &self.entry.kind)
            .finish_non_exhaustive()
    }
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
#[derive(Debug)]
pub(crate) enum SecretCheck {
    /// The secret matched a live ticket, which is now consumed.
    Ok(Spent),
    /// The secret matched a ticket that is past its expiry.
    Expired,
    /// No ticket matches (wrong secret, used ticket, voided ticket).
    Refused,
}

/// Outstanding tickets and join requests of a device, and the pairing
/// exchanges it is in.
pub(crate) struct PairingState {
    tickets: Vec<TicketEntry>,
    /// Raised whenever all tickets are voided: a ticket taken before is
    /// not put back afterwards.
    epoch: u64,
    pending: HashMap<u64, PendingRequest>,
    max_failures: u32,
    /// Wrong secrets per remote device: (start of the window, count).
    source_failures: HashMap<DeviceId, (u64, u32)>,
    /// Exchanges under way in which another device used this one's code.
    admitting: u32,
    /// An exchange is under way in which this device used a code.
    moving: bool,
    /// Kinds of the tickets that were voided by wrong secrets and not yet
    /// reported (`take_voided`).
    voided: Vec<TicketKind>,
}

/// This device's part in one pairing exchange, from the moment it starts
/// to the end. A device that used a code takes part in nothing else
/// meanwhile, and a device whose code is being used does not use one
/// itself: one pairing at a time (`PairingBusy` otherwise).
pub(crate) struct Turn {
    inner: Arc<Inner>,
    moving: bool,
}

impl Turn {
    /// `None` when another exchange is in the way.
    fn take(inner: &Arc<Inner>, moving: bool) -> Option<Turn> {
        let mut state = lock(&inner.pairing);
        if state.moving || (moving && state.admitting > 0) {
            return None;
        }
        if moving {
            state.moving = true;
        } else {
            state.admitting += 1;
        }
        Some(Turn {
            inner: inner.clone(),
            moving,
        })
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = lock(&self.inner.pairing);
        if self.moving {
            state.moving = false;
        } else {
            state.admitting = state.admitting.saturating_sub(1);
        }
    }
}

/// Whether the user of this device is asked ([`Event::PairingRequest`])
/// before a device that used one of its codes is paired with it. **This is
/// the only place that decides it**; where the answer is no, the core goes
/// on by itself (the application is never asked to answer for the user).
///
/// `kind`: which of this device's codes was used. `alone`: this device has
/// no other device with it yet.
///
/// The rule: only a text code that lets a
/// device into an existing group is confirmed, on the device that showed
/// it (a text code can be passed on to somebody else). A QR code is never
/// confirmed: it is on screen for a minute at most and has to be scanned
/// from there. The device that used a code is never asked either: using it
/// was its user's consent.
pub(crate) fn needs_confirmation(kind: TicketKind, alone: bool) -> bool {
    match kind {
        TicketKind::Qr => false,
        TicketKind::Text => !alone,
    }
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
            epoch: 0,
            pending: HashMap::new(),
            max_failures: max_failures.max(1),
            source_failures: HashMap::new(),
            admitting: 0,
            moving: false,
            voided: Vec::new(),
        }
    }

    /// The kinds of the tickets voided by wrong secrets since the last
    /// call.
    pub fn take_voided(&mut self) -> Vec<TicketKind> {
        std::mem::take(&mut self.voided)
    }

    pub fn add_ticket(&mut self, secret: [u8; SECRET_LEN], kind: TicketKind, expires_at_ms: u64) {
        self.insert(TicketEntry {
            secret,
            kind,
            expires_at_ms,
            failures: 0,
        });
    }

    /// Adds a ticket; the oldest of its kind makes room when there are
    /// `MAX_ACTIVE_TICKETS` of that kind already.
    fn insert(&mut self, entry: TicketEntry) {
        let same_kind = self.tickets.iter().filter(|t| t.kind == entry.kind).count();
        if same_kind >= MAX_ACTIVE_TICKETS {
            if let Some(oldest) = self.tickets.iter().position(|t| t.kind == entry.kind) {
                self.tickets.remove(oldest);
            }
        }
        self.tickets.push(entry);
    }

    /// Voids every ticket that was not used (the page that showed them was
    /// closed). Requests that wait for an answer and exchanges under way
    /// are not touched: their tickets were taken already.
    pub fn void_all(&mut self) {
        self.tickets.clear();
        self.epoch += 1;
    }

    /// Makes a ticket usable again: it was presented correctly, but this
    /// device was busy for the moment (another pairing under way) and
    /// nothing changed. Not after the tickets were voided in between, and
    /// not once it has expired.
    pub fn put_back(&mut self, spent: Spent, now_ms: u64) {
        if spent.epoch == self.epoch && now_ms < spent.entry.expires_at_ms {
            self.insert(spent.entry);
        }
    }

    /// Whether a ticket that has not expired is out (Bluetooth accepts a
    /// device that introduces itself only then).
    pub fn has_live_ticket(&self, now_ms: u64) -> bool {
        self.tickets.iter().any(|t| now_ms < t.expires_at_ms)
    }

    /// The secrets of the tickets that have not expired (Bluetooth links
    /// show a tag derived from them, see "Recognizing the device behind a
    /// link" in `docs/architecture/bluetooth.md`).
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
            let entry = self.tickets.remove(i);
            return if now_ms >= entry.expires_at_ms {
                SecretCheck::Expired
            } else {
                SecretCheck::Ok(Spent {
                    entry,
                    epoch: self.epoch,
                })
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
            let voided = &mut self.voided;
            self.tickets.retain(|t| {
                if t.failures >= max {
                    voided.push(t.kind);
                }
                t.failures < max
            });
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
        roster: None,
        e1: None,
    }
}

/// The error a final status stands for.
fn status_error(status: PairStatus) -> Error {
    match status {
        PairStatus::Rejected => Error::PairingRejected,
        PairStatus::Expired => Error::TicketExpired,
        PairStatus::Timeout => Error::PairingTimeout,
        PairStatus::Busy => Error::PairingBusy,
        PairStatus::Refused | PairStatus::Unspecified | PairStatus::Accepted => {
            Error::TicketRefused
        }
    }
}

/// Sends a final status, waits briefly for the joiner to read it, closes.
async fn finish(send: &mut iroh::endpoint::SendStream, conn: &Connection, status: PairStatus) {
    let _ = write_frame_timeout(send, &response(status), STATUS_WRITE_TIMEOUT).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
    conn.close(CLOSE_OK.into(), b"");
}

/// The side that showed a code: handles one pairing connection.
pub(crate) async fn serve(inner: &Arc<Inner>, conn: &Connection) -> Result<()> {
    let remote = DeviceId::from(conn.remote_id());
    // One device holds at most `MAX_PAIR_PER_SOURCE` of the slots, and a
    // connection that says nothing gives its slot back after
    // `first_frame_timeout`: the slots cannot be kept busy by one device
    // opening connections and staying silent.
    let _source_slot = {
        let mut held = lock(&inner.pair_sources);
        let count = held.entry(remote).or_insert(0);
        if *count >= MAX_PAIR_PER_SOURCE {
            conn.close(CLOSE_PROTOCOL.into(), b"");
            return Err(Error::InvalidState(
                "too many pairing connections from one device".into(),
            ));
        }
        *count += 1;
        SourceSlot(inner.clone(), remote)
    };
    let Ok(_slot) = inner.pair_slots.clone().try_acquire_owned() else {
        debug!(peer = %remote.short(), "too many pairing connections; refusing one");
        conn.close(CLOSE_PROTOCOL.into(), b"busy");
        return Err(Error::InvalidState("too many pairing connections".into()));
    };
    let first_frame = first_frame_timeout(conn);
    let (mut send, mut recv) = tokio::time::timeout(first_frame, conn.accept_bi())
        .await
        .map_err(|_| Error::Network("no stream opened".into()))?
        .map_err(|e| Error::Network(e.to_string()))?;
    let request: proto::PairRequest =
        read_frame_timeout(&mut recv, MAX_PAIR_REQUEST_FRAME, first_frame).await?;

    let (check, voided) = {
        let mut state = lock(&inner.pairing);
        let check = state.check_secret(&request.secret, hlc::wall_ms(), &remote);
        (check, state.take_voided())
    };
    // A code on screen that wrong secrets just voided: the page replaces it.
    for kind in voided {
        inner.emit(Event::TicketSpent { kind });
    }
    let spent = match check {
        SecretCheck::Ok(spent) => spent,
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
    };
    // From here on the other device has shown that it holds the code.
    let kind = spent.kind();
    // This device's turn. "Busy for the moment" leaves the ticket usable.
    let Some(_turn) = Turn::take(inner, false) else {
        info!(peer = %remote.short(), "pairing: busy with another pairing");
        tokio::time::sleep(REFUSE_DELAY).await;
        lock(&inner.pairing).put_back(spent, hlc::wall_ms());
        finish(&mut send, conn, PairStatus::Busy).await;
        return Err(Error::PairingBusy);
    };
    // The code is used up, whatever comes of it: the page that shows it
    // gets a new one.
    inner.emit(Event::TicketSpent { kind });
    // Its roster follows the secret (read only now that the secret was
    // right: a stranger cannot make this device read a large frame).
    let theirs: proto::RosterHello =
        match read_frame_timeout(&mut recv, MAX_PAIR_FRAME, first_frame).await {
            Ok(roster) => roster,
            Err(e) => {
                conn.close(CLOSE_PROTOCOL.into(), b"");
                return Err(Error::PairingInterrupted(e.to_string()));
            }
        };
    let req = Hello::from_proto(&theirs);
    let alone = inner.store.active_members()?.len() <= 1;
    admit_checked(inner, conn, &mut send, &mut recv, remote, &req, kind, alone).await
}

/// The side that showed a code, once the other device has shown the
/// secret: asks the user where [`needs_confirmation`] says so, then goes on
/// with the pairing.
#[allow(clippy::too_many_arguments)]
async fn admit_checked(
    inner: &Arc<Inner>,
    conn: &Connection,
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    remote: DeviceId,
    req: &Hello,
    kind: TicketKind,
    alone: bool,
) -> Result<()> {
    // What the other device says about itself (signed by it).
    let profile = req
        .profiles
        .iter()
        .find(|p| p.subject == remote && p.verify());
    let name = clean_name(profile.map(|p| p.name.as_str()).unwrap_or(""), &remote);
    let platform = profile.map(|p| p.platform()).unwrap_or(Platform::Cli);
    if !needs_confirmation(kind, alone) {
        info!(peer = %remote.short(), name = %name, ?kind, "pairing: going on without asking");
        // Like an answered request, this is waited for by `Node::shutdown`.
        let _busy = Busy::new(&inner.pairing_busy);
        return admit(inner, conn, send, recv, remote, req).await;
    }
    let request_id = inner.next_id();
    let answer = lock(&inner.pairing).add_request(request_id, remote, name.clone(), platform);
    let Some(answer) = answer else {
        finish(send, conn, PairStatus::Refused).await;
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
        finish(send, conn, PairStatus::Timeout).await;
        return Err(Error::PairingTimeout);
    };
    // `answer` (and with it the in-flight marker `Node::shutdown` waits
    // for) stays alive until the reply has been dealt with.
    let result = if answer.accept {
        admit(inner, conn, send, recv, remote, req).await
    } else {
        finish(send, conn, PairStatus::Rejected).await;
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

/// How long each side waits for the other one's last step (the host for
/// `PairDone`, the joiner for the host to take it). Without `PairDone`
/// nothing changes on the host.
const CONFIRM_WAIT: Duration = Duration::from_secs(10);

/// The side that showed a code, after the decision ("Pairing" in
/// `docs/architecture/membership.md`): takes the other device's roster into a
/// copy of its own, writes `E1` and sends both. Its own roster changes only
/// once the other device answered with `E2`; without that (it went away, or
/// took longer than `CONFIRM_WAIT`) nothing is stored here and the pairing
/// can simply be tried again. `Ok` means the other device confirmed.
async fn admit(
    inner: &Arc<Inner>,
    conn: &Connection,
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    remote: DeviceId,
    req: &Hello,
) -> Result<()> {
    let (roster, e1) = inner
        .store
        .pair_host_accept(&inner.secret, &remote, req, hlc::wall_ms())?;
    let reply = proto::PairResponse {
        status: PairStatus::Accepted as i32,
        roster: Some(roster.to_proto()),
        e1: Some(e1.to_proto()),
    };
    let sent = write_frame_timeout(send, &reply, CONFIRM_WAIT).await;
    let _ = send.finish();
    let done: Option<proto::PairDone> = match sent {
        Ok(()) => read_frame_timeout(recv, MAX_PAIR_REQUEST_FRAME, CONFIRM_WAIT)
            .await
            .ok(),
        Err(_) => None,
    };
    conn.close(CLOSE_OK.into(), b"");
    // "This device is present", written by the other one.
    let e2 = done
        .and_then(|d| d.e2.as_ref().and_then(Record::from_proto))
        .filter(|e2| {
            e2.subject == inner.me
                && e2.writer == remote
                && e2.status == Status::Present
                && e2.verify()
        });
    let Some(e2) = e2 else {
        // Nothing was stored: the other device is not in the list here. If
        // it did finish on its side, it shows `E1` when it connects and is
        // taken in then.
        warn!(peer = %remote.short(), "the device did not confirm the pairing; nothing changed");
        return Err(Error::PairingInterrupted(
            "the other device did not confirm the pairing".into(),
        ));
    };
    // Remember how to reach the new member before it becomes one, so the
    // dial loop started by the roster change has an address to try.
    net::remember_addrs(inner, &remote, conn);
    let outcome = inner
        .store
        .pair_host_commit(&inner.secret, req, &e1, &e2, hlc::wall_ms())?;
    inner.after_roster(outcome, true);
    info!(peer = %remote.short(), "pairing: paired with the device that used the code");
    inner.emit(Event::Paired {
        device: remote,
        name: member_name(inner, &remote),
    });
    Ok(())
}

fn member_name(inner: &Inner, device: &DeviceId) -> String {
    match inner.store.member(device) {
        Ok(Some(member)) => member.name,
        _ => device.short(),
    }
}

/// The side that used a code (scanned or pasted it): pairs this device
/// with the one that showed it ("Pairing" in
/// `docs/architecture/membership.md`).
pub(crate) async fn pair(inner: &Arc<Inner>, ticket: &str) -> Result<()> {
    let ticket = PairingTicket::decode(ticket)?;
    if ticket.is_expired(hlc::wall_ms().saturating_sub(LOCAL_EXPIRY_SLACK_MS)) {
        return Err(Error::TicketExpired);
    }
    if ticket.host == inner.me {
        return Err(Error::InvalidArgument(
            "this ticket was created by this device".into(),
        ));
    }
    // Bluetooth: the host is recognized on a link by the key in the ticket.
    let ble = inner.ble.active();
    let _ble_join = ble.then(|| crate::ble_mgr::JoinGuard::new(inner, ticket.host, &ticket.secret));
    let _turn = Turn::take(inner, true).ok_or(Error::PairingBusy)?;
    let net = inner.net().ok_or(Error::Shutdown)?;

    // A ticket without a relay comes from a device that had none (no
    // internet access): only its direct addresses are worth trying. With
    // one, the host may have moved to another of the configured relays
    // since (see `Net::relays_for`).
    let relays = match ticket.relay_url.as_deref() {
        Some(url) if url.parse::<RelayUrl>().is_ok() => net.relays_for(Some(url)),
        _ => Vec::new(),
    };
    if relays.is_empty() && ticket.direct_addrs.is_empty() && !ble {
        return Err(Error::PairingUnreachable(
            "the ticket has no address usable with the current relay policy".into(),
        ));
    }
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
    // The connection is to the key in the ticket (that is what was
    // dialed); everything below relies on it.
    if DeviceId::from(conn.remote_id()) != ticket.host {
        conn.close(CLOSE_PROTOCOL.into(), b"");
        return Err(Error::Protocol(
            "connected to another device than the ticket names".into(),
        ));
    }

    // The other device may wait for its user; allow a little more than it
    // does.
    let reply_wait = inner.cfg.tuning.pairing_response_timeout + Duration::from_secs(20);
    let result = match ask(inner, &conn, &ticket.secret, reply_wait).await {
        Ok((send, reply)) => join(inner, ticket.host, &conn, send, reply).await,
        Err(e) => Err(e),
    };
    let code = if result.is_ok() {
        CLOSE_OK
    } else {
        CLOSE_PROTOCOL
    };
    conn.close(code.into(), b"");
    result?;
    inner.emit(Event::Paired {
        device: ticket.host,
        name: member_name(inner, &ticket.host),
    });
    Ok(())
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

/// The side that used a code, steps 1 and 2: opens a stream, sends the
/// ticket's secret and this device's roster, and waits for the answer.
/// Returns the stream to answer on and the accepting reply (every other
/// answer is an error).
///
/// The other device gets `REQUEST_WAIT` to take the request (a stream
/// opened, the frames written) and `reply_wait` to answer it.
async fn ask(
    inner: &Inner,
    conn: &Connection,
    secret: &[u8; SECRET_LEN],
    reply_wait: Duration,
) -> Result<(iroh::endpoint::SendStream, proto::PairResponse)> {
    // The other device was reached; whatever fails from here on is an
    // interruption.
    let interrupted = |e: Error| Error::PairingInterrupted(e.to_string());
    let taken = tokio::time::Instant::now() + REQUEST_WAIT;
    let (mut send, mut recv) = tokio::time::timeout_at(taken, conn.open_bi())
        .await
        .map_err(|_| Error::PairingInterrupted("the other device took no request".into()))?
        .map_err(|e| Error::PairingInterrupted(e.to_string()))?;
    let request = proto::PairRequest {
        secret: secret.to_vec(),
    };
    let roster = inner.store.roster_hello().to_proto();
    for step in 0..2 {
        let left = taken.saturating_duration_since(tokio::time::Instant::now());
        let written = if step == 0 {
            write_frame_timeout(&mut send, &request, left).await
        } else {
            write_frame_timeout(&mut send, &roster, left).await
        };
        written.map_err(interrupted)?;
    }
    // The stream stays open: `PairDone` goes on it (see `join`).

    let read = read_frame_timeout(&mut recv, MAX_PAIR_FRAME, reply_wait);
    let reply: proto::PairResponse = tokio::select! {
        r = read => match r {
            Ok(r) => r,
            Err(Error::Network(m)) if m.contains("timed out") => return Err(Error::PairingTimeout),
            Err(e) => return Err(interrupted(e)),
        },
        _ = lost(inner, conn) => {
            return Err(Error::PairingInterrupted("lost the connection to the other device".into()));
        }
    };
    match PairStatus::try_from(reply.status).unwrap_or(PairStatus::Unspecified) {
        PairStatus::Accepted => Ok((send, reply)),
        status => Err(status_error(status)),
    }
}

/// Resolves once the other device has been silent long enough for the
/// connection to count as lost (see `SILENCE_LOST`).
async fn lost(inner: &Inner, conn: &Connection) {
    const CHECK: Duration = Duration::from_millis(500);
    let mut seen = conn.stats().udp_rx.datagrams;
    let mut heard = tokio::time::Instant::now();
    loop {
        tokio::time::sleep(CHECK).await;
        let now = conn.stats().udp_rx.datagrams;
        if now != seen {
            seen = now;
            heard = tokio::time::Instant::now();
            continue;
        }
        let quiet = heard.elapsed();
        if quiet >= SILENCE_LOST
            || (quiet >= SILENCE_LOST_NO_LINK && crate::ble_mgr::stranded(inner, conn))
        {
            info!(
                peer = %DeviceId::from(conn.remote_id()).short(),
                quiet_ms = quiet.as_millis() as u64,
                "pairing: no sign of the other device; giving up"
            );
            return;
        }
    }
}

/// The side that used a code, step 4: takes in the roster of the device
/// `host` and its `E1`, writes `E2`, stores all of it (pairing is complete
/// for this device) and sends `E2` back.
async fn join(
    inner: &Arc<Inner>,
    host: DeviceId,
    conn: &Connection,
    mut send: iroh::endpoint::SendStream,
    reply: proto::PairResponse,
) -> Result<()> {
    // Everything below comes from the host we authenticated by its key (the
    // one in the ticket), but is still validated.
    let accept = reply
        .roster
        .as_ref()
        .map(Hello::from_proto)
        .ok_or_else(|| Error::Protocol("the answer lacks the roster".into()))?;
    let e1 = reply
        .e1
        .as_ref()
        .and_then(Record::from_proto)
        .filter(|e1| {
            e1.subject == inner.me
                && e1.writer == host
                && e1.status == Status::Present
                && e1.verify()
        })
        .ok_or_else(|| Error::Protocol("the answer lacks the host's record".into()))?;
    let now = hlc::wall_ms();
    let (e2, outcome) = inner
        .store
        .pair_joiner_commit(&inner.secret, &host, &accept, &e1, now)?;
    for addr in net::direct_remote_addrs(conn) {
        let _ = inner
            .store
            .remember_peer_addr(&host, &addr.to_string(), now);
    }
    // The ticket's direct addresses are not remembered: only addresses
    // of paths that worked both ways are. One that merely reaches the host
    // would stall every later dial that offers it to iroh (see
    // `Net::connect_relay_first`).
    inner.emit(Event::TimelineChanged { item: None });
    inner.after_roster(outcome, true);
    // Tell the host, and wait (briefly) until it has that (`stopped`
    // resolves once all stream data, the end included, is acknowledged).
    // Only then may the connection be closed. Should it be lost, the host
    // still takes this device in when it connects: it shows the record the
    // host signed.
    let done = proto::PairDone {
        e2: Some(e2.to_proto()),
    };
    if let Err(e) = write_frame_timeout(&mut send, &done, CONFIRM_WAIT).await {
        debug!("the host did not take the confirmation: {e}");
    }
    let _ = send.finish();
    match tokio::time::timeout(CONFIRM_WAIT, send.stopped()).await {
        Ok(Ok(None)) => {}
        other => debug!("the host did not acknowledge the confirmation: {other:?}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const QR: TicketKind = TicketKind::Qr;
    const TEXT: TicketKind = TicketKind::Text;

    fn src(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// A secret that shares its first `TAG_LEN` bytes with `[base; ..]`.
    fn same_tag(base: u8, rest: u8) -> [u8; SECRET_LEN] {
        let mut s = [rest; SECRET_LEN];
        s[..TAG_LEN].fill(base);
        s
    }

    fn ok(check: SecretCheck) -> bool {
        matches!(check, SecretCheck::Ok(_))
    }

    fn refused(check: SecretCheck) -> bool {
        matches!(check, SecretCheck::Refused)
    }

    #[test]
    fn ticket_is_single_use() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], TEXT, 1000);
        assert!(ok(state.check_secret(&[1; SECRET_LEN], 10, &src(1))));
        assert!(refused(state.check_secret(&[1; SECRET_LEN], 11, &src(1))));
    }

    #[test]
    fn expired_ticket_is_reported_and_consumed() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], TEXT, 1000);
        assert!(matches!(
            state.check_secret(&[1; SECRET_LEN], 1000, &src(1)),
            SecretCheck::Expired
        ));
        assert_eq!(state.ticket_count(), 0);
    }

    #[test]
    fn wrong_secrets_void_the_ticket() {
        let mut state = PairingState::new(3);
        state.add_ticket([1; SECRET_LEN], TEXT, 1000);
        state.add_ticket([2; SECRET_LEN], TEXT, 1000);
        // Misses aimed at ticket 1 (same tag), from different devices.
        assert!(refused(state.check_secret(&same_tag(1, 9), 10, &src(9))));
        assert!(refused(state.check_secret(&same_tag(1, 8), 10, &src(8))));
        assert_eq!(state.ticket_count(), 2);
        assert!(state.take_voided().is_empty());
        assert!(refused(state.check_secret(&same_tag(1, 7), 10, &src(7))));
        assert_eq!(state.ticket_count(), 1);
        // The page that shows it is told which code to replace, once.
        assert_eq!(state.take_voided(), vec![TEXT]);
        assert!(state.take_voided().is_empty());
        // The right secret no longer works ...
        assert!(refused(state.check_secret(&[1; SECRET_LEN], 10, &src(1))));
        // ... but the other ticket is untouched.
        assert!(ok(state.check_secret(&[2; SECRET_LEN], 10, &src(2))));
    }

    /// Review finding D: wrong secrets that belong to no ticket (a stranger
    /// guessing) void nothing; the guessing device is refused after a few.
    #[test]
    fn unattributable_misses_void_nothing_and_block_the_source() {
        let mut state = PairingState::new(3);
        state.add_ticket([1; SECRET_LEN], TEXT, 1_000_000);
        // Many strangers, a few guesses each.
        for n in 10..60u8 {
            for g in 0..3u8 {
                assert!(refused(state.check_secret(
                    &[n.wrapping_add(g); SECRET_LEN],
                    10,
                    &src(n)
                )));
            }
        }
        assert_eq!(state.ticket_count(), 1, "no ticket voided");
        // One device that keeps guessing gets blocked, even with the right
        // secret, for the rest of the window.
        let pest = src(200);
        for g in 0..SOURCE_MAX_FAILURES as u8 {
            state.check_secret(&[100 + g; SECRET_LEN], 10, &pest);
        }
        assert!(refused(state.check_secret(&[1; SECRET_LEN], 11, &pest)));
        assert_eq!(state.ticket_count(), 1);
        // Everybody else can still pair.
        assert!(ok(state.check_secret(&[1; SECRET_LEN], 12, &src(3))));
        // After the window the blocked device may try again.
        state.add_ticket([5; SECRET_LEN], TEXT, 10 * SOURCE_WINDOW_MS);
        assert!(ok(state.check_secret(
            &[5; SECRET_LEN],
            11 + SOURCE_WINDOW_MS,
            &pest
        )));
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
        state.add_ticket([1; SECRET_LEN], TEXT, 1000);
        assert!(refused(state.check_secret(&[1; 4], 10, &src(1))));
        assert!(refused(state.check_secret(&[], 10, &src(2))));
        assert_eq!(state.ticket_count(), 1);
    }

    #[test]
    fn old_tickets_are_dropped_when_too_many() {
        let mut state = PairingState::new(5);
        for i in 0..(MAX_ACTIVE_TICKETS as u8 + 2) {
            state.add_ticket([i; SECRET_LEN], TEXT, 1000);
        }
        assert_eq!(state.ticket_count(), MAX_ACTIVE_TICKETS);
        assert!(refused(state.check_secret(&[0; SECRET_LEN], 10, &src(1))));
    }

    /// The QR code is replaced every half minute; however many of them
    /// come and go, the text code made before them stays (and the other
    /// way round).
    #[test]
    fn each_kind_has_its_own_share_of_the_tickets() {
        let mut state = PairingState::new(5);
        state.add_ticket([200; SECRET_LEN], TEXT, 600_000);
        for i in 0..40u8 {
            state.add_ticket([i; SECRET_LEN], QR, 60_000);
        }
        assert_eq!(state.ticket_count(), MAX_ACTIVE_TICKETS + 1);
        // The oldest QR codes made room for the newer ones ...
        assert!(refused(state.check_secret(&[0; SECRET_LEN], 10, &src(1))));
        assert!(ok(state.check_secret(&[39; SECRET_LEN], 10, &src(1))));
        // ... and the text code is still there, and known as one.
        match state.check_secret(&[200; SECRET_LEN], 10, &src(2)) {
            SecretCheck::Ok(spent) => assert_eq!(spent.kind(), TEXT),
            other => panic!("{other:?}"),
        }
        // Text codes do not push out QR codes either.
        state.add_ticket([100; SECRET_LEN], QR, 60_000);
        for i in 0..40u8 {
            state.add_ticket([101 + i; SECRET_LEN], TEXT, 600_000);
        }
        match state.check_secret(&[100; SECRET_LEN], 10, &src(3)) {
            SecretCheck::Ok(spent) => assert_eq!(spent.kind(), QR),
            other => panic!("{other:?}"),
        }
    }

    /// A QR code that was replaced is good until its own time is up, and
    /// not a moment longer; the text code made at the same time outlives
    /// both.
    #[test]
    fn a_replaced_qr_code_lives_out_its_time() {
        let mut state = PairingState::new(5);
        // Made at 0, each QR code for 60 s; replaced after 30 s.
        state.add_ticket([9; SECRET_LEN], TEXT, 600_000);
        state.add_ticket([1; SECRET_LEN], QR, 60_000);
        state.add_ticket([2; SECRET_LEN], QR, 90_000);
        state.add_ticket([3; SECRET_LEN], QR, 120_000);
        // 45 s: the first one was replaced 15 s ago and still works.
        assert!(ok(state.check_secret(&[1; SECRET_LEN], 45_000, &src(1))));
        // 90 s: the second one has run out; the third has not.
        assert!(matches!(
            state.check_secret(&[2; SECRET_LEN], 90_000, &src(2)),
            SecretCheck::Expired
        ));
        assert!(ok(state.check_secret(&[3; SECRET_LEN], 119_999, &src(3))));
        // The text code: fine after all of them, gone after ten minutes.
        assert!(state.has_live_ticket(599_999));
        assert!(!state.has_live_ticket(600_000));
        assert!(matches!(
            state.check_secret(&[9; SECRET_LEN], 600_000, &src(4)),
            SecretCheck::Expired
        ));
    }

    #[test]
    fn voiding_drops_every_unused_ticket_of_both_kinds() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], QR, 60_000);
        state.add_ticket([2; SECRET_LEN], TEXT, 600_000);
        let _waiting = state
            .add_request(7, src(7), "phone".into(), Platform::Android)
            .unwrap();
        state.void_all();
        assert_eq!(state.ticket_count(), 0);
        assert!(!state.has_live_ticket(10));
        assert!(refused(state.check_secret(&[1; SECRET_LEN], 10, &src(1))));
        assert!(refused(state.check_secret(&[2; SECRET_LEN], 10, &src(2))));
        // A request that already waits for its answer is not affected.
        assert_eq!(state.pending().len(), 1);
        // New tickets work as before.
        state.add_ticket([3; SECRET_LEN], QR, 60_000);
        assert!(ok(state.check_secret(&[3; SECRET_LEN], 10, &src(3))));
    }

    #[test]
    fn a_ticket_put_back_works_once_more_unless_voided_or_expired() {
        let mut state = PairingState::new(5);
        let take = |state: &mut PairingState, now| match state.check_secret(
            &[1; SECRET_LEN],
            now,
            &src(1),
        ) {
            SecretCheck::Ok(spent) => spent,
            other => panic!("{other:?}"),
        };
        state.add_ticket([1; SECRET_LEN], QR, 60_000);
        let spent = take(&mut state, 10);
        assert_eq!(state.ticket_count(), 0);
        state.put_back(spent, 20);
        // Usable again, once.
        let spent = take(&mut state, 30);
        assert!(refused(state.check_secret(&[1; SECRET_LEN], 31, &src(2))));
        // Not once it has expired ...
        state.put_back(spent, 60_000);
        assert_eq!(state.ticket_count(), 0);
        // ... and not after the page was closed in between.
        state.add_ticket([1; SECRET_LEN], QR, 60_000);
        let spent = take(&mut state, 40);
        state.void_all();
        state.put_back(spent, 41);
        assert_eq!(state.ticket_count(), 0);
        assert!(refused(state.check_secret(&[1; SECRET_LEN], 42, &src(3))));
    }

    /// The whole rule, every case: only a text code that lets a device
    /// into an existing group is confirmed.
    #[test]
    fn when_the_user_is_asked() {
        for alone in [true, false] {
            assert!(!needs_confirmation(QR, alone));
        }
        assert!(!needs_confirmation(TEXT, true));
        assert!(needs_confirmation(TEXT, false));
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
