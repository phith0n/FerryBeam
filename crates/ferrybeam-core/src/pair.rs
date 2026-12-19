//! Pairing protocol (`ferrybeam/pair/1`).
//!
//! The joiner dials the host with the addresses from the ticket and sends
//! the one-time secret together with its name and platform. The host checks
//! the secret, asks its user, and on acceptance writes the `MemberAdd`
//! operation and returns the circle snapshot.

use std::{collections::HashMap, sync::Arc, time::Duration};

use iroh::{endpoint::Connection, EndpointAddr, RelayUrl, TransportAddr};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::{
    error::{Error, Result},
    hlc, net,
    node::{lock, Inner, PairingRequestInfo},
    op::{Op, OpBody, MAX_DEVICE_NAME_BYTES},
    proto::{self, PairStatus},
    ticket::{PairingTicket, SECRET_LEN},
    types::{CircleId, DeviceId, Event, Platform},
    wire::{read_frame_timeout, write_frame, ALPN_PAIR, CLOSE_OK, MAX_PAIR_FRAME},
};

/// Tickets that can be outstanding at once; older ones are dropped.
const MAX_ACTIVE_TICKETS: usize = 8;
/// Join requests that can wait for an answer at once.
const MAX_PENDING_REQUESTS: usize = 8;
/// Members accepted in a snapshot.
const MAX_SNAPSHOT_MEMBERS: usize = 256;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

struct TicketEntry {
    secret: [u8; SECRET_LEN],
    expires_at_ms: u64,
    failures: u32,
}

struct PendingRequest {
    device: DeviceId,
    name: String,
    platform: Platform,
    answer: oneshot::Sender<bool>,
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

    /// Checks a presented secret. A match consumes the ticket (single use).
    /// A miss counts against every outstanding ticket; a ticket that
    /// collected too many misses is voided.
    pub fn check_secret(&mut self, presented: &[u8], now_ms: u64) -> SecretCheck {
        // Compare against every ticket so timing does not reveal which one
        // (if any) matched.
        let mut matched = None;
        for (i, t) in self.tickets.iter().enumerate() {
            if ct_eq(&t.secret, presented) {
                matched = Some(i);
            }
        }
        match matched {
            Some(i) => {
                let ticket = self.tickets.remove(i);
                if now_ms >= ticket.expires_at_ms {
                    SecretCheck::Expired
                } else {
                    SecretCheck::Ok
                }
            }
            None => {
                let max = self.max_failures;
                for t in &mut self.tickets {
                    t.failures += 1;
                }
                let before = self.tickets.len();
                self.tickets.retain(|t| t.failures < max);
                if self.tickets.len() != before {
                    warn!("pairing ticket voided after repeated wrong secrets");
                }
                self.tickets.retain(|t| now_ms < t.expires_at_ms);
                SecretCheck::Refused
            }
        }
    }

    fn add_request(
        &mut self,
        id: u64,
        device: DeviceId,
        name: String,
        platform: Platform,
    ) -> Option<oneshot::Receiver<bool>> {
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

    pub fn respond(&mut self, id: u64, accept: bool) -> Result<()> {
        let request = self
            .pending
            .remove(&id)
            .ok_or_else(|| Error::NotFound(format!("pairing request {id}")))?;
        request
            .answer
            .send(accept)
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
    let (mut send, mut recv) = tokio::time::timeout(REQUEST_TIMEOUT, conn.accept_bi())
        .await
        .map_err(|_| Error::Network("no stream opened".into()))?
        .map_err(|e| Error::Network(e.to_string()))?;
    let request: proto::PairRequest =
        read_frame_timeout(&mut recv, MAX_PAIR_FRAME, REQUEST_TIMEOUT).await?;

    let check = lock(&inner.pairing).check_secret(&request.secret, hlc::wall_ms());
    match check {
        SecretCheck::Ok => {}
        SecretCheck::Expired => {
            finish(&mut send, conn, PairStatus::Expired).await;
            return Err(Error::TicketExpired);
        }
        SecretCheck::Refused => {
            info!(peer = %remote.short(), "pairing attempt with an invalid ticket");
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
    inner.emit(Event::PairingRequest {
        request_id,
        device: remote,
        name: name.clone(),
        platform,
    });

    let decision = tokio::select! {
        a = answer => a.ok(),
        _ = tokio::time::sleep(inner.cfg.tuning.pairing_response_timeout) => None,
        _ = conn.closed() => {
            lock(&inner.pairing).drop_request(request_id);
            return Err(Error::Network("joiner disconnected".into()));
        }
        _ = inner.shutdown.cancelled() => None,
    };
    lock(&inner.pairing).drop_request(request_id);
    match decision {
        Some(true) => {}
        Some(false) => {
            finish(&mut send, conn, PairStatus::Rejected).await;
            return Err(Error::PairingRejected);
        }
        None => {
            finish(&mut send, conn, PairStatus::Timeout).await;
            return Err(Error::PairingTimeout);
        }
    }

    // Remember how to reach the new member before it becomes one, so the
    // dial loop started by the membership change has an address to try.
    net::remember_addrs(inner, &remote, conn);
    let circle = inner.store.circle_id()?;
    let add_op = inner.local_op(
        OpBody::MemberAdd {
            circle,
            device: remote,
            name,
            platform,
        },
        None,
    )?;
    let members = inner
        .store
        .active_members()?
        .into_iter()
        .map(|m| proto::MemberEntry {
            device: m.device.as_bytes().to_vec(),
            name: m.name,
            platform: m.platform.as_str().to_string(),
            relay_url: m.relay_url.unwrap_or_default(),
        })
        .collect();
    let reply = proto::PairResponse {
        status: PairStatus::Accepted as i32,
        circle_id: circle.as_bytes().to_vec(),
        members,
        add_op: Some(add_op.to_signed()),
    };
    write_frame(&mut send, &reply).await?;
    let _ = send.finish();
    info!(peer = %remote.short(), "device joined the circle");
    // The joiner closes once it has stored the snapshot.
    let _ = tokio::time::timeout(Duration::from_secs(10), conn.closed()).await;
    conn.close(CLOSE_OK.into(), b"");
    Ok(())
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
    if inner.store.active_members()?.len() > 1 {
        return Err(Error::AlreadyInCircle);
    }
    let net = inner.net().ok_or(Error::Shutdown)?;
    let me = inner
        .store
        .member(&inner.me)?
        .ok_or_else(|| Error::Storage("own member row is missing".into()))?;

    let mut addrs: Vec<TransportAddr> = ticket
        .direct_addrs
        .iter()
        .map(|a| TransportAddr::Ip(*a))
        .collect();
    if net.relay_enabled {
        if let Some(url) = ticket
            .relay_url
            .as_deref()
            .and_then(|u| u.parse::<RelayUrl>().ok())
        {
            addrs.push(TransportAddr::Relay(url));
        }
    }
    if addrs.is_empty() {
        return Err(Error::PairingUnreachable(
            "the ticket has no address usable with the current relay policy".into(),
        ));
    }
    let addr = EndpointAddr::from_parts(ticket.host.to_public()?, addrs);
    let conn = tokio::time::timeout(
        inner.cfg.tuning.dial_timeout,
        net.endpoint.connect(addr, ALPN_PAIR),
    )
    .await
    .map_err(|_| Error::PairingUnreachable("connection attempt timed out".into()))?
    .map_err(|e| Error::PairingUnreachable(e.to_string()))?;

    let result = join_on(inner, &ticket, &conn, me.name, me.platform).await;
    conn.close(CLOSE_OK.into(), b"");
    result
}

async fn join_on(
    inner: &Arc<Inner>,
    ticket: &PairingTicket,
    conn: &Connection,
    name: String,
    platform: Platform,
) -> Result<()> {
    let unreachable = |e: Error| Error::PairingUnreachable(e.to_string());
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| Error::PairingUnreachable(e.to_string()))?;
    let request = proto::PairRequest {
        secret: ticket.secret.to_vec(),
        name,
        platform: platform.as_str().to_string(),
    };
    write_frame(&mut send, &request)
        .await
        .map_err(unreachable)?;
    let _ = send.finish();

    // The host waits for its user; allow a little more than it does.
    let wait = inner.cfg.tuning.pairing_response_timeout + Duration::from_secs(20);
    let reply: proto::PairResponse = match read_frame_timeout(&mut recv, MAX_PAIR_FRAME, wait).await
    {
        Ok(r) => r,
        Err(Error::Network(m)) if m.contains("timed out") => return Err(Error::PairingTimeout),
        Err(e) => return Err(unreachable(e)),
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

    // Stop talking to nobody in particular: the old (single device) circle
    // has no peers, but running downloads belong to it.
    crate::xfer::cancel_all_downloads(inner);
    let outcome = inner
        .store
        .adopt_circle(circle, &members, &add_op, hlc::wall_ms())?;
    let now = hlc::wall_ms();
    for addr in net::direct_remote_addrs(conn) {
        let _ = inner
            .store
            .remember_peer_addr(&ticket.host, &addr.to_string(), now);
    }
    for addr in &ticket.direct_addrs {
        let _ = inner
            .store
            .remember_peer_addr(&ticket.host, &addr.to_string(), now);
    }
    debug!(
        members = members.len(),
        "adopted circle from pairing snapshot"
    );
    inner.emit(Event::CircleChanged);
    inner.emit(Event::TimelineChanged { item: None });
    // Forwards the membership operation and starts the dial loops.
    inner.after_ingest(outcome, Some(ticket.host));
    net::reconcile_peers(inner);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_is_single_use() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], 1000);
        assert_eq!(state.check_secret(&[1; SECRET_LEN], 10), SecretCheck::Ok);
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 11),
            SecretCheck::Refused
        );
    }

    #[test]
    fn expired_ticket_is_reported_and_consumed() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], 1000);
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 1000),
            SecretCheck::Expired
        );
        assert_eq!(state.ticket_count(), 0);
    }

    #[test]
    fn wrong_secrets_void_the_ticket() {
        let mut state = PairingState::new(3);
        state.add_ticket([1; SECRET_LEN], 1000);
        assert_eq!(
            state.check_secret(&[9; SECRET_LEN], 10),
            SecretCheck::Refused
        );
        assert_eq!(
            state.check_secret(&[8; SECRET_LEN], 10),
            SecretCheck::Refused
        );
        assert_eq!(state.ticket_count(), 1);
        assert_eq!(
            state.check_secret(&[7; SECRET_LEN], 10),
            SecretCheck::Refused
        );
        assert_eq!(state.ticket_count(), 0);
        // The right secret no longer works.
        assert_eq!(
            state.check_secret(&[1; SECRET_LEN], 10),
            SecretCheck::Refused
        );
    }

    #[test]
    fn wrong_length_secret_is_refused() {
        let mut state = PairingState::new(5);
        state.add_ticket([1; SECRET_LEN], 1000);
        assert_eq!(state.check_secret(&[1; 4], 10), SecretCheck::Refused);
        assert_eq!(state.check_secret(&[], 10), SecretCheck::Refused);
    }

    #[test]
    fn old_tickets_are_dropped_when_too_many() {
        let mut state = PairingState::new(5);
        for i in 0..(MAX_ACTIVE_TICKETS as u8 + 2) {
            state.add_ticket([i; SECRET_LEN], 1000);
        }
        assert_eq!(state.ticket_count(), MAX_ACTIVE_TICKETS);
        assert_eq!(
            state.check_secret(&[0; SECRET_LEN], 10),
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
        state.respond(7, true).unwrap();
        assert!(rx.try_recv().unwrap());
        assert!(matches!(state.respond(7, true), Err(Error::NotFound(_))));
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
