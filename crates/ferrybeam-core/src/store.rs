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
    membership::{self, Add, Logs, Pin, Status, Tag, View, ZERO},
    op::{Op, OpBody, OpKind},
    proto,
    types::{
        CircleId, ConnState, DeviceId, FileItem, FileState, ItemContent, ItemId, Platform,
        TimelineItem,
    },
};

/// Layout of the database. Not released yet: an older layout is refused
/// (the user deletes the data directory); the upgrade from layout 4 below
/// is not used any more and goes in the clean-up before the release.
const SCHEMA_VERSION: i64 = 6;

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
-- Index of the membership operations of the current circle that are on the
-- held logs (the operations themselves are in `ops`).
CREATE TABLE mops (
    hash BLOB PRIMARY KEY,
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    removal INTEGER NOT NULL,
    auth BLOB NOT NULL,
    device BLOB NOT NULL,
    target BLOB
) WITHOUT ROWID;
CREATE INDEX mops_author ON mops (author, removal);
CREATE INDEX mops_target ON mops (target);
-- The cut-offs known per tag: at most two rows per tag (two different
-- cut-offs void it; whatever comes later changes nothing). `unit`: the
-- removal with the admissions that root its signer, when the removal is
-- not on a held log.
CREATE TABLE cuts (
    tag BLOB NOT NULL,
    cut_seq INTEGER NOT NULL,
    cut_hash BLOB NOT NULL,
    device BLOB NOT NULL,
    signer BLOB NOT NULL,
    removal BLOB NOT NULL,
    unit BLOB,
    PRIMARY KEY (tag, cut_seq, cut_hash)
) WITHOUT ROWID;
-- Tags this device has announced as removed in its own operations.
CREATE TABLE told (tag BLOB PRIMARY KEY) WITHOUT ROWID;
-- Tags a member announced as removed (see `Op::learned`) whose admission
-- is not on a held log here. Should the admission arrive later, the tag
-- does not count until a removal of it is known.
CREATE TABLE noted (tag BLOB PRIMARY KEY, author BLOB NOT NULL) WITHOUT ROWID;
CREATE INDEX noted_author ON noted (author);
-- Per author out of the circle: the state of the waiting area when the
-- chain to its cut-off was last found incomplete (no use looking again
-- before it changes).
CREATE TABLE walked (author BLOB PRIMARY KEY, n INTEGER NOT NULL, bytes INTEGER NOT NULL) WITHOUT ROWID;
-- Proof that a device signed two different operations for one position
-- (the lowest such position per device).
CREATE TABLE forks (
    author BLOB PRIMARY KEY,
    seq INTEGER NOT NULL,
    a_payload BLOB NOT NULL,
    a_sig BLOB NOT NULL,
    b_payload BLOB NOT NULL,
    b_sig BLOB NOT NULL
) WITHOUT ROWID;
-- Cut-offs whose chain is known not to continue the log held here.
CREATE TABLE dead_pins (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    hash BLOB NOT NULL,
    PRIMARY KEY (author, seq, hash)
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
    stored_ms INTEGER,
    exported_ms INTEGER,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
-- Members that received a file this device sent, from this device.
CREATE TABLE handed (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    peer BLOB NOT NULL,
    PRIMARY KEY (author, seq, peer)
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
    DELETE FROM pending_stats WHERE author = OLD.author AND author != x'' AND n <= 0;
END;
"#;

/// Layout 4 to 5: received files are kept inside the data directory
/// (`docs/design.md` 14.4). Partial downloads of layout 4 live in the old
/// download directory; they are discarded by `migrate_from_4`.
#[allow(dead_code)] // see SCHEMA_VERSION
const MIGRATE_4_TO_5: &str = r#"
ALTER TABLE files ADD COLUMN stored_ms INTEGER;
ALTER TABLE files ADD COLUMN exported_ms INTEGER;
CREATE TABLE handed (
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    peer BLOB NOT NULL,
    PRIMARY KEY (author, seq, peer)
) WITHOUT ROWID;
DELETE FROM settings WHERE key = 'download_dir';
"#;

/// Folder of the data directory that holds the files FerryBeam keeps
/// (received files, partial downloads, files handed over for sending).
pub const FILES_DIR: &str = "files";

/// Translates between the paths the node works with (absolute) and what the
/// database stores: files under `<data_dir>/files/` are stored relative to
/// the data directory with `/` separators, so they are found again when the
/// whole data directory moves (an iOS update moves the app container);
/// anything else is stored as the absolute path it is.
#[derive(Clone, Debug)]
pub(crate) struct PathCodec {
    root: PathBuf,
}

impl PathCodec {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Text stored for `path`.
    pub(crate) fn encode(&self, path: &Path) -> Result<String> {
        if let Some(rel) = self.relative(path) {
            return Ok(rel);
        }
        path_to_text(path)
    }

    /// `path` relative to the data directory, when it is inside `files/`.
    fn relative(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.root).ok()?;
        let mut parts = Vec::new();
        for c in rel.components() {
            match c {
                std::path::Component::Normal(part) => parts.push(part.to_str()?),
                _ => return None,
            }
        }
        (parts.len() >= 2 && parts[0] == FILES_DIR && parts.iter().all(|p| valid_part(p)))
            .then(|| parts.join("/"))
    }

    /// Path for stored text. `None` when relative text is malformed (such a
    /// file counts as missing; nothing outside the data directory is ever
    /// derived from relative text).
    pub(crate) fn decode(&self, text: &str) -> Option<PathBuf> {
        if Path::new(text).is_absolute() {
            return Some(PathBuf::from(text));
        }
        let mut path = self.root.clone();
        let mut count = 0;
        for part in text.split('/') {
            if !valid_part(part) || (count == 0 && part != FILES_DIR) {
                return None;
            }
            count += 1;
            path.push(part);
        }
        // `files/<something>`: never the data directory or `files/` itself.
        (count >= 2).then_some(path)
    }
}

/// One segment of a stored relative path.
fn valid_part(part: &str) -> bool {
    !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\', ':', '\0'])
}

/// True when stored path text is relative to the data directory.
fn is_internal_text(text: &str) -> bool {
    !Path::new(text).is_absolute()
}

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
    /// `local_path` is a file FerryBeam keeps (under `<data_dir>/files/`).
    pub internal: bool,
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
    /// When the internal copy appeared (Unix milliseconds).
    pub stored_ms: Option<u64>,
    /// When the file was last exported (Unix milliseconds).
    pub exported_ms: Option<u64>,
}

/// A file item with a local copy, see [`Store::stored_files`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    /// Item id.
    pub id: ItemId,
    /// `Done` or `Local`.
    pub state: FileState,
    /// The local copy (`None` when the stored text is malformed).
    pub path: Option<PathBuf>,
    /// The copy is kept by FerryBeam (under `files/`).
    pub internal: bool,
    /// Size recorded for the copy.
    pub size: u64,
    /// When the internal copy appeared.
    pub stored_ms: Option<u64>,
    /// When it was last exported.
    pub exported_ms: Option<u64>,
    /// The item is deleted (tombstone).
    pub deleted: bool,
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
    /// The operations of [`Store::membership_tail`] changed: peers have to
    /// get them again.
    pub tail_changed: bool,
    /// Members that were just found to have signed two different
    /// operations for one position.
    pub forked: Vec<DeviceId>,
    /// An operation of a member waits for a removal its author knew of
    /// (see `Op::learned`): the certificate has to be fetched.
    pub gated: bool,
}

impl Outcome {
    /// True when nothing was stored.
    pub fn is_noop(&self) -> bool {
        self.applied.is_empty()
    }

    /// Adds what a later step of the same transaction changed.
    fn absorb(&mut self, other: Outcome) {
        self.applied.extend(other.applied);
        self.new_items.extend(other.new_items);
        self.new_files.extend(other.new_files);
        self.deleted.extend(other.deleted);
        self.members_changed |= other.members_changed;
        self.added_members.extend(other.added_members);
        self.removed_members.extend(other.removed_members);
        self.removed_self |= other.removed_self;
        self.tail_changed |= other.tail_changed;
        self.forked.extend(other.forked);
    }
}

fn blob(id: &DeviceId) -> &[u8] {
    id.as_bytes().as_slice()
}

fn to_i64(v: u64) -> Result<i64> {
    i64::try_from(v).map_err(|_| Error::Protocol("number out of range".into()))
}

/// Upgrades a layout 4 database (see `MIGRATE_4_TO_5`). Partial downloads
/// recorded by layout 4 are in the old download directory: they are deleted
/// and those downloads start over inside the data directory. Completed
/// files stay where they are and count as files outside FerryBeam.
#[allow(dead_code)] // see SCHEMA_VERSION
fn migrate_from_4(conn: &mut Connection) -> Result<()> {
    let parts: Vec<String> = {
        let mut stmt = conn.prepare("SELECT part_path FROM files WHERE part_path IS NOT NULL")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let tx = conn.transaction()?;
    tx.execute_batch(MIGRATE_4_TO_5)?;
    tx.execute(
        "UPDATE files SET part_path = NULL, bytes_done = 0 WHERE part_path IS NOT NULL",
        [],
    )?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    for part in parts {
        let part = Path::new(&part);
        if part.is_absolute() && part.extension().is_some_and(|e| e == "fbpart") {
            let _ = std::fs::remove_file(part);
        }
    }
    tracing::info!("database upgraded from layout 4 to 5");
    Ok(())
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
    paths: PathCodec,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("me", &self.me).finish()
    }
}

impl Store {
    /// Opens (creating if needed) the database at `path` for device `me`.
    /// The directory holding the database is the data directory: stored
    /// paths under its `files/` folder are relative to it.
    pub fn open(path: &Path, me: DeviceId) -> Result<Self> {
        let conn = Connection::open(path)?;
        let root = path
            .parent()
            .map(std::path::absolute)
            .transpose()?
            .unwrap_or_default();
        Self::init(conn, me, root)
    }

    /// In-memory database, for tests.
    pub fn open_in_memory(me: DeviceId) -> Result<Self> {
        Self::init(Connection::open_in_memory()?, me, std::env::temp_dir())
    }

    fn init(mut conn: Connection, me: DeviceId, root: PathBuf) -> Result<Self> {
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
            paths: PathCodec::new(root),
        })
    }

    /// The data directory (absolute).
    pub fn root(&self) -> &Path {
        &self.paths.root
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
        if let Some(bytes) = meta_get(&conn, "join_op")? {
            use prost::Message;
            return Ok(proto::SignedOp::decode(bytes.as_slice()).ok());
        }
        let Some(tag) = meta_get(&conn, "my_auth")? else {
            return Ok(None);
        };
        let Some(add) = held_add(&conn, &to_tag(&tag)?)? else {
            return Ok(None);
        };
        Ok(op_row(&conn, &add.author, add.seq)?.map(|op| op.to_signed()))
    }

    /// The device this one is joining through, while it has not yet
    /// fetched the logs that show its own admission.
    pub fn joining(&self) -> Result<Option<DeviceId>> {
        let conn = self.lock()?;
        joining(&conn)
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

    /// What shows that `device` is not a member: the certificates of the
    /// removals of its tags and of the tags its admission depends on
    /// (`proof` is the admission it presented, if any), and the proofs of
    /// forks of the devices involved. Handed to a device that is refused.
    pub fn rejection_proofs(&self, device: &DeviceId, proof: Option<&Op>) -> Result<Vec<Vec<Op>>> {
        let conn = self.lock()?;
        explain(&conn, device, proof)
    }

    /// What this device presents when it connects: the certificates of
    /// the removals it signed in the current circle that decided
    /// something (a peer which considers this device removed sees them all
    /// the same). While it is leaving (it left, or found itself removed):
    /// also its removal of itself and everything that shows why it is out,
    /// so that what only it may know reaches the members before it goes.
    pub fn own_removals(&self) -> Result<Vec<Vec<Op>>> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        let leaving = meta_get(&conn, "leaving")?.is_some();
        // While leaving, what shows why this device is out comes first:
        // it must not be what a limit cuts off.
        let mut groups = Vec::new();
        if leaving {
            groups = explain(&conn, &self.me, None)?;
        }
        let mut rows = load_cut_rows(&conn)?;
        rows.sort_by_key(|row| row.device != self.me);
        for row in rows {
            if row.signer == self.me && (row.device != self.me || leaving) {
                let group = build_unit(&conn, &circle, &row)?;
                if !groups.contains(&group) {
                    groups.push(group);
                }
            }
        }
        let mut out = Vec::new();
        let mut bytes = 0usize;
        for group in groups {
            bytes += group.iter().map(Op::wire_len).sum::<usize>();
            if bytes > MAX_OWN_REMOVALS_BYTES {
                break;
            }
            out.push(group);
        }
        Ok(out)
    }

    /// What a joining device is told by its host.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let conn = self.lock()?;
        Ok(Snapshot {
            circle: circle_id(&conn)?,
            founder: founder(&conn)?,
            names: load_members(&conn)?
                .into_iter()
                .map(|m| (m.device, m.name, m.platform, m.relay_url))
                .collect(),
        })
    }

    /// Enters the circle described by `snapshot` through `host`, which
    /// signed `add_op` for this device. Nothing this device holds is
    /// deleted; its own log continues and syncs into the new circle.
    ///
    /// The device is not a member in its own view yet: admissions count
    /// only on the verified logs of their signers, and it holds none of
    /// those logs. It syncs with `host` (see [`Store::joining`]) until the
    /// logs it fetched show its own admission.
    pub fn begin_join(
        &self,
        snapshot: &Snapshot,
        add_op: &Op,
        host: DeviceId,
        now_ms: u64,
    ) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = Before::load(&tx)?;
        meta_set(&tx, "circle_id", snapshot.circle.as_bytes())?;
        meta_set(&tx, "founder", snapshot.founder.as_bytes())?;
        clear_circle_state(&tx)?;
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
        // Where the logs stood, in case the join fails (`rollback_join`).
        let mut base = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT author, contig FROM chains")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let author: Vec<u8> = row.get(0)?;
                if author.len() == 32 {
                    base.extend_from_slice(&author);
                    base.extend_from_slice(&row.get::<_, i64>(1)?.to_be_bytes());
                }
            }
        }
        meta_set(&tx, "join_base", &base)?;
        meta_set(&tx, "joining", host.as_bytes())?;
        meta_set(&tx, "join_tag", &add_op.hash)?;
        {
            use prost::Message;
            meta_set(&tx, "join_op", &add_op.to_signed().encode_to_vec())?;
        }
        // Whatever this device already holds of that circle counts.
        reindex_committed(&tx, &snapshot.circle)?;
        evaluate_members(&tx, self.me)?;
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
        clear_circle_state(&tx)?;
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
        let source = source.map(|s| self.encoded_source(s)).transpose()?;
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body, source.as_ref())?;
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
            let source = source.map(|s| self.encoded_source(&s)).transpose()?;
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
        let circle = circle_id(&tx)?;
        let auth = my_auth(&tx)?;
        let view = membership_state(&tx, &circle)?;
        if view
            .tags
            .get(&auth)
            .is_none_or(|i| i.depth >= membership::MAX_DEPTH)
        {
            return Err(Error::InvalidState(
                "this device cannot admit others (not a member yet, or the chain of admissions is too long)".into(),
            ));
        }
        let body = OpBody::MemberAdd {
            circle,
            device,
            name: name.to_string(),
            platform,
            auth,
        };
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body, None)?;
        tx.commit()?;
        Ok((op, outcome))
    }

    /// Removes `device` from the circle. One removal is signed for every
    /// tag of the device that is live.
    ///
    /// The cut-off is the part of the device's log this device has verified
    /// without gaps. Whatever the device signs beyond it will never count,
    /// and neither will anybody it admitted beyond it.
    pub fn append_member_remove(
        &self,
        secret: &SecretKey,
        device: DeviceId,
    ) -> Result<(Vec<Op>, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let done = remove_in_tx(&tx, self.me, secret, device)?;
        tx.commit()?;
        Ok(done)
    }

    /// Leaves the circle: signs the removal of this device (the cut-off is
    /// that operation itself) and enters the *leaving* state. The device
    /// stays in the old circle, and goes on connecting to its members,
    /// until one of them has the removal; then [`Store::reset_to_solo`]
    /// ends it.
    pub fn begin_leave(&self, secret: &SecretKey) -> Result<(Vec<Op>, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        meta_set(&tx, "leaving", &[1])?;
        let done = remove_in_tx(&tx, self.me, secret, self.me)?;
        tx.commit()?;
        Ok(done)
    }

    /// This device's removals of itself in the current circle.
    pub fn own_leave_ops(&self) -> Result<Vec<Op>> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        let mut out = Vec::new();
        for row in load_cut_rows(&conn)? {
            if row.signer == self.me && row.device == self.me {
                if let Some(op) = build_unit(&conn, &circle, &row)?.pop() {
                    out.push(op);
                }
            }
        }
        Ok(out)
    }

    /// A member refused this device and handed it `removals` (hashes of
    /// the removals in its explanation). True when one of them is a removal
    /// this device itself holds as a reason for being out: the member has
    /// recorded it.
    pub fn farewell_delivered(&self, removals: &[Tag]) -> Result<bool> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        for group in explain(&conn, &self.me, None)? {
            if let Some(last) = group.last() {
                if last.as_removal(&circle).is_some() && removals.contains(&last.hash) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// A member whose next operation links to its log held here but
    /// cannot be applied (it waits for a removal, or the member announced
    /// too many tags that do not exist).
    pub fn stalled_author(&self) -> Result<Option<DeviceId>> {
        let conn = self.lock()?;
        for m in load_members(&conn)? {
            if m.active && m.device != self.me && has_pending(&conn, &m.device)? {
                let (contig, tip) = chain_of(&conn, &m.device)?;
                let waiting = conn
                    .prepare_cached(
                        "SELECT 1 FROM pending WHERE author = ?1 AND seq = ?2 AND prev = ?3",
                    )?
                    .exists(params![
                        blob(&m.device),
                        to_i64(contig + 1)?,
                        tip.as_slice()
                    ])?;
                if waiting {
                    return Ok(Some(m.device));
                }
            }
        }
        Ok(None)
    }

    /// The tags of `device` on the held logs (the founder's: the genesis
    /// tag).
    pub fn tags_of(&self, device: &DeviceId) -> Result<Vec<Tag>> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        Ok(membership_state(&conn, &circle)?
            .tags
            .into_iter()
            .filter(|(_, i)| i.device == *device)
            .map(|(t, _)| t)
            .collect())
    }

    /// Undoes what a join that failed brought in: the operations of other
    /// devices received since [`Store::begin_join`] (they are not content
    /// the user held before). This device's own log is untouched.
    pub fn rollback_join(&self) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let Some(base) = meta_get(&tx, "join_base")? else {
            return Ok(());
        };
        let mut keep: BTreeMap<Vec<u8>, i64> = BTreeMap::new();
        for entry in base.as_chunks::<40>().0 {
            let mut seq = [0u8; 8];
            seq.copy_from_slice(&entry[32..]);
            keep.insert(entry[..32].to_vec(), i64::from_be_bytes(seq));
        }
        let mut authors: Vec<Vec<u8>> = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT author FROM chains")?;
            let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
            for row in rows {
                authors.push(row?);
            }
        }
        for author in authors {
            if author.as_slice() == blob(&self.me) {
                continue;
            }
            let upto = keep.get(&author).copied().unwrap_or(0);
            // A file of it that was (partly) downloaded meanwhile is kept,
            // and so is everything of that author: nothing on disk is lost.
            let fetched = tx
                .prepare_cached(
                    "SELECT 1 FROM files WHERE author = ?1 AND seq > ?2 AND (local_path IS NOT NULL OR part_path IS NOT NULL) LIMIT 1",
                )?
                .exists(params![author, upto])?;
            if fetched {
                continue;
            }
            for sql in [
                "DELETE FROM ops WHERE author = ?1 AND seq > ?2",
                "DELETE FROM items WHERE author = ?1 AND seq > ?2",
                "DELETE FROM files WHERE author = ?1 AND seq > ?2",
                "DELETE FROM tombstones WHERE by_author = ?1 AND by_seq > ?2",
            ] {
                tx.execute(sql, params![author, upto])?;
            }
            let tip: Option<Vec<u8>> = tx
                .query_row(
                    "SELECT hash FROM ops WHERE author = ?1 AND seq = ?2",
                    params![author, upto],
                    |r| r.get(0),
                )
                .optional()?;
            match tip {
                Some(tip) if upto > 0 => {
                    tx.execute(
                        "UPDATE chains SET contig = ?2, tip = ?3 WHERE author = ?1",
                        params![author, upto, tip],
                    )?;
                }
                _ => {
                    tx.execute("DELETE FROM chains WHERE author = ?1", [&author])?;
                }
            }
        }
        tx.execute("DELETE FROM pending", [])?;
        tx.execute("DELETE FROM meta WHERE key = 'join_base'", [])?;
        tx.commit()?;
        Ok(())
    }

    /// True between [`Store::begin_leave`] (or a contested cut-off) and
    /// the reset that ends it.
    pub fn leaving(&self) -> Result<bool> {
        let conn = self.lock()?;
        Ok(meta_get(&conn, "leaving")?.is_some())
    }

    /// This device found itself out of the circle. It enters the leaving
    /// state: it stays connected until a member has taken what it presents
    /// (see [`Store::own_removals`]), because it may be the only one that
    /// holds what put it out.
    ///
    /// If it was removed with a cut-off that is not on its own log (beyond
    /// its end, or with another hash there), nobody else can tell whether
    /// that cut-off is merely not synced yet, and the devices this one
    /// admitted would stay undecided. This device knows: it signs a removal
    /// of its own tag, which voids the tag for everybody. Returns whether
    /// it did that.
    pub fn farewell(&self, secret: &SecretKey) -> Result<bool> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let circle = circle_id(&tx)?;
        let view = membership_state(&tx, &circle)?;
        let (contig, _) = chain_of(&tx, &self.me)?;
        meta_set(&tx, "leaving", &[1])?;
        let mut contested = false;
        for (tag, info) in &view.tags {
            let membership::TagState::Cut { seq, hash } = info.state else {
                continue;
            };
            if info.device != self.me
                || (contig >= seq && hash_at(&tx, &self.me, seq)? == Some(hash))
            {
                continue;
            }
            let body = OpBody::MemberRemove {
                circle,
                device: self.me,
                auth: *tag,
                tags: vec![*tag],
                cutoff_seq: 0,
                cutoff_hash: ZERO,
            };
            append_in_tx(&tx, self.me, secret, body, None)?;
            contested = true;
        }
        evaluate_members(&tx, self.me)?;
        tx.commit()?;
        Ok(contested)
    }

    /// Stores and applies verified operations received from a peer or the
    /// mailbox. Duplicates are ignored; order does not matter: operations
    /// that cannot be linked to their author's log yet wait until they can.
    pub fn ingest(&self, ops: &[Op], now_ms: u64) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = Before::load(&tx)?;
        let mut outcome = Outcome::default();
        let circle = circle_id(&tx)?;
        let mut dirty = false;
        // Two different operations for one position in the same batch.
        let mut positions: BTreeMap<(DeviceId, u64), &Op> = BTreeMap::new();
        for op in ops {
            if let Some(other) = positions.insert((op.author, op.seq), op) {
                dirty |= record_fork(&tx, other, op, &mut outcome)?;
            }
        }
        for op in ops {
            ingest_one(&tx, self.me, &circle, op, now_ms, &mut outcome, &mut dirty)?;
        }
        // A removal that is not on a held log counts if the batch brings
        // the admissions that root its signer (a certificate).
        for op in ops {
            if matches!(op.body, OpBody::MemberRemove { .. }) {
                dirty |= accept_cut(&tx, &circle, op, Some(ops))?;
            }
        }
        if dirty {
            evaluate_members(&tx, self.me)?;
        }
        settle(&tx, self.me, now_ms, &mut outcome)?;
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Takes in removal certificates (a removal preceded by the admissions
    /// that root its signer) and proofs of forks (two operations one
    /// device signed for one position), one group each. Nothing of it
    /// enters a log or the waiting area.
    pub fn ingest_groups(&self, groups: &[Vec<Op>], now_ms: u64) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = Before::load(&tx)?;
        let mut outcome = Outcome::default();
        let circle = circle_id(&tx)?;
        let mut dirty = false;
        for group in groups {
            match group.as_slice() {
                [a, b] if a.author == b.author && a.seq == b.seq => {
                    dirty |= record_fork(&tx, a, b, &mut outcome)?;
                }
                [.., last] => dirty |= accept_cut(&tx, &circle, last, Some(group))?,
                [] => {}
            }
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
    /// each log is held without gaps. For devices that are out only the
    /// part up to their cut-off counts, and only on the chain the cut-off
    /// names.
    pub fn version_vector(&self) -> Result<BTreeMap<DeviceId, u64>> {
        let conn = self.lock()?;
        version_vector(&conn)
    }

    /// The version vector with the hash each log has at its position.
    pub fn version_tips(&self) -> Result<Vec<(DeviceId, u64, Tag)>> {
        let conn = self.lock()?;
        let mut out = Vec::new();
        for (device, seq) in version_vector(&conn)? {
            let tip = hash_at(&conn, &device, seq)?.unwrap_or(ZERO);
            out.push((device, seq, tip));
        }
        Ok(out)
    }

    /// A peer says the log of `author` has `tip` at `seq`. If this device
    /// holds another operation there, returns it: together with the
    /// peer's, it proves that `author` signed two.
    pub fn tip_conflict(&self, author: &DeviceId, seq: u64, tip: &Tag) -> Result<Option<Op>> {
        let conn = self.lock()?;
        if seq == 0 || chain_of(&conn, author)?.0 < seq {
            return Ok(None);
        }
        match op_row(&conn, author, seq)? {
            Some(op) if op.hash != *tip => Ok(Some(op)),
            _ => Ok(None),
        }
    }

    /// Length of the verified, gap-free log held for `author`.
    pub fn max_seq(&self, author: &DeviceId) -> Result<u64> {
        let conn = self.lock()?;
        Ok(chain_of(&conn, author)?.0)
    }

    /// The devices of the current circle with the highest sequence number
    /// of their log that may be sent to peers (the cut-off for devices that
    /// are out, once the log held here is known to be the one it names).
    pub fn authors(&self) -> Result<Vec<(DeviceId, u64)>> {
        let conn = self.lock()?;
        authors(&conn)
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

    /// What every device needs to reach the same member list besides the
    /// logs: the certificate of every removal that decides the state of a
    /// tag (at most two per tag), and the proofs of forks. One group each;
    /// a group is passed on whole or not at all.
    pub fn membership_tail(&self) -> Result<Vec<Vec<Op>>> {
        let conn = self.lock()?;
        let circle = circle_id(&conn)?;
        let mut out = Vec::new();
        for row in load_cut_rows(&conn)? {
            out.push(build_unit(&conn, &circle, &row)?);
        }
        for (a, b) in load_forks(&conn)? {
            out.push(vec![a, b]);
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
        let map = |r: &rusqlite::Row<'_>| item_from_row(r, &self.me, &names, &self.paths);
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
            item_from_row(r, &self.me, &names, &self.paths)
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
             relay_choice, error, stored_ms, exported_ms FROM files WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?],
            |r| file_from_row(r, *id, &self.paths),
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
                r.get::<_, String>(2)?,
            ))
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, text)| {
                let path = self.paths.decode(&text).unwrap_or_default();
                (id, path)
            })
            .collect())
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
        let part = part.map(|p| self.paths.encode(p)).transpose()?;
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
        let path = self.paths.encode(path)?;
        let stored = is_internal_text(&path).then(|| hlc::wall_ms() as i64);
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET state = 'done', error = NULL, error_code = NULL, local_path = ?3, part_path = NULL, \
             bytes_done = ?4, src_size = ?4, src_mtime_ns = ?5, hash = ?6, done_path = ?7, \
             stored_ms = ?8, exported_ms = NULL WHERE author = ?1 AND seq = ?2",
            params![
                blob(&id.author),
                to_i64(id.seq)?,
                path,
                to_i64(size)?,
                mtime_ns,
                hash.as_slice(),
                (via != ConnState::Offline).then(|| via.as_str()),
                stored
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

    // ------------------------------------------------------------ stored files

    /// `source` with its path in the stored form (relative when inside
    /// `files/`).
    fn encoded_source(&self, source: &LocalSource) -> Result<LocalSource> {
        Ok(LocalSource {
            path: PathBuf::from(self.paths.encode(&source.path)?),
            size: source.size,
            mtime_ns: source.mtime_ns,
        })
    }

    /// Records an export of the local copies of `ids` (items without a local
    /// copy are skipped). Returns the items that were updated.
    pub fn set_exported(&self, ids: &[ItemId], now_ms: u64) -> Result<Vec<ItemId>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let mut done = Vec::new();
        for id in ids {
            let n = tx.execute(
                "UPDATE files SET exported_ms = ?3 WHERE author = ?1 AND seq = ?2 \
                 AND state IN ('done', 'local') AND local_path IS NOT NULL",
                params![blob(&id.author), to_i64(id.seq)?, to_i64(now_ms)?],
            )?;
            if n > 0 {
                done.push(*id);
            }
        }
        tx.commit()?;
        Ok(done)
    }

    /// Forgets the local copy of an item and sets its state (`Remote` for a
    /// received file, `SourceUnavailable` for one this device sent).
    pub fn clear_local_copy(&self, id: &ItemId, state: FileState) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE files SET state = ?3, local_path = NULL, stored_ms = NULL, exported_ms = NULL, \
             error = NULL, error_code = NULL, done_path = NULL, bytes_done = 0 \
             WHERE author = ?1 AND seq = ?2",
            params![blob(&id.author), to_i64(id.seq)?, state.as_str()],
        )?;
        Ok(())
    }

    /// Notes that `peer` received the whole file `id` from this device.
    pub fn record_handed(&self, id: &ItemId, peer: &DeviceId) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT OR IGNORE INTO handed (author, seq, peer) VALUES (?1, ?2, ?3)",
            params![blob(&id.author), to_i64(id.seq)?, blob(peer)],
        )?;
        Ok(())
    }

    /// Members that received the file `id` from this device.
    pub fn handed(&self, id: &ItemId) -> Result<BTreeSet<DeviceId>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT peer FROM handed WHERE author = ?1 AND seq = ?2")?;
        let rows = stmt.query_map(params![blob(&id.author), to_i64(id.seq)?], |r| {
            device_from_row(r.get(0)?)
        })?;
        rows.collect::<rusqlite::Result<BTreeSet<_>>>()
            .map_err(Into::into)
    }

    /// Every file item with a local copy (`Done` or `Local`), deleted or not.
    pub fn stored_files(&self) -> Result<Vec<StoredFile>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT f.author, f.seq, f.state, f.local_path, f.src_size, f.stored_ms, f.exported_ms, \
             EXISTS (SELECT 1 FROM tombstones t WHERE t.target_author = f.author AND t.target_seq = f.seq) \
             FROM files f WHERE f.local_path IS NOT NULL AND f.state IN ('done', 'local')",
        )?;
        let rows = stmt.query_map([], |r| {
            let text: String = r.get(3)?;
            Ok(StoredFile {
                id: ItemId::new(device_from_row(r.get(0)?)?, r.get::<_, i64>(1)? as u64),
                state: FileState::parse(&r.get::<_, String>(2)?),
                path: self.paths.decode(&text),
                internal: is_internal_text(&text),
                size: r.get::<_, Option<i64>>(4)?.unwrap_or(0) as u64,
                stored_ms: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
                exported_ms: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
                deleted: r.get(7)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Paths of every local copy and partial download of items that are not
    /// deleted (what the orphan sweep must keep).
    pub fn live_paths(&self) -> Result<Vec<PathBuf>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT f.local_path, f.part_path FROM files f WHERE NOT EXISTS \
             (SELECT 1 FROM tombstones t WHERE t.target_author = f.author AND t.target_seq = f.seq) \
             AND (f.local_path IS NOT NULL OR f.part_path IS NOT NULL)",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (a, b) = row?;
            out.extend(
                a.iter()
                    .chain(b.iter())
                    .filter_map(|t| self.paths.decode(t)),
            );
        }
        Ok(out)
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
    i.batch_id, i.rel_path, f.state, f.local_path, f.bytes_done, f.error, f.error_code, f.done_path, \
    f.stored_ms, f.exported_ms \
    FROM items i LEFT JOIN files f ON f.author = i.author AND f.seq = i.seq";

fn item_from_row(
    r: &rusqlite::Row<'_>,
    me: &DeviceId,
    names: &BTreeMap<DeviceId, String>,
    paths: &PathCodec,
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

fn file_from_row(
    r: &rusqlite::Row<'_>,
    id: ItemId,
    paths: &PathCodec,
) -> rusqlite::Result<FileRow> {
    let hash: Option<Vec<u8>> = r.get(6)?;
    let local: Option<String> = r.get(1)?;
    Ok(FileRow {
        id,
        state: FileState::parse(&r.get::<_, String>(0)?),
        local_path: local.as_deref().and_then(|t| paths.decode(t)),
        internal: local.as_deref().is_some_and(is_internal_text),
        part_path: r
            .get::<_, Option<String>>(2)?
            .and_then(|t| paths.decode(&t)),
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
        stored_ms: r.get::<_, Option<i64>>(9)?.map(|v| v as u64),
        exported_ms: r.get::<_, Option<i64>>(10)?.map(|v| v as u64),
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

/// Most payload bytes of own removals sent in a hello.
const MAX_OWN_REMOVALS_BYTES: usize = 128 * 1024;

/// See [`Store::rejection_proofs`].
fn explain(conn: &Connection, device: &DeviceId, proof: Option<&Op>) -> Result<Vec<Vec<Op>>> {
    let circle = circle_id(conn)?;
    let view = membership_state(conn, &circle)?;
    let founder = founder(conn)?;
    let genesis = membership::genesis_tag(&circle, &founder);
    let mut tags: BTreeSet<Tag> = BTreeSet::new();
    let mut start: Vec<Tag> = view
        .tags
        .iter()
        .filter(|(_, i)| i.device == *device)
        .map(|(t, _)| *t)
        .collect();
    let mut fork = None;
    if let Some(add) = proof.and_then(|op| op.as_add(&circle)) {
        start.push(add.auth);
        // The operation held at the position of the presented admission,
        // if it is another one: proof of a fork.
        if let Some(ours) = op_row(conn, &add.author, add.seq)? {
            if ours.hash != add.hash {
                if let Some(theirs) = proof {
                    fork = Some(vec![ours, theirs.clone()]);
                }
            }
        }
    }
    for mut at in start {
        for _ in 0..=membership::MAX_DEPTH {
            if !tags.insert(at) || at == genesis {
                break;
            }
            match held_add(conn, &at)? {
                Some(add) => at = add.auth,
                None => break,
            }
        }
    }
    let mut out: Vec<Vec<Op>> = fork.into_iter().collect();
    let mut owners: BTreeSet<DeviceId> = BTreeSet::new();
    let mut rows = load_cut_rows(conn)?;
    // What concerns the device itself comes first.
    rows.sort_by_key(|row| row.device != *device);
    for row in rows {
        if tags.contains(&row.tag) {
            owners.insert(row.device);
            out.push(build_unit(conn, &circle, &row)?);
        }
    }
    for (a, b) in load_forks(conn)? {
        if owners.contains(&a.author) {
            out.push(vec![a, b]);
        }
    }
    Ok(out)
}

/// See [`Store::append_member_remove`].
fn remove_in_tx(
    tx: &Transaction<'_>,
    me: DeviceId,
    secret: &SecretKey,
    device: DeviceId,
) -> Result<(Vec<Op>, Outcome)> {
    let circle = circle_id(tx)?;
    let view = membership_state(tx, &circle)?;
    // Only tags that are not removed yet: a second, different cut-off
    // would void what the device did before the first.
    let tags = view.live_tags(&device);
    if tags.is_empty() {
        return Err(Error::NotMember);
    }
    let auth = my_auth(tx)?;
    let mut ops = Vec::with_capacity(tags.len());
    let mut total = Outcome::default();
    for tag in tags {
        let (cutoff_seq, cutoff_hash) = if device == me {
            // A device that leaves cuts itself at the removal itself.
            (0, ZERO)
        } else {
            chain_of(tx, &device)?
        };
        let body = OpBody::MemberRemove {
            circle,
            device,
            auth,
            tags: vec![tag],
            cutoff_seq,
            cutoff_hash,
        };
        let (op, outcome) = append_in_tx(tx, me, secret, body, None)?;
        ops.push(op);
        total.absorb(outcome);
    }
    if device != me && membership_state(tx, &circle)?.is_member(&device) {
        return Err(Error::InvalidState(
            "the device is still a member after the removal".into(),
        ));
    }
    Ok((ops, total))
}

/// See [`Store::joining`].
fn joining(conn: &Connection) -> Result<Option<DeviceId>> {
    Ok(meta_get(conn, "joining")?.and_then(|b| DeviceId::from_slice(&b).ok()))
}

/// Forgets everything that belongs to the circle being left (not the logs).
fn clear_circle_state(tx: &Transaction<'_>) -> Result<()> {
    for table in [
        "mops",
        "cuts",
        "told",
        "noted",
        "walked",
        "forks",
        "dead_pins",
        "members",
        "peer_addrs",
    ] {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    tx.execute(
        "DELETE FROM meta WHERE key IN ('joining', 'join_tag', 'join_op', 'join_base', 'my_auth', 'leaving')",
        [],
    )?;
    Ok(())
}

/// See [`Store::version_vector`].
fn version_vector(conn: &Connection) -> Result<BTreeMap<DeviceId, u64>> {
    let mut map = BTreeMap::new();
    for m in load_members(conn)? {
        let (contig, _) = chain_of(conn, &m.device)?;
        if m.active {
            map.insert(m.device, contig);
        } else if let Some((cut_seq, cut_hash)) = m.cutoff {
            let have = match pin_state(conn, &m.device, cut_seq, &cut_hash)? {
                Pin::Confirmed => cut_seq,
                // Whoever holds the right chain sends it from the start;
                // the first operation that differs is the proof of a fork.
                Pin::Contradicted => 0,
                Pin::Open => contig,
            };
            map.insert(m.device, have);
        }
    }
    Ok(map)
}

/// See [`Store::authors`].
fn authors(conn: &Connection) -> Result<Vec<(DeviceId, u64)>> {
    let mut out = Vec::new();
    for m in load_members(conn)? {
        let (contig, _) = chain_of(conn, &m.device)?;
        let limit = match m.cutoff {
            _ if m.active => contig,
            Some((cut_seq, cut_hash))
                if pin_state(conn, &m.device, cut_seq, &cut_hash)? == Pin::Confirmed =>
            {
                cut_seq
            }
            _ => 0,
        };
        if limit > 0 {
            out.push((m.device, limit));
        }
    }
    Ok(out)
}

/// The stored operation `seq` of `author`.
fn op_row(conn: &Connection, author: &DeviceId, seq: u64) -> Result<Option<Op>> {
    let row: Option<(Vec<u8>, Vec<u8>)> = conn
        .prepare_cached("SELECT payload, sig FROM ops WHERE author = ?1 AND seq = ?2")?
        .query_row(params![blob(author), to_i64(seq)?], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    row.map(|(payload, sig)| Op::from_stored(payload, sig))
        .transpose()
}

/// How the log held for `device` relates to the cut-off `(seq, hash)`.
fn pin_state(conn: &Connection, device: &DeviceId, seq: u64, hash: &Tag) -> Result<Pin> {
    let (contig, _) = chain_of(conn, device)?;
    if contig >= seq {
        return Ok(if hash_at(conn, device, seq)? == Some(*hash) {
            Pin::Confirmed
        } else {
            Pin::Contradicted
        });
    }
    let dead = conn
        .prepare_cached("SELECT 1 FROM dead_pins WHERE author = ?1 AND seq = ?2 AND hash = ?3")?
        .exists(params![blob(device), to_i64(seq)?, hash.as_slice()])?;
    Ok(if dead { Pin::Contradicted } else { Pin::Open })
}

/// What the held logs say about cut-offs (input of the evaluation).
struct StoreLogs<'a>(&'a Connection);

impl Logs for StoreLogs<'_> {
    fn pin(&self, device: &DeviceId, seq: u64, hash: &Tag) -> Pin {
        // Undecided when the database cannot be read: nobody becomes a
        // member because of an error.
        pin_state(self.0, device, seq, hash).unwrap_or(Pin::Open)
    }

    fn fork(&self, device: &DeviceId) -> Option<u64> {
        self.0
            .query_row(
                "SELECT seq FROM forks WHERE author = ?1",
                [blob(device)],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .map(|seq| seq as u64)
    }
}

/// Records that `a` and `b` are two different operations their author
/// signed for the same position (kept for the lowest such position, and
/// only for devices of this circle). Returns whether this was news.
fn record_fork(tx: &Transaction<'_>, a: &Op, b: &Op, outcome: &mut Outcome) -> Result<bool> {
    if a.author != b.author || a.seq != b.seq || a.hash == b.hash {
        return Ok(false);
    }
    let Some(member) = load_member(tx, &a.author)? else {
        return Ok(false);
    };
    if StoreLogs(tx).fork(&a.author).is_some_and(|at| at <= a.seq) {
        return Ok(false);
    }
    tracing::warn!(
        author = %a.author.short(),
        seq = a.seq,
        "device signed two different operations for one position"
    );
    tx.execute(
        "INSERT OR REPLACE INTO forks (author, seq, a_payload, a_sig, b_payload, b_sig) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            blob(&a.author),
            to_i64(a.seq)?,
            a.payload,
            a.signature,
            b.payload,
            b.signature
        ],
    )?;
    if member.active && !outcome.forked.contains(&a.author) {
        outcome.forked.push(a.author);
    }
    Ok(true)
}

/// The recorded proofs of forks.
fn load_forks(conn: &Connection) -> Result<Vec<(Op, Op)>> {
    let mut stmt =
        conn.prepare("SELECT a_payload, a_sig, b_payload, b_sig FROM forks ORDER BY author")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, Vec<u8>>(2)?,
            r.get::<_, Vec<u8>>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (a_payload, a_sig, b_payload, b_sig) = row?;
        out.push((
            Op::from_stored(a_payload, a_sig)?,
            Op::from_stored(b_payload, b_sig)?,
        ));
    }
    Ok(out)
}

/// The admission with tag `tag`, if it is on a held log.
fn held_add(conn: &Connection, tag: &Tag) -> Result<Option<Add>> {
    type Row = (Vec<u8>, i64, Vec<u8>, Vec<u8>);
    let row: Option<Row> = conn
        .prepare_cached(
            "SELECT author, seq, auth, device FROM mops WHERE hash = ?1 AND removal = 0",
        )?
        .query_row([tag.as_slice()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    let Some((author, seq, auth, device)) = row else {
        return Ok(None);
    };
    Ok(Some(Add {
        author: DeviceId::from_slice(&author)
            .map_err(|_| Error::Storage("corrupt device id".into()))?,
        seq: seq as u64,
        hash: *tag,
        auth: to_tag(&auth)?,
        device: DeviceId::from_slice(&device)
            .map_err(|_| Error::Storage("corrupt device id".into()))?,
    }))
}

/// The admissions on the held logs.
fn load_adds(conn: &Connection) -> Result<Vec<Add>> {
    let mut stmt =
        conn.prepare("SELECT hash, author, seq, auth, device FROM mops WHERE removal = 0")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Vec<u8>>(3)?,
            r.get::<_, Vec<u8>>(4)?,
        ))
    })?;
    let bad = |_| Error::Storage("corrupt device id".into());
    let mut out = Vec::new();
    for row in rows {
        let (hash, author, seq, auth, device) = row?;
        out.push(Add {
            author: DeviceId::from_slice(&author).map_err(bad)?,
            seq: seq as u64,
            hash: to_tag(&hash)?,
            auth: to_tag(&auth)?,
            device: DeviceId::from_slice(&device).map_err(bad)?,
        });
    }
    Ok(out)
}

/// A row of `cuts`.
struct CutRow {
    tag: Tag,
    cut: (u64, Tag),
    device: DeviceId,
    signer: DeviceId,
    removal: Tag,
    unit: Option<Vec<u8>>,
}

fn load_cut_rows(conn: &Connection) -> Result<Vec<CutRow>> {
    let mut stmt = conn.prepare(
        "SELECT tag, cut_seq, cut_hash, device, signer, removal, unit FROM cuts ORDER BY tag, cut_seq, cut_hash",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, Vec<u8>>(2)?,
            r.get::<_, Vec<u8>>(3)?,
            r.get::<_, Vec<u8>>(4)?,
            r.get::<_, Vec<u8>>(5)?,
            r.get::<_, Option<Vec<u8>>>(6)?,
        ))
    })?;
    let bad = |_| Error::Storage("corrupt device id".into());
    let mut out = Vec::new();
    for row in rows {
        let (tag, seq, hash, device, signer, removal, unit) = row?;
        out.push(CutRow {
            tag: to_tag(&tag)?,
            cut: (seq as u64, to_tag(&hash)?),
            device: DeviceId::from_slice(&device).map_err(bad)?,
            signer: DeviceId::from_slice(&signer).map_err(bad)?,
            removal: to_tag(&removal)?,
            unit,
        });
    }
    Ok(out)
}

fn has_cut(conn: &Connection, tag: &Tag) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM cuts WHERE tag = ?1 LIMIT 1")?
        .exists([tag.as_slice()])?)
}

/// The certificate of a recorded removal: the admissions that root its
/// signer (founder's side first), the admission of the removed tag, the
/// removal.
fn build_unit(conn: &Connection, circle: &CircleId, row: &CutRow) -> Result<Vec<Op>> {
    if let Some(bytes) = &row.unit {
        use prost::Message;
        let batch = proto::OpBatch::decode(bytes.as_slice())
            .map_err(|e| Error::Storage(format!("corrupt stored certificate: {e}")))?;
        return batch
            .ops
            .into_iter()
            .map(|s| Op::from_stored(s.payload, s.signature))
            .collect();
    }
    // The removal is on a held log, and so is everything that roots it.
    let position: Option<(Vec<u8>, i64)> = conn
        .query_row(
            "SELECT author, seq FROM mops WHERE hash = ?1",
            [row.removal.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let missing = || Error::Storage("recorded removal is not on a held log".into());
    let (author, seq) = position.ok_or_else(missing)?;
    let author = DeviceId::from_slice(&author).map_err(|_| missing())?;
    let removal = op_row(conn, &author, seq as u64)?.ok_or_else(missing)?;
    let mut unit = Vec::new();
    let mut at = removal.as_removal(circle).ok_or_else(missing)?.auth;
    for _ in 0..membership::MAX_DEPTH {
        let Some(add) = held_add(conn, &at)? else {
            break;
        };
        unit.extend(op_row(conn, &add.author, add.seq)?);
        at = add.auth;
    }
    unit.reverse();
    unit.push(removal);
    Ok(unit)
}

/// The admissions that root `auth`, founder's side first: taken from
/// `group` where it brings them, from the held logs otherwise. `None` if a
/// link is missing.
fn root_chain(
    conn: &Connection,
    circle: &CircleId,
    genesis: &Tag,
    auth: &Tag,
    group: &[Op],
) -> Result<Option<Vec<Op>>> {
    let mut chain = Vec::new();
    let mut at = *auth;
    while at != *genesis {
        if chain.len() >= membership::MAX_DEPTH {
            return Ok(None);
        }
        let op = match group
            .iter()
            .find(|o| o.hash == at && o.as_add(circle).is_some())
        {
            Some(op) => op.clone(),
            None => match held_add(conn, &at)? {
                Some(add) => match op_row(conn, &add.author, add.seq)? {
                    Some(op) => op,
                    None => return Ok(None),
                },
                None => return Ok(None),
            },
        };
        at = match op.as_add(circle) {
            Some(add) => add.auth,
            None => return Ok(None),
        };
        chain.push(op);
    }
    chain.reverse();
    Ok(Some(chain))
}

/// Rule 2 and 3 for one removal: records its cut-off for the tag it names
/// if it counts and still decides something. `group`: what arrived with it
/// (a certificate), `None` for a removal on a held log.
///
/// * A tag takes at most two cut-offs (two different ones void it);
///   whatever comes later is ignored, so a tag that is void never causes
///   work again.
/// * Only tags whose admission is on a held log (or the founder's) are
///   recorded: what is kept is bounded by the admissions on the held logs.
/// * What is recorded can be passed on and verified by a device that holds
///   nothing: the removal is kept with *every* admission that roots its
///   signer, whether the group brought it or this device held it.
fn accept_cut(
    tx: &Transaction<'_>,
    circle: &CircleId,
    op: &Op,
    group: Option<&[Op]>,
) -> Result<bool> {
    let Some(removal) = op.as_removal(circle) else {
        return Ok(false);
    };
    let known: i64 = tx
        .prepare_cached("SELECT COUNT(*) FROM cuts WHERE tag = ?1")?
        .query_row([removal.tag.as_slice()], |r| r.get(0))?;
    if known >= 2 {
        return Ok(false);
    }
    let cut = removal.cut;
    let same = tx
        .prepare_cached("SELECT 1 FROM cuts WHERE tag = ?1 AND cut_seq = ?2 AND cut_hash = ?3")?
        .exists(params![
            removal.tag.as_slice(),
            to_i64(cut.0)?,
            cut.1.as_slice()
        ])?;
    if same {
        return Ok(false);
    }
    let founder = founder(tx)?;
    let genesis = membership::genesis_tag(circle, &founder);
    // The tag must be one of the device the removal names, on a held log.
    let names_device = if removal.tag == genesis {
        removal.device == founder
    } else {
        held_add(tx, &removal.tag)?.is_some_and(|add| add.device == removal.device)
    };
    if !names_device {
        return Ok(false);
    }
    let Some(chain) = root_chain(
        tx,
        circle,
        &genesis,
        &removal.auth,
        group.unwrap_or_default(),
    )?
    else {
        return Ok(false);
    };
    let adds: Vec<Add> = chain.iter().filter_map(|o| o.as_add(circle)).collect();
    if !membership::verify_certificate(&founder, &genesis, &removal, &adds, &|_| None) {
        return Ok(false);
    }
    // A removal on a held log whose signer is rooted by held logs alone is
    // passed on from there. Everything else is kept as a whole.
    let attached = tx
        .prepare_cached("SELECT 1 FROM mops WHERE hash = ?1")?
        .exists([op.hash.as_slice()])?;
    let mut all_held = attached;
    for add in &adds {
        all_held = all_held && held_add(tx, &add.hash)?.is_some();
    }
    let unit = if all_held {
        None
    } else {
        use prost::Message;
        let mut ops: Vec<proto::SignedOp> = chain.iter().map(Op::to_signed).collect();
        ops.push(op.to_signed());
        Some(proto::OpBatch { ops }.encode_to_vec())
    };
    tx.execute(
        "INSERT INTO cuts (tag, cut_seq, cut_hash, device, signer, removal, unit) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            removal.tag.as_slice(),
            to_i64(cut.0)?,
            cut.1.as_slice(),
            blob(&removal.device),
            blob(&removal.author),
            op.hash.as_slice(),
            unit
        ],
    )?;
    // The tag is no longer merely announced as removed.
    tx.execute("DELETE FROM noted WHERE tag = ?1", [removal.tag.as_slice()])?;
    Ok(true)
}

/// Enters a membership operation that was just committed to a held log
/// into the index, and lets it (and what was waiting for it) take effect.
fn index_mop(tx: &Transaction<'_>, circle: &CircleId, op: &Op) -> Result<bool> {
    if let Some(add) = op.as_add(circle) {
        tx.execute(
            "INSERT OR IGNORE INTO mops (hash, author, seq, removal, auth, device, target) VALUES (?1, ?2, ?3, 0, ?4, ?5, NULL)",
            params![
                op.hash.as_slice(),
                blob(&op.author),
                to_i64(op.seq)?,
                add.auth.as_slice(),
                blob(&add.device)
            ],
        )?;
        // Removals on held logs that could not count before: of this tag,
        // or signed by the admitted device under it.
        let mut waiting = Vec::new();
        {
            let mut stmt = tx.prepare_cached(
                "SELECT author, seq FROM mops WHERE removal = 1 AND (target = ?1 OR auth = ?1)",
            )?;
            let rows = stmt.query_map([op.hash.as_slice()], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                waiting.push(row?);
            }
        }
        for (author, seq) in waiting {
            if let Ok(author) = DeviceId::from_slice(&author) {
                if let Some(removal) = op_row(tx, &author, seq as u64)? {
                    accept_cut(tx, circle, &removal, None)?;
                }
            }
        }
        return Ok(true);
    }
    if let Some(removal) = op.as_removal(circle) {
        tx.execute(
            "INSERT OR IGNORE INTO mops (hash, author, seq, removal, auth, device, target) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6)",
            params![
                op.hash.as_slice(),
                blob(&op.author),
                to_i64(op.seq)?,
                removal.auth.as_slice(),
                blob(&removal.device),
                removal.tag.as_slice()
            ],
        )?;
        accept_cut(tx, circle, op, None)?;
        return Ok(true);
    }
    Ok(false)
}

/// Evaluates the membership of `circle`.
fn membership_state(conn: &Connection, circle: &CircleId) -> Result<View> {
    let founder = founder(conn)?;
    let genesis = membership::genesis_tag(circle, &founder);
    let adds = load_adds(conn)?;
    let mut cuts: BTreeMap<Tag, Vec<(DeviceId, u64, Tag)>> = BTreeMap::new();
    for row in load_cut_rows(conn)? {
        cuts.entry(row.tag)
            .or_default()
            .push((row.device, row.cut.0, row.cut.1));
    }
    let logs = StoreLogs(conn);
    let view = membership::evaluate(&founder, &genesis, &adds, &cuts, &logs);
    // Tags a member announced as removed before their admission was held
    // here, and of which no removal is known (yet): they do not count
    // while the announcer is a member. (A member can remove anybody, so
    // this gives it nothing new; it ends when the removal arrives, or when
    // the announcer is out.)
    let mut suspended = false;
    {
        let mut stmt = conn.prepare_cached(
            "SELECT n.tag, n.author, m.device FROM noted n JOIN mops m ON m.hash = n.tag AND m.removal = 0",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let tag = to_tag(&row.get::<_, Vec<u8>>(0)?)?;
            let author = DeviceId::from_slice(&row.get::<_, Vec<u8>>(1)?);
            let device = DeviceId::from_slice(&row.get::<_, Vec<u8>>(2)?);
            if let (Ok(author), Ok(device)) = (author, device) {
                if view.is_member(&author) && !cuts.contains_key(&tag) {
                    cuts.entry(tag).or_default().push((device, 0, ZERO));
                    suspended = true;
                }
            }
        }
    }
    if !suspended {
        return Ok(view);
    }
    Ok(membership::evaluate(
        &founder, &genesis, &adds, &cuts, &logs,
    ))
}

/// True when a tag on a held log is held back because a member announced
/// its removal and no removal of it is known here.
fn has_suspended(conn: &Connection) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM noted n JOIN mops m ON m.hash = n.tag AND m.removal = 0 \
             WHERE NOT EXISTS (SELECT 1 FROM cuts c WHERE c.tag = n.tag) LIMIT 1",
        )?
        .exists([])?)
}

/// Recomputes the `members` table.
fn evaluate_members(tx: &Transaction<'_>, me: DeviceId) -> Result<()> {
    let circle = circle_id(tx)?;
    let view = membership_state(tx, &circle)?;
    tx.execute("DELETE FROM members", [])?;
    let mut my_tag = view.auth_tag(&me);
    for (device, status) in &view.devices {
        let (active, cutoff) = match status {
            Status::Member { .. } => (true, None),
            // This device's own admission cannot be checked yet (a log is
            // not held far enough): it carries on and finds out by syncing.
            // Everybody else in that state is not a member.
            Status::Out {
                pending: Some(tag), ..
            } if *device == me => {
                my_tag = Some(*tag);
                (true, None)
            }
            Status::Out { limit, .. } => (false, *limit),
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
    if let Some(host) = joining(tx)? {
        if view.is_member(&me) {
            // The logs fetched so far show this device's admission.
            tx.execute(
                "DELETE FROM meta WHERE key IN ('joining', 'join_tag', 'join_op', 'join_base')",
                [],
            )?;
        } else {
            // Not yet: this device and the one it joins through count as
            // connected, so the logs can be fetched.
            my_tag = meta_get(tx, "join_tag")?.and_then(|t| to_tag(&t).ok());
            for device in [me, host] {
                tx.execute(
                    "INSERT OR REPLACE INTO members (device, active, cutoff_seq, cutoff_hash) VALUES (?1, 1, NULL, NULL)",
                    [blob(&device)],
                )?;
            }
        }
    }
    let leaving = meta_get(tx, "leaving")?.is_some();
    if leaving {
        // Still connected to the circle it is leaving, to deliver that.
        tx.execute(
            "INSERT OR REPLACE INTO members (device, active, cutoff_seq, cutoff_hash) VALUES (?1, 1, NULL, NULL)",
            [blob(&me)],
        )?;
    }
    match my_tag {
        Some(tag) => meta_set(tx, "my_auth", &tag)?,
        None if leaving => {}
        None => {
            tx.execute("DELETE FROM meta WHERE key = 'my_auth'", [])?;
        }
    }
    // What peers have to be given besides the logs: note when it changes.
    let mut digest = blake3::Hasher::new();
    {
        let mut stmt = tx.prepare("SELECT removal FROM cuts ORDER BY removal")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            digest.update(&row.get::<_, Vec<u8>>(0)?);
        }
        let mut stmt = tx.prepare("SELECT author, seq FROM forks ORDER BY author")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            digest.update(&row.get::<_, Vec<u8>>(0)?);
            digest.update(&row.get::<_, i64>(1)?.to_be_bytes());
        }
    }
    meta_set(tx, "carry_digest", digest.finalize().as_bytes())?;
    Ok(())
}

/// State before a batch, to report what the batch changed.
struct Before {
    active: BTreeSet<DeviceId>,
    carry: Option<Vec<u8>>,
}

impl Before {
    fn load(conn: &Connection) -> Result<Self> {
        Ok(Self {
            active: active_set(conn)?,
            carry: meta_get(conn, "carry_digest")?,
        })
    }
}

/// Feeds the membership index from the logs already held (used when this
/// device enters a circle it has operations of).
fn reindex_committed(tx: &Transaction<'_>, circle: &CircleId) -> Result<()> {
    let mut found = Vec::new();
    {
        let mut stmt =
            tx.prepare("SELECT payload, sig FROM ops WHERE kind IN (?1, ?2) ORDER BY author, seq")?;
        let rows = stmt.query_map(
            params![OpKind::MemberAdd as i64, OpKind::MemberRemove as i64],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?;
        for row in rows {
            let (payload, sig) = row?;
            found.push(Op::from_stored(payload, sig)?);
        }
    }
    for op in &found {
        index_mop(tx, circle, op)?;
    }
    Ok(())
}

/// The tags this device knows to be removed and has not announced in an
/// operation of its own yet (see `Op::learned`).
fn unannounced(tx: &Transaction<'_>) -> Result<Vec<Tag>> {
    let mut stmt = tx.prepare_cached(
        "SELECT DISTINCT tag FROM cuts WHERE tag NOT IN (SELECT tag FROM told) ORDER BY tag",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(to_tag(&row?)?);
    }
    Ok(out)
}

fn append_in_tx(
    tx: &Transaction<'_>,
    me: DeviceId,
    secret: &SecretKey,
    body: OpBody,
    source: Option<&LocalSource>,
) -> Result<(Op, Outcome)> {
    let before = Before::load(tx)?;
    let mut clock = load_hlc(tx)?;
    let now_ms = hlc::wall_ms();
    let circle = circle_id(tx)?;
    let mut outcome = Outcome::default();
    let mut dirty = false;
    // Every operation says which removals its author has learned of since
    // its previous one; operations that only say that come first if there
    // are too many for one.
    let mut learned = unannounced(tx)?;
    let mut body = Some(body);
    let op = loop {
        let now: Vec<Tag> = learned
            .drain(..learned.len().min(crate::op::MAX_LEARNED))
            .collect();
        let last = learned.is_empty();
        let ts = clock.tick(now_ms);
        let (contig, tip) = chain_of(tx, &me)?;
        let op = Op::create_with(
            secret,
            contig + 1,
            ts,
            tip,
            now.clone(),
            if last { body.take() } else { None },
        )?;
        if op.author != me {
            return Err(Error::InvalidState(
                "secret key does not belong to this store".into(),
            ));
        }
        for tag in &now {
            tx.execute(
                "INSERT OR IGNORE INTO told (tag) VALUES (?1)",
                [tag.as_slice()],
            )?;
        }
        commit_op(
            tx,
            me,
            &circle,
            &op,
            if last { source } else { None },
            &mut outcome,
            &mut dirty,
        )?;
        if last {
            break op;
        }
    };
    save_hlc(tx, &clock)?;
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
    if op.author != me && !op.learned.is_empty() {
        note_learned(tx, op)?;
        *dirty = true;
    }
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
                        "INSERT OR REPLACE INTO files (author, seq, state, local_path, bytes_done, src_size, src_mtime_ns, hash, stored_ms) \
                         VALUES (?1, ?2, 'local', ?3, ?4, ?4, ?5, ?6, ?7)",
                        params![
                            blob(&op.author),
                            to_i64(op.seq)?,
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
        OpBody::MemberAdd {
            circle: c,
            device,
            name,
            platform,
            ..
        } => {
            if c == circle {
                // The name a device announced when it was admitted, until
                // it says more.
                tx.execute(
                    "INSERT OR IGNORE INTO devinfo (device, name, platform, relay_url, seq) VALUES (?1, ?2, ?3, '', 0)",
                    params![blob(device), name, platform.as_str()],
                )?;
            }
            *dirty |= index_mop(tx, circle, op)?;
        }
        OpBody::MemberRemove { .. } => {
            *dirty |= index_mop(tx, circle, op)?;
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

/// Most tags one author may announce as removed without their admission
/// being on a log held here (cumulative).
pub(crate) const MAX_NOTED_PER_AUTHOR: i64 = 1024;

/// An operation is applied only by a device that knows a removal of every
/// tag its author had learned to be removed (see `Op::learned`), as far as
/// those tags are on the logs held here.
///
/// A tag whose admission is not on a held log is nobody's tag here; it is
/// noted when the operation is applied (`note_learned`), so that it does
/// not count should the admission arrive later without a removal. What is
/// noted per author is limited: an author beyond the limit is not applied
/// any further (it announces removals of tags that do not exist).
fn gate(conn: &Connection, op: &Op) -> Result<bool> {
    let mut unheld = 0i64;
    for tag in &op.learned {
        if has_cut(conn, tag)? {
            continue;
        }
        if held_add(conn, tag)?.is_some() || is_genesis(conn, tag)? {
            return Ok(false);
        }
        unheld += 1;
    }
    if unheld > 0 {
        let noted: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM noted WHERE author = ?1")?
            .query_row([blob(&op.author)], |r| r.get(0))?;
        if noted + unheld > MAX_NOTED_PER_AUTHOR {
            return Ok(false);
        }
    }
    Ok(true)
}

fn is_genesis(conn: &Connection, tag: &Tag) -> Result<bool> {
    let circle = circle_id(conn)?;
    Ok(membership::genesis_tag(&circle, &founder(conn)?) == *tag)
}

/// Remembers the tags `op` announces as removed that are neither known to
/// be removed nor on a held log (see `gate`).
fn note_learned(tx: &Transaction<'_>, op: &Op) -> Result<()> {
    for tag in &op.learned {
        if !has_cut(tx, tag)? {
            tx.execute(
                "INSERT OR IGNORE INTO noted (tag, author) VALUES (?1, ?2)",
                params![tag.as_slice(), blob(&op.author)],
            )?;
        }
    }
    Ok(())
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
            .prepare_cached(
                "SELECT payload, sig FROM pending WHERE author = ?1 AND seq = ?2 AND prev = ?3 \
                 ORDER BY hash LIMIT 1",
            )?
            .query_row(
                params![blob(author), to_i64(contig + 1)?, tip.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((payload, sig)) = next else {
            return Ok(any);
        };
        let op = Op::from_stored(payload, sig)?;
        if !gate(tx, &op)? {
            return Ok(any);
        }
        commit_op(tx, me, circle, &op, None, outcome, dirty)?;
        any = true;
    }
}

/// For an author that is out: extends the held log up to its cut-off, if
/// the waiting operations allow it.
///
/// The cut-off hash authenticates the whole log up to the cut-off, so the
/// operations are verified backwards from it and committed only when the
/// chain reaches the end of the log held here. Operations that do not lead
/// to that hash (signed after the removal, at whatever position) are never
/// committed. Nothing that is held is ever replaced: if the chain turns out
/// not to continue the held log, the cut-off is marked as unreachable from
/// here (and, where both operations for one position are at hand, the fork
/// is recorded).
///
/// Called once per batch and author, and only walks when every position up
/// to the cut-off has a waiting operation.
fn commit_pinned(
    tx: &Transaction<'_>,
    me: DeviceId,
    circle: &CircleId,
    author: &DeviceId,
    (cut_seq, cut_hash): (u64, Tag),
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<bool> {
    let (contig, tip) = chain_of(tx, author)?;
    if contig >= cut_seq {
        return Ok(false);
    }
    let positions: i64 = tx
        .prepare_cached(
            "SELECT COUNT(DISTINCT seq) FROM pending WHERE author = ?1 AND seq > ?2 AND seq <= ?3",
        )?
        .query_row(
            params![blob(author), to_i64(contig)?, to_i64(cut_seq)?],
            |r| r.get(0),
        )?;
    if (positions as u64) < cut_seq - contig {
        return Ok(false);
    }
    // Every position has a waiting operation, but that says nothing about
    // them forming the chain. If the last look found they do not, there is
    // no use looking again before something new arrived for this author.
    let stats = pending_usage(tx, blob(author))?;
    let seen: Option<(i64, i64)> = tx
        .prepare_cached("SELECT n, bytes FROM walked WHERE author = ?1")?
        .query_row([blob(author)], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if seen == Some(stats) {
        return Ok(false);
    }
    tx.execute(
        "INSERT OR REPLACE INTO walked (author, n, bytes) VALUES (?1, ?2, ?3)",
        params![blob(author), stats.0, stats.1],
    )?;
    let waiting = |hash: &Tag| -> Result<Option<Op>> {
        let row: Option<(Vec<u8>, Vec<u8>)> = tx
            .prepare_cached("SELECT payload, sig FROM pending WHERE author = ?1 AND hash = ?2")?
            .query_row(params![blob(author), hash.as_slice()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        row.map(|(payload, sig)| Op::from_stored(payload, sig))
            .transpose()
    };
    let dead = |tx: &Transaction<'_>| -> Result<bool> {
        Ok(tx.execute(
            "INSERT OR IGNORE INTO dead_pins (author, seq, hash) VALUES (?1, ?2, ?3)",
            params![blob(author), to_i64(cut_seq)?, cut_hash.as_slice()],
        )? > 0)
    };
    let mut chain: Vec<Op> = Vec::new();
    let mut want = cut_hash;
    let mut seq = cut_seq;
    while seq > contig {
        let Some(op) = waiting(&want)? else {
            return Ok(false);
        };
        if op.seq != seq {
            // The hash belongs to an operation at another position: no
            // log can have it at the position the cut-off names.
            *dirty |= dead(tx)?;
            return Ok(false);
        }
        want = op.prev;
        seq -= 1;
        chain.push(op);
    }
    if want != tip {
        // The chain that ends in the cut-off is not a continuation of the
        // log held here.
        *dirty |= dead(tx)?;
        if let (Some(theirs), Some(ours)) = (waiting(&want)?, op_row(tx, author, contig)?) {
            *dirty |= record_fork(tx, &ours, &theirs, outcome)?;
        }
        return Ok(false);
    }
    for op in &chain {
        if !gate(tx, op)? {
            return Ok(false);
        }
    }
    for op in chain.into_iter().rev() {
        commit_op(tx, me, circle, &op, None, outcome, dirty)?;
    }
    // The cut-off is confirmed now: whoever hangs below it may count.
    *dirty = true;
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
    if op.seq <= contig {
        // A position that is held: the same operation again, or proof that
        // the author signed two different ones.
        if hash_at(tx, &op.author, op.seq)? != Some(op.hash) {
            if let Some(held) = op_row(tx, &op.author, op.seq)? {
                *dirty |= record_fork(tx, &held, op, outcome)?;
            }
        }
        return Ok(());
    }
    match load_member(tx, &op.author)? {
        None => {
            // Author not known in this circle (yet): keep it for later.
            if stash(tx, op, now_ms, outcome)? {
                outcome.deferred.push(op.clone());
            }
        }
        Some(m) if m.active => {
            if op.seq == contig + 1 && op.prev == tip && gate(tx, op)? {
                commit_op(tx, me, circle, op, None, outcome, dirty)?;
                drain_active(tx, me, circle, &op.author, outcome, dirty)?;
            } else {
                // A gap, or a removal its author knew of is not known
                // here yet: wait.
                stash(tx, op, now_ms, outcome)?;
            }
        }
        Some(m) => match m.cutoff {
            // Within the cut-off: it counts if it is on the chain the
            // cut-off names, which shows once that chain is complete
            // (`settle` looks, once per batch).
            Some(cut) if op.seq <= cut.0 => {
                stash(tx, op, now_ms, outcome)?;
            }
            // Signed after the device was cut off: void, whatever it says.
            _ => outcome.refused += 1,
        },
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
                Some(cut) => commit_pinned(tx, me, &circle, &m.device, cut, outcome, &mut dirty)?,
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

/// Fills in what the batch changed.
fn finish_outcome(
    tx: &Transaction<'_>,
    me: DeviceId,
    before: &Before,
    outcome: &mut Outcome,
) -> Result<()> {
    let after = active_set(tx)?;
    if after != before.active {
        outcome.added_members = after.difference(&before.active).copied().collect();
        outcome.removed_members = before.active.difference(&after).copied().collect();
        outcome.removed_self = before.active.contains(&me) && !after.contains(&me);
        outcome.members_changed = true;
    }
    // Out of the circle: from this very moment the device is leaving (see
    // `Store::farewell`), so nobody ever sees it in its old circle without
    // itself.
    if outcome.removed_self && meta_get(tx, "leaving")?.is_none() {
        meta_set(tx, "leaving", &[1])?;
        evaluate_members(tx, me)?;
    }
    outcome.tail_changed = meta_get(tx, "carry_digest")? != before.carry;
    outcome.gated = has_suspended(tx)?;
    // Whatever of a member is still first in line although it links to the
    // end of the log waits for a certificate.
    for m in load_members(tx)? {
        if m.active && m.device != me && has_pending(tx, &m.device)? {
            let (contig, tip) = chain_of(tx, &m.device)?;
            outcome.gated |= tx
                .prepare_cached(
                    "SELECT 1 FROM pending WHERE author = ?1 AND seq = ?2 AND prev = ?3",
                )?
                .exists(params![
                    blob(&m.device),
                    to_i64(contig + 1)?,
                    tip.as_slice()
                ])?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
