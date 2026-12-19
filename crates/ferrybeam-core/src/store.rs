//! SQLite storage: the operation log and everything derived from it.
//!
//! All state lives in one database file. The log (`ops`) is the source of
//! truth; `items`, `tombstones`, `members` and `vv` are derived from it and
//! are updated in the same transaction as the insert that causes the change.
//!
//! Every effect of an operation is order independent:
//!
//! * `Text` / `File` add a timeline item keyed by `(author, seq)`.
//! * `Delete` adds a tombstone; it hides its target whether the target
//!   arrives before or after it.
//! * `DeviceInfo` is last-writer-wins by timestamp.
//! * Membership is recomputed by folding all membership operations in
//!   timestamp order over the baseline (see `rebuild_members`).
//!
//! Therefore operations may arrive duplicated, out of order, with gaps, from
//! a direct sync or from the mailbox, and every device that holds the same
//! set of operations shows the same state.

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
    op::{Op, OpBody, OpKind},
    proto,
    types::{
        CircleId, ConnState, DeviceId, FileItem, FileState, ItemContent, ItemId, Platform,
        TimelineItem,
    },
};

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = r#"
CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE ops (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    payload BLOB NOT NULL,
    sig BLOB NOT NULL,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
CREATE INDEX ops_kind_ts ON ops (kind, ts);
CREATE TABLE vv (author BLOB PRIMARY KEY, contig INTEGER NOT NULL) WITHOUT ROWID;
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
CREATE TABLE baseline (
    device BLOB PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    relay_url TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE members (
    device BLOB PRIMARY KEY,
    active INTEGER NOT NULL,
    last_seq INTEGER,
    change_ts INTEGER NOT NULL,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    relay_url TEXT NOT NULL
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
    /// For removed devices: operations above this sequence are refused.
    pub last_seq: Option<u64>,
    /// Timestamp of the add/remove operation that set the current status.
    pub change_ts: u64,
    /// Display name.
    pub name: String,
    /// Platform.
    pub platform: Platform,
    /// Announced relay url.
    pub relay_url: Option<String>,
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
        } else if version > SCHEMA_VERSION {
            return Err(Error::Storage(format!(
                "database was created by a newer version (schema {version})"
            )));
        }
        conn.execute_batch(SCHEMA_EXTRA)?;
        // Columns added after the first release; `ADD COLUMN` is not
        // idempotent, so look first.
        let has_done_path: bool = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('files') WHERE name = 'done_path'",
            [],
            |r| r.get::<_, i64>(0),
        )? > 0;
        if !has_done_path {
            conn.execute_batch("ALTER TABLE files ADD COLUMN done_path TEXT")?;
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
        tx.execute(
            "INSERT OR REPLACE INTO baseline (device, name, platform, relay_url) VALUES (?1, ?2, ?3, '')",
            params![blob(&self.me), name, platform.as_str()],
        )?;
        rebuild_members(&tx, self.me, circle)?;
        tx.commit()?;
        Ok(true)
    }

    /// Current circle id.
    pub fn circle_id(&self) -> Result<CircleId> {
        let conn = self.lock()?;
        circle_id(&conn)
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

    /// The `MemberAdd` operation that made this device a member, if it joined
    /// through pairing.
    pub fn membership_proof(&self) -> Result<Option<proto::SignedOp>> {
        use prost::Message;
        let conn = self.lock()?;
        match meta_get(&conn, "membership_proof")? {
            Some(bytes) => Ok(proto::SignedOp::decode(bytes.as_slice()).ok()),
            None => Ok(None),
        }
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

    /// Finds the newest stored `MemberRemove` that names `device` in the
    /// current circle.
    pub fn removal_op_for(&self, device: &DeviceId) -> Result<Option<Op>> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        let mut stmt = conn.prepare(
            "SELECT payload, sig FROM ops WHERE kind = ?1 ORDER BY ts DESC, author DESC, seq DESC",
        )?;
        let rows = stmt.query_map(params![OpKind::MemberRemove as i64], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        for row in rows {
            let (payload, sig) = row?;
            let op = Op::from_stored(payload, sig)?;
            if let OpBody::MemberRemove {
                circle: c,
                device: d,
                ..
            } = &op.body
            {
                if *c == circle && d == device {
                    return Ok(Some(op));
                }
            }
        }
        Ok(None)
    }

    /// Replaces the current circle by the one described in a pairing
    /// snapshot. Operations of other authors are dropped, this device's own
    /// log is kept and will sync into the new circle.
    pub fn adopt_circle(
        &self,
        circle: CircleId,
        members: &[(DeviceId, String, Platform, Option<String>)],
        add_op: &Op,
        now_ms: u64,
    ) -> Result<Outcome> {
        use prost::Message;
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = active_set(&tx)?;
        let own = load_member(&tx, &self.me)?;
        purge_foreign(&tx, self.me)?;
        meta_set(&tx, "circle_id", circle.as_bytes())?;
        meta_set(&tx, "membership_proof", &add_op.to_signed().encode_to_vec())?;
        tx.execute("DELETE FROM baseline", [])?;
        let mut has_self = false;
        for (device, name, platform, relay_url) in members {
            has_self |= *device == self.me;
            tx.execute(
                "INSERT OR REPLACE INTO baseline (device, name, platform, relay_url) VALUES (?1, ?2, ?3, ?4)",
                params![
                    blob(device),
                    name,
                    platform.as_str(),
                    relay_url.clone().unwrap_or_default()
                ],
            )?;
        }
        if !has_self {
            let (name, platform) = own
                .map(|m| (m.name, m.platform))
                .unwrap_or_else(|| (self.me.short(), Platform::Cli));
            tx.execute(
                "INSERT OR REPLACE INTO baseline (device, name, platform, relay_url) VALUES (?1, ?2, ?3, '')",
                params![blob(&self.me), name, platform.as_str()],
            )?;
        }
        rebuild_members(&tx, self.me, circle)?;
        let mut outcome = Outcome::default();
        ingest_batch(
            &tx,
            self.me,
            std::slice::from_ref(add_op),
            now_ms,
            &mut outcome,
        )?;
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        outcome.members_changed = true;
        outcome.removed_self = false;
        tx.commit()?;
        Ok(outcome)
    }

    /// Leaves the current circle: a fresh solo circle is created, operations
    /// of other authors are dropped, this device's own log is kept.
    pub fn reset_to_solo(&self) -> Result<CircleId> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let own = load_member(&tx, &self.me)?;
        purge_foreign(&tx, self.me)?;
        let circle = CircleId::random();
        meta_set(&tx, "circle_id", circle.as_bytes())?;
        tx.execute("DELETE FROM meta WHERE key = 'membership_proof'", [])?;
        tx.execute("DELETE FROM baseline", [])?;
        let (name, platform, relay) = own
            .map(|m| (m.name, m.platform, m.relay_url.unwrap_or_default()))
            .unwrap_or_else(|| (self.me.short(), Platform::Cli, String::new()));
        tx.execute(
            "INSERT INTO baseline (device, name, platform, relay_url) VALUES (?1, ?2, ?3, ?4)",
            params![blob(&self.me), name, platform.as_str(), relay],
        )?;
        tx.execute("DELETE FROM peer_addrs", [])?;
        rebuild_members(&tx, self.me, circle)?;
        tx.commit()?;
        Ok(circle)
    }

    // ------------------------------------------------------------ log

    /// Appends a new local operation: assigns the next sequence number and a
    /// fresh timestamp, signs, stores and applies it.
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

    /// Stores and applies verified operations received from a peer or the
    /// mailbox. Duplicates are ignored; order does not matter.
    pub fn ingest(&self, ops: &[Op], now_ms: u64) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = active_set(&tx)?;
        let mut outcome = Outcome::default();
        ingest_batch(&tx, self.me, ops, now_ms, &mut outcome)?;
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Version vector: for every author the highest sequence number held
    /// without gaps.
    pub fn version_vector(&self) -> Result<BTreeMap<DeviceId, u64>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT author, contig FROM vv")?;
        let rows = stmt.query_map([], |r| {
            Ok((device_from_row(r.get(0)?)?, r.get::<_, i64>(1)? as u64))
        })?;
        let mut map = BTreeMap::new();
        for row in rows {
            let (a, s) = row?;
            map.insert(a, s);
        }
        Ok(map)
    }

    /// Highest sequence number held for `author` (gaps allowed below it).
    pub fn max_seq(&self, author: &DeviceId) -> Result<u64> {
        let conn = self.lock()?;
        max_seq(&conn, author)
    }

    /// Every author with at least one stored operation and its highest
    /// sequence number.
    pub fn authors(&self) -> Result<Vec<(DeviceId, u64)>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT author, MAX(seq) FROM ops GROUP BY author")?;
        let rows = stmt.query_map([], |r| {
            Ok((device_from_row(r.get(0)?)?, r.get::<_, i64>(1)? as u64))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Operations of `author` with a sequence number above `after`, ascending.
    /// Stops after `limit` operations or once `max_bytes` of payload were
    /// collected (always returns at least one operation if there is one).
    pub fn ops_after(
        &self,
        author: &DeviceId,
        after: u64,
        limit: usize,
        max_bytes: usize,
    ) -> Result<Vec<Op>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT payload, sig FROM ops WHERE author = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let mut rows = stmt.query(params![blob(author), to_i64(after)?, limit as i64])?;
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

    /// All membership and device info operations in timestamp order. Sent
    /// first during catch-up so the receiver knows every author.
    pub fn membership_ops(&self) -> Result<Vec<Op>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT payload, sig FROM ops WHERE kind IN (?1, ?2, ?3) ORDER BY ts, author, seq",
        )?;
        let rows = stmt.query_map(
            params![
                OpKind::MemberAdd as i64,
                OpKind::MemberRemove as i64,
                OpKind::DeviceInfo as i64
            ],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?;
        let mut out = Vec::new();
        for row in rows {
            let (payload, sig) = row?;
            out.push(Op::from_stored(payload, sig)?);
        }
        Ok(out)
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
               WHERE t.target_author = i.author AND t.target_seq = i.seq) \
             FROM items i WHERE i.author = ?1 AND i.seq = ?2 AND i.kind = ?3",
            params![blob(&id.author), to_i64(id.seq)?, OpKind::File as i64],
            |r| {
                Ok(FileMeta {
                    name: r.get(0)?,
                    size: r.get::<_, i64>(1)? as u64,
                    rel_path: r.get(2)?,
                    deleted: r.get(3)?,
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

fn max_seq(conn: &Connection, author: &DeviceId) -> Result<u64> {
    let v: Option<i64> = conn.query_row(
        "SELECT MAX(seq) FROM ops WHERE author = ?1",
        [blob(author)],
        |r| r.get(0),
    )?;
    Ok(v.unwrap_or(0) as u64)
}

fn member_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MemberRow> {
    let relay: String = r.get(6)?;
    Ok(MemberRow {
        device: device_from_row(r.get(0)?)?,
        active: r.get(1)?,
        last_seq: r.get::<_, Option<i64>>(2)?.map(|v| v as u64),
        change_ts: r.get::<_, i64>(3)? as u64,
        name: r.get(4)?,
        platform: Platform::parse_lossy(&r.get::<_, String>(5)?),
        relay_url: (!relay.is_empty()).then_some(relay),
    })
}

const MEMBER_SELECT: &str =
    "SELECT device, active, last_seq, change_ts, name, platform, relay_url FROM members";

fn load_members(conn: &Connection) -> Result<Vec<MemberRow>> {
    let mut stmt = conn.prepare(&format!("{MEMBER_SELECT} ORDER BY name, device"))?;
    let rows = stmt.query_map([], member_from_row)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

fn load_member(conn: &Connection, device: &DeviceId) -> Result<Option<MemberRow>> {
    conn.query_row(
        &format!("{MEMBER_SELECT} WHERE device = ?1"),
        [blob(device)],
        member_from_row,
    )
    .optional()
    .map_err(Into::into)
}

fn member_names(conn: &Connection) -> Result<BTreeMap<DeviceId, String>> {
    Ok(load_members(conn)?
        .into_iter()
        .map(|m| (m.device, m.name))
        .collect())
}

fn active_set(conn: &Connection) -> Result<BTreeSet<DeviceId>> {
    Ok(load_members(conn)?
        .into_iter()
        .filter(|m| m.active)
        .map(|m| m.device)
        .collect())
}

/// Removes everything authored by other devices (used when the circle is
/// replaced). Files already saved on disk are not touched.
fn purge_foreign(tx: &Transaction<'_>, me: DeviceId) -> Result<()> {
    let me = blob(&me);
    tx.execute("DELETE FROM ops WHERE author != ?1", [me])?;
    tx.execute("DELETE FROM items WHERE author != ?1", [me])?;
    tx.execute("DELETE FROM files WHERE author != ?1", [me])?;
    tx.execute("DELETE FROM tombstones WHERE by_author != ?1", [me])?;
    tx.execute("DELETE FROM vv WHERE author != ?1", [me])?;
    Ok(())
}

enum AuthorStatus {
    Allowed,
    Unknown,
    Refused,
}

fn author_status(conn: &Connection, author: &DeviceId, seq: u64) -> Result<AuthorStatus> {
    Ok(match load_member(conn, author)? {
        Some(m) if m.active => AuthorStatus::Allowed,
        Some(m) => match m.last_seq {
            Some(last) if seq <= last => AuthorStatus::Allowed,
            _ => AuthorStatus::Refused,
        },
        None => AuthorStatus::Unknown,
    })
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
    let ts = clock.tick(hlc::wall_ms());
    save_hlc(tx, &clock)?;
    let seq = max_seq(tx, &me)? + 1;
    let op = Op::create(secret, seq, ts, body)?;
    if op.author != me {
        return Err(Error::InvalidState(
            "secret key does not belong to this store".into(),
        ));
    }
    let mut outcome = Outcome::default();
    if !insert_op(tx, &op)? {
        return Err(Error::Storage("sequence number already used".into()));
    }
    if let (OpBody::File { .. }, Some(src)) = (&op.body, source) {
        tx.execute(
            "INSERT OR REPLACE INTO files (author, seq, state, local_path, bytes_done, src_size, src_mtime_ns) \
             VALUES (?1, ?2, 'local', ?3, ?4, ?4, ?5)",
            params![
                blob(&me),
                to_i64(seq)?,
                path_to_text(&src.path)?,
                to_i64(src.size)?,
                src.mtime_ns
            ],
        )?;
    }
    apply_effects(tx, me, &op, &mut outcome)?;
    outcome.applied.push(op.clone());
    finish_outcome(tx, me, &before, &mut outcome)?;
    Ok((op, outcome))
}

/// Inserts an operation row; returns false when `(author, seq)` exists.
fn insert_op(tx: &Transaction<'_>, op: &Op) -> Result<bool> {
    let n = tx.execute(
        "INSERT OR IGNORE INTO ops (author, seq, ts, kind, payload, sig) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            blob(&op.author),
            to_i64(op.seq)?,
            to_i64(op.ts)?,
            op.kind() as i64,
            op.payload,
            op.signature
        ],
    )?;
    if n == 0 {
        return Ok(false);
    }
    // Advance the gap-free high-water mark.
    let contig: i64 = tx
        .query_row(
            "SELECT contig FROM vv WHERE author = ?1",
            [blob(&op.author)],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    if op.seq as i64 == contig + 1 {
        let mut next = contig + 1;
        let mut stmt = tx.prepare_cached("SELECT 1 FROM ops WHERE author = ?1 AND seq = ?2")?;
        while stmt.exists(params![blob(&op.author), next + 1])? {
            next += 1;
        }
        tx.execute(
            "INSERT INTO vv (author, contig) VALUES (?1, ?2) \
             ON CONFLICT (author) DO UPDATE SET contig = excluded.contig",
            params![blob(&op.author), next],
        )?;
    }
    Ok(true)
}

fn apply_effects(tx: &Transaction<'_>, me: DeviceId, op: &Op, outcome: &mut Outcome) -> Result<()> {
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
        } => {
            // Sizes beyond i64 cannot exist on any file system we support.
            let size = i64::try_from(*size).unwrap_or(i64::MAX);
            tx.execute(
                "INSERT OR IGNORE INTO items (author, seq, ts, kind, name, size, mime, batch_id, rel_path) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    blob(&op.author),
                    to_i64(op.seq)?,
                    to_i64(op.ts)?,
                    OpKind::File as i64,
                    name,
                    size,
                    mime,
                    batch_id,
                    rel_path
                ],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO files (author, seq, state) VALUES (?1, ?2, 'remote')",
                params![blob(&op.author), to_i64(op.seq)?],
            )?;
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
        OpBody::MemberAdd { .. } | OpBody::MemberRemove { .. } | OpBody::DeviceInfo { .. } => {
            let circle = circle_id(tx)?;
            rebuild_members(tx, me, circle)?;
        }
        OpBody::Unknown => {}
    }
    Ok(())
}

fn ingest_batch(
    tx: &Transaction<'_>,
    me: DeviceId,
    ops: &[Op],
    now_ms: u64,
    outcome: &mut Outcome,
) -> Result<()> {
    let mut clock = load_hlc(tx)?;
    let mut pending: Vec<&Op> = ops.iter().collect();
    loop {
        let mut progress = false;
        let mut next = Vec::new();
        for op in pending {
            if i64::try_from(op.ts).is_err() || i64::try_from(op.seq).is_err() {
                outcome.refused += 1;
                continue;
            }
            match author_status(tx, &op.author, op.seq)? {
                AuthorStatus::Allowed => {
                    if insert_op(tx, op)? {
                        clock.observe(op.ts, now_ms);
                        apply_effects(tx, me, op, outcome)?;
                        outcome.applied.push(op.clone());
                        progress = true;
                    }
                }
                AuthorStatus::Unknown => next.push(op),
                AuthorStatus::Refused => outcome.refused += 1,
            }
        }
        pending = next;
        if pending.is_empty() || !progress {
            break;
        }
    }
    outcome.deferred = pending.into_iter().cloned().collect();
    save_hlc(tx, &clock)?;
    Ok(())
}

/// Fills in the membership diff and drops results that a membership change
/// in the same batch invalidated.
fn finish_outcome(
    tx: &Transaction<'_>,
    me: DeviceId,
    before: &BTreeSet<DeviceId>,
    outcome: &mut Outcome,
) -> Result<()> {
    let touched_members = outcome.applied.iter().any(|op| {
        matches!(
            op.kind(),
            OpKind::MemberAdd | OpKind::MemberRemove | OpKind::DeviceInfo
        )
    });
    if !touched_members {
        return Ok(());
    }
    let after = active_set(tx)?;
    outcome.added_members = after.difference(before).copied().collect();
    outcome.removed_members = before.difference(&after).copied().collect();
    outcome.removed_self = before.contains(&me) && !after.contains(&me);
    outcome.members_changed = true;
    // A removal may have purged operations stored earlier in this batch.
    let mut still_there = Vec::with_capacity(outcome.applied.len());
    let mut stmt = tx.prepare_cached("SELECT 1 FROM ops WHERE author = ?1 AND seq = ?2")?;
    for op in outcome.applied.drain(..) {
        if stmt.exists(params![blob(&op.author), to_i64(op.seq)?])? {
            still_there.push(op);
        }
    }
    let kept: BTreeSet<ItemId> = still_there.iter().map(Op::id).collect();
    outcome.applied = still_there;
    outcome.new_items.retain(|id| kept.contains(id));
    outcome.new_files.retain(|id| kept.contains(id));
    Ok(())
}

#[derive(Clone)]
struct MemberState {
    active: bool,
    last_seq: Option<u64>,
    change_ts: u64,
    name: String,
    platform: String,
    relay_url: String,
}

/// Recomputes the `members` table from the baseline and the stored log.
///
/// The fold is deterministic for a given set of operations:
///
/// 1. Start with the baseline (the founder itself, or the member list of the
///    pairing snapshot); all of them are active.
/// 2. Walk every `MemberAdd` / `MemberRemove` of this circle in
///    `(timestamp, author, seq)` order. An operation only counts when its
///    author is an active member at that point of the walk.
/// 3. For every removed device, discard its operations above the `last_seq`
///    named by the removal (its own device excepted: a removed device keeps
///    its own log). If that discarded membership operations, walk again.
/// 4. Apply `DeviceInfo` operations last-writer-wins.
fn rebuild_members(tx: &Transaction<'_>, me: DeviceId, circle: CircleId) -> Result<()> {
    // Bounded: every extra round deletes at least one membership operation.
    for _round in 0..64 {
        let mut map: BTreeMap<DeviceId, MemberState> = BTreeMap::new();
        {
            let mut stmt = tx.prepare("SELECT device, name, platform, relay_url FROM baseline")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    device_from_row(r.get(0)?)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (device, name, platform, relay_url) = row?;
                map.insert(
                    device,
                    MemberState {
                        active: true,
                        last_seq: None,
                        change_ts: 0,
                        name,
                        platform,
                        relay_url,
                    },
                );
            }
        }
        {
            let mut stmt = tx.prepare(
                "SELECT payload, sig FROM ops WHERE kind IN (?1, ?2) ORDER BY ts, author, seq",
            )?;
            let rows = stmt.query_map(
                params![OpKind::MemberAdd as i64, OpKind::MemberRemove as i64],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )?;
            for row in rows {
                let (payload, sig) = row?;
                let op = Op::from_stored(payload, sig)?;
                let author_active = map.get(&op.author).is_some_and(|m| m.active);
                match op.body {
                    OpBody::MemberAdd {
                        circle: c,
                        device,
                        name,
                        platform,
                    } if c == circle && author_active => {
                        let entry = map.entry(device).or_insert_with(|| MemberState {
                            active: false,
                            last_seq: None,
                            change_ts: 0,
                            name: String::new(),
                            platform: String::new(),
                            relay_url: String::new(),
                        });
                        entry.active = true;
                        entry.last_seq = None;
                        entry.change_ts = op.ts;
                        if entry.name.is_empty() {
                            entry.name = name;
                            entry.platform = platform.as_str().to_string();
                        }
                    }
                    OpBody::MemberRemove {
                        circle: c,
                        device,
                        last_seq,
                    } if c == circle && author_active => {
                        let entry = map.entry(device).or_insert_with(|| MemberState {
                            active: false,
                            last_seq: None,
                            change_ts: 0,
                            name: device.short(),
                            platform: Platform::Cli.as_str().to_string(),
                            relay_url: String::new(),
                        });
                        entry.active = false;
                        entry.last_seq = Some(last_seq);
                        entry.change_ts = op.ts;
                    }
                    _ => {}
                }
            }
        }

        let mut purged_membership_ops = false;
        for (device, state) in &map {
            let (false, Some(last_seq)) = (state.active, state.last_seq) else {
                continue;
            };
            if *device == me {
                continue;
            }
            let last = i64::try_from(last_seq).unwrap_or(i64::MAX);
            let membership: i64 = tx.query_row(
                "SELECT COUNT(*) FROM ops WHERE author = ?1 AND seq > ?2 AND kind IN (?3, ?4)",
                params![
                    blob(device),
                    last,
                    OpKind::MemberAdd as i64,
                    OpKind::MemberRemove as i64
                ],
                |r| r.get(0),
            )?;
            let deleted = tx.execute(
                "DELETE FROM ops WHERE author = ?1 AND seq > ?2",
                params![blob(device), last],
            )?;
            if deleted > 0 {
                tx.execute(
                    "DELETE FROM items WHERE author = ?1 AND seq > ?2",
                    params![blob(device), last],
                )?;
                tx.execute(
                    "DELETE FROM files WHERE author = ?1 AND seq > ?2",
                    params![blob(device), last],
                )?;
                tx.execute(
                    "DELETE FROM tombstones WHERE by_author = ?1 AND by_seq > ?2",
                    params![blob(device), last],
                )?;
                tx.execute(
                    "UPDATE vv SET contig = MIN(contig, ?2) WHERE author = ?1",
                    params![blob(device), last],
                )?;
            }
            purged_membership_ops |= membership > 0;
        }
        if purged_membership_ops {
            continue;
        }

        {
            let mut stmt = tx
                .prepare("SELECT payload, sig FROM ops WHERE kind = ?1 ORDER BY ts, author, seq")?;
            let rows = stmt.query_map(params![OpKind::DeviceInfo as i64], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?;
            for row in rows {
                let (payload, sig) = row?;
                let op = Op::from_stored(payload, sig)?;
                if let (
                    OpBody::DeviceInfo {
                        name,
                        platform,
                        relay_url,
                    },
                    Some(entry),
                ) = (op.body, map.get_mut(&op.author))
                {
                    entry.name = name;
                    entry.platform = platform.as_str().to_string();
                    entry.relay_url = relay_url.unwrap_or_default();
                }
            }
        }

        tx.execute("DELETE FROM members", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO members (device, active, last_seq, change_ts, name, platform, relay_url) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (device, s) in &map {
            let name = if s.name.is_empty() {
                device.short()
            } else {
                s.name.clone()
            };
            stmt.execute(params![
                blob(device),
                s.active,
                s.last_seq.map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
                i64::try_from(s.change_ts).unwrap_or(i64::MAX),
                name,
                s.platform,
                s.relay_url
            ])?;
        }
        return Ok(());
    }
    Err(Error::Storage("membership did not converge".into()))
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
