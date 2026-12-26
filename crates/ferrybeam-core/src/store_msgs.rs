//! Messages, deliveries, deletions and retractions
//! (`docs/architecture/messaging.md`).
//!
//! A message is stored by its author when it is sent, and by each recipient
//! when it arrives and passes the receiving rules ([`Store::receive_msgs`]).
//! The author keeps one delivery state per recipient (`deliveries`), which
//! only moves forward. A message deleted here is recorded in `gone` and
//! never stored again, however often it arrives. A retraction that arrives
//! before its target waits in `retracts`.

use std::cmp::Reverse;

use super::*;
use crate::{
    msg::{Msg, MsgBody, MsgKind, MAX_RECIPIENTS},
    proto::MsgAckState,
    types::{Conversation, Delivery, DeliveryState, Recipient, Scope, SendTo},
};

/// Saved retractions kept per sender, and for how long.
pub(crate) const MAX_RETRACTS_PER_SENDER: i64 = 4096;
pub(crate) const RETRACT_TTL_MS: u64 = 60 * 24 * 3600 * 1000;

/// Kinds shown in the timeline (texts and files).
const VISIBLE: &str = "(1, 2)";

/// The setting that holds the pinned conversations: `all` and device ids,
/// separated by commas.
const PINNED_KEY: &str = "pinned_conversations";

/// The answer to the sender of a message on a direct connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Stored, or held already, or deleted here before, or of a kind this
    /// version does not know: the sender is done.
    Received,
    /// Not accepted, for good: a removed author (or this
    /// device), not for this device, brought by a third device, or a
    /// different message under the same id.
    Refused,
    /// Not now: the author is not a member here (yet), but was not removed
    /// either (this device may not have heard of it yet). Nothing is stored
    /// and nothing is answered: the author keeps it and sends it again on a
    /// later connection.
    Later,
}

/// What a batch of received messages changed.
#[derive(Debug, Default)]
pub struct MsgOutcome {
    /// The answer for every message of the batch, in order.
    pub verdicts: Vec<(ItemId, Verdict)>,
    /// Texts and file entries that appeared.
    pub stored: Vec<ItemId>,
    /// File entries that appeared (to be downloaded automatically).
    pub files: Vec<ItemId>,
    /// Messages a retraction removed here (their files have to go too).
    pub deleted: Vec<ItemId>,
    /// Messages taken in for the first time (stored, or a retraction that
    /// took effect or was kept for later).
    pub accepted: usize,
    /// Messages refused or put off because of who sent them (steps 3-6 of
    /// the receiving rules).
    pub refused: usize,
}

/// Fixed facts for receiving one batch.
struct Ctx {
    me: DeviceId,
    /// The members (roster).
    active: BTreeSet<DeviceId>,
    /// The devices the roster lists as removed.
    removed: BTreeSet<DeviceId>,
}

/// How far after a retraction's own stamp its target may lie for the
/// retraction to be kept when the target has not arrived yet. A device
/// withdraws only what it has seen, and its clock follows what it sees, so
/// an honest retraction is later than its target; this margin only absorbs
/// rounding. Retractions of "future" messages (made-up, predicted ids) are
/// dropped.
const RETRACT_AHEAD: u64 = 1000 << 16;

fn id_params(id: &ItemId) -> Result<(Vec<u8>, i64)> {
    Ok((id.author.as_bytes().to_vec(), to_i64(id.seq)?))
}

fn is_gone(conn: &Connection, id: &ItemId) -> Result<bool> {
    let (a, s) = id_params(id)?;
    Ok(conn
        .prepare_cached("SELECT 1 FROM gone WHERE author = ?1 AND stamp = ?2")?
        .exists(params![a, s])?)
}

/// The stored message `id`, any kind.
fn held(conn: &Connection, id: &ItemId) -> Result<Option<Msg>> {
    let (a, s) = id_params(id)?;
    let row: Option<(Vec<u8>, Vec<u8>)> = conn
        .prepare_cached("SELECT payload, sig FROM msgs WHERE author = ?1 AND stamp = ?2")?
        .query_row(params![a, s], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    row.map(|(payload, sig)| Msg::from_stored(payload, sig))
        .transpose()
}

/// Stores a message and its recipients.
fn insert_msg(tx: &Transaction<'_>, msg: &Msg, now_ms: u64) -> Result<()> {
    let (text, file, target) = match &msg.body {
        MsgBody::Text { text } => (Some(text.as_str()), None, None),
        MsgBody::File {
            name,
            size,
            mime,
            batch_id,
            rel_path,
            blake3,
        } => (
            None,
            Some((name, *size, mime, batch_id, rel_path, blake3)),
            None,
        ),
        MsgBody::Retract { target } => (None, None, Some(*target)),
        MsgBody::Unknown => (None, None, None),
    };
    tx.prepare_cached(
        "INSERT INTO msgs (author, stamp, kind, to_all, payload, sig, received_ms, text, name, size, \
         mime, batch_id, rel_path, hash, target_author, target_stamp) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?
    .execute(params![
        blob(&msg.author),
        to_i64(msg.stamp)?,
        msg.kind() as i64,
        msg.to_all,
        msg.payload,
        msg.signature,
        to_i64(now_ms)?,
        text,
        file.map(|f| f.0.as_str()),
        // Sizes beyond i64 are refused when the message is decoded.
        file.map(|f| i64::try_from(f.1).unwrap_or(i64::MAX)),
        file.map(|f| f.2.as_str()),
        file.and_then(|f| f.3.clone()),
        file.and_then(|f| f.4.clone()),
        file.map(|f| f.5.to_vec()),
        target.map(|t| t.author.as_bytes().to_vec()),
        target.map(|t| i64::try_from(t.seq).unwrap_or(i64::MAX)),
    ])?;
    let mut stmt = tx.prepare_cached(
        "INSERT OR IGNORE INTO msg_rcpt (author, stamp, device) VALUES (?1, ?2, ?3)",
    )?;
    for device in &msg.recipients {
        stmt.execute(params![blob(&msg.author), to_i64(msg.stamp)?, blob(device)])?;
    }
    Ok(())
}

/// Removes the message `id` here and records it as gone. Its undelivered
/// deliveries (when it is this device's) go with it: nothing of it is sent
/// any more. The row of its file stays until the file is dealt with.
/// Returns whether the message was held.
fn delete_local(tx: &Transaction<'_>, me: DeviceId, id: &ItemId) -> Result<bool> {
    let (a, s) = id_params(id)?;
    let held = tx.execute(
        "DELETE FROM msgs WHERE author = ?1 AND stamp = ?2",
        params![a, s],
    )? > 0;
    tx.execute(
        "DELETE FROM msg_rcpt WHERE author = ?1 AND stamp = ?2",
        params![a, s],
    )?;
    if id.author == me {
        tx.execute("DELETE FROM deliveries WHERE stamp = ?1", [s])?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO gone (author, stamp) VALUES (?1, ?2)",
        params![a, s],
    )?;
    Ok(held)
}

/// Keeps a retraction whose target is not here (yet), within the limits:
/// at most `MAX_RETRACTS_PER_SENDER` per sender (the oldest go first), for
/// `RETRACT_TTL_MS`.
fn save_retract(
    tx: &Transaction<'_>,
    target: &ItemId,
    sender: &DeviceId,
    now_ms: u64,
) -> Result<()> {
    let (a, s) = id_params(target)?;
    tx.execute(
        "INSERT INTO retracts (target_author, target_stamp, sender, received_ms) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (target_author, target_stamp, sender) DO NOTHING",
        params![a, s, blob(sender), to_i64(now_ms)?],
    )?;
    tx.execute(
        "DELETE FROM retracts WHERE sender = ?1 AND (target_author, target_stamp) IN \
         (SELECT target_author, target_stamp FROM retracts WHERE sender = ?1 \
          ORDER BY received_ms DESC, target_author DESC, target_stamp DESC LIMIT -1 OFFSET ?2)",
        params![blob(sender), MAX_RETRACTS_PER_SENDER],
    )?;
    prune_retracts(tx, now_ms)
}

fn prune_retracts(conn: &Connection, now_ms: u64) -> Result<()> {
    conn.execute(
        "DELETE FROM retracts WHERE received_ms < ?1",
        [to_i64(now_ms.saturating_sub(RETRACT_TTL_MS))?],
    )?;
    Ok(())
}

/// A message arrives that a party to it withdrew already (the retraction
/// came first): it is not stored but recorded as gone. Only a retraction of
/// a party that is a member now counts. Retractions kept for it are dealt
/// with either way.
fn withdrawn_early(tx: &Transaction<'_>, msg: &Msg, active: &BTreeSet<DeviceId>) -> Result<bool> {
    let (a, s) = id_params(&msg.id())?;
    let mut senders = Vec::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT sender FROM retracts WHERE target_author = ?1 AND target_stamp = ?2",
        )?;
        let rows = stmt.query_map(params![a, s], |r| device_from_row(r.get(0)?))?;
        for row in rows {
            senders.push(row?);
        }
    }
    if senders.is_empty() {
        return Ok(false);
    }
    tx.execute(
        "DELETE FROM retracts WHERE target_author = ?1 AND target_stamp = ?2",
        params![a, s],
    )?;
    if senders
        .iter()
        .any(|sender| msg.involves(sender) && active.contains(sender))
    {
        tx.execute(
            "INSERT OR IGNORE INTO gone (author, stamp) VALUES (?1, ?2)",
            params![a, s],
        )?;
        return Ok(true);
    }
    Ok(false)
}

/// The receiving rules (`docs/architecture/messaging.md`) for one message
/// whose form and signature were checked (step 1).
fn receive_one(
    tx: &Transaction<'_>,
    ctx: &Ctx,
    msg: &Msg,
    via: Option<DeviceId>,
    now_ms: u64,
    clock: &mut Hlc,
    out: &mut MsgOutcome,
) -> Result<Verdict> {
    // 2. Refused for good: written by this device, not for this device,
    // handed over on a direct connection by a device other than its
    // author, or from a removed device.
    // 3. An author that is merely not known here (yet) is answered with
    // nothing, so it tries again later.
    let refused = msg.author == ctx.me
        || msg.recipients.binary_search(&ctx.me).is_err()
        || via.is_some_and(|peer| peer != msg.author)
        || ctx.removed.contains(&msg.author);
    if refused {
        out.refused += 1;
        return Ok(Verdict::Refused);
    }
    if !ctx.active.contains(&msg.author) {
        out.refused += 1;
        return Ok(Verdict::Later);
    }
    clock.observe(msg.stamp, now_ms);
    let id = msg.id();
    // 4. Deleted here before.
    if is_gone(tx, &id)? {
        return Ok(Verdict::Received);
    }
    // 5. Held already.
    if let Some(stored) = held(tx, &id)? {
        if stored.payload == msg.payload {
            return Ok(Verdict::Received);
        }
        tracing::warn!(
            author = %msg.author.short(),
            stamp = msg.stamp,
            "a member sent two different messages under one id; ignoring the second"
        );
        return Ok(Verdict::Refused);
    }
    // 6. Takes effect. A message of a kind this version does not know is
    // acknowledged and not kept (it could not be shown or deleted).
    if msg.kind() == MsgKind::Unknown {
        return Ok(Verdict::Received);
    }
    if let MsgBody::Retract { target } = &msg.body {
        match held(tx, target)? {
            Some(t) if t.kind() != MsgKind::Retract => {
                // Only a party to the message can withdraw it.
                if t.involves(&msg.author) && delete_local(tx, ctx.me, target)? {
                    out.deleted.push(*target);
                    out.accepted += 1;
                }
            }
            Some(_) => {}
            None if is_gone(tx, target)? => {}
            // A retraction of a message "from the future" (an id nobody
            // could have seen yet): dropped.
            None if target.seq > msg.stamp.saturating_add(RETRACT_AHEAD) => {}
            None => {
                save_retract(tx, target, &msg.author, now_ms)?;
                out.accepted += 1;
            }
        }
        return Ok(Verdict::Received);
    }
    if withdrawn_early(tx, msg, &ctx.active)? {
        return Ok(Verdict::Received);
    }
    insert_msg(tx, msg, now_ms)?;
    out.accepted += 1;
    match msg.kind() {
        MsgKind::Text => out.stored.push(id),
        MsgKind::File => {
            tx.prepare_cached(
                "INSERT OR IGNORE INTO files (author, seq, state) VALUES (?1, ?2, 'remote')",
            )?
            .execute(params![blob(&msg.author), to_i64(msg.stamp)?])?;
            out.stored.push(id);
            out.files.push(id);
        }
        MsgKind::Retract | MsgKind::Unknown => {}
    }
    Ok(Verdict::Received)
}

/// The recipients of a new message: every other member (`All`), or the
/// devices named, each another member ("Sending" in
/// `docs/architecture/messaging.md`).
fn resolve(conn: &Connection, me: DeviceId, to: &SendTo) -> Result<(Vec<DeviceId>, bool)> {
    let mut others = active_set(conn)?;
    others.remove(&me);
    let (list, to_all): (Vec<DeviceId>, bool) = match to {
        SendTo::All => (others.iter().copied().collect(), true),
        SendTo::Devices(devices) => {
            let set: BTreeSet<DeviceId> = devices.iter().copied().filter(|d| *d != me).collect();
            if set.iter().any(|d| !others.contains(d)) {
                return Err(Error::NotMember);
            }
            (set.into_iter().collect(), false)
        }
    };
    if list.is_empty() {
        return Err(Error::NoRecipients);
    }
    if list.len() > MAX_RECIPIENTS {
        return Err(Error::TooLarge(format!(
            "a message goes to at most {MAX_RECIPIENTS} devices"
        )));
    }
    Ok((list, to_all))
}

/// Stores a new message of this device with a `waiting` delivery for each
/// recipient.
fn store_own(
    tx: &Transaction<'_>,
    msg: &Msg,
    source: Option<&LocalSource>,
    now_ms: u64,
) -> Result<()> {
    insert_msg(tx, msg, now_ms)?;
    let mut stmt = tx.prepare_cached(
        "INSERT INTO deliveries (stamp, recipient, state, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?4, ?4)",
    )?;
    for device in &msg.recipients {
        stmt.execute(params![
            to_i64(msg.stamp)?,
            blob(device),
            Stage::Waiting.code(),
            to_i64(now_ms)?
        ])?;
    }
    if let (MsgBody::File { blake3, .. }, Some(src)) = (&msg.body, source) {
        tx.execute(
            "INSERT OR REPLACE INTO files (author, seq, state, local_path, bytes_done, src_size, src_mtime_ns, hash, stored_ms) \
             VALUES (?1, ?2, 'local', ?3, ?4, ?4, ?5, ?6, ?7)",
            params![
                blob(&msg.author),
                to_i64(msg.stamp)?,
                path_to_text(&src.path)?,
                to_i64(src.size)?,
                src.mtime_ns,
                blake3.as_slice(),
                src.path
                    .to_str()
                    .is_some_and(is_internal_text)
                    .then(|| hlc::wall_ms() as i64)
            ],
        )?;
    }
    Ok(())
}

/// The steps a delivery goes through as stored (`deliveries.state`). Finer
/// than [`DeliveryState`]: a file's entry being acknowledged (`Received`)
/// stops it from being sent again, but to the user the file is still on
/// its way until the recipient has all of it (`Done`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Waiting,
    /// In the recipient's server mailbox.
    Mailed,
    /// The recipient acknowledged the message (a file: its entry).
    Received,
    /// Files only: the recipient has the whole file.
    Done,
    Expired,
    Cancelled,
    Refused,
}

impl Stage {
    /// Database code.
    pub(crate) fn code(self) -> i64 {
        match self {
            Stage::Waiting => 1,
            Stage::Mailed => 2,
            Stage::Received => 3,
            Stage::Done => 4,
            Stage::Expired => 5,
            Stage::Cancelled => 6,
            Stage::Refused => 7,
        }
    }

    /// From the database code.
    pub(crate) fn from_code(code: i64) -> Stage {
        match code {
            1 => Stage::Waiting,
            2 => Stage::Mailed,
            3 => Stage::Received,
            4 => Stage::Done,
            5 => Stage::Expired,
            7 => Stage::Refused,
            _ => Stage::Cancelled,
        }
    }

    /// Whether a delivery at this stage may move on to `next` (only
    /// forward: `waiting -> mailed -> received -> done`; `waiting` may
    /// expire; `waiting` and `mailed` may be cancelled or refused).
    fn may_become(self, next: Stage) -> bool {
        use Stage::*;
        matches!(
            (self, next),
            (
                Waiting,
                Mailed | Received | Done | Expired | Cancelled | Refused
            ) | (Mailed, Received | Done | Cancelled | Refused)
                | (Received, Done)
        )
    }

    /// What the user is told: a text is delivered once acknowledged, a
    /// file once the recipient has all of it.
    pub(crate) fn shown(self, file: bool) -> DeliveryState {
        match self {
            Stage::Waiting => DeliveryState::Waiting,
            Stage::Mailed => DeliveryState::Sent,
            Stage::Received if file => DeliveryState::Sent,
            Stage::Received | Stage::Done => DeliveryState::Delivered,
            Stage::Expired => DeliveryState::Expired,
            Stage::Cancelled => DeliveryState::Cancelled,
            Stage::Refused => DeliveryState::Refused,
        }
    }
}

/// Moves the delivery of this device's message `stamp` to `recipient` on to
/// `next` if that is a step forward. Returns whether it changed.
fn advance(
    tx: &Transaction<'_>,
    me: &DeviceId,
    stamp: u64,
    recipient: &DeviceId,
    next: Stage,
    now_ms: u64,
) -> Result<bool> {
    let row: Option<(i64, i64)> = tx
        .prepare_cached(
            "SELECT d.state, COALESCE((SELECT m.kind FROM msgs m WHERE m.author = ?3 AND m.stamp = d.stamp), 0) \
             FROM deliveries d WHERE d.stamp = ?1 AND d.recipient = ?2",
        )?
        .query_row(
            params![to_i64(stamp)?, blob(recipient), blob(me)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((state, kind)) = row else {
        return Ok(false);
    };
    if next == Stage::Done && kind != MsgKind::File as i64 {
        return Ok(false);
    }
    if !Stage::from_code(state).may_become(next) {
        return Ok(false);
    }
    tx.prepare_cached(
        "UPDATE deliveries SET state = ?3, updated_ms = ?4 WHERE stamp = ?1 AND recipient = ?2",
    )?
    .execute(params![
        to_i64(stamp)?,
        blob(recipient),
        next.code(),
        to_i64(now_ms)?
    ])?;
    Ok(true)
}

/// Keeps only the ids of messages shown in the timeline.
fn visible_only(conn: &Connection, ids: Vec<ItemId>) -> Result<Vec<ItemId>> {
    let mut out = Vec::new();
    for id in ids {
        let (a, s) = id_params(&id)?;
        let shown = conn
            .prepare_cached(&format!(
                "SELECT 1 FROM msgs WHERE author = ?1 AND stamp = ?2 AND kind IN {VISIBLE}"
            ))?
            .exists(params![a, s])?;
        if shown && !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

fn cancel_where(tx: &Transaction<'_>, me: DeviceId, condition: &str) -> Result<Vec<ItemId>> {
    let mut stamps = Vec::new();
    {
        let mut stmt = tx.prepare(&format!(
            "SELECT DISTINCT stamp FROM deliveries WHERE state IN (1, 2) AND {condition}"
        ))?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        for row in rows {
            stamps.push(row? as u64);
        }
    }
    if stamps.is_empty() {
        return Ok(Vec::new());
    }
    tx.execute(
        &format!(
            "UPDATE deliveries SET state = {}, updated_ms = ?1 WHERE state IN (1, 2) AND {condition}",
            Stage::Cancelled.code()
        ),
        [to_i64(hlc::wall_ms())?],
    )?;
    visible_only(tx, stamps.into_iter().map(|s| ItemId::new(me, s)).collect())
}

/// Cancels every delivery that did not get through (the group is left).
pub(super) fn cancel_all_undelivered(tx: &Transaction<'_>, me: DeviceId) -> Result<Vec<ItemId>> {
    cancel_where(tx, me, "1 = 1")
}

/// Cancels this device's deliveries to devices that are not members (they
/// were removed), and drops the retractions kept from removed devices (a
/// removed device's word has no effect any more). Returns the messages
/// concerned.
pub(super) fn cancel_to_non_members(tx: &Transaction<'_>, me: DeviceId) -> Result<Vec<ItemId>> {
    tx.execute(
        "DELETE FROM retracts WHERE sender IN \
         (SELECT subject FROM roster WHERE current = 1 AND status = 2)",
        [],
    )?;
    const OUT: &str =
        "recipient NOT IN (SELECT subject FROM roster WHERE current = 1 AND status = 1)";
    let any = tx
        .prepare_cached(&format!(
            "SELECT 1 FROM deliveries WHERE state IN (1, 2) AND {OUT} LIMIT 1"
        ))?
        .exists([])?;
    if !any {
        return Ok(Vec::new());
    }
    cancel_where(tx, me, OUT)
}

// ---------------------------------------------------------------- timeline

const MSG_SELECT: &str = "SELECT m.author, m.stamp, m.kind, m.to_all, m.text, m.name, m.size, m.mime, \
    m.batch_id, m.rel_path, f.state, f.local_path, f.bytes_done, f.error, f.error_code, f.done_path, \
    f.stored_ms, f.exported_ms \
    FROM msgs m LEFT JOIN files f ON f.author = m.author AND f.seq = m.stamp";

fn item_from_row(
    r: &rusqlite::Row<'_>,
    me: &DeviceId,
    names: &Names,
    paths: &PathCodec,
) -> rusqlite::Result<TimelineItem> {
    let author = device_from_row(r.get(0)?)?;
    let stamp = r.get::<_, i64>(1)? as u64;
    let kind = MsgKind::from_code(r.get(2)?);
    let content = if kind == MsgKind::Text {
        ItemContent::Text {
            text: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        }
    } else {
        let size = r.get::<_, Option<i64>>(6)?.unwrap_or(0) as u64;
        let state = r
            .get::<_, Option<String>>(10)?
            .map(|s| FileState::parse(&s))
            .unwrap_or(FileState::Remote);
        let bytes_done = match state {
            FileState::Local | FileState::Done => size,
            _ => r.get::<_, Option<i64>>(12)?.unwrap_or(0) as u64,
        };
        let local: Option<String> = r.get(11)?;
        ItemContent::File(FileItem {
            name: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            size,
            mime: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
            batch_id: r
                .get::<_, Option<Vec<u8>>>(8)?
                .map(|b| data_encoding::HEXLOWER.encode(&b)),
            rel_path: r.get(9)?,
            state,
            bytes_done,
            local_path: local.as_deref().and_then(|t| paths.decode(t)),
            internal: local.as_deref().is_some_and(is_internal_text),
            stored_at_ms: r.get::<_, Option<i64>>(16)?.map(|v| v as u64),
            exported_at_ms: r.get::<_, Option<i64>>(17)?.map(|v| v as u64),
            error: r.get(13)?,
            error_code: r
                .get::<_, Option<String>>(14)?
                .and_then(|c| ErrorCode::parse(&c)),
            path: ConnState::Offline,
            done_path: r
                .get::<_, Option<String>>(15)?
                .and_then(|p| ConnState::parse(&p)),
        })
    };
    Ok(TimelineItem {
        id: ItemId::new(author, stamp),
        timestamp_ms: hlc::physical_ms(stamp),
        hlc: stamp,
        author_name: name_of(names, &author),
        is_mine: author == *me,
        to_all: r.get(3)?,
        recipients: Vec::new(),
        deliveries: Vec::new(),
        content,
    })
}

fn name_of(names: &Names, device: &DeviceId) -> String {
    names
        .get(device)
        .map(|(name, _)| name.clone())
        .unwrap_or_else(|| device.short())
}

fn platform_of(names: &Names, device: &DeviceId) -> Option<Platform> {
    names.get(device).map(|(_, platform)| *platform)
}

/// Adds the recipients (with names) and, for own messages, the deliveries.
fn fill_parties(
    conn: &Connection,
    me: &DeviceId,
    names: &Names,
    item: &mut TimelineItem,
) -> Result<()> {
    let (a, s) = id_params(&item.id)?;
    let mut devices = Vec::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT device FROM msg_rcpt WHERE author = ?1 AND stamp = ?2 ORDER BY device",
        )?;
        let rows = stmt.query_map(params![a, s], |r| device_from_row(r.get(0)?))?;
        for row in rows {
            devices.push(row?);
        }
    }
    item.recipients = devices
        .iter()
        .map(|d| Recipient {
            device: *d,
            // A device never heard of (a recipient list may name anything)
            // has no name.
            name: names.get(d).map(|(n, _)| n.clone()).unwrap_or_default(),
            platform: platform_of(names, d),
            is_self: d == me,
        })
        .collect();
    if item.is_mine {
        let file = matches!(item.content, ItemContent::File(_));
        let mut states: BTreeMap<DeviceId, (DeliveryState, u64)> = BTreeMap::new();
        let mut stmt = conn.prepare_cached(
            "SELECT recipient, state, updated_ms FROM deliveries WHERE stamp = ?1",
        )?;
        let rows = stmt.query_map([s], |r| {
            Ok((
                device_from_row(r.get(0)?)?,
                Stage::from_code(r.get(1)?).shown(file),
                r.get::<_, i64>(2)? as u64,
            ))
        })?;
        for row in rows {
            let (device, state, updated) = row?;
            states.insert(device, (state, updated));
        }
        item.deliveries = devices
            .iter()
            .filter_map(|d| {
                states.get(d).map(|(state, updated_ms)| Delivery {
                    device: *d,
                    state: *state,
                    updated_ms: *updated_ms,
                })
            })
            .collect();
    }
    Ok(())
}

/// The `WHERE` part and its named parameters for a scope.
fn scope_filter(scope: &Scope) -> (&'static str, Option<Vec<u8>>) {
    match scope {
        Scope::Everything => ("", None),
        Scope::All => (" AND m.to_all = 1", None),
        Scope::With(device) => (
            " AND m.to_all = 0 AND (m.author = :device OR EXISTS (SELECT 1 FROM msg_rcpt r \
             WHERE r.author = m.author AND r.stamp = m.stamp AND r.device = :device))",
            Some(device.as_bytes().to_vec()),
        ),
    }
}

fn query_items(
    conn: &Connection,
    me: &DeviceId,
    paths: &PathCodec,
    scope: &Scope,
    before: Option<&ItemId>,
    limit: usize,
) -> Result<Vec<TimelineItem>> {
    let names = member_names(conn)?;
    let (filter, device) = scope_filter(scope);
    let cursor = match before {
        Some(id) => Some(id_params(id)?),
        None => None,
    };
    let sql = format!(
        "{MSG_SELECT} WHERE m.kind IN {VISIBLE}{filter}{} ORDER BY m.stamp DESC, m.author DESC LIMIT :limit",
        if cursor.is_some() {
            " AND (m.stamp, m.author) < (:stamp, :author)"
        } else {
            ""
        }
    );
    let mut stmt = conn.prepare(&sql)?;
    let limit = limit as i64;
    let mut named: Vec<(&str, &dyn rusqlite::ToSql)> = vec![(":limit", &limit)];
    if let Some(d) = &device {
        named.push((":device", d));
    }
    if let Some((a, s)) = &cursor {
        named.push((":stamp", s));
        named.push((":author", a));
    }
    let rows = stmt
        .query_map(named.as_slice(), |r| item_from_row(r, me, &names, paths))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for mut item in rows {
        fill_parties(conn, me, &names, &mut item)?;
        out.push(item);
    }
    Ok(out)
}

impl Store {
    // ------------------------------------------------------------ sending

    /// Writes new messages of this device, one per body, to `to`
    /// ("Sending" in `docs/architecture/messaging.md`): each gets a fresh stamp and a `waiting`
    /// delivery per recipient, all in one transaction. `source` is the local
    /// file of a file entry.
    pub fn send_msgs(
        &self,
        secret: &SecretKey,
        to: &SendTo,
        bodies: Vec<(MsgBody, Option<LocalSource>)>,
    ) -> Result<Vec<Msg>> {
        let bodies = bodies
            .into_iter()
            .map(|(body, source)| Ok((body, source.map(|s| self.encoded_source(&s)).transpose()?)))
            .collect::<Result<Vec<_>>>()?;
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let (recipients, to_all) = resolve(&tx, self.me, to)?;
        let now = hlc::wall_ms();
        let mut clock = load_hlc(&tx)?;
        let mut out = Vec::with_capacity(bodies.len());
        for (body, source) in bodies {
            let stamp = clock.tick(now);
            let msg = Msg::create(secret, stamp, recipients.clone(), to_all, body)?;
            if msg.author != self.me {
                return Err(Error::InvalidState(
                    "secret key does not belong to this store".into(),
                ));
            }
            store_own(&tx, &msg, source.as_ref(), now)?;
            out.push(msg);
        }
        save_hlc(&tx, &clock)?;
        tx.commit()?;
        Ok(out)
    }

    // ------------------------------------------------------------ receiving

    /// Applies the receiving rules to messages whose form and signature were
    /// checked. `via`: the device at the other end of the direct connection
    /// they came on (`None`: the mailbox, where the depositor is not known).
    pub fn receive_msgs(
        &self,
        msgs: &[Msg],
        via: Option<DeviceId>,
        now_ms: u64,
    ) -> Result<MsgOutcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let ctx = Ctx {
            me: self.me,
            active: active_set(&tx)?,
            removed: removed_set(&tx)?,
        };
        let mut clock = load_hlc(&tx)?;
        let mut out = MsgOutcome::default();
        for msg in msgs {
            let verdict = receive_one(&tx, &ctx, msg, via, now_ms, &mut clock, &mut out)?;
            out.verdicts.push((msg.id(), verdict));
        }
        save_hlc(&tx, &clock)?;
        tx.commit()?;
        Ok(out)
    }

    // ------------------------------------------------------------ deleting

    /// "Delete on this device": the message goes, and is never stored here
    /// again. When it is this device's, what was not delivered of it is not
    /// sent any more. Returns the message (`NotFound` unless it is a text or
    /// file entry held here).
    pub fn delete_msg(&self, id: &ItemId) -> Result<Msg> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let msg = visible(&tx, id)?;
        delete_local(&tx, self.me, id)?;
        tx.commit()?;
        Ok(msg)
    }

    /// "Delete from every device": deletes the message here and writes a
    /// retraction for its other parties that are members (none: only the
    /// deletion). Returns the message and the retraction.
    pub fn delete_everywhere(&self, secret: &SecretKey, id: &ItemId) -> Result<(Msg, Option<Msg>)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let msg = visible(&tx, id)?;
        let active = active_set(&tx)?;
        let others: Vec<DeviceId> = msg
            .parties()
            .filter(|d| **d != self.me && active.contains(d))
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        delete_local(&tx, self.me, id)?;
        let mut retract = None;
        if !others.is_empty() {
            let now = hlc::wall_ms();
            let mut clock = load_hlc(&tx)?;
            let stamp = clock.tick(now);
            let r = Msg::create(
                secret,
                stamp,
                others,
                false,
                MsgBody::Retract { target: *id },
            )?;
            store_own(&tx, &r, None, now)?;
            save_hlc(&tx, &clock)?;
            retract = Some(r);
        }
        tx.commit()?;
        Ok((msg, retract))
    }

    /// True when the message was deleted or withdrawn here.
    pub fn is_gone(&self, id: &ItemId) -> Result<bool> {
        let conn = self.lock()?;
        is_gone(&conn, id)
    }

    /// Drops saved retractions older than their lifetime.
    pub fn prune_retracts(&self, now_ms: u64) -> Result<()> {
        let conn = self.lock()?;
        prune_retracts(&conn, now_ms)
    }

    /// Number of retractions kept for messages that did not arrive (yet).
    pub fn saved_retracts(&self) -> Result<u64> {
        let conn = self.lock()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM retracts", [], |r| r.get::<_, i64>(0))? as u64)
    }

    // ------------------------------------------------------------ deliveries

    /// This device's messages that `peer` has not confirmed yet (`waiting`
    /// or `mailed`), oldest first: what goes to it on a direct connection.
    pub fn outgoing_to(&self, peer: &DeviceId) -> Result<Vec<Msg>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT m.payload, m.sig FROM deliveries d JOIN msgs m ON m.author = ?1 AND m.stamp = d.stamp \
             WHERE d.recipient = ?2 AND d.state IN (1, 2) ORDER BY d.stamp",
        )?;
        let rows = stmt.query_map(params![blob(&self.me), blob(peer)], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (payload, sig) = row?;
            out.push(Msg::from_stored(payload, sig)?);
        }
        Ok(out)
    }

    /// True while this device's message `stamp` is still owed to `peer`:
    /// its delivery is `waiting` or `mailed`.
    pub fn owes(&self, peer: &DeviceId, stamp: u64) -> Result<bool> {
        let conn = self.lock()?;
        let owed = conn
            .prepare_cached(
                "SELECT 1 FROM deliveries WHERE stamp = ?1 AND recipient = ?2 AND state IN (1, 2)",
            )?
            .exists(params![to_i64(stamp)?, blob(peer)])?;
        Ok(owed)
    }

    /// This device's messages still `waiting` for some recipient that may
    /// go into its mailbox, by recipient, oldest first.
    pub fn mailable(&self) -> Result<Vec<(DeviceId, Msg)>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT d.recipient, m.payload, m.sig FROM deliveries d JOIN msgs m ON m.author = ?1 AND m.stamp = d.stamp \
             WHERE d.state = 1 AND d.nomail = 0 ORDER BY d.recipient, d.stamp",
        )?;
        let rows = stmt.query_map([blob(&self.me)], |r| {
            Ok((
                device_from_row(r.get(0)?)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (device, payload, sig) = row?;
            out.push((device, Msg::from_stored(payload, sig)?));
        }
        Ok(out)
    }

    /// The messages went into `recipient`'s mailbox. Returns the timeline
    /// items whose state changed.
    pub fn mark_mailed(&self, recipient: &DeviceId, stamps: &[u64]) -> Result<Vec<ItemId>> {
        self.advance_many(recipient, stamps, Stage::Mailed)
    }

    /// The message does not fit into `recipient`'s mailbox: it waits for a
    /// direct connection.
    pub fn set_nomail(&self, recipient: &DeviceId, stamp: u64) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE deliveries SET nomail = 1 WHERE stamp = ?1 AND recipient = ?2",
            params![to_i64(stamp)?, blob(recipient)],
        )?;
        Ok(())
    }

    fn advance_many(
        &self,
        recipient: &DeviceId,
        stamps: &[u64],
        next: Stage,
    ) -> Result<Vec<ItemId>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let now = hlc::wall_ms();
        let mut changed = Vec::new();
        for stamp in stamps {
            if advance(&tx, &self.me, *stamp, recipient, next, now)? {
                changed.push(ItemId::new(self.me, *stamp));
            }
        }
        let changed = visible_only(&tx, changed)?;
        tx.commit()?;
        Ok(changed)
    }

    /// What `peer` answered about messages (on a direct connection). Only
    /// answers about this device's own messages, and only for `peer`'s own
    /// deliveries, count. Returns the timeline items whose state changed.
    pub fn apply_acks(
        &self,
        peer: &DeviceId,
        acks: &[(ItemId, MsgAckState)],
    ) -> Result<Vec<ItemId>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let now = hlc::wall_ms();
        let mut changed = Vec::new();
        for (id, state) in acks {
            if id.author != self.me {
                continue;
            }
            let next = match state {
                MsgAckState::Received => Stage::Received,
                MsgAckState::FileDone => Stage::Done,
                MsgAckState::Refused => Stage::Refused,
                MsgAckState::Unspecified => continue,
            };
            if advance(&tx, &self.me, id.seq, peer, next, now)? {
                changed.push(*id);
            }
        }
        let changed = visible_only(&tx, changed)?;
        tx.commit()?;
        Ok(changed)
    }

    /// This device served the whole file of its message `stamp` to
    /// `recipient`: that file is delivered.
    pub fn mark_file_done(&self, recipient: &DeviceId, stamp: u64) -> Result<Vec<ItemId>> {
        self.advance_many(recipient, &[stamp], Stage::Done)
    }

    /// Gives up the deliveries still `waiting` that were written at least
    /// `ttl` ago (`expired`). Returns the timeline items concerned.
    pub fn expire_deliveries(&self, now_ms: u64, ttl: std::time::Duration) -> Result<Vec<ItemId>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let limit = to_i64(now_ms.saturating_sub(ttl.as_millis() as u64))?;
        let mut stamps = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT stamp FROM deliveries WHERE state = 1 AND created_ms <= ?1",
            )?;
            let rows = stmt.query_map([limit], |r| r.get::<_, i64>(0))?;
            for row in rows {
                stamps.push(row? as u64);
            }
        }
        if !stamps.is_empty() {
            tx.execute(
                "UPDATE deliveries SET state = ?2, updated_ms = ?3 WHERE state = 1 AND created_ms <= ?1",
                params![limit, Stage::Expired.code(), to_i64(now_ms)?],
            )?;
        }
        let changed = visible_only(
            &tx,
            stamps
                .into_iter()
                .map(|s| ItemId::new(self.me, s))
                .collect(),
        )?;
        tx.commit()?;
        Ok(changed)
    }

    /// True while some delivery of these messages is `waiting` (neither
    /// handed to the recipient nor to its mailbox).
    pub fn any_waiting(&self, items: &[ItemId]) -> Result<bool> {
        let conn = self.lock()?;
        for id in items {
            if id.author != self.me {
                continue;
            }
            let waiting = conn
                .prepare_cached("SELECT 1 FROM deliveries WHERE stamp = ?1 AND state = 1")?
                .exists([to_i64(id.seq)?])?;
            if waiting {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The deliveries of this device's message `stamp`.
    pub fn deliveries(&self, stamp: u64) -> Result<Vec<Delivery>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT d.recipient, d.state, d.updated_ms, \
             COALESCE((SELECT m.kind FROM msgs m WHERE m.author = ?2 AND m.stamp = d.stamp), 0) \
             FROM deliveries d WHERE d.stamp = ?1 ORDER BY d.recipient",
        )?;
        let rows = stmt.query_map(params![to_i64(stamp)?, blob(&self.me)], |r| {
            let file = r.get::<_, i64>(3)? == MsgKind::File as i64;
            Ok(Delivery {
                device: device_from_row(r.get(0)?)?,
                state: Stage::from_code(r.get(1)?).shown(file),
                updated_ms: r.get::<_, i64>(2)? as u64,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Whether the file of this device's message `stamp` may still be
    /// fetched by a recipient: some delivery is not finished (`waiting`,
    /// `mailed`, `delivered`) and the message is younger than `ttl`.
    pub fn file_still_wanted(
        &self,
        stamp: u64,
        now_ms: u64,
        ttl: std::time::Duration,
    ) -> Result<bool> {
        let conn = self.lock()?;
        let since = to_i64(now_ms.saturating_sub(ttl.as_millis() as u64))?;
        let wanted = conn
            .prepare_cached(
                "SELECT 1 FROM deliveries WHERE stamp = ?1 AND state IN (1, 2, 3) AND created_ms > ?2",
            )?
            .exists(params![to_i64(stamp)?, since])?;
        Ok(wanted)
    }

    /// Files of `author`'s messages that are complete here and of which the
    /// author has not been told yet (their stamps).
    pub fn file_done_untold(&self, author: &DeviceId) -> Result<Vec<u64>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT f.seq FROM files f WHERE f.author = ?1 AND f.state = 'done' AND f.done_told = 0 \
             AND EXISTS (SELECT 1 FROM msgs m WHERE m.author = f.author AND m.stamp = f.seq) ORDER BY f.seq",
        )?;
        let rows = stmt.query_map([blob(author)], |r| r.get::<_, i64>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row? as u64);
        }
        Ok(out)
    }

    /// The author was told that the file of `id` is complete here.
    pub fn set_done_told(&self, id: &ItemId) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET done_told = 1 WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------ queries

    /// The message `id` held here (any kind).
    pub fn msg(&self, id: &ItemId) -> Result<Option<Msg>> {
        let conn = self.lock()?;
        held(&conn, id)
    }

    /// Every message held here, any kind, by stamp (tests).
    pub fn all_msgs(&self) -> Result<Vec<Msg>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT payload, sig FROM msgs ORDER BY stamp, author")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (payload, sig) = row?;
            out.push(Msg::from_stored(payload, sig)?);
        }
        Ok(out)
    }

    /// Number of messages held (diagnostics and tests).
    pub fn msg_count(&self) -> Result<u64> {
        let conn = self.lock()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM msgs", [], |r| r.get::<_, i64>(0))? as u64)
    }

    /// Reads one page of the timeline in `scope`, newest first. `before` is
    /// exclusive and must be a message held here.
    pub fn timeline(
        &self,
        scope: &Scope,
        before: Option<&ItemId>,
        limit: usize,
    ) -> Result<Vec<TimelineItem>> {
        let conn = self.lock()?;
        if let Some(id) = before {
            if held(&conn, id)?.is_none() {
                return Err(Error::NotFound(format!("timeline item {id}")));
            }
        }
        query_items(&conn, &self.me, &self.paths, scope, before, limit)
    }

    /// Reads one timeline item (`None` when it is not held here, or is not
    /// a text or file entry).
    pub fn item(&self, id: &ItemId) -> Result<Option<TimelineItem>> {
        let conn = self.lock()?;
        let names = member_names(&conn)?;
        let (a, s) = id_params(id)?;
        let sql =
            format!("{MSG_SELECT} WHERE m.author = ?1 AND m.stamp = ?2 AND m.kind IN {VISIBLE}");
        let item = conn
            .query_row(&sql, params![a, s], |r| {
                item_from_row(r, &self.me, &names, &self.paths)
            })
            .optional()?;
        match item {
            Some(mut item) => {
                fill_parties(&conn, &self.me, &names, &mut item)?;
                Ok(Some(item))
            }
            None => Ok(None),
        }
    }

    /// Announced metadata of a file message held here.
    pub fn file_meta(&self, id: &ItemId) -> Result<Option<FileMeta>> {
        let conn = self.lock()?;
        let (a, s) = id_params(id)?;
        conn.query_row(
            "SELECT name, size, rel_path, hash FROM msgs WHERE author = ?1 AND stamp = ?2 AND kind = ?3",
            params![a, s, MsgKind::File as i64],
            |r| {
                Ok(FileMeta {
                    name: r.get(0)?,
                    size: r.get::<_, i64>(1)? as u64,
                    rel_path: r.get(2)?,
                    blake3: r
                        .get::<_, Option<Vec<u8>>>(3)?
                        .and_then(|h| h.try_into().ok()),
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    /// The recipients of the file message `id` held here; `None` when it is
    /// not held (or not a file).
    pub fn file_recipients(&self, id: &ItemId) -> Result<Option<Vec<DeviceId>>> {
        let conn = self.lock()?;
        let (a, s) = id_params(id)?;
        let is_file = conn
            .prepare_cached("SELECT 1 FROM msgs WHERE author = ?1 AND stamp = ?2 AND kind = ?3")?
            .exists(params![a, s, MsgKind::File as i64])?;
        if !is_file {
            return Ok(None);
        }
        let mut stmt = conn.prepare_cached(
            "SELECT device FROM msg_rcpt WHERE author = ?1 AND stamp = ?2 ORDER BY device",
        )?;
        let rows = stmt.query_map(params![a, s], |r| device_from_row(r.get(0)?))?;
        Ok(Some(rows.collect::<rusqlite::Result<Vec<_>>>()?))
    }

    /// Pins or unpins a conversation (see [`crate::Node::set_pinned`]).
    pub fn set_pinned(&self, scope: &Scope, pinned: bool) -> Result<()> {
        let conn = self.lock()?;
        if let (Scope::With(device), true) = (scope, pinned) {
            if *device == self.me || !active_set(&conn)?.contains(device) {
                return Err(Error::NotMember);
            }
        }
        let name = pin_name(scope).ok_or_else(|| {
            Error::InvalidArgument("only a conversation of the list can be pinned".into())
        })?;
        let mut pins = pins(&conn)?;
        let changed = if pinned {
            pins.insert(name)
        } else {
            pins.remove(&name)
        };
        if !changed {
            return Ok(());
        }
        let value = pins.into_iter().collect::<Vec<_>>().join(",");
        let value = Some(value.as_str()).filter(|v| !v.is_empty());
        write_setting(&conn, PINNED_KEY, value)
    }

    /// The conversation list in display order (see
    /// [`crate::Node::conversations`]).
    pub fn conversations(&self) -> Result<Vec<Conversation>> {
        // Read first and let go of: the roster is locked before the
        // database, never after it.
        let joined: BTreeMap<DeviceId, u64> = {
            let roster = self.roster();
            let members = roster.members().into_iter();
            members
                .filter_map(|d| Some((d, roster.joined_ms(&d)?)))
                .collect()
        };
        let conn = self.lock()?;
        let names = member_names(&conn)?;
        let pins = pins(&conn)?;
        let is_pinned = |scope: &Scope| pin_name(scope).is_some_and(|n| pins.contains(&n));
        let mut others = active_set(&conn)?;
        others.remove(&self.me);
        let mut devices: BTreeSet<DeviceId> = others.clone();
        {
            let mut stmt = conn.prepare(&format!(
                "SELECT m.author FROM msgs m WHERE m.to_all = 0 AND m.kind IN {VISIBLE} \
                 UNION SELECT r.device FROM msg_rcpt r JOIN msgs m ON m.author = r.author AND m.stamp = r.stamp \
                 WHERE m.to_all = 0 AND m.kind IN {VISIBLE}"
            ))?;
            let rows = stmt.query_map([], |r| device_from_row(r.get(0)?))?;
            for row in rows {
                devices.insert(row?);
            }
        }
        devices.remove(&self.me);
        // Only devices that are members, or that this device has heard of
        // (`names`): a recipient list can name made-up devices.
        devices.retain(|d| others.contains(d) || names.contains_key(d));
        let mut out = Vec::new();
        let last_of = |scope: &Scope| -> Result<Option<TimelineItem>> {
            Ok(query_items(&conn, &self.me, &self.paths, scope, None, 1)?
                .into_iter()
                .next())
        };
        let all_last = last_of(&Scope::All)?;
        if all_last.is_some() || others.len() >= 2 {
            out.push(Conversation {
                scope: Scope::All,
                name: String::new(),
                platform: None,
                is_member: true,
                pinned: is_pinned(&Scope::All),
                last: all_last,
            });
        }
        for device in devices {
            let scope = Scope::With(device);
            let is_member = others.contains(&device);
            out.push(Conversation {
                last: last_of(&scope)?,
                scope,
                name: name_of(&names, &device),
                platform: platform_of(&names, &device),
                is_member,
                pinned: is_member && is_pinned(&scope),
            });
        }
        out.sort_by_cached_key(|c| {
            let group = match (c.is_member, &c.last, c.scope) {
                (true, Some(_), _) => 0,
                (true, None, Scope::With(_)) => 1,
                (true, None, _) => 2,
                (false, ..) => 3,
            };
            let last = c.last.as_ref().map(|i| (i.hlc, i.id.author));
            let joined = match &c.scope {
                Scope::With(device) => joined.get(device),
                _ => None,
            };
            // Reversed: newest first, and `None` last.
            (
                !c.pinned,
                group,
                Reverse(last),
                Reverse(joined),
                c.name.to_lowercase(),
            )
        });
        Ok(out)
    }
}

/// How a conversation is written in [`PINNED_KEY`]; `None` for what is not
/// a conversation of the list.
fn pin_name(scope: &Scope) -> Option<String> {
    match scope {
        Scope::Everything => None,
        Scope::All => Some("all".into()),
        Scope::With(device) => Some(device.to_string()),
    }
}

fn pins(conn: &Connection) -> Result<BTreeSet<String>> {
    let value = read_setting(conn, PINNED_KEY)?.unwrap_or_default();
    let names = value.split(',').filter(|n| !n.is_empty());
    Ok(names.map(str::to_owned).collect())
}

/// The text or file message `id`, held here (`NotFound` otherwise).
fn visible(conn: &Connection, id: &ItemId) -> Result<Msg> {
    match held(conn, id)? {
        Some(msg) if matches!(msg.kind(), MsgKind::Text | MsgKind::File) => Ok(msg),
        _ => Err(Error::NotFound(format!("timeline item {id}"))),
    }
}
