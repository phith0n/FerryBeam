//! SQLite storage: the operation log and everything derived from it.
//!
//! All state lives in one database file. The log (`ops`) is the source of
//! truth; `items`, `tombstones`, `members` and `vv` are derived from it and
//! are updated in the same transaction as the insert that causes the change.
//!
//! Each device's log is a hash chain and is only ever extended at its end:
//! an operation is committed when it links to the last committed operation
//! of its author. Operations that arrive early wait in `pending`. The
//! effects of committed operations do not depend on the order in which the
//! logs of different devices grow:
//!
//! * `Text` / `File` add a timeline item keyed by `(author, seq)`.
//! * `Delete` adds a tombstone; it hides its target whether the target
//!   arrives before or after it.
//! * `DeviceInfo`: the author's latest one (by its own log order) wins.
//! * Membership is a pure function of the set of membership operations
//!   (see [`crate::membership`]).
//!
//! Therefore operations may arrive duplicated, out of order, from a direct
//! sync or from the mailbox, and every device that holds the same
//! operations shows the same state. Nothing is ever deleted because of a
//! removal: a cut-off only decides what is accepted and what counts.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use iroh::SecretKey;
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use crate::{
    error::{Error, ErrorCode, Result},
    hlc::{self, Hlc},
    membership::{self, MKind, MOp, Status, Tag, View, ZERO},
    op::{Op, OpBody, OpKind},
    proto,
    types::{
        CircleId, ConnState, DeviceId, FileItem, FileState, ItemContent, ItemId, Platform,
        TimelineItem,
    },
};

const SCHEMA_VERSION: i64 = 2;

const SCHEMA: &str = r#"
CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
-- Verified, gap-free logs: every row links to the previous one by hash.
CREATE TABLE ops (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    hash BLOB NOT NULL,
    payload BLOB NOT NULL,
    sig BLOB NOT NULL,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
CREATE INDEX ops_kind ON ops (kind, author, seq);
CREATE TABLE chains (author BLOB PRIMARY KEY, contig INTEGER NOT NULL, tip BLOB NOT NULL) WITHOUT ROWID;
-- Signed operations that cannot be linked to their author's log yet.
CREATE TABLE pending (
    author BLOB NOT NULL,
    hash BLOB NOT NULL,
    seq INTEGER NOT NULL,
    prev BLOB NOT NULL,
    payload BLOB NOT NULL,
    sig BLOB NOT NULL,
    PRIMARY KEY (author, hash)
) WITHOUT ROWID;
CREATE INDEX pending_seq ON pending (author, seq);
-- Membership operations of the current circle (input of the evaluation).
-- detached = 1: a removal signed beyond its author's cut-off.
CREATE TABLE mops (
    hash BLOB PRIMARY KEY,
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    payload BLOB NOT NULL,
    sig BLOB NOT NULL,
    detached INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE acks (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    target BLOB NOT NULL,
    target_seq INTEGER NOT NULL,
    PRIMARY KEY (author, seq, target)
) WITHOUT ROWID;
CREATE TABLE devinfo (
    device BLOB PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    relay_url TEXT NOT NULL,
    seq INTEGER NOT NULL
) WITHOUT ROWID;
-- Result of the evaluation.
CREATE TABLE members (
    device BLOB PRIMARY KEY,
    active INTEGER NOT NULL,
    cutoff_seq INTEGER,
    cutoff_hash BLOB
) WITHOUT ROWID;
CREATE TABLE items (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    text TEXT,
    name TEXT,
    size INTEGER,
    mime TEXT,
    batch_id BLOB,
    rel_path TEXT,
    hash BLOB,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
CREATE INDEX items_ts ON items (ts, author, seq);
CREATE TABLE tombstones (
    target_author BLOB NOT NULL,
    target_seq INTEGER NOT NULL,
    by_author BLOB NOT NULL,
    by_seq INTEGER NOT NULL,
    PRIMARY KEY (target_author, target_seq, by_author, by_seq)
) WITHOUT ROWID;
CREATE TABLE files (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    state TEXT NOT NULL,
    local_path TEXT,
    part_path TEXT,
    bytes_done INTEGER NOT NULL DEFAULT 0,
    src_size INTEGER,
    src_mtime_ns INTEGER,
    hash BLOB,
    relay_choice INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    error_code TEXT,
    done_path TEXT,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
CREATE TABLE peer_addrs (
    device BLOB NOT NULL,
    addr TEXT NOT NULL,
    seen_ms INTEGER NOT NULL,
    PRIMARY KEY (device, addr)
) WITHOUT ROWID;
"#;

/// Tables added after schema version 1. Created with `IF NOT EXISTS` on
/// every open instead of bumping `user_version`, so older builds of the
/// library can still open the same database (they simply ignore the table).
const SCHEMA_EXTRA: &str = r#"
CREATE TABLE IF NOT EXISTS outbox (
    recipient BLOB NOT NULL,
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    added_ms INTEGER NOT NULL,
    PRIMARY KEY (recipient, author, seq)
) WITHOUT ROWID;
-- Size of the waiting area per author (and in total, under the empty
-- author), kept up to date by triggers so a limit check costs one lookup.
-- `touched`: when an operation of the author was last put there.
CREATE TABLE IF NOT EXISTS pending_stats (
    author BLOB PRIMARY KEY,
    n INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    touched INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS pending_stats_touched ON pending_stats (touched);
CREATE TRIGGER IF NOT EXISTS pending_stats_ins AFTER INSERT ON pending BEGIN
    INSERT INTO pending_stats (author, n, bytes) VALUES (NEW.author, 1, length(NEW.payload))
        ON CONFLICT (author) DO UPDATE SET n = n + 1, bytes = bytes + excluded.bytes;
    INSERT INTO pending_stats (author, n, bytes) VALUES (x'', 1, length(NEW.payload))
        ON CONFLICT (author) DO UPDATE SET n = n + 1, bytes = bytes + excluded.bytes;
END;
CREATE TRIGGER IF NOT EXISTS pending_stats_del AFTER DELETE ON pending BEGIN
    UPDATE pending_stats SET n = n - 1, bytes = bytes - length(OLD.payload)
        WHERE author = OLD.author OR author = x'';
END;
"#;

/// Recomputes `pending_stats` from `pending` (at open: a database written by
/// an older build has no statistics, or stale ones).
const PENDING_STATS_REBUILD: &str = r#"
DELETE FROM pending_stats;
INSERT INTO pending_stats (author, n, bytes)
    SELECT author, COUNT(*), COALESCE(SUM(length(payload)), 0) FROM pending GROUP BY author;
INSERT INTO pending_stats (author, n, bytes)
    SELECT x'', COUNT(*), COALESCE(SUM(length(payload)), 0) FROM pending;
"#;

/// One operation waiting to be mailed to a member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxEntry {
    /// Member the operation is for.
    pub recipient: DeviceId,
    /// Author of the operation.
    pub author: DeviceId,
    /// Sequence number of the operation.
    pub seq: u64,
    /// When it was queued (Unix milliseconds).
    pub added_ms: u64,
}

/// Most direct addresses remembered per peer.
const MAX_PEER_ADDRS: usize = 8;

/// Membership row of a device known to the circle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    /// Device id.
    pub device: DeviceId,
    /// False once removed.
    pub active: bool,
    /// For removed devices: the last position of their log that counts and
    /// the hash the log must have there.
    pub cutoff: Option<(u64, Tag)>,
    /// Display name.
    pub name: String,
    /// Platform.
    pub platform: Platform,
    /// Announced relay url.
    pub relay_url: Option<String>,
}

/// What a joining device receives from its host: enough to compute the
/// member list itself.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Circle id.
    pub circle: CircleId,
    /// Founder of the circle.
    pub founder: DeviceId,
    /// Every membership operation the host knows.
    pub membership: Vec<Op>,
    /// Acknowledgements: `(author, author seq, target, target seq)`.
    pub acks: Vec<(DeviceId, u64, DeviceId, u64)>,
    /// Names for display: `(device, name, platform, relay url)`.
    pub names: Vec<(DeviceId, String, Platform, Option<String>)>,
}

/// The user's answer to "send this file over the relay?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayChoice {
    /// Not asked or not answered yet.
    Unset = 0,
    /// Continue over the relay.
    Allow = 1,
    /// Wait for a direct path.
    Wait = 2,
}

/// Local state of a file item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    /// Item id.
    pub id: ItemId,
    /// State.
    pub state: FileState,
    /// Source path (sender) or saved path (receiver, when done).
    pub local_path: Option<PathBuf>,
    /// Partial download path.
    pub part_path: Option<PathBuf>,
    /// Bytes received so far.
    pub bytes_done: u64,
    /// Size of the local file when it was registered / completed.
    pub src_size: Option<u64>,
    /// Modification time of the local file when registered / completed.
    pub src_mtime_ns: Option<i64>,
    /// BLAKE3 of the whole file, once known.
    pub hash: Option<[u8; 32]>,
    /// Relay confirmation answer.
    pub relay_choice: RelayChoice,
    /// Failure reason.
    pub error: Option<String>,
}

/// Announced metadata of a file item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    /// Announced name (untrusted for non local items).
    pub name: String,
    /// Announced size.
    pub size: u64,
    /// Announced relative path.
    pub rel_path: Option<String>,
    /// True when a tombstone hides the item.
    pub deleted: bool,
    /// BLAKE3 hash of the content, signed by the author of the entry.
    pub blake3: Option<[u8; 32]>,
}

/// Source file facts recorded when a file is sent.
#[derive(Clone, Debug)]
pub struct LocalSource {
    /// Absolute path of the source file.
    pub path: PathBuf,
    /// Size at send time.
    pub size: u64,
    /// Modification time at send time (nanoseconds since the Unix epoch).
    pub mtime_ns: i64,
}

/// What a batch of operations changed.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Operations that were new and are now stored (in application order).
    pub applied: Vec<Op>,
    /// Timeline items that appeared.
    pub new_items: Vec<ItemId>,
    /// File items by other devices that appeared.
    pub new_files: Vec<ItemId>,
    /// Timeline items hidden by a tombstone.
    pub deleted: Vec<ItemId>,
    /// The member table changed (membership or device info).
    pub members_changed: bool,
    /// Devices that became active members.
    pub added_members: Vec<DeviceId>,
    /// Devices that stopped being active members.
    pub removed_members: Vec<DeviceId>,
    /// This device was removed from the circle by a valid operation.
    pub removed_self: bool,
    /// Operations whose author is not (yet) known; may be retried later.
    pub deferred: Vec<Op>,
    /// Operations refused for good (removed author above its cut-off, bad range).
    pub refused: usize,
    /// Payload bytes newly put into the waiting area (operations that
    /// cannot be linked to their author's log yet).
    pub stashed_bytes: u64,
}

impl Outcome {
    /// True when nothing was stored.
    pub fn is_noop(&self) -> bool {
        self.applied.is_empty()
    }
}

fn blob(id: &DeviceId) -> &[u8] {
    id.as_bytes().as_slice()
}

fn to_i64(v: u64) -> Result<i64> {
    i64::try_from(v).map_err(|_| Error::Protocol("number out of range".into()))
}

fn path_to_text(p: &Path) -> Result<String> {
    p.to_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::InvalidArgument("path is not valid Unicode".into()))
}

fn device_from_row(bytes: Vec<u8>) -> rusqlite::Result<DeviceId> {
    DeviceId::from_slice(&bytes).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Blob,
            "device id must be 32 bytes".into(),
        )
    })
}

/// Exclusive access to the open database connection.
struct ConnGuard<'a>(MutexGuard<'a, Option<Connection>>);

impl std::ops::Deref for ConnGuard<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        match self.0.as_ref() {
            Some(conn) => conn,
            // `Store::lock` only hands out guards over an open connection.
            None => unreachable!("guard over a closed database"),
        }
    }
}

impl std::ops::DerefMut for ConnGuard<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        match self.0.as_mut() {
            Some(conn) => conn,
            None => unreachable!("guard over a closed database"),
        }
    }
}

/// The database of one node.
pub struct Store {
    conn: Mutex<Option<Connection>>,
    me: DeviceId,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("me", &self.me).finish()
    }
}

impl Store {
    /// Opens (creating if needed) the database at `path` for device `me`.
    pub fn open(path: &Path, me: DeviceId) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn, me)
    }

    /// In-memory database, for tests.
    pub fn open_in_memory(me: DeviceId) -> Result<Self> {
        Self::init(Connection::open_in_memory()?, me)
    }

    fn init(mut conn: Connection, me: DeviceId) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 0 {
            let tx = conn.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        } else if version != SCHEMA_VERSION {
            // Not released yet: no migration from earlier layouts.
            return Err(Error::Storage(format!(
                "the database has an incompatible layout (version {version}, expected {SCHEMA_VERSION}); \
                 delete the data directory to start over"
            )));
        }
        conn.execute_batch(SCHEMA_EXTRA)?;
        {
            let tx = conn.transaction()?;
            tx.execute_batch(PENDING_STATS_REBUILD)?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Mutex::new(Some(conn)),
            me,
        })
    }

    fn lock(&self) -> Result<ConnGuard<'_>> {
        // A panic while holding the lock cannot leave SQLite in a torn state
        // (transactions roll back), so a poisoned lock is still usable.
        let guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            return Err(Error::Shutdown);
        }
        Ok(ConnGuard(guard))
    }

    /// Closes the database: the connection is dropped, which releases the
    /// database file and its `-wal` / `-shm` companions. Every later call
    /// fails with [`Error::Shutdown`].
    pub fn close(&self) {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(conn) = conn {
            if let Err((_conn, e)) = conn.close() {
                tracing::warn!("database did not close cleanly: {e}");
            }
        }
    }

    /// The local device id.
    pub fn me(&self) -> DeviceId {
        self.me
    }

    // ------------------------------------------------------------ circle

    /// Creates the solo circle on first start. Returns true when created.
    pub fn ensure_circle(&self, name: &str, platform: Platform) -> Result<bool> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        if meta_get(&tx, "circle_id")?.is_some() {
            return Ok(false);
        }
        let circle = CircleId::random();
        meta_set(&tx, "circle_id", circle.as_bytes())?;
        meta_set(&tx, "founder", self.me.as_bytes())?;
        tx.execute(
            "INSERT OR REPLACE INTO devinfo (device, name, platform, relay_url, seq) VALUES (?1, ?2, ?3, '', 0)",
            params![blob(&self.me), name, platform.as_str()],
        )?;
        evaluate_members(&tx, self.me)?;
        tx.commit()?;
        Ok(true)
    }

    /// Current circle id.
    pub fn circle_id(&self) -> Result<CircleId> {
        let conn = self.lock()?;
        circle_id(&conn)
    }

    /// Founder of the current circle.
    pub fn founder(&self) -> Result<DeviceId> {
        let conn = self.lock()?;
        founder(&conn)
    }

    /// All known devices of the circle, active and removed.
    pub fn all_members(&self) -> Result<Vec<MemberRow>> {
        let conn = self.lock()?;
        load_members(&conn)
    }

    /// Active members only.
    pub fn active_members(&self) -> Result<Vec<MemberRow>> {
        Ok(self
            .all_members()?
            .into_iter()
            .filter(|m| m.active)
            .collect())
    }

    /// One member row.
    pub fn member(&self, device: &DeviceId) -> Result<Option<MemberRow>> {
        let conn = self.lock()?;
        load_member(&conn, device)
    }

    /// True when `device` is an active member in the local view.
    pub fn is_active_member(&self, device: &DeviceId) -> Result<bool> {
        Ok(self.member(device)?.is_some_and(|m| m.active))
    }

    /// The `MemberAdd` operation that admitted this device (its current
    /// admission tag). `None` for the founder.
    pub fn membership_proof(&self) -> Result<Option<proto::SignedOp>> {
        let conn = self.lock()?;
        let Some(tag) = meta_get(&conn, "my_auth")? else {
            return Ok(None);
        };
        let row: Option<(Vec<u8>, Vec<u8>)> = conn
            .query_row(
                "SELECT payload, sig FROM mops WHERE hash = ?1",
                [tag.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(payload, signature)| proto::SignedOp { payload, signature }))
    }

    /// Finds this device's own `MemberRemove` for `circle` (written when it
    /// left that circle), to explain a rejection to a former peer.
    pub fn own_leave_op(&self, circle: &CircleId) -> Result<Option<Op>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT payload, sig FROM ops WHERE author = ?1 AND kind = ?2 ORDER BY seq DESC LIMIT 64",
        )?;
        let rows = stmt.query_map(params![blob(&self.me), OpKind::MemberRemove as i64], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        for row in rows {
            let (payload, sig) = row?;
            let op = Op::from_stored(payload, sig)?;
            if let OpBody::MemberRemove {
                circle: c, device, ..
            } = &op.body
            {
                if c == circle && *device == self.me {
                    return Ok(Some(op));
                }
            }
        }
        Ok(None)
    }

    /// The valid removals of `device` in the current circle (the evidence
    /// handed to a device that is refused).
    pub fn removal_ops_for(&self, device: &DeviceId) -> Result<Vec<Op>> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        let (ops, view) = membership_state(&conn, &circle)?;
        Ok(ops
            .into_iter()
            .filter(|op| view.valid.contains(&op.hash))
            .filter(|op| matches!(&op.body, OpBody::MemberRemove { device: d, .. } if d == device))
            .take(8)
            .collect())
    }

    /// Removals this device signed in the current circle. Sent along when
    /// connecting, so that a peer which considers this device removed can
    /// see a mutual removal.
    pub fn own_removals(&self) -> Result<Vec<Op>> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        let mut ops: Vec<Op> = load_mops(&conn)?
            .into_iter()
            .filter(|op| op.author == self.me)
            .filter(|op| {
                matches!(&op.body, OpBody::MemberRemove { circle: c, device, .. }
                    if *c == circle && *device != self.me)
            })
            .collect();
        ops.sort_by_key(|op| std::cmp::Reverse(op.seq));
        ops.truncate(32);
        Ok(ops)
    }

    /// Everything a joining device needs to compute the member list itself.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT author, seq, target, target_seq FROM acks")?;
        let acks = stmt
            .query_map([], |r| {
                Ok((
                    device_from_row(r.get(0)?)?,
                    r.get::<_, i64>(1)? as u64,
                    device_from_row(r.get(2)?)?,
                    r.get::<_, i64>(3)? as u64,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Snapshot {
            circle: circle_id(&conn)?,
            founder: founder(&conn)?,
            membership: load_mops(&conn)?,
            acks,
            names: load_members(&conn)?
                .into_iter()
                .map(|m| (m.device, m.name, m.platform, m.relay_url))
                .collect(),
        })
    }

    /// Replaces the current circle by the one described in a pairing
    /// snapshot. Nothing this device holds is deleted; its own log continues
    /// and syncs into the new circle.
    ///
    /// Fails if the snapshot does not make this device a member.
    pub fn adopt_circle(&self, snapshot: &Snapshot, now_ms: u64) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = active_set(&tx)?;
        meta_set(&tx, "circle_id", snapshot.circle.as_bytes())?;
        meta_set(&tx, "founder", snapshot.founder.as_bytes())?;
        tx.execute("DELETE FROM mops", [])?;
        tx.execute("DELETE FROM acks", [])?;
        tx.execute("DELETE FROM members", [])?;
        tx.execute("DELETE FROM peer_addrs", [])?;
        for (device, name, platform, relay_url) in &snapshot.names {
            if *device == self.me {
                continue;
            }
            tx.execute(
                "INSERT INTO devinfo (device, name, platform, relay_url, seq) VALUES (?1, ?2, ?3, ?4, 0) \
                 ON CONFLICT (device) DO UPDATE SET name = excluded.name, platform = excluded.platform, \
                 relay_url = excluded.relay_url WHERE devinfo.seq = 0",
                params![
                    blob(device),
                    name,
                    platform.as_str(),
                    relay_url.clone().unwrap_or_default()
                ],
            )?;
        }
        // The host vouches that these are on their authors' logs.
        for op in &snapshot.membership {
            if op.membership(&snapshot.circle).is_some() {
                insert_mop(&tx, op, false)?;
            }
        }
        for (author, seq, target, target_seq) in &snapshot.acks {
            tx.execute(
                "INSERT OR IGNORE INTO acks (author, seq, target, target_seq) VALUES (?1, ?2, ?3, ?4)",
                params![blob(author), to_i64(*seq)?, blob(target), to_i64(*target_seq)?],
            )?;
        }
        // Whatever this device already holds for that circle (it may have
        // been a member before) counts as well.
        reindex_committed(&tx, &snapshot.circle)?;
        evaluate_members(&tx, self.me)?;
        if !load_member(&tx, &self.me)?.is_some_and(|m| m.active) {
            return Err(Error::Protocol(
                "the snapshot does not admit this device".into(),
            ));
        }
        let mut outcome = Outcome::default();
        settle(&tx, self.me, now_ms, &mut outcome)?;
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        outcome.members_changed = true;
        outcome.removed_self = false;
        tx.commit()?;
        Ok(outcome)
    }

    /// Leaves the current circle: a fresh solo circle is created. Nothing
    /// this device holds is deleted.
    pub fn reset_to_solo(&self) -> Result<CircleId> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let circle = CircleId::random();
        meta_set(&tx, "circle_id", circle.as_bytes())?;
        meta_set(&tx, "founder", self.me.as_bytes())?;
        tx.execute("DELETE FROM mops", [])?;
        tx.execute("DELETE FROM acks", [])?;
        tx.execute("DELETE FROM members", [])?;
        tx.execute("DELETE FROM peer_addrs", [])?;
        evaluate_members(&tx, self.me)?;
        tx.commit()?;
        Ok(circle)
    }

    // ------------------------------------------------------------ log

    /// Appends a new local operation: assigns the next sequence number and a
    /// fresh timestamp, links it to the previous one, signs, stores and
    /// applies it.
    pub fn append_local(
        &self,
        secret: &SecretKey,
        body: OpBody,
        source: Option<&LocalSource>,
    ) -> Result<(Op, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body, source)?;
        tx.commit()?;
        Ok((op, outcome))
    }

    /// Appends several local operations atomically (one folder, one batch).
    pub fn append_local_many(
        &self,
        secret: &SecretKey,
        bodies: Vec<(OpBody, Option<LocalSource>)>,
    ) -> Result<(Vec<Op>, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let mut ops = Vec::with_capacity(bodies.len());
        let mut total = Outcome::default();
        for (body, source) in bodies {
            let (op, outcome) = append_in_tx(&tx, self.me, secret, body, source.as_ref())?;
            ops.push(op);
            total.applied.extend(outcome.applied);
            total.new_items.extend(outcome.new_items);
            total.deleted.extend(outcome.deleted);
            total.members_changed |= outcome.members_changed;
        }
        tx.commit()?;
        Ok((ops, total))
    }

    /// Admits `device` to the circle (this device must be a member).
    pub fn append_member_add(
        &self,
        secret: &SecretKey,
        device: DeviceId,
        name: &str,
        platform: Platform,
    ) -> Result<(Op, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let body = OpBody::MemberAdd {
            circle: circle_id(&tx)?,
            device,
            name: name.to_string(),
            platform,
            auth: my_auth(&tx)?,
        };
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body, None)?;
        tx.commit()?;
        Ok((op, outcome))
    }

    /// Removes `device` from the circle; `device == me` is leaving.
    ///
    /// The cut-off is the part of the device's log this device has verified
    /// without gaps. Whatever the device signs beyond it will never count.
    pub fn append_member_remove(
        &self,
        secret: &SecretKey,
        device: DeviceId,
    ) -> Result<(Op, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let circle = circle_id(&tx)?;
        let (ops, view) = membership_state(&tx, &circle)?;
        let mops: Vec<MOp> = ops.iter().filter_map(|o| o.membership(&circle)).collect();
        let founder = founder(&tx)?;
        let genesis = membership::genesis_tag(&circle, &founder);
        let tags = view.all_tags(&device, &founder, &genesis, &mops);
        if tags.is_empty() {
            return Err(Error::NotMember);
        }
        let (cutoff_seq, cutoff_hash) = if device == self.me {
            // A device that leaves cuts itself at the removal itself.
            (0, ZERO)
        } else {
            chain_of(&tx, &device)?
        };
        let body = OpBody::MemberRemove {
            circle,
            device,
            auth: my_auth(&tx)?,
            tags,
            cutoff_seq,
            cutoff_hash,
        };
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body, None)?;
        tx.commit()?;
        Ok((op, outcome))
    }

    /// Stores and applies verified operations received from a peer or the
    /// mailbox. Duplicates are ignored; order does not matter: operations
    /// that cannot be linked to their author's log yet wait until they can.
    pub fn ingest(&self, ops: &[Op], now_ms: u64) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = active_set(&tx)?;
        let mut outcome = Outcome::default();
        let circle = circle_id(&tx)?;
        let mut dirty = false;
        for op in ops {
            ingest_one(&tx, self.me, &circle, op, now_ms, &mut outcome, &mut dirty)?;
        }
        if dirty {
            evaluate_members(&tx, self.me)?;
        }
        settle(&tx, self.me, now_ms, &mut outcome)?;
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Version vector for the devices of the current circle: how much of
    /// each log is held without gaps. For removed devices only the part up
    /// to their cut-off counts.
    pub fn version_vector(&self) -> Result<BTreeMap<DeviceId, u64>> {
        let conn = self.lock()?;
        let mut map = BTreeMap::new();
        for m in load_members(&conn)? {
            let (contig, _) = chain_of(&conn, &m.device)?;
            let have = match m.cutoff {
                Some((cut_seq, cut_hash)) if !m.active => {
                    // A log that does not match the cut-off has to be
                    // fetched again from somebody who holds the right one.
                    if contig >= cut_seq && hash_at(&conn, &m.device, cut_seq)? != Some(cut_hash) {
                        0
                    } else {
                        contig.min(cut_seq)
                    }
                }
                _ => contig,
            };
            map.insert(m.device, have);
        }
        Ok(map)
    }

    /// Length of the verified, gap-free log held for `author`.
    pub fn max_seq(&self, author: &DeviceId) -> Result<u64> {
        let conn = self.lock()?;
        Ok(chain_of(&conn, author)?.0)
    }

    /// The devices of the current circle with the highest sequence number
    /// of their log that may be sent to peers (the cut-off for removed
    /// devices).
    pub fn authors(&self) -> Result<Vec<(DeviceId, u64)>> {
        let conn = self.lock()?;
        let mut out = Vec::new();
        for m in load_members(&conn)? {
            let (contig, _) = chain_of(&conn, &m.device)?;
            let limit = match m.cutoff {
                Some((cut_seq, _)) if !m.active => contig.min(cut_seq),
                _ => contig,
            };
            if limit > 0 {
                out.push((m.device, limit));
            }
        }
        Ok(out)
    }

    /// Operations of `author` with a sequence number in `after+1..=upto`,
    /// ascending. Stops after `limit` operations or once `max_bytes` of
    /// payload were collected (always returns at least one if there is one).
    pub fn ops_after(
        &self,
        author: &DeviceId,
        after: u64,
        upto: u64,
        limit: usize,
        max_bytes: usize,
    ) -> Result<Vec<Op>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT payload, sig FROM ops WHERE author = ?1 AND seq > ?2 AND seq <= ?3 ORDER BY seq LIMIT ?4",
        )?;
        let mut rows = stmt.query(params![
            blob(author),
            to_i64(after)?,
            i64::try_from(upto).unwrap_or(i64::MAX),
            limit as i64
        ])?;
        let mut out = Vec::new();
        let mut bytes = 0usize;
        while let Some(row) = rows.next()? {
            let payload: Vec<u8> = row.get(0)?;
            let sig: Vec<u8> = row.get(1)?;
            bytes += payload.len();
            out.push(Op::from_stored(payload, sig)?);
            if bytes >= max_bytes {
                break;
            }
        }
        Ok(out)
    }

    /// Membership operations that lie beyond their author's cut-off
    /// (removals signed by devices that are themselves out). They are not
    /// part of any log that is synced, yet every device must see them to
    /// reach the same member list.
    pub fn membership_tail(&self) -> Result<Vec<Op>> {
        let conn = self.lock()?;
        let members: BTreeMap<DeviceId, MemberRow> = load_members(&conn)?
            .into_iter()
            .map(|m| (m.device, m))
            .collect();
        Ok(load_mops(&conn)?
            .into_iter()
            .filter(|op| matches!(op.body, OpBody::MemberRemove { .. }))
            .filter(|op| match members.get(&op.author) {
                Some(m) if !m.active => m.cutoff.is_some_and(|(cut, _)| op.seq > cut),
                _ => false,
            })
            .collect())
    }

    /// Number of stored operations (diagnostics and tests).
    pub fn op_count(&self) -> Result<u64> {
        let conn = self.lock()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM ops", [], |r| r.get::<_, i64>(0))? as u64)
    }

    // ------------------------------------------------------------ timeline

    /// Reads one page of the timeline, newest first. `before` is exclusive.
    pub fn timeline(&self, before: Option<&ItemId>, limit: usize) -> Result<Vec<TimelineItem>> {
        let conn = self.lock()?;
        let cursor = match before {
            Some(id) => {
                let ts: Option<i64> = conn
                    .query_row(
                        "SELECT ts FROM items WHERE author = ?1 AND seq = ?2",
                        params![blob(&id.author), to_i64(id.seq)?],
                        |r| r.get(0),
                    )
                    .optional()?;
                match ts {
                    Some(ts) => Some((ts, id.author, to_i64(id.seq)?)),
                    None => return Err(Error::NotFound(format!("timeline item {id}"))),
                }
            }
            None => None,
        };
        let names = member_names(&conn)?;
        let sql = format!(
            "{ITEM_SELECT} WHERE NOT EXISTS (SELECT 1 FROM tombstones t \
               WHERE t.target_author = i.author AND t.target_seq = i.seq) \
             {} ORDER BY i.ts DESC, i.author DESC, i.seq DESC LIMIT ?1",
            if cursor.is_some() {
                "AND (i.ts, i.author, i.seq) < (?2, ?3, ?4)"
            } else {
                ""
            }
        );
        let mut stmt = conn.prepare(&sql)?;
        let map = |r: &rusqlite::Row<'_>| item_from_row(r, &self.me, &names);
        let rows = match cursor {
            Some((ts, author, seq)) => stmt
                .query_map(params![limit as i64, ts, blob(&author), seq], map)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            None => stmt
                .query_map(params![limit as i64], map)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        };
        Ok(rows)
    }

    /// Reads one timeline item (also when deleted: returns `None` then).
    pub fn item(&self, id: &ItemId) -> Result<Option<TimelineItem>> {
        let conn = self.lock()?;
        let names = member_names(&conn)?;
        let sql = format!(
            "{ITEM_SELECT} WHERE i.author = ?1 AND i.seq = ?2 AND NOT EXISTS \
             (SELECT 1 FROM tombstones t WHERE t.target_author = i.author AND t.target_seq = i.seq)"
        );
        conn.query_row(&sql, params![blob(&id.author), to_i64(id.seq)?], |r| {
            item_from_row(r, &self.me, &names)
        })
        .optional()
        .map_err(Into::into)
    }

    /// Announced metadata of a file item, deleted or not.
    pub fn file_meta(&self, id: &ItemId) -> Result<Option<FileMeta>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT i.name, i.size, i.rel_path, EXISTS (SELECT 1 FROM tombstones t \
               WHERE t.target_author = i.author AND t.target_seq = i.seq), i.hash \
             FROM items i WHERE i.author = ?1 AND i.seq = ?2 AND i.kind = ?3",
            params![blob(&id.author), to_i64(id.seq)?, OpKind::File as i64],
            |r| {
                Ok(FileMeta {
                    name: r.get(0)?,
                    size: r.get::<_, i64>(1)? as u64,
                    rel_path: r.get(2)?,
                    deleted: r.get(3)?,
                    blake3: r
                        .get::<_, Option<Vec<u8>>>(4)?
                        .and_then(|h| h.try_into().ok()),
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    // ------------------------------------------------------------ files

    /// Local state of a file item.
    pub fn file(&self, id: &ItemId) -> Result<Option<FileRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT state, local_path, part_path, bytes_done, src_size, src_mtime_ns, hash, \
             relay_choice, error FROM files WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?],
            |r| file_from_row(r, *id),
        )
        .optional()
        .map_err(Into::into)
    }

    /// File items whose download should be running (used at start-up).
    pub fn active_files(&self) -> Result<Vec<ItemId>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT author, seq FROM files WHERE state IN \
             ('queued', 'downloading', 'waiting_direct', 'need_relay_confirm', 'waiting_peer')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ItemId::new(
                device_from_row(r.get(0)?)?,
                r.get::<_, i64>(1)? as u64,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// File items that have a partial file recorded, with its path.
    pub fn partial_files(&self) -> Result<Vec<(ItemId, PathBuf)>> {
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare("SELECT author, seq, part_path FROM files WHERE part_path IS NOT NULL")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                ItemId::new(device_from_row(r.get(0)?)?, r.get::<_, i64>(1)? as u64),
                PathBuf::from(r.get::<_, String>(2)?),
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Sets state, error code and error text of a file item.
    pub fn set_file_state(
        &self,
        id: &ItemId,
        state: FileState,
        code: Option<ErrorCode>,
        error: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET state = ?3, error = ?4, error_code = ?5 WHERE author = ?1 AND seq = ?2",
            params![
                blob(&id.author),
                to_i64(id.seq)?,
                state.as_str(),
                error,
                code.map(|c| c.as_str())
            ],
        )?;
        Ok(())
    }

    /// Records the partial file path and the bytes present in it.
    pub fn set_file_part(&self, id: &ItemId, part: Option<&Path>, bytes_done: u64) -> Result<()> {
        let part = part.map(path_to_text).transpose()?;
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET part_path = ?3, bytes_done = ?4 WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?, part, to_i64(bytes_done)?],
        )?;
        Ok(())
    }

    /// Records download progress.
    pub fn set_file_progress(&self, id: &ItemId, bytes_done: u64) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET bytes_done = ?3 WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?, to_i64(bytes_done)?],
        )?;
        Ok(())
    }

    /// Marks a download complete.
    pub fn set_file_done(
        &self,
        id: &ItemId,
        path: &Path,
        size: u64,
        mtime_ns: i64,
        hash: &[u8; 32],
        via: ConnState,
    ) -> Result<()> {
        let path = path_to_text(path)?;
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET state = 'done', error = NULL, error_code = NULL, local_path = ?3, part_path = NULL, \
             bytes_done = ?4, src_size = ?4, src_mtime_ns = ?5, hash = ?6, done_path = ?7 \
             WHERE author = ?1 AND seq = ?2",
            params![
                blob(&id.author),
                to_i64(id.seq)?,
                path,
                to_i64(size)?,
                mtime_ns,
                hash.as_slice(),
                (via != ConnState::Offline).then(|| via.as_str())
            ],
        )?;
        Ok(())
    }

    /// Caches the whole-file hash of a local file.
    pub fn set_file_hash(&self, id: &ItemId, hash: &[u8; 32]) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET hash = ?3 WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?, hash.as_slice()],
        )?;
        Ok(())
    }

    /// Stores the user's relay confirmation answer.
    pub fn set_relay_choice(&self, id: &ItemId, choice: RelayChoice) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET relay_choice = ?3 WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?, choice as i64],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------ settings

    /// Reads a setting.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.lock()?;
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()
        .map_err(Into::into)
    }

    /// Writes (`Some`) or clears (`None`) a setting.
    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        let conn = self.lock()?;
        match value {
            Some(v) => conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) \
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?,
            None => conn.execute("DELETE FROM settings WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    // ------------------------------------------------------------ addresses

    /// Remembers a direct address a peer was reached at.
    pub fn remember_peer_addr(&self, device: &DeviceId, addr: &str, now_ms: u64) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO peer_addrs (device, addr, seen_ms) VALUES (?1, ?2, ?3) \
             ON CONFLICT (device, addr) DO UPDATE SET seen_ms = excluded.seen_ms",
            params![blob(device), addr, to_i64(now_ms)?],
        )?;
        conn.execute(
            "DELETE FROM peer_addrs WHERE device = ?1 AND addr NOT IN \
             (SELECT addr FROM peer_addrs WHERE device = ?1 ORDER BY seen_ms DESC LIMIT ?2)",
            params![blob(device), MAX_PEER_ADDRS as i64],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------ outbox

    /// Queues operations for offline delivery to `recipients`.
    pub fn outbox_add(&self, recipients: &[DeviceId], ops: &[ItemId], now_ms: u64) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO outbox (recipient, author, seq, added_ms) \
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for r in recipients {
                for op in ops {
                    stmt.execute(params![
                        blob(r),
                        blob(&op.author),
                        to_i64(op.seq)?,
                        to_i64(now_ms)?
                    ])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every queued entry, by recipient, author and sequence.
    pub fn outbox(&self) -> Result<Vec<OutboxEntry>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT recipient, author, seq, added_ms FROM outbox ORDER BY recipient, author, seq",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(OutboxEntry {
                recipient: device_from_row(r.get(0)?)?,
                author: device_from_row(r.get(1)?)?,
                seq: r.get::<_, i64>(2)? as u64,
                added_ms: r.get::<_, i64>(3)? as u64,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Number of queued entries.
    pub fn outbox_len(&self) -> Result<u64> {
        let conn = self.lock()?;
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get(0))?;
        Ok(n as u64)
    }

    /// Removes the given operations from the queue of `recipient`.
    pub fn outbox_remove(&self, recipient: &DeviceId, ops: &[ItemId]) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        {
            let mut stmt =
                tx.prepare("DELETE FROM outbox WHERE recipient = ?1 AND author = ?2 AND seq = ?3")?;
            for op in ops {
                stmt.execute(params![blob(recipient), blob(&op.author), to_i64(op.seq)?])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Removes everything queued for `recipient`.
    pub fn outbox_clear(&self, recipient: &DeviceId) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM outbox WHERE recipient = ?1", [blob(recipient)])?;
        Ok(())
    }

    /// Loads one stored operation.
    pub fn op_at(&self, author: &DeviceId, seq: u64) -> Result<Option<Op>> {
        let conn = self.lock()?;
        let row: Option<(Vec<u8>, Vec<u8>)> = conn
            .query_row(
                "SELECT payload, sig FROM ops WHERE author = ?1 AND seq = ?2",
                params![blob(author), to_i64(seq)?],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(payload, sig)| Op::from_stored(payload, sig))
            .transpose()
    }

    /// Direct addresses remembered for a peer, most recent first.
    pub fn peer_addrs(&self, device: &DeviceId) -> Result<Vec<String>> {
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare("SELECT addr FROM peer_addrs WHERE device = ?1 ORDER BY seen_ms DESC")?;
        let rows = stmt.query_map([blob(device)], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }
}

// ---------------------------------------------------------------- helpers

const ITEM_SELECT: &str = "SELECT i.author, i.seq, i.ts, i.kind, i.text, i.name, i.size, i.mime, \
    i.batch_id, i.rel_path, f.state, f.local_path, f.bytes_done, f.error, f.error_code, f.done_path \
    FROM items i LEFT JOIN files f ON f.author = i.author AND f.seq = i.seq";

fn item_from_row(
    r: &rusqlite::Row<'_>,
    me: &DeviceId,
    names: &BTreeMap<DeviceId, String>,
) -> rusqlite::Result<TimelineItem> {
    let author = device_from_row(r.get(0)?)?;
    let seq = r.get::<_, i64>(1)? as u64;
    let ts = r.get::<_, i64>(2)? as u64;
    let kind: i64 = r.get(3)?;
    let content = if kind == OpKind::Text as i64 {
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
            local_path: r.get::<_, Option<String>>(11)?.map(PathBuf::from),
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
        id: ItemId::new(author, seq),
        timestamp_ms: hlc::physical_ms(ts),
        hlc: ts,
        author_name: names
            .get(&author)
            .cloned()
            .unwrap_or_else(|| author.short()),
        is_mine: author == *me,
        content,
    })
}

fn file_from_row(r: &rusqlite::Row<'_>, id: ItemId) -> rusqlite::Result<FileRow> {
    let hash: Option<Vec<u8>> = r.get(6)?;
    Ok(FileRow {
        id,
        state: FileState::parse(&r.get::<_, String>(0)?),
        local_path: r.get::<_, Option<String>>(1)?.map(PathBuf::from),
        part_path: r.get::<_, Option<String>>(2)?.map(PathBuf::from),
        bytes_done: r.get::<_, i64>(3)? as u64,
        src_size: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
        src_mtime_ns: r.get(5)?,
        hash: hash.and_then(|h| h.try_into().ok()),
        relay_choice: match r.get::<_, i64>(7)? {
            1 => RelayChoice::Allow,
            2 => RelayChoice::Wait,
            _ => RelayChoice::Unset,
        },
        error: r.get(8)?,
    })
}

fn meta_get(conn: &Connection, key: &str) -> Result<Option<Vec<u8>>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()
        .map_err(Into::into)
}

fn meta_set(conn: &Connection, key: &str, value: &[u8]) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn circle_id(conn: &Connection) -> Result<CircleId> {
    let bytes = meta_get(conn, "circle_id")?
        .ok_or_else(|| Error::Storage("circle is not initialized".into()))?;
    CircleId::from_slice(&bytes).map_err(|_| Error::Storage("corrupt circle id".into()))
}

fn load_hlc(conn: &Connection) -> Result<Hlc> {
    let last = meta_get(conn, "hlc")?
        .and_then(|b| <[u8; 8]>::try_from(b.as_slice()).ok())
        .map(u64::from_be_bytes)
        .unwrap_or(0);
    Ok(Hlc::new(last))
}

fn save_hlc(conn: &Connection, clock: &Hlc) -> Result<()> {
    meta_set(conn, "hlc", &clock.last().to_be_bytes())
}

fn to_tag(bytes: &[u8]) -> Result<Tag> {
    bytes
        .try_into()
        .map_err(|_| Error::Storage("corrupt hash in database".into()))
}

/// Length and last hash of the verified, gap-free log held for `author`.
fn chain_of(conn: &Connection, author: &DeviceId) -> Result<(u64, Tag)> {
    let row: Option<(i64, Vec<u8>)> = conn
        .query_row(
            "SELECT contig, tip FROM chains WHERE author = ?1",
            [blob(author)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match row {
        Some((contig, tip)) => Ok((contig as u64, to_tag(&tip)?)),
        None => Ok((0, ZERO)),
    }
}

/// Hash of the stored operation `seq` of `author`.
fn hash_at(conn: &Connection, author: &DeviceId, seq: u64) -> Result<Option<Tag>> {
    if seq == 0 {
        return Ok(Some(ZERO));
    }
    let row: Option<Vec<u8>> = conn
        .query_row(
            "SELECT hash FROM ops WHERE author = ?1 AND seq = ?2",
            params![blob(author), to_i64(seq)?],
            |r| r.get(0),
        )
        .optional()?;
    row.map(|h| to_tag(&h)).transpose()
}

fn founder(conn: &Connection) -> Result<DeviceId> {
    let bytes = meta_get(conn, "founder")?
        .ok_or_else(|| Error::Storage("circle is not initialized".into()))?;
    DeviceId::from_slice(&bytes).map_err(|_| Error::Storage("corrupt founder id".into()))
}

/// The admission tag this device currently acts under.
fn my_auth(conn: &Connection) -> Result<Tag> {
    let bytes = meta_get(conn, "my_auth")?.ok_or(Error::NotMember)?;
    to_tag(&bytes)
}

fn member_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MemberRow> {
    let device = device_from_row(r.get(0)?)?;
    let cutoff_seq: Option<i64> = r.get(2)?;
    let cutoff_hash: Option<Vec<u8>> = r.get(3)?;
    let cutoff = match (cutoff_seq, cutoff_hash) {
        (Some(seq), Some(hash)) => <Tag>::try_from(hash.as_slice())
            .ok()
            .map(|h| (seq as u64, h)),
        _ => None,
    };
    let name: String = r.get(4)?;
    let relay: String = r.get(6)?;
    Ok(MemberRow {
        device,
        active: r.get(1)?,
        cutoff,
        name: if name.is_empty() {
            device.short()
        } else {
            name
        },
        platform: Platform::parse_lossy(&r.get::<_, String>(5)?),
        relay_url: (!relay.is_empty()).then_some(relay),
    })
}

const MEMBER_SELECT: &str = "SELECT m.device, m.active, m.cutoff_seq, m.cutoff_hash, \
    COALESCE(d.name, ''), COALESCE(d.platform, 'cli'), COALESCE(d.relay_url, '') \
    FROM members m LEFT JOIN devinfo d ON d.device = m.device";

fn load_members(conn: &Connection) -> Result<Vec<MemberRow>> {
    let mut stmt = conn.prepare(&format!("{MEMBER_SELECT} ORDER BY 5, m.device"))?;
    let rows = stmt.query_map([], member_from_row)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

fn load_member(conn: &Connection, device: &DeviceId) -> Result<Option<MemberRow>> {
    conn.query_row(
        &format!("{MEMBER_SELECT} WHERE m.device = ?1"),
        [blob(device)],
        member_from_row,
    )
    .optional()
    .map_err(Into::into)
}

/// Display names of every device this store has heard of (also devices of
/// circles this device was in before: their old items keep their names).
fn member_names(conn: &Connection) -> Result<BTreeMap<DeviceId, String>> {
    let mut stmt = conn.prepare("SELECT device, name FROM devinfo")?;
    let rows = stmt.query_map([], |r| {
        Ok((device_from_row(r.get(0)?)?, r.get::<_, String>(1)?))
    })?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (device, name) = row?;
        if !name.is_empty() {
            map.insert(device, name);
        }
    }
    Ok(map)
}

fn active_set(conn: &Connection) -> Result<BTreeSet<DeviceId>> {
    Ok(load_members(conn)?
        .into_iter()
        .filter(|m| m.active)
        .map(|m| m.device)
        .collect())
}

/// The membership operations of the current circle that feed the
/// evaluation.
fn load_mops(conn: &Connection) -> Result<Vec<Op>> {
    let mut stmt = conn.prepare("SELECT payload, sig FROM mops ORDER BY hash")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (payload, sig) = row?;
        out.push(Op::from_stored(payload, sig)?);
    }
    Ok(out)
}

fn insert_mop(tx: &Transaction<'_>, op: &Op, detached: bool) -> Result<()> {
    tx.execute(
        "INSERT INTO mops (hash, author, seq, payload, sig, detached) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (hash) DO UPDATE SET detached = MIN(detached, excluded.detached)",
        params![
            op.hash.as_slice(),
            blob(&op.author),
            to_i64(op.seq)?,
            op.payload,
            op.signature,
            detached
        ],
    )?;
    Ok(())
}

/// Evaluates the membership operations of `circle`.
fn membership_state(conn: &Connection, circle: &CircleId) -> Result<(Vec<Op>, View)> {
    let ops = load_mops(conn)?;
    let founder = founder(conn)?;
    let genesis = membership::genesis_tag(circle, &founder);
    let mops: Vec<MOp> = ops.iter().filter_map(|o| o.membership(circle)).collect();
    let acked = |author: &DeviceId, before: u64, target: &DeviceId| -> u64 {
        conn.query_row(
            "SELECT MAX(target_seq) FROM acks WHERE author = ?1 AND seq < ?2 AND target = ?3",
            params![
                blob(author),
                i64::try_from(before).unwrap_or(i64::MAX),
                blob(target)
            ],
            |r| r.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten()
        .unwrap_or(0) as u64
    };
    let view = membership::evaluate(&founder, &genesis, &mops, &acked);
    Ok((ops, view))
}

/// Recomputes the `members` table from the membership operations.
fn evaluate_members(tx: &Transaction<'_>, me: DeviceId) -> Result<()> {
    let circle = circle_id(tx)?;
    let (ops, view) = membership_state(tx, &circle)?;
    tx.execute("DELETE FROM members", [])?;
    for (device, status) in &view.devices {
        let (active, cutoff) = match status {
            Status::Active { .. } => (true, None),
            Status::Removed {
                cutoff_seq,
                cutoff_hash,
            } => (false, Some((*cutoff_seq, *cutoff_hash))),
        };
        tx.execute(
            "INSERT INTO members (device, active, cutoff_seq, cutoff_hash) VALUES (?1, ?2, ?3, ?4)",
            params![
                blob(device),
                active,
                cutoff.map(|(s, _)| i64::try_from(s).unwrap_or(i64::MAX)),
                cutoff.map(|(_, h)| h.to_vec())
            ],
        )?;
    }
    // The name a device announced when it was admitted, until it says more.
    for op in &ops {
        if let (
            true,
            OpBody::MemberAdd {
                device,
                name,
                platform,
                ..
            },
        ) = (view.valid.contains(&op.hash), &op.body)
        {
            tx.execute(
                "INSERT OR IGNORE INTO devinfo (device, name, platform, relay_url, seq) VALUES (?1, ?2, ?3, '', 0)",
                params![blob(device), name, platform.as_str()],
            )?;
        }
    }
    match view.auth_tag(&me) {
        Some(tag) => meta_set(tx, "my_auth", &tag)?,
        None => {
            tx.execute("DELETE FROM meta WHERE key = 'my_auth'", [])?;
        }
    }
    Ok(())
}

fn insert_acks(tx: &Transaction<'_>, op: &Op, seen: &[(DeviceId, u64)]) -> Result<()> {
    for (target, target_seq) in seen {
        if *target == op.author {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO acks (author, seq, target, target_seq) VALUES (?1, ?2, ?3, ?4)",
            params![
                blob(&op.author),
                to_i64(op.seq)?,
                blob(target),
                i64::try_from(*target_seq).unwrap_or(i64::MAX)
            ],
        )?;
    }
    Ok(())
}

/// Feeds the membership tables from the logs already held (used when this
/// device enters a circle it has operations of).
fn reindex_committed(tx: &Transaction<'_>, circle: &CircleId) -> Result<()> {
    let mut stmt =
        tx.prepare("SELECT payload, sig FROM ops WHERE kind IN (?1, ?2, ?3) ORDER BY author, seq")?;
    let rows = stmt.query_map(
        params![
            OpKind::MemberAdd as i64,
            OpKind::MemberRemove as i64,
            OpKind::MemberAck as i64
        ],
        |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
    )?;
    for row in rows {
        let (payload, sig) = row?;
        let op = Op::from_stored(payload, sig)?;
        if op.membership(circle).is_some() {
            insert_mop(tx, &op, false)?;
        } else if let OpBody::MemberAck { circle: c, seen } = &op.body {
            if c == circle {
                insert_acks(tx, &op, seen)?;
            }
        }
    }
    Ok(())
}

fn append_in_tx(
    tx: &Transaction<'_>,
    me: DeviceId,
    secret: &SecretKey,
    body: OpBody,
    source: Option<&LocalSource>,
) -> Result<(Op, Outcome)> {
    let before = active_set(tx)?;
    let mut clock = load_hlc(tx)?;
    let now_ms = hlc::wall_ms();
    let ts = clock.tick(now_ms);
    save_hlc(tx, &clock)?;
    let (contig, tip) = chain_of(tx, &me)?;
    let op = Op::create(secret, contig + 1, ts, tip, body)?;
    if op.author != me {
        return Err(Error::InvalidState(
            "secret key does not belong to this store".into(),
        ));
    }
    let circle = circle_id(tx)?;
    let mut outcome = Outcome::default();
    let mut dirty = false;
    commit_op(tx, me, &circle, &op, source, &mut outcome, &mut dirty)?;
    if dirty {
        evaluate_members(tx, me)?;
    }
    settle(tx, me, now_ms, &mut outcome)?;
    finish_outcome(tx, me, &before, &mut outcome)?;
    Ok((op, outcome))
}

/// Appends `op` to its author's verified log and applies its effects. The
/// caller has checked that it links to the current end of that log.
fn commit_op(
    tx: &Transaction<'_>,
    me: DeviceId,
    circle: &CircleId,
    op: &Op,
    source: Option<&LocalSource>,
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<()> {
    tx.execute(
        "INSERT INTO ops (author, seq, ts, kind, hash, payload, sig) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            blob(&op.author),
            to_i64(op.seq)?,
            to_i64(op.ts)?,
            op.kind() as i64,
            op.hash.as_slice(),
            op.payload,
            op.signature
        ],
    )?;
    tx.execute(
        "INSERT INTO chains (author, contig, tip) VALUES (?1, ?2, ?3) \
         ON CONFLICT (author) DO UPDATE SET contig = excluded.contig, tip = excluded.tip",
        params![blob(&op.author), to_i64(op.seq)?, op.hash.as_slice()],
    )?;
    tx.execute(
        "DELETE FROM pending WHERE author = ?1 AND seq <= ?2",
        params![blob(&op.author), to_i64(op.seq)?],
    )?;
    match &op.body {
        OpBody::Text { text } => {
            tx.execute(
                "INSERT OR IGNORE INTO items (author, seq, ts, kind, text) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    blob(&op.author),
                    to_i64(op.seq)?,
                    to_i64(op.ts)?,
                    OpKind::Text as i64,
                    text
                ],
            )?;
            outcome.new_items.push(op.id());
        }
        OpBody::File {
            name,
            size,
            mime,
            batch_id,
            rel_path,
            blake3,
        } => {
            // Sizes beyond i64 cannot exist on any file system we support.
            let size = i64::try_from(*size).unwrap_or(i64::MAX);
            tx.execute(
                "INSERT OR IGNORE INTO items (author, seq, ts, kind, name, size, mime, batch_id, rel_path, hash) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    blob(&op.author),
                    to_i64(op.seq)?,
                    to_i64(op.ts)?,
                    OpKind::File as i64,
                    name,
                    size,
                    mime,
                    batch_id,
                    rel_path,
                    blake3.as_slice()
                ],
            )?;
            match source {
                Some(src) => {
                    tx.execute(
                        "INSERT OR REPLACE INTO files (author, seq, state, local_path, bytes_done, src_size, src_mtime_ns, hash) \
                         VALUES (?1, ?2, 'local', ?3, ?4, ?4, ?5, ?6)",
                        params![
                            blob(&op.author),
                            to_i64(op.seq)?,
                            path_to_text(&src.path)?,
                            to_i64(src.size)?,
                            src.mtime_ns,
                            blake3.as_slice()
                        ],
                    )?;
                }
                None => {
                    tx.execute(
                        "INSERT OR IGNORE INTO files (author, seq, state) VALUES (?1, ?2, 'remote')",
                        params![blob(&op.author), to_i64(op.seq)?],
                    )?;
                }
            }
            outcome.new_items.push(op.id());
            if op.author != me {
                outcome.new_files.push(op.id());
            }
        }
        OpBody::Delete { target } => {
            if let Ok(target_seq) = i64::try_from(target.seq) {
                tx.execute(
                    "INSERT OR IGNORE INTO tombstones (target_author, target_seq, by_author, by_seq) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        blob(&target.author),
                        target_seq,
                        blob(&op.author),
                        to_i64(op.seq)?
                    ],
                )?;
                outcome.deleted.push(*target);
            }
        }
        OpBody::MemberAdd { .. } | OpBody::MemberRemove { .. } => {
            if op.membership(circle).is_some() {
                insert_mop(tx, op, false)?;
                *dirty = true;
            }
        }
        OpBody::MemberAck { circle: c, seen } => {
            if c == circle {
                insert_acks(tx, op, seen)?;
                // An acknowledgement can make a later removal by the same
                // author invalid.
                *dirty = true;
            }
        }
        OpBody::DeviceInfo {
            name,
            platform,
            relay_url,
        } => {
            // The author's own log order decides, not a timestamp.
            tx.execute(
                "INSERT INTO devinfo (device, name, platform, relay_url, seq) VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (device) DO UPDATE SET name = excluded.name, platform = excluded.platform, \
                 relay_url = excluded.relay_url, seq = excluded.seq WHERE excluded.seq > devinfo.seq",
                params![
                    blob(&op.author),
                    name,
                    platform.as_str(),
                    relay_url.clone().unwrap_or_default(),
                    to_i64(op.seq)?
                ],
            )?;
            outcome.members_changed = true;
        }
        OpBody::Unknown => {}
    }
    outcome.applied.push(op.clone());
    Ok(())
}

/// Most waiting operations kept per author / in total.
const MAX_PENDING_PER_AUTHOR: i64 = 4096;
pub(crate) const MAX_PENDING_BYTES: i64 = 32 * 1024 * 1024;
/// Most counter-removals kept per (author, target).
const MAX_DETACHED_PER_PAIR: usize = 4;

/// Count and bytes of the waiting operations of `author` (the empty blob:
/// all authors).
fn pending_usage(tx: &Transaction<'_>, author: &[u8]) -> Result<(i64, i64)> {
    Ok(tx
        .prepare_cached("SELECT n, bytes FROM pending_stats WHERE author = ?1")?
        .query_row([author], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .unwrap_or((0, 0)))
}

/// Keeps an operation that cannot be linked to its author's log yet.
/// Returns false when it cannot be kept (its author already has
/// `MAX_PENDING_PER_AUTHOR` waiting operations).
///
/// The waiting area holds at most `MAX_PENDING_BYTES`. When a new operation
/// does not fit, the waiting operations of the author whose operations
/// arrived longest ago are dropped (all of them, author by author) until it
/// fits. Nothing is lost for good: whatever is still needed is sent again
/// by the next sync. Every check is a lookup in `pending_stats`, so the
/// cost does not grow with the size of the waiting area.
fn stash(tx: &Transaction<'_>, op: &Op, now_ms: u64, outcome: &mut Outcome) -> Result<bool> {
    let (count, _) = pending_usage(tx, blob(&op.author))?;
    if count >= MAX_PENDING_PER_AUTHOR {
        return Ok(false);
    }
    let size = op.payload.len() as i64;
    loop {
        let (_, total) = pending_usage(tx, &[])?;
        if total + size <= MAX_PENDING_BYTES {
            break;
        }
        let victim: Option<Vec<u8>> = tx
            .prepare_cached(
                "SELECT author FROM pending_stats WHERE n > 0 AND author != x'' AND author != ?1 \
                 ORDER BY touched, author LIMIT 1",
            )?
            .query_row([blob(&op.author)], |r| r.get(0))
            .optional()?;
        let Some(victim) = victim else {
            return Ok(false);
        };
        tracing::warn!(
            dropped = %DeviceId::from_slice(&victim).map(|d| d.short()).unwrap_or_default(),
            "waiting area for early operations is full; dropping the oldest author's operations"
        );
        tx.execute("DELETE FROM pending WHERE author = ?1", [&victim])?;
    }
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO pending (author, hash, seq, prev, payload, sig) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            blob(&op.author),
            op.hash.as_slice(),
            to_i64(op.seq)?,
            op.prev.as_slice(),
            op.payload,
            op.signature
        ],
    )?;
    if inserted > 0 {
        outcome.stashed_bytes += op.payload.len() as u64;
        tx.prepare_cached("UPDATE pending_stats SET touched = ?2 WHERE author = ?1")?
            .execute(params![blob(&op.author), to_i64(now_ms)?])?;
    }
    Ok(true)
}

fn has_pending(conn: &Connection, author: &DeviceId) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM pending WHERE author = ?1 LIMIT 1")?
        .exists([blob(author)])?)
}

/// Commits waiting operations of an active author for as long as the next
/// one links to the end of its log. Returns whether anything was committed.
fn drain_active(
    tx: &Transaction<'_>,
    me: DeviceId,
    circle: &CircleId,
    author: &DeviceId,
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<bool> {
    let mut any = false;
    loop {
        let (contig, tip) = chain_of(tx, author)?;
        let next: Option<(Vec<u8>, Vec<u8>)> = tx
            .query_row(
                "SELECT payload, sig FROM pending WHERE author = ?1 AND seq = ?2 AND prev = ?3 \
                 ORDER BY hash LIMIT 1",
                params![blob(author), to_i64(contig + 1)?, tip.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((payload, sig)) = next else {
            return Ok(any);
        };
        let op = Op::from_stored(payload, sig)?;
        commit_op(tx, me, circle, &op, None, outcome, dirty)?;
        any = true;
    }
}

/// For a removed author: brings the held log to exactly the state the
/// remover cut, if the waiting operations allow it.
///
/// The cut-off hash authenticates the whole log up to the cut-off, so the
/// operations are verified backwards from it. Operations that do not lead
/// to that hash (forgeries offered under the removed device's name) are
/// never committed. If the log held so far differs from the cut log, the
/// author had shown different logs to different members; the differing
/// part is replaced by the cut one.
fn commit_removed(
    tx: &Transaction<'_>,
    me: DeviceId,
    circle: &CircleId,
    author: &DeviceId,
    (cut_seq, cut_hash): (u64, Tag),
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<bool> {
    let (contig, _) = chain_of(tx, author)?;
    if cut_seq == 0 || (contig >= cut_seq && hash_at(tx, author, cut_seq)? == Some(cut_hash)) {
        return Ok(false);
    }
    let mut chain: Vec<Op> = Vec::new();
    let mut want = cut_hash;
    let mut seq = cut_seq;
    // Walk back until a position where the held log agrees.
    while !(seq <= contig && hash_at(tx, author, seq)? == Some(want)) {
        if seq == 0 {
            return Ok(false);
        }
        let row: Option<(Vec<u8>, Vec<u8>)> = tx
            .query_row(
                "SELECT payload, sig FROM pending WHERE author = ?1 AND hash = ?2",
                params![blob(author), want.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((payload, sig)) = row else {
            return Ok(false);
        };
        let op = Op::from_stored(payload, sig)?;
        if op.seq != seq {
            return Ok(false);
        }
        want = op.prev;
        seq -= 1;
        chain.push(op);
    }
    if seq < contig {
        tracing::warn!(
            author = %author.short(),
            "removed device had shown a different log; replacing {} operations",
            contig - seq
        );
        let from = to_i64(seq)?;
        for sql in [
            "DELETE FROM mops WHERE detached = 0 AND hash IN (SELECT hash FROM ops WHERE author = ?1 AND seq > ?2)",
            "DELETE FROM ops WHERE author = ?1 AND seq > ?2",
            "DELETE FROM items WHERE author = ?1 AND seq > ?2",
            "DELETE FROM files WHERE author = ?1 AND seq > ?2",
            "DELETE FROM tombstones WHERE by_author = ?1 AND by_seq > ?2",
            "DELETE FROM acks WHERE author = ?1 AND seq > ?2",
        ] {
            tx.execute(sql, params![blob(author), from])?;
        }
        let tip = hash_at(tx, author, seq)?.unwrap_or(ZERO);
        tx.execute(
            "INSERT INTO chains (author, contig, tip) VALUES (?1, ?2, ?3) \
             ON CONFLICT (author) DO UPDATE SET contig = excluded.contig, tip = excluded.tip",
            params![blob(author), from, tip.as_slice()],
        )?;
        *dirty = true;
        outcome.members_changed = true;
    }
    for op in chain.into_iter().rev() {
        commit_op(tx, me, circle, &op, None, outcome, dirty)?;
    }
    Ok(true)
}

/// A removal signed by a device that is itself out, beyond its cut-off.
/// It is not part of any accepted log, but it must be visible to the
/// membership evaluation: it may be the other half of a mutual removal.
fn keep_counter_removal(tx: &Transaction<'_>, circle: &CircleId, op: &Op) -> Result<bool> {
    let Some(MOp {
        kind:
            MKind::Remove {
                device: target,
                cutoff_seq,
                ..
            },
        ..
    }) = op.membership(circle)
    else {
        return Ok(false);
    };
    if target == op.author {
        return Ok(false);
    }
    if tx
        .prepare_cached("SELECT 1 FROM mops WHERE hash = ?1")?
        .exists([op.hash.as_slice()])?
    {
        return Ok(false);
    }
    // Keep only the few with the lowest cut-off per (author, target); the
    // choice is the same on every device, whatever arrives first.
    let mut kept: Vec<(u64, Tag)> = load_mops(tx)?
        .into_iter()
        .filter(|o| o.author == op.author)
        .filter_map(|o| match o.membership(circle)?.kind {
            MKind::Remove {
                device, cutoff_seq, ..
            } if device == target => Some((cutoff_seq, o.hash)),
            _ => None,
        })
        .collect();
    // Only detached ones are limited (committed ones are part of a log).
    let detached: BTreeSet<Tag> = {
        let mut stmt = tx.prepare("SELECT hash FROM mops WHERE detached = 1 AND author = ?1")?;
        let rows = stmt.query_map([blob(&op.author)], |r| r.get::<_, Vec<u8>>(0))?;
        rows.filter_map(|h| h.ok().and_then(|h| <Tag>::try_from(h.as_slice()).ok()))
            .collect()
    };
    kept.retain(|(_, h)| detached.contains(h));
    kept.push((cutoff_seq, op.hash));
    kept.sort();
    if kept.len() > MAX_DETACHED_PER_PAIR {
        let dropped = kept.split_off(MAX_DETACHED_PER_PAIR);
        if dropped.iter().any(|(_, h)| *h == op.hash) {
            return Ok(false);
        }
        for (_, hash) in dropped {
            tx.execute("DELETE FROM mops WHERE hash = ?1", [hash.as_slice()])?;
        }
    }
    insert_mop(tx, op, true)?;
    Ok(true)
}

fn ingest_one(
    tx: &Transaction<'_>,
    me: DeviceId,
    circle: &CircleId,
    op: &Op,
    now_ms: u64,
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<()> {
    let (contig, tip) = chain_of(tx, &op.author)?;
    let member = load_member(tx, &op.author)?;
    match member {
        None => {
            // Author not known in this circle (yet): keep it for later.
            if op.seq > contig && stash(tx, op, now_ms, outcome)? {
                outcome.deferred.push(op.clone());
            }
        }
        Some(m) if m.active => {
            if op.seq <= contig {
                if hash_at(tx, &op.author, op.seq)? != Some(op.hash) {
                    tracing::warn!(author = %op.author.short(), seq = op.seq, "conflicting operation for a position already held");
                }
            } else if op.seq == contig + 1 && op.prev == tip {
                commit_op(tx, me, circle, op, None, outcome, dirty)?;
                drain_active(tx, me, circle, &op.author, outcome, dirty)?;
            } else {
                // A gap: wait for the operations in between.
                stash(tx, op, now_ms, outcome)?;
            }
        }
        Some(m) => {
            let (cut_seq, cut_hash) = m.cutoff.unwrap_or((0, ZERO));
            if op.seq <= contig && hash_at(tx, &op.author, op.seq)? == Some(op.hash) {
                // Already held.
            } else if op.seq > cut_seq {
                // Signed after the device was cut off: void, whatever it
                // says. Only a removal is kept as evidence for the
                // membership evaluation.
                if keep_counter_removal(tx, circle, op)? {
                    *dirty = true;
                    outcome.applied.push(op.clone());
                } else {
                    outcome.refused += 1;
                }
            } else if stash(tx, op, now_ms, outcome)? {
                commit_removed(
                    tx,
                    me,
                    circle,
                    &op.author,
                    (cut_seq, cut_hash),
                    outcome,
                    dirty,
                )?;
            }
        }
    }
    Ok(())
}

/// Re-evaluates membership and commits waiting operations until nothing
/// changes any more (a new member's operations may have been waiting; a
/// removal may complete a cut log).
fn settle(tx: &Transaction<'_>, me: DeviceId, now_ms: u64, outcome: &mut Outcome) -> Result<()> {
    let circle = circle_id(tx)?;
    for _round in 0..256 {
        let mut dirty = false;
        let mut progress = false;
        for m in load_members(tx)? {
            if !has_pending(tx, &m.device)? {
                continue;
            }
            progress |= match m.cutoff {
                _ if m.active => drain_active(tx, me, &circle, &m.device, outcome, &mut dirty)?,
                Some(cut) => commit_removed(tx, me, &circle, &m.device, cut, outcome, &mut dirty)?,
                None => false,
            };
        }
        if dirty {
            evaluate_members(tx, me)?;
            progress = true;
        }
        if !progress {
            break;
        }
    }
    // Later local operations sort after everything seen so far.
    let mut clock = load_hlc(tx)?;
    for op in &outcome.applied {
        clock.observe(op.ts, now_ms);
    }
    save_hlc(tx, &clock)?;
    Ok(())
}

/// Fills in the membership diff.
fn finish_outcome(
    tx: &Transaction<'_>,
    me: DeviceId,
    before: &BTreeSet<DeviceId>,
    outcome: &mut Outcome,
) -> Result<()> {
    let after = active_set(tx)?;
    if after != *before {
        outcome.added_members = after.difference(before).copied().collect();
        outcome.removed_members = before.difference(&after).copied().collect();
        outcome.removed_self = before.contains(&me) && !after.contains(&me);
        outcome.members_changed = true;
    }
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
