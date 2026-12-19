//! Pairing protocol (`ferrybeam/pair/5`).
//!
//! One device shows a code (a ticket), the other one uses it (scans or
//! pastes it, [`pair`]). The device that used the code dials the one that
//! showed it and presents the ticket's one time secret, together with its
//! name, its platform and what it can do: join, take the other device in,
//! or both. Which of the two moves into the other's circle is decided by
//! the device that showed the code, from the standing of both ([`plan`]):
//!
//! * it takes the other device in ([`admit`]): after asking its user where
//!   [`needs_confirmation`] says so, it signs the `MemberAdd` operation and
//!   sends it with the circle snapshot (members and removed devices); the
//!   joining device adopts the circle at once and confirms; only then is
//!   the admission stored; or
//! * it answers `Reversed` and joins the other device itself: on a second
//!   stream of the same connection it sends the very request a joining
//!   device sends, with the one time invitation it was just given as the
//!   secret, and the device that used the code runs [`admit`].
//!
//! Either way the same two pieces of code run: the joining side is
//! [`ask`] + [`adopt`], the admitting side is [`admit`].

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
    ticket::{PairingTicket, TicketKind, SECRET_LEN},
    types::{CircleId, DeviceId, Event, Platform},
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
/// In a reversed exchange: how long the device that used the code waits
/// for the other one to open its stream and send its request (this is also
/// how long the invitation lives), and how long the other one waits for
/// the answer to that request. Also the time a device gives the other one
/// to take a request it sends (open a stream, write the frame).
const REVERSE_WAIT: Duration = Duration::from_secs(10);
/// How long a final status may take to be written.
const STATUS_WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// Join requests that can wait for an answer at once.
const MAX_PENDING_REQUESTS: usize = 8;
/// Members accepted in a snapshot.
const MAX_SNAPSHOT_MEMBERS: usize = 256;
/// Removed devices accepted in a snapshot.
const MAX_SNAPSHOT_REMOVALS: usize = 1024;
/// How long a pairing connection may take to send its request.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
/// Bytes the host accepts on the joiner's stream after the request (the
/// confirmation is its end, with no data).
const MAX_CONFIRM_BYTES: usize = 64;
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
    /// Exchanges under way in which this device takes another one in.
    admitting: u32,
    /// An exchange is under way in which this device may move to another
    /// circle.
    moving: bool,
    /// Kinds of the tickets that were voided by wrong secrets and not yet
    /// reported (`take_voided`).
    voided: Vec<TicketKind>,
}

/// This device's part in one pairing exchange, from the moment it is
/// decided to the end. A device that may move to another circle takes part
/// in nothing else meanwhile, and a device that takes others in does not
/// move: two devices that use each other's codes at the same moment would
/// otherwise each move into the circle the other one is leaving.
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

/// How another device came to ask for admission to this device's circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Via {
    /// This device used the other one's code: its user opened "add a
    /// device" and scanned or pasted it.
    OwnScan,
    /// The other device used a code this device showed, of this kind.
    Code(TicketKind),
}

/// Whether the user of this device is asked ([`Event::PairingRequest`])
/// before another device is admitted to its circle. **This is the only
/// place that decides it**; where the answer is no, the core admits the
/// device by itself (the application is never asked to answer for the
/// user).
///
/// `alone`: this device shares its circle with nobody yet.
///
/// The rule (owner's decision of 2026-11-19): only a text code that lets a
/// new device into an existing group is confirmed, on the device that
/// showed it. A QR code is never confirmed: it is on screen for a minute
/// at most and has to be scanned from there. The device that used a code
/// is never asked either: using it was its user's consent.
///
/// A device that *moves* into another circle is not asked in any case (it
/// can only move while it has no other device with it).
pub(crate) fn needs_confirmation(via: Via, alone: bool) -> bool {
    match via {
        Via::OwnScan => false,
        Via::Code(TicketKind::Qr) => false,
        Via::Code(TicketKind::Text) => !alone,
    }
}

/// Where a device stands when a pairing starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    /// No other device in its circle: it can join and it can take in.
    Alone,
    /// Shares its circle with other devices: it can only take in.
    Grouped,
}

fn standing(inner: &Inner) -> Result<Standing> {
    Ok(if inner.store.active_members()?.len() > 1 {
        Standing::Grouped
    } else {
        Standing::Alone
    })
}

/// What the device that showed a code does with a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// Take the other device into this device's circle.
    Admit,
    /// Join the other device's circle (the reversed exchange).
    Join,
    /// Neither; nothing changes on either device.
    Refuse(PairStatus),
}

/// Decides who moves. `mine`: where this device (which showed the code)
/// stands. `grouped`: the other device shares a circle with other devices
/// (it cannot join, and always invites this one). `member`: the other
/// device is a member of this device's circle.
fn plan(mine: Standing, grouped: bool, member: bool) -> Plan {
    match mine {
        Standing::Alone if !grouped => Plan::Admit,
        Standing::Alone => Plan::Join,
        Standing::Grouped if !grouped => Plan::Admit,
        Standing::Grouped if member => Plan::Refuse(PairStatus::SameCircle),
        Standing::Grouped => Plan::Refuse(PairStatus::BothInCircles),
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
    /// device was busy for the moment (another pairing under way, joining
    /// a circle) and nothing changed. Only for that: an answer that says
    /// something about this device's circle ("both have a group", "same
    /// circle") uses the ticket up, or its holder could ask again and
    /// again until the answer changes. Not after the tickets were voided
    /// in between, and not once it has expired.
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
        circle_id: Vec::new(),
        members: Vec::new(),
        add_op: None,
        removals: Vec::new(),
    }
}

/// The error a final status stands for.
fn status_error(status: PairStatus) -> Error {
    match status {
        PairStatus::Rejected => Error::PairingRejected,
        PairStatus::Expired => Error::TicketExpired,
        PairStatus::Timeout => Error::PairingTimeout,
        PairStatus::BothInCircles => Error::BothInCircles,
        PairStatus::SameCircle => Error::AlreadyPaired,
        PairStatus::Busy => Error::PairingBusy,
        PairStatus::Removed => {
            Error::Protocol("a removal answered a request it does not fit".into())
        }
        PairStatus::Refused
        | PairStatus::Unspecified
        | PairStatus::Accepted
        | PairStatus::Reversed => Error::TicketRefused,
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
    let invite: Option<[u8; SECRET_LEN]> = request.invite.as_slice().try_into().ok();
    if (invite.is_none() && !request.invite.is_empty()) || (request.grouped && invite.is_none()) {
        inner.emit(Event::TicketSpent { kind });
        finish(&mut send, conn, PairStatus::Refused).await;
        return Err(Error::Protocol("malformed pairing request".into()));
    }

    // A device that was removed from this circle and does not know it yet
    // (it learns that when it connects to a member, which over Bluetooth
    // alone it may not have done): it is shown the removal, and the code
    // stays usable for the pairing it goes on with at once, on its own now.
    if request.grouped {
        if let Ok(Some(removal)) = inner.store.removal_of(&remote) {
            info!(peer = %remote.short(), "pairing: the device was removed and does not know it yet; showing it the removal");
            lock(&inner.pairing).put_back(spent, hlc::wall_ms());
            let mut told = response(PairStatus::Removed);
            told.removals = vec![removal.to_signed()];
            let _ = write_frame_timeout(&mut send, &told, STATUS_WRITE_TIMEOUT).await;
            let _ = send.finish();
            let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
            conn.close(CLOSE_OK.into(), b"");
            return Ok(());
        }
    }

    // Who moves; then this device's turn for it, under which the question
    // is asked once more (a pairing that just ended may have changed the
    // answer). Only "busy for the moment" leaves the ticket usable; every
    // other outcome uses it up (see `PairingState::put_back`).
    let decide = || -> Result<(Plan, Standing)> {
        let mine = standing(inner)?;
        let member = inner.store.is_active_member(&remote)?;
        Ok((plan(mine, request.grouped, member), mine))
    };
    let busy = (Plan::Refuse(PairStatus::Busy), Standing::Grouped, None);
    let (planned, mine, _turn) = match decide() {
        Ok((Plan::Refuse(status), mine)) => (Plan::Refuse(status), mine, None),
        Ok((planned, _)) => {
            let turn = Turn::take(inner, planned == Plan::Join);
            match (turn, decide()) {
                (Some(turn), Ok((again, mine))) if again == planned => (planned, mine, Some(turn)),
                _ => busy,
            }
        }
        Err(e) => {
            warn!("cannot read the state of the circle for a pairing: {e}");
            busy
        }
    };
    if planned != Plan::Refuse(PairStatus::Busy) {
        // The code is used up, whatever comes of it: the page that shows
        // it gets a new one.
        inner.emit(Event::TicketSpent { kind });
    }
    match planned {
        Plan::Refuse(status) => {
            info!(peer = %remote.short(), ?status, "pairing: not possible");
            // Answered no faster than a wrong secret: these answers cannot
            // be asked for at a high rate either.
            tokio::time::sleep(REFUSE_DELAY).await;
            if status == PairStatus::Busy {
                lock(&inner.pairing).put_back(spent, hlc::wall_ms());
            }
            finish(&mut send, conn, status).await;
            Err(status_error(status))
        }
        Plan::Admit => {
            let alone = mine == Standing::Alone;
            admit_checked(
                inner,
                conn,
                &mut send,
                &mut recv,
                remote,
                &request,
                Via::Code(kind),
                alone,
            )
            .await
        }
        Plan::Join => {
            // `plan` chose this only with an invitation.
            let Some(invite) = invite else {
                finish(&mut send, conn, PairStatus::Refused).await;
                return Err(Error::Protocol("malformed pairing request".into()));
            };
            info!(peer = %remote.short(), "pairing: joining the device that used the code");
            let told = write_frame_timeout(
                &mut send,
                &response(PairStatus::Reversed),
                STATUS_WRITE_TIMEOUT,
            )
            .await;
            let _ = send.finish();
            if let Err(e) = told {
                conn.close(CLOSE_PROTOCOL.into(), b"");
                return Err(Error::PairingInterrupted(e.to_string()));
            }
            join_reversed(inner, conn, remote, invite).await
        }
    }
}

/// The admitting side, once the other device has shown the secret it was
/// to show: asks the user where [`needs_confirmation`] says so, then
/// admits the device.
#[allow(clippy::too_many_arguments)]
async fn admit_checked(
    inner: &Arc<Inner>,
    conn: &Connection,
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    remote: DeviceId,
    request: &proto::PairRequest,
    via: Via,
    alone: bool,
) -> Result<()> {
    let name = clean_name(&request.name, &remote);
    let platform = Platform::parse_lossy(&request.platform);
    if !needs_confirmation(via, alone) {
        info!(peer = %remote.short(), name = %name, ?via, "pairing: admitting without asking");
        // Like an answered request, this is waited for by `Node::shutdown`.
        let _busy = Busy::new(&inner.pairing_busy);
        return admit(inner, conn, send, recv, remote, name, platform).await;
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
        admit(inner, conn, send, recv, remote, name, platform).await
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

/// How long the admitting side waits for the joining device to confirm
/// that it adopted the circle. Without the confirmation nothing changes on
/// the admitting side either.
const CONFIRM_WAIT: Duration = Duration::from_secs(10);

/// The admitting side, after the decision: signs the admission and hands
/// it to the joining device with the circle snapshot. The admission is
/// stored only once the joining device confirmed that it adopted the
/// circle; without that confirmation (it went away, or took longer than
/// `CONFIRM_WAIT`) nothing is stored and the pairing can simply be tried
/// again. `Ok` means the joiner confirmed.
async fn admit(
    inner: &Arc<Inner>,
    conn: &Connection,
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    remote: DeviceId,
    name: String,
    platform: Platform,
) -> Result<()> {
    let add_op = inner
        .store
        .sign_member_add(&inner.secret, remote, &name, platform)?;
    // The joiner trusts what it is told here: it scanned this device's code
    // (or this one scanned its code) a moment ago.
    let mut snapshot = inner.store.snapshot()?;
    if !snapshot.names.iter().any(|(d, ..)| *d == remote) {
        snapshot.names.push((remote, name.clone(), platform, None));
    }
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
        removals: snapshot.removals.iter().map(|op| op.to_signed()).collect(),
    };
    let sent = write_frame_timeout(send, &reply, CONFIRM_WAIT).await;
    let _ = send.finish();
    // The joiner ends its side of the stream once it has adopted the
    // circle; that is its confirmation. It travels as stream data, which
    // QUIC delivers reliably, and the joiner closes the connection only
    // after this side acknowledged it. A close with code 0 also counts: the
    // joiner sends it only after the end of the stream got here.
    let confirmed = sent.is_ok()
        && match tokio::time::timeout(CONFIRM_WAIT, recv.read_to_end(MAX_CONFIRM_BYTES)).await {
            Ok(Ok(_)) => true,
            Ok(Err(_)) => matches!(
                conn.close_reason(),
                Some(ConnectionError::ApplicationClosed(close))
                    if close.error_code.into_inner() == u64::from(CLOSE_OK)
            ),
            Err(_) => false,
        };
    conn.close(CLOSE_OK.into(), b"");
    if !confirmed {
        // Nothing was stored: the other device is not in the list here.
        warn!(peer = %remote.short(), "the device did not confirm that it joined; nothing changed");
        return Err(Error::PairingInterrupted(
            "the other device did not confirm that it joined".into(),
        ));
    }
    // Remember how to reach the new member before it becomes one, so the
    // dial loop started by the membership change has an address to try.
    net::remember_addrs(inner, &remote, conn);
    let outcome = inner.store.commit_member_add(&inner.secret, &add_op)?;
    inner.after_ingest(outcome, None);
    info!(peer = %remote.short(), "pairing: device joined the circle");
    inner.emit(Event::Paired {
        device: remote,
        name,
    });
    Ok(())
}

/// The side that used a code (scanned or pasted it): pairs this device
/// with the one that showed it. Which of the two moves into the other's
/// circle is decided by the other device (see `plan`); this device says
/// what it can do.
pub(crate) async fn pair(inner: &Arc<Inner>, ticket: &str) -> Result<()> {
    // Bluetooth: the host is recognized on a link by the key in the ticket,
    // for both attempts (between them the link to it must stay).
    let decoded = PairingTicket::decode(ticket)?;
    let ble = inner.ble.active() && decoded.host != inner.me;
    let _ble_join =
        ble.then(|| crate::ble_mgr::JoinGuard::new(inner, decoded.host, &decoded.secret));
    match pair_once(inner, ticket, ble).await? {
        Paired::Done => Ok(()),
        // It learned that it had been removed, and is on its own now: the
        // same code again, as the device it is now (once).
        Paired::LearnedRemoval => match pair_once(inner, ticket, ble).await? {
            Paired::Done => Ok(()),
            Paired::LearnedRemoval => Err(Error::Protocol(
                "the other device showed a removal twice".into(),
            )),
        },
    }
}

/// How one attempt of [`pair`] ended well.
enum Paired {
    Done,
    /// The other device showed this one that it had been removed from its
    /// circle; this device took that in and is on its own now.
    LearnedRemoval,
}

/// One attempt of [`pair`]; `ble`: Bluetooth is in use (and `pair` holds
/// the join's `JoinGuard`).
async fn pair_once(inner: &Arc<Inner>, ticket: &str, ble: bool) -> Result<Paired> {
    let ticket = PairingTicket::decode(ticket)?;
    if ticket.is_expired(hlc::wall_ms().saturating_sub(LOCAL_EXPIRY_SLACK_MS)) {
        return Err(Error::TicketExpired);
    }
    if ticket.host == inner.me {
        return Err(Error::InvalidArgument(
            "this ticket was created by this device".into(),
        ));
    }
    // What this device can do. With other devices in its circle it never
    // moves: it can only take the other device in.
    let read = || standing(inner);
    let mine = read()?;
    let _turn = Turn::take(inner, mine != Standing::Grouped).ok_or(Error::PairingBusy)?;
    if read()? != mine {
        // A pairing that just ended changed it.
        return Err(Error::PairingBusy);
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

    // An invitation for the other device to join this one instead: one
    // time, for this connection only, never shown or stored.
    let invite: Option<[u8; SECRET_LEN]> = Some(rand::random());
    // The other device may wait for its user; allow a little more than it
    // does.
    let reply_wait = inner.cfg.tuning.pairing_response_timeout + Duration::from_secs(20);
    let asked = ask(
        inner,
        &conn,
        &ticket.secret,
        invite.as_ref(),
        mine == Standing::Grouped,
        me.name,
        me.platform,
        reply_wait,
    )
    .await;
    match asked {
        // The other device takes this one in.
        Ok(Reply::Accepted(send, recv, reply)) => {
            if mine == Standing::Grouped {
                // Never asked for: this device does not leave its group.
                conn.close(CLOSE_PROTOCOL.into(), b"");
                return Err(Error::Protocol(
                    "the other device answered a request it was not sent".into(),
                ));
            }
            finish_join(inner, ticket.host, &conn, send, recv, *reply)
                .await
                .map(|()| Paired::Done)
        }
        // This device was removed and did not know it: it takes that in
        // the way it does from a refused sync (`sync::handle_reject`).
        Ok(Reply::Removed(removal)) => {
            conn.close(CLOSE_OK.into(), b"");
            let circle = inner.store.circle_id()?;
            let about_me = removal
                .as_member_op(&circle)
                .is_some_and(|m| m.removal && m.device == inner.me);
            if mine != Standing::Grouped || !about_me {
                return Err(Error::Protocol(
                    "the other device showed a removal that does not fit".into(),
                ));
            }
            let outcome = inner
                .store
                .accept_member_ops(std::slice::from_ref(&*removal))?;
            inner.after_ingest(outcome, Some(ticket.host));
            if standing(inner)? == Standing::Grouped {
                return Err(Error::Protocol(
                    "the removal the other device showed did not count".into(),
                ));
            }
            info!(peer = %ticket.host.short(), "pairing: this device had been removed; pairing again on its own");
            Ok(Paired::LearnedRemoval)
        }
        // The other device joins this one.
        Ok(Reply::Reversed(mut send, _recv)) => {
            let _ = send.finish();
            let Some(invite) = invite else {
                conn.close(CLOSE_PROTOCOL.into(), b"");
                return Err(Error::Protocol(
                    "the other device answered a request it was not sent".into(),
                ));
            };
            let result = admit_reversed(inner, &conn, &invite, mine == Standing::Alone).await;
            if result.is_err() {
                conn.close(CLOSE_PROTOCOL.into(), b"");
            }
            result.map(|()| Paired::Done)
        }
        Err(e) => {
            conn.close(CLOSE_PROTOCOL.into(), b"");
            Err(e)
        }
    }
}

/// The side that used a code, after the other device answered `Reversed`:
/// waits for its request on a new stream of the same connection and admits
/// it. The request must present the invitation this device sent it a
/// moment ago, on this connection.
async fn admit_reversed(
    inner: &Arc<Inner>,
    conn: &Connection,
    invite: &[u8; SECRET_LEN],
    alone: bool,
) -> Result<()> {
    let remote = DeviceId::from(conn.remote_id());
    let interrupted = |e: String| Error::PairingInterrupted(e);
    let deadline = tokio::time::Instant::now() + REVERSE_WAIT;
    let (mut send, mut recv) = tokio::time::timeout_at(deadline, conn.accept_bi())
        .await
        .map_err(|_| interrupted("the other device did not go on".into()))?
        .map_err(|e| interrupted(e.to_string()))?;
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    let request: proto::PairRequest = read_frame_timeout(&mut recv, MAX_PAIR_REQUEST_FRAME, left)
        .await
        .map_err(|e| interrupted(e.to_string()))?;
    // The invitation, and nothing but a plain request to join.
    if !ct_eq(&request.secret, invite) || request.grouped || !request.invite.is_empty() {
        warn!(peer = %remote.short(), "pairing: the other device did not present the invitation");
        finish(&mut send, conn, PairStatus::Refused).await;
        return Err(Error::Protocol(
            "the other device did not present the invitation it was given".into(),
        ));
    }
    admit_checked(
        inner,
        conn,
        &mut send,
        &mut recv,
        remote,
        &request,
        Via::OwnScan,
        alone,
    )
    .await
}

/// The side that showed a code, after it answered `Reversed`: joins the
/// device that used the code, with the invitation as the secret, the way
/// any device joins.
async fn join_reversed(
    inner: &Arc<Inner>,
    conn: &Connection,
    host: DeviceId,
    invite: [u8; SECRET_LEN],
) -> Result<()> {
    // The device that used the code answers by itself (it asks nobody):
    // a short wait is enough, and a device that keeps silent does not hold
    // this one's pairing slot and turn.
    let asked = match inner.store.member(&inner.me) {
        Ok(Some(me)) => {
            ask(
                inner,
                conn,
                &invite,
                None,
                false,
                me.name,
                me.platform,
                REVERSE_WAIT,
            )
            .await
        }
        Ok(None) => Err(Error::Storage("own member row is missing".into())),
        Err(e) => Err(e),
    };
    match asked {
        Ok(Reply::Accepted(send, recv, reply)) => {
            finish_join(inner, host, conn, send, recv, *reply).await
        }
        Ok(Reply::Reversed(..) | Reply::Removed(_)) => {
            conn.close(CLOSE_PROTOCOL.into(), b"");
            Err(Error::Protocol(
                "an answer that does not fit a reversed pairing".into(),
            ))
        }
        Err(e) => {
            conn.close(CLOSE_PROTOCOL.into(), b"");
            Err(e)
        }
    }
}

/// The joining side, from the accepting reply on: adopts the circle and
/// confirms it to the host.
async fn finish_join(
    inner: &Arc<Inner>,
    host: DeviceId,
    conn: &Connection,
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
    reply: proto::PairResponse,
) -> Result<()> {
    let result = adopt(inner, host, conn, send, recv, reply).await;
    // Code 0 tells the host that the circle was adopted.
    let code = if result.is_ok() {
        CLOSE_OK
    } else {
        CLOSE_PROTOCOL
    };
    conn.close(code.into(), b"");
    result?;
    let name = match inner.store.member(&host) {
        Ok(Some(member)) => member.name,
        _ => host.short(),
    };
    inner.emit(Event::Paired { device: host, name });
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

/// What the other device answered a request with (every other answer is an
/// error of [`ask`]).
enum Reply {
    /// It takes this device in: `adopt` goes on from there.
    Accepted(
        iroh::endpoint::SendStream,
        iroh::endpoint::RecvStream,
        Box<proto::PairResponse>,
    ),
    /// It joins this device instead (see `PairStatus::Reversed`).
    Reversed(iroh::endpoint::SendStream, iroh::endpoint::RecvStream),
    /// This device was removed from the circle it believes it is in: the
    /// removal that took it out (see `PairStatus::Removed`).
    Removed(Box<Op>),
}

/// Opens a stream and sends a request: `secret` is what entitles this
/// device to ask (the secret of the ticket it used; in a reversed exchange
/// the invitation it was given). `invite` / `grouped`: see
/// `proto::PairRequest`. Returns the [`Reply`].
///
/// The other device gets `REVERSE_WAIT` to take the request (a stream
/// opened, the frame written) and `reply_wait` to answer it.
#[allow(clippy::too_many_arguments)]
async fn ask(
    inner: &Inner,
    conn: &Connection,
    secret: &[u8; SECRET_LEN],
    invite: Option<&[u8; SECRET_LEN]>,
    grouped: bool,
    name: String,
    platform: Platform,
    reply_wait: Duration,
) -> Result<Reply> {
    // The other device was reached; whatever fails from here on is an
    // interruption.
    let interrupted = |e: Error| Error::PairingInterrupted(e.to_string());
    let taken = tokio::time::Instant::now() + REVERSE_WAIT;
    let (mut send, mut recv) = tokio::time::timeout_at(taken, conn.open_bi())
        .await
        .map_err(|_| Error::PairingInterrupted("the other device took no request".into()))?
        .map_err(|e| Error::PairingInterrupted(e.to_string()))?;
    let request = proto::PairRequest {
        secret: secret.to_vec(),
        name,
        platform: platform.as_str().to_string(),
        invite: invite.map(|i| i.to_vec()).unwrap_or_default(),
        grouped,
    };
    let left = taken.saturating_duration_since(tokio::time::Instant::now());
    write_frame_timeout(&mut send, &request, left)
        .await
        .map_err(interrupted)?;
    // The stream stays open: its end is the confirmation (see `adopt`).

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
        PairStatus::Accepted => Ok(Reply::Accepted(send, recv, Box::new(reply))),
        PairStatus::Reversed => Ok(Reply::Reversed(send, recv)),
        PairStatus::Removed => {
            let removal = reply
                .removals
                .first()
                .and_then(|signed| Op::verify(signed).ok())
                .ok_or_else(|| Error::Protocol("a removed status without its removal".into()))?;
            Ok(Reply::Removed(Box::new(removal)))
        }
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

/// The joining side, after the device `host` accepted: checks what it sent
/// and adopts its circle.
async fn adopt(
    inner: &Arc<Inner>,
    host: DeviceId,
    conn: &Connection,
    mut send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
    reply: proto::PairResponse,
) -> Result<()> {
    // Everything below comes from the host we authenticated by its key (the
    // one in the ticket; in a reversed exchange the device that used this
    // device's code), but is still validated.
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
    if !proves_us || add_op.author != host {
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
    if !members.iter().any(|(d, ..)| *d == host) {
        return Err(Error::Protocol("snapshot does not list the host".into()));
    }
    if reply.removals.len() > MAX_SNAPSHOT_REMOVALS {
        return Err(Error::Protocol("snapshot has too many removals".into()));
    }
    let mut removals = Vec::with_capacity(reply.removals.len());
    for signed in &reply.removals {
        let op = Op::verify(signed)?;
        if !matches!(&op.body, OpBody::MemberRemove { circle: c, .. } if *c == circle) {
            return Err(Error::Protocol("snapshot removal is not one".into()));
        }
        removals.push(op);
    }
    let snapshot = Snapshot {
        circle,
        names: members.clone(),
        removals,
    };

    // Running downloads belong to the circle that is being left; what
    // they fetched so far stays on disk.
    crate::xfer::stop_all_downloads(inner);
    let outcome = inner.store.adopt_circle(&snapshot, &add_op)?;
    let now = hlc::wall_ms();
    for addr in net::direct_remote_addrs(conn) {
        let _ = inner
            .store
            .remember_peer_addr(&host, &addr.to_string(), now);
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
    inner.after_ingest(outcome, None);
    net::reconcile_peers(inner);
    // Confirm: end the stream and wait (briefly) until the host
    // acknowledged that (`stopped` resolves once all stream data, the end
    // included, is acknowledged). Only then may the connection be closed;
    // see `admit`. The logs of the circle come by sync, in the background.
    // (Should the confirmation be lost, the host still takes this device
    // in when it connects: it shows the admission the host signed.)
    let _ = recv;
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

    /// The whole rule, every case: only a text code that lets a new device
    /// into an existing group is confirmed.
    #[test]
    fn when_the_user_is_asked() {
        for alone in [true, false] {
            assert!(!needs_confirmation(Via::OwnScan, alone));
            assert!(!needs_confirmation(Via::Code(QR), alone));
        }
        assert!(!needs_confirmation(Via::Code(TEXT), true));
        assert!(needs_confirmation(Via::Code(TEXT), false));
    }

    /// Who moves, for every standing of the two devices.
    #[test]
    fn who_moves() {
        use Standing::*;
        let refuse = |s| Plan::Refuse(s);
        // (shown by, used by: grouped, member) -> plan
        // The device that used the code is on its own.
        assert_eq!(plan(Alone, false, false), Plan::Admit);
        assert_eq!(plan(Grouped, false, false), Plan::Admit);
        // Pairing a member again (it starts over under the same identity).
        assert_eq!(plan(Grouped, false, true), Plan::Admit);
        // It has a group: it never moves.
        assert_eq!(plan(Alone, true, false), Plan::Join);
        assert_eq!(
            plan(Grouped, true, false),
            refuse(PairStatus::BothInCircles)
        );
        assert_eq!(plan(Grouped, true, true), refuse(PairStatus::SameCircle));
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
