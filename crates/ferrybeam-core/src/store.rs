//! SQLite storage: the ledger (membership log), the messages, the
//! deliveries and the local state of files.
//!
//! All state lives in one database file. The ledger (`ops`) holds the
//! membership changes and device information of every device, one
//! hash-chained log per device; the membership (`roots`, `mops`, `removed`,
//! `members`) is derived from it and updated in the same transaction as the
//! insert that causes the change (rules in [`crate::membership`]).
//! Messages (texts, file entries, retractions) are not part of the ledger:
//! they live in `msgs` and travel between their author and recipients only
//! (see the `msgs` submodule and `docs/p2p-design.md`).
//!
//! Each device's log is only ever extended at its end: an operation is
//! committed when it links to the last committed operation of its author.
//! Operations that arrive early wait in `pending`. A device is the
//! authority on its own log: when it presents a log that does not agree
//! with the copy held here, the copy is dropped and fetched again.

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
    membership::{self, Hash as Tag, MemberOp, ZERO},
    op::{Op, OpBody},
    proto,
    types::{
        CircleId, ConnState, DeviceId, FileItem, FileState, ItemContent, ItemId, Platform,
        TimelineItem,
    },
};

/// Layout of the database. A database with any other layout is refused
/// (the user deletes the data directory).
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
-- Devices that are members of the current circle without an admission:
-- this device on a circle of its own; the members its host listed when it
-- joined.
CREATE TABLE roots (device BLOB PRIMARY KEY) WITHOUT ROWID;
-- Membership operations of the current circle: from the logs held, and
-- admissions / removals members presented on their own.
CREATE TABLE mops (
    hash BLOB PRIMARY KEY,
    author BLOB NOT NULL,
    device BLOB NOT NULL,
    removal INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    payload BLOB NOT NULL,
    sig BLOB NOT NULL
) WITHOUT ROWID;
-- The devices that are removed now (their latest removal is newer than
-- their latest admission), with that removal. A new admission, signed by a
-- member through a new pairing, takes a device off it.
CREATE TABLE removed (device BLOB PRIMARY KEY, ts INTEGER NOT NULL, payload BLOB NOT NULL, sig BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE devinfo (
    device BLOB PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    relay_url TEXT NOT NULL,
    seq INTEGER NOT NULL
) WITHOUT ROWID;
-- The last name and platform seen for every device, kept across circles
-- (messages of former members still show who wrote them).
CREATE TABLE names (device BLOB PRIMARY KEY, name TEXT NOT NULL, platform TEXT NOT NULL) WITHOUT ROWID;
CREATE TRIGGER names_ins AFTER INSERT ON devinfo WHEN NEW.name != '' BEGIN
    INSERT INTO names (device, name, platform) VALUES (NEW.device, NEW.name, NEW.platform)
        ON CONFLICT (device) DO UPDATE SET name = excluded.name, platform = excluded.platform;
END;
CREATE TRIGGER names_upd AFTER UPDATE ON devinfo WHEN NEW.name != '' BEGIN
    INSERT INTO names (device, name, platform) VALUES (NEW.device, NEW.name, NEW.platform)
        ON CONFLICT (device) DO UPDATE SET name = excluded.name, platform = excluded.platform;
END;
-- Result of the evaluation: admitted and removed devices.
CREATE TABLE members (device BLOB PRIMARY KEY, active INTEGER NOT NULL) WITHOUT ROWID;
-- Every message this device holds (its own and those sent to it), with
-- the signed bytes and the fields shown in the timeline.
CREATE TABLE msgs (
    author BLOB NOT NULL,
    stamp INTEGER NOT NULL,
    circle BLOB NOT NULL,
    kind INTEGER NOT NULL,
    to_all INTEGER NOT NULL,
    payload BLOB NOT NULL,
    sig BLOB NOT NULL,
    received_ms INTEGER NOT NULL,
    text TEXT,
    name TEXT,
    size INTEGER,
    mime TEXT,
    batch_id BLOB,
    rel_path TEXT,
    hash BLOB,
    target_author BLOB,
    target_stamp INTEGER,
    PRIMARY KEY (author, stamp)
) WITHOUT ROWID;
CREATE INDEX msgs_order ON msgs (stamp, author);
CREATE INDEX msgs_to_all ON msgs (to_all, stamp, author);
-- The recipients of every message held.
CREATE TABLE msg_rcpt (
    author BLOB NOT NULL,
    stamp INTEGER NOT NULL,
    device BLOB NOT NULL,
    PRIMARY KEY (author, stamp, device)
) WITHOUT ROWID;
CREATE INDEX msg_rcpt_device ON msg_rcpt (device, stamp, author);
-- This device's messages: how far each got to each recipient (see
-- `DeliveryState`). `nomail`: does not fit into a mailbox envelope.
CREATE TABLE deliveries (
    stamp INTEGER NOT NULL,
    recipient BLOB NOT NULL,
    state INTEGER NOT NULL,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    nomail INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (stamp, recipient)
) WITHOUT ROWID;
CREATE INDEX deliveries_state ON deliveries (state, recipient, stamp);
-- Messages deleted or withdrawn here: they never come back.
CREATE TABLE gone (author BLOB NOT NULL, stamp INTEGER NOT NULL, PRIMARY KEY (author, stamp)) WITHOUT ROWID;
-- The removal that took this device out of a circle (its own when it
-- left): shown to a former member that still connects. A few circles.
CREATE TABLE farewells (circle BLOB PRIMARY KEY, payload BLOB NOT NULL, sig BLOB NOT NULL, saved_ms INTEGER NOT NULL) WITHOUT ROWID;
-- Retractions that arrived before the message they withdraw.
CREATE TABLE retracts (
    target_author BLOB NOT NULL,
    target_stamp INTEGER NOT NULL,
    sender BLOB NOT NULL,
    received_ms INTEGER NOT NULL,
    PRIMARY KEY (target_author, target_stamp, sender)
) WITHOUT ROWID;
CREATE INDEX retracts_sender ON retracts (sender, received_ms);
CREATE INDEX retracts_age ON retracts (received_ms);
-- Local state of file messages, keyed by `(author, stamp)` (`seq` is the
-- stamp). `done_told`: the author was told that the file is complete here.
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
    done_told INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
CREATE TABLE peer_addrs (
    device BLOB NOT NULL,
    addr TEXT NOT NULL,
    seen_ms INTEGER NOT NULL,
    PRIMARY KEY (device, addr)
) WITHOUT ROWID;
-- Ledger operations of this device waiting to be mailed to a member
-- (messages wait in `deliveries`).
CREATE TABLE outbox (
    recipient BLOB NOT NULL,
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    added_ms INTEGER NOT NULL,
    PRIMARY KEY (recipient, author, seq)
) WITHOUT ROWID;
-- Size of the waiting area per author (and in total, under the empty
-- author), kept up to date by triggers so a limit check costs one lookup.
-- `touched`: when an operation of the author was last put there.
CREATE TABLE pending_stats (
    author BLOB PRIMARY KEY,
    n INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    touched INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE INDEX pending_stats_touched ON pending_stats (touched);
CREATE TRIGGER pending_stats_ins AFTER INSERT ON pending BEGIN
    INSERT INTO pending_stats (author, n, bytes) VALUES (NEW.author, 1, length(NEW.payload))
        ON CONFLICT (author) DO UPDATE SET n = n + 1, bytes = bytes + excluded.bytes;
    INSERT INTO pending_stats (author, n, bytes) VALUES (x'', 1, length(NEW.payload))
        ON CONFLICT (author) DO UPDATE SET n = n + 1, bytes = bytes + excluded.bytes;
END;
CREATE TRIGGER pending_stats_del AFTER DELETE ON pending BEGIN
    UPDATE pending_stats SET n = n - 1, bytes = bytes - length(OLD.payload)
        WHERE author = OLD.author OR author = x'';
    DELETE FROM pending_stats WHERE author = OLD.author AND author != x'' AND n <= 0;
END;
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

/// One ledger operation waiting to be mailed to a member.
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
    /// Display name.
    pub name: String,
    /// Platform.
    pub platform: Platform,
    /// Announced relay url.
    pub relay_url: Option<String>,
}

/// What a joining device receives from its host, and trusts.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Circle id.
    pub circle: CircleId,
    /// The members: `(device, name, platform, relay url)`.
    pub names: Vec<(DeviceId, String, Platform, Option<String>)>,
    /// The list of removed devices (one removal each).
    pub removals: Vec<Op>,
}

/// The user's answer to "send this file over the slow line?". It is asked
/// once per file: a yes holds for every slow line (relay or Bluetooth).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayChoice {
    /// Not asked or not answered yet.
    Unset = 0,
    /// Continue over the slow line (code 1, 3 and 4 all mean this; 4 is
    /// what is written).
    AllowRelay = 1,
    /// Wait for a direct path.
    Wait = 2,
    /// See `AllowRelay`.
    AllowBluetooth = 3,
    /// Continue over any slow line.
    AllowBoth = 4,
}

impl RelayChoice {
    /// The answer after a yes given on `path`; `None` when `path` is not a
    /// slow line. A yes is for every slow line.
    pub fn with_yes(self, path: ConnState) -> Option<RelayChoice> {
        path.is_slow().then_some(RelayChoice::AllowBoth)
    }

    /// The user agreed to this file travelling over `path`.
    pub fn allows(self, path: ConnState) -> bool {
        path.is_slow()
            && matches!(
                self,
                RelayChoice::AllowRelay | RelayChoice::AllowBluetooth | RelayChoice::AllowBoth
            )
    }

    /// The user still has to be asked: no answer yet.
    pub fn open_for(self, _path: ConnState) -> bool {
        self == RelayChoice::Unset
    }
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
    /// The message was deleted here (the row of its file stays until the
    /// copy is gone).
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
    /// This device's messages whose deliveries were cancelled because the
    /// recipient was removed (or the circle changed).
    pub cancelled: Vec<ItemId>,
    /// The member table changed (membership or device info).
    pub members_changed: bool,
    /// Devices that became members.
    pub added_members: Vec<DeviceId>,
    /// Devices that stopped being members.
    pub removed_members: Vec<DeviceId>,
    /// This device was removed from the circle.
    pub removed_self: bool,
    /// Operations refused (their author was removed).
    pub refused: usize,
    /// Payload bytes newly put into the waiting area (operations that
    /// cannot be linked to their author's log yet).
    pub stashed_bytes: u64,
    /// Devices whose log held here was dropped because they presented
    /// another one themselves: peers have to send them again.
    pub rewound: Vec<DeviceId>,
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
            return Err(Error::Storage(format!(
                "the database has an incompatible layout (version {version}, expected {SCHEMA_VERSION}); \
                 delete the data directory to start over"
            )));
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
        meta_set(&tx, "circle_id", CircleId::random().as_bytes())?;
        tx.execute("INSERT INTO roots (device) VALUES (?1)", [blob(&self.me)])?;
        tx.execute(
            "INSERT OR REPLACE INTO devinfo (device, name, platform, relay_url, seq) VALUES (?1, ?2, ?3, '', 0)",
            params![blob(&self.me), name, platform.as_str()],
        )?;
        evaluate_members(&tx)?;
        tx.commit()?;
        Ok(true)
    }

    /// Current circle id.
    pub fn circle_id(&self) -> Result<CircleId> {
        let conn = self.lock()?;
        circle_id(&conn)
    }

    /// All known devices of the circle, members and removed ones.
    pub fn all_members(&self) -> Result<Vec<MemberRow>> {
        let conn = self.lock()?;
        load_members(&conn)
    }

    /// Members only.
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

    /// True when `device` is a member in the local view.
    pub fn is_active_member(&self, device: &DeviceId) -> Result<bool> {
        Ok(self.member(device)?.is_some_and(|m| m.active))
    }

    /// True when `device` is on the circle's list of removed devices.
    pub fn is_removed(&self, device: &DeviceId) -> Result<bool> {
        let conn = self.lock()?;
        is_removed(&conn, device)
    }

    /// The circle's list of removed devices.
    pub fn removed(&self) -> Result<BTreeSet<DeviceId>> {
        let conn = self.lock()?;
        removed_set(&conn)
    }

    /// The devices on the list of removed devices, the most recently
    /// removed first, at most `limit` of them.
    pub fn recently_removed(&self, limit: usize) -> Result<Vec<DeviceId>> {
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare_cached("SELECT device FROM removed ORDER BY ts DESC LIMIT ?1")?;
        let rows = stmt.query_map([limit as i64], |r| device_from_row(r.get(0)?))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// The removal that put `device` on the list of removed devices.
    pub fn removal_of(&self, device: &DeviceId) -> Result<Option<Op>> {
        let conn = self.lock()?;
        let row: Option<(Vec<u8>, Vec<u8>)> = conn
            .query_row(
                "SELECT payload, sig FROM removed WHERE device = ?1",
                [blob(device)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(payload, sig)| Op::from_stored(payload, sig))
            .transpose()
    }

    /// The `MemberAdd` operation that admitted this device to the current
    /// circle when it joined (shown to members that have not synced it
    /// yet). `None` on a circle of its own.
    pub fn membership_proof(&self) -> Result<Option<proto::SignedOp>> {
        let conn = self.lock()?;
        let Some(bytes) = meta_get(&conn, "join_op")? else {
            return Ok(None);
        };
        use prost::Message;
        Ok(proto::SignedOp::decode(bytes.as_slice()).ok())
    }

    /// What a joining device is told by its host: the members and the list
    /// of removed devices.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let conn = self.lock()?;
        let mut removals = Vec::new();
        {
            let mut stmt = conn.prepare("SELECT payload, sig FROM removed")?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?;
            for row in rows {
                let (payload, sig) = row?;
                removals.push(Op::from_stored(payload, sig)?);
            }
        }
        Ok(Snapshot {
            circle: circle_id(&conn)?,
            names: load_members(&conn)?
                .into_iter()
                .filter(|m| m.active)
                .map(|m| (m.device, m.name, m.platform, m.relay_url))
                .collect(),
            removals,
        })
    }

    /// Enters the circle described by `snapshot`, whose host signed
    /// `add_op` for this device. The members it lists are members here from
    /// this moment (the host was paired with in person); the logs follow by
    /// sync. Nothing this device holds of its messages is deleted;
    /// deliveries to the old circle that did not get through are cancelled.
    /// Its own log continues.
    pub fn adopt_circle(&self, snapshot: &Snapshot, add_op: &Op) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = Before::load(&tx)?;
        meta_set(&tx, "circle_id", snapshot.circle.as_bytes())?;
        let cancelled = clear_circle_state(&tx, self.me)?;
        for (device, name, platform, relay_url) in &snapshot.names {
            tx.execute(
                "INSERT OR IGNORE INTO roots (device) VALUES (?1)",
                [blob(device)],
            )?;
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
        tx.execute(
            "INSERT OR IGNORE INTO roots (device) VALUES (?1)",
            [blob(&self.me)],
        )?;
        for op in &snapshot.removals {
            if let Some(m) = op.as_member_op(&snapshot.circle).filter(|m| m.removal) {
                if m.device != self.me {
                    tx.execute(
                        "INSERT OR IGNORE INTO removed (device, ts, payload, sig) VALUES (?1, ?2, ?3, ?4)",
                        params![blob(&m.device), to_i64(op.ts)?, op.payload, op.signature],
                    )?;
                }
            }
        }
        {
            use prost::Message;
            meta_set(&tx, "join_op", &add_op.to_signed().encode_to_vec())?;
        }
        evaluate_members(&tx)?;
        let mut outcome = Outcome {
            cancelled,
            ..Outcome::default()
        };
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        outcome.members_changed = true;
        outcome.removed_self = false;
        tx.commit()?;
        Ok(outcome)
    }

    /// Starts a circle of this device's own. Nothing this device holds of
    /// its messages is deleted; deliveries that did not get through are
    /// cancelled (returned). `farewell`: the removal that took this device
    /// out of the circle it is in (its own when it leaves), kept and shown
    /// to former members that still connect.
    pub fn reset_to_solo(&self, farewell: Option<&Op>) -> Result<Vec<ItemId>> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        if let Some(op) = farewell {
            tx.execute(
                "INSERT OR REPLACE INTO farewells (circle, payload, sig, saved_ms) VALUES (?1, ?2, ?3, ?4)",
                params![
                    circle_id(&tx)?.as_bytes().as_slice(),
                    op.payload,
                    op.signature,
                    to_i64(hlc::wall_ms())?
                ],
            )?;
            tx.execute(
                "DELETE FROM farewells WHERE circle NOT IN \
                 (SELECT circle FROM farewells ORDER BY saved_ms DESC LIMIT ?1)",
                [MAX_FAREWELLS],
            )?;
        }
        meta_set(&tx, "circle_id", CircleId::random().as_bytes())?;
        let cancelled = clear_circle_state(&tx, self.me)?;
        tx.execute("INSERT INTO roots (device) VALUES (?1)", [blob(&self.me)])?;
        evaluate_members(&tx)?;
        tx.commit()?;
        Ok(cancelled)
    }

    /// The removal that took this device out of `circle` (see
    /// [`Store::reset_to_solo`]).
    pub fn farewell_for(&self, circle: &CircleId) -> Result<Option<Op>> {
        let conn = self.lock()?;
        let row: Option<(Vec<u8>, Vec<u8>)> = conn
            .query_row(
                "SELECT payload, sig FROM farewells WHERE circle = ?1",
                [circle.as_bytes().as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(payload, sig)| Op::from_stored(payload, sig))
            .transpose()
    }

    // ------------------------------------------------------------ log

    /// Appends a new local ledger operation: assigns the next sequence
    /// number and a fresh timestamp, links it to the previous one, signs,
    /// stores and applies it.
    pub fn append_local(&self, secret: &SecretKey, body: OpBody) -> Result<(Op, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body)?;
        tx.commit()?;
        Ok((op, outcome))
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
        let body = member_add_body(&tx, self.me, device, name, platform)?;
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body)?;
        tx.commit()?;
        Ok((op, outcome))
    }

    /// Signs the admission of `device` for the next position of this
    /// device's log without storing it: it is committed with
    /// [`Store::commit_member_add`] once the device confirmed that it
    /// joined, and simply dropped otherwise.
    pub fn sign_member_add(
        &self,
        secret: &SecretKey,
        device: DeviceId,
        name: &str,
        platform: Platform,
    ) -> Result<Op> {
        let conn = self.lock()?;
        let body = member_add_body(&conn, self.me, device, name, platform)?;
        let (contig, tip) = chain_of(&conn, &self.me)?;
        let ts = load_hlc(&conn)?.tick(hlc::wall_ms());
        Op::create(secret, contig + 1, ts, tip, body)
    }

    /// Commits an admission signed by [`Store::sign_member_add`]. If this
    /// device's log moved on meanwhile, the admission is signed again at
    /// the current end. Whatever was held of the admitted device's log
    /// goes (it may be a device that was paired before under the same
    /// identity: its new log is fetched instead).
    pub fn commit_member_add(&self, secret: &SecretKey, op: &Op) -> Result<Outcome> {
        let OpBody::MemberAdd {
            device,
            name,
            platform,
            ..
        } = &op.body
        else {
            return Err(Error::InvalidArgument("not an admission".into()));
        };
        {
            let mut conn = self.lock()?;
            let tx = conn.transaction()?;
            forget_log(&tx, self.me, device)?;
            tx.commit()?;
        }
        let outcome = self.ingest(std::slice::from_ref(op), None, hlc::wall_ms())?;
        if outcome.applied.iter().any(|o| o.hash == op.hash) {
            return Ok(outcome);
        }
        Ok(self.append_member_add(secret, *device, name, *platform)?.1)
    }

    /// Removes `device` from the circle, for good (`device` may be this
    /// device: it leaves).
    pub fn append_member_remove(
        &self,
        secret: &SecretKey,
        device: DeviceId,
    ) -> Result<(Op, Outcome)> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        if !load_member(&tx, &device)?.is_some_and(|m| m.active) {
            return Err(Error::NotMember);
        }
        let body = OpBody::MemberRemove {
            circle: circle_id(&tx)?,
            device,
        };
        let (op, outcome) = append_in_tx(&tx, self.me, secret, body)?;
        tx.commit()?;
        Ok((op, outcome))
    }

    /// Stores and applies verified operations received from a peer (`from`:
    /// the device at the other end of the connection) or the mailbox
    /// (`None`). Duplicates are ignored; order does not matter: operations
    /// that cannot be linked to their author's log yet wait until they can.
    ///
    /// * Nothing signed by a device on the list of removed devices is taken.
    /// * A membership operation signed by a member takes effect at once,
    ///   whether or not it links to the author's log yet.
    /// * Where `from` itself presents an operation of its own log that does
    ///   not agree with the copy held here, the copy is dropped and the
    ///   operation taken (the device is the authority on its own log); the
    ///   device is listed in `Outcome::rewound`. Anybody else's version of a
    ///   log held here is ignored.
    pub fn ingest(&self, ops: &[Op], from: Option<DeviceId>, now_ms: u64) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = Before::load(&tx)?;
        let mut outcome = Outcome::default();
        let circle = circle_id(&tx)?;
        let mut dirty = false;
        for op in ops {
            if counts_on_its_own(&tx, self.me, &circle, op)? {
                dirty |= index_mop(&tx, &circle, op)?;
            }
            if is_removed(&tx, &op.author)? {
                outcome.refused += 1;
                continue;
            }
            ingest_one(
                &tx,
                self.me,
                &circle,
                op,
                from,
                now_ms,
                &mut outcome,
                &mut dirty,
            )?;
        }
        settle(&tx, &circle, now_ms, &mut outcome, &mut dirty)?;
        if dirty {
            evaluate_members(&tx)?;
        }
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Takes in membership operations that came on their own (an
    /// admission a device presents when it connects, the removal a peer
    /// explains a refusal with): each counts when it belongs to the current
    /// circle and its author is a member here (a removal of this device: see
    /// `counts_on_its_own`). Nothing enters a log.
    pub fn accept_member_ops(&self, ops: &[Op]) -> Result<Outcome> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let before = Before::load(&tx)?;
        let circle = circle_id(&tx)?;
        let mut dirty = false;
        for op in ops {
            if counts_on_its_own(&tx, self.me, &circle, op)? {
                dirty |= index_mop(&tx, &circle, op)?;
            }
        }
        if dirty {
            evaluate_members(&tx)?;
        }
        let mut outcome = Outcome::default();
        finish_outcome(&tx, self.me, &before, &mut outcome)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// `author` says its own log is `seq` long and ends in `tip`. If the
    /// copy held here does not agree (it is longer, or has another
    /// operation there), it is dropped: the author is the authority on its
    /// log, and sends it again. Returns whether it was dropped.
    pub fn drop_divergent_log(&self, author: &DeviceId, seq: u64, tip: &Tag) -> Result<bool> {
        if *author == self.me {
            return Ok(false);
        }
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let (contig, _) = chain_of(&tx, author)?;
        let diverged =
            contig > seq || (seq > 0 && contig >= seq && hash_at(&tx, author, seq)? != Some(*tip));
        if diverged {
            forget_log(&tx, self.me, author)?;
            tx.commit()?;
        }
        Ok(diverged)
    }

    /// Version vector: how much of each log is held without gaps.
    pub fn version_vector(&self) -> Result<BTreeMap<DeviceId, u64>> {
        let conn = self.lock()?;
        Ok(authors(&conn)?.into_iter().collect())
    }

    /// The version vector with the hash each log has at its position.
    pub fn version_tips(&self) -> Result<Vec<(DeviceId, u64, Tag)>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT author, contig, tip FROM chains WHERE author NOT IN (SELECT device FROM removed) ORDER BY author")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                device_from_row(r.get(0)?)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (device, seq, tip) = row?;
            out.push((device, seq, to_tag(&tip)?));
        }
        Ok(out)
    }

    /// Length of the verified, gap-free log held for `author`.
    pub fn max_seq(&self, author: &DeviceId) -> Result<u64> {
        let conn = self.lock()?;
        Ok(chain_of(&conn, author)?.0)
    }

    /// Every log held (but those of removed devices: they are not passed on),
    /// with its length.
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

    /// Number of stored operations (diagnostics and tests).
    pub fn op_count(&self) -> Result<u64> {
        let conn = self.lock()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM ops", [], |r| r.get::<_, i64>(0))? as u64)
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
            "SELECT f.author, f.seq FROM files f WHERE f.state IN \
             ('queued', 'downloading', 'waiting_direct', 'need_relay_confirm', 'waiting_peer') \
             AND EXISTS (SELECT 1 FROM msgs m WHERE m.author = f.author AND m.stamp = f.seq)",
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

    /// Marks a download complete. The author is to be told (see
    /// [`Store::file_done_untold`]).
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
             stored_ms = ?8, exported_ms = NULL, done_told = 0 WHERE author = ?1 AND seq = ?2",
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
    pub(crate) fn encoded_source(&self, source: &LocalSource) -> Result<LocalSource> {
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

    /// Every file item with a local copy (`Done` or `Local`), deleted or not.
    pub fn stored_files(&self) -> Result<Vec<StoredFile>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT f.author, f.seq, f.state, f.local_path, f.src_size, f.stored_ms, f.exported_ms, \
             NOT EXISTS (SELECT 1 FROM msgs m WHERE m.author = f.author AND m.stamp = f.seq) \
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
            "SELECT f.local_path, f.part_path FROM files f WHERE EXISTS \
             (SELECT 1 FROM msgs m WHERE m.author = f.author AND m.stamp = f.seq) \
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

    /// Queues ledger operations for offline delivery to `recipients`.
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

    /// Number of queued ledger operations plus messages still waiting to
    /// be handed over (one per item and recipient).
    pub fn outbox_len(&self) -> Result<u64> {
        let conn = self.lock()?;
        let n: i64 = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM outbox) + (SELECT COUNT(*) FROM deliveries WHERE state = 1)",
            [],
            |r| r.get(0),
        )?;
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
            1 => RelayChoice::AllowRelay,
            2 => RelayChoice::Wait,
            3 => RelayChoice::AllowBluetooth,
            4 => RelayChoice::AllowBoth,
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

fn member_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MemberRow> {
    let device = device_from_row(r.get(0)?)?;
    let name: String = r.get(2)?;
    let relay: String = r.get(4)?;
    Ok(MemberRow {
        device,
        active: r.get(1)?,
        name: if name.is_empty() {
            device.short()
        } else {
            name
        },
        platform: Platform::parse_lossy(&r.get::<_, String>(3)?),
        relay_url: (!relay.is_empty()).then_some(relay),
    })
}

const MEMBER_SELECT: &str = "SELECT m.device, m.active, \
    COALESCE(d.name, ''), COALESCE(d.platform, 'cli'), COALESCE(d.relay_url, '') \
    FROM members m LEFT JOIN devinfo d ON d.device = m.device";

fn load_members(conn: &Connection) -> Result<Vec<MemberRow>> {
    let mut stmt = conn.prepare(&format!("{MEMBER_SELECT} ORDER BY 3, m.device"))?;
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

/// Name and platform of every device this store has heard of, as last
/// seen (also devices of circles this device was in before: their old
/// messages keep their names). For members this is their current one.
type Names = BTreeMap<DeviceId, (String, Platform)>;

fn member_names(conn: &Connection) -> Result<Names> {
    let mut stmt = conn.prepare("SELECT device, name, platform FROM names")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            device_from_row(r.get(0)?)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (device, name, platform) = row?;
        if !name.is_empty() {
            map.insert(device, (name, Platform::parse_lossy(&platform)));
        }
    }
    Ok(map)
}

fn devices(conn: &Connection, sql: &str) -> Result<BTreeSet<DeviceId>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([], |r| device_from_row(r.get(0)?))?;
    rows.collect::<rusqlite::Result<BTreeSet<_>>>()
        .map_err(Into::into)
}

/// The members.
fn active_set(conn: &Connection) -> Result<BTreeSet<DeviceId>> {
    devices(conn, "SELECT device FROM members WHERE active = 1")
}

/// The circle's list of removed devices.
fn removed_set(conn: &Connection) -> Result<BTreeSet<DeviceId>> {
    devices(conn, "SELECT device FROM removed")
}

fn is_active(conn: &Connection, device: &DeviceId) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM members WHERE device = ?1 AND active = 1")?
        .exists([blob(device)])?)
}

fn is_removed(conn: &Connection, device: &DeviceId) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM removed WHERE device = ?1")?
        .exists([blob(device)])?)
}

/// Whether a membership operation of `circle` counts on its own, before
/// (or without) being on its author's log held here: when a member signed
/// it; and a removal of this device whoever signed it (the evaluation
/// still counts it only if the signer was ever admitted). The latter lets
/// a device that removed its remover in the meantime learn that it is out,
/// instead of staying stuck with members that refuse it.
fn counts_on_its_own(conn: &Connection, me: DeviceId, circle: &CircleId, op: &Op) -> Result<bool> {
    let Some(m) = op.as_member_op(circle) else {
        return Ok(false);
    };
    Ok((m.removal && m.device == me) || is_active(conn, &op.author)?)
}

/// The body admitting `device`, if this device may admit it.
fn member_add_body(
    conn: &Connection,
    me: DeviceId,
    device: DeviceId,
    name: &str,
    platform: Platform,
) -> Result<OpBody> {
    if !is_active(conn, &me)? {
        return Err(Error::InvalidState(
            "this device is not a member of its circle".into(),
        ));
    }
    Ok(OpBody::MemberAdd {
        circle: circle_id(conn)?,
        device,
        name: name.to_string(),
        platform,
    })
}

/// Most circles whose farewell is kept.
const MAX_FAREWELLS: i64 = 16;

/// Forgets everything that belongs to the circle being left (not this
/// device's own log, not the messages). Deliveries that did not get through
/// are cancelled; returns their messages.
fn clear_circle_state(tx: &Transaction<'_>, me: DeviceId) -> Result<Vec<ItemId>> {
    for table in [
        "roots",
        "mops",
        "removed",
        "members",
        "peer_addrs",
        // Retractions kept from the members of the circle being left.
        "retracts",
    ] {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    // The logs of the other devices belonged to that circle.
    tx.execute("DELETE FROM ops WHERE author != ?1", [blob(&me)])?;
    tx.execute("DELETE FROM chains WHERE author != ?1", [blob(&me)])?;
    tx.execute("DELETE FROM pending", [])?;
    tx.execute("DELETE FROM devinfo WHERE device != ?1", [blob(&me)])?;
    tx.execute("DELETE FROM meta WHERE key = 'join_op'", [])?;
    msgs::cancel_all_undelivered(tx, me)
}

/// Drops the copy of `author`'s log held here (never this device's own).
fn forget_log(tx: &Transaction<'_>, me: DeviceId, author: &DeviceId) -> Result<()> {
    if *author == me {
        return Ok(());
    }
    tx.execute("DELETE FROM ops WHERE author = ?1", [blob(author)])?;
    tx.execute("DELETE FROM chains WHERE author = ?1", [blob(author)])?;
    tx.execute("DELETE FROM pending WHERE author = ?1", [blob(author)])?;
    // Its device information is taken again from the log that comes.
    tx.execute(
        "UPDATE devinfo SET seq = 0 WHERE device = ?1",
        [blob(author)],
    )?;
    Ok(())
}

/// See [`Store::authors`].
fn authors(conn: &Connection) -> Result<Vec<(DeviceId, u64)>> {
    let mut stmt = conn.prepare_cached("SELECT author, contig FROM chains WHERE author NOT IN (SELECT device FROM removed) ORDER BY author")?;
    let rows = stmt.query_map([], |r| {
        Ok((device_from_row(r.get(0)?)?, r.get::<_, i64>(1)? as u64))
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

/// Enters a membership operation of `circle` into the index. Returns
/// whether it is new.
fn index_mop(tx: &Transaction<'_>, circle: &CircleId, op: &Op) -> Result<bool> {
    let Some(m) = op.as_member_op(circle) else {
        return Ok(false);
    };
    Ok(tx.execute(
        "INSERT OR IGNORE INTO mops (hash, author, device, removal, ts, payload, sig) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            op.hash.as_slice(),
            blob(&m.author),
            blob(&m.device),
            m.removal,
            to_i64(m.ts)?,
            op.payload,
            op.signature
        ],
    )? > 0)
}

/// Recomputes the `members` table and the list of removed devices.
fn evaluate_members(tx: &Transaction<'_>) -> Result<()> {
    let roots = devices(tx, "SELECT device FROM roots")?;
    let mut ops = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT author, device, removal, ts FROM mops")?;
        let rows = stmt.query_map([], |r| {
            Ok(MemberOp {
                author: device_from_row(r.get(0)?)?,
                device: device_from_row(r.get(1)?)?,
                removal: r.get(2)?,
                ts: r.get::<_, i64>(3)? as u64,
            })
        })?;
        for row in rows {
            ops.push(row?);
        }
    }
    let mut kept: BTreeMap<DeviceId, u64> = BTreeMap::new();
    {
        let mut stmt = tx.prepare("SELECT device, ts FROM removed")?;
        let rows = stmt.query_map([], |r| {
            Ok((device_from_row(r.get(0)?)?, r.get::<_, i64>(1)? as u64))
        })?;
        for row in rows {
            let (device, ts) = row?;
            kept.insert(device, ts);
        }
    }
    let view = membership::evaluate(&roots, &ops, &kept);
    // Brought back by a newer admission.
    for device in kept.keys().filter(|d| !view.removed.contains_key(d)) {
        tx.execute("DELETE FROM removed WHERE device = ?1", [blob(device)])?;
    }
    // Removed now, or by a newer removal: keep that removal (what is shown
    // to the device).
    for (device, ts) in &view.removed {
        if kept.get(device) == Some(ts) {
            continue;
        }
        let mut stmt = tx.prepare_cached(
            "SELECT author, payload, sig FROM mops WHERE removal = 1 AND device = ?1 AND ts = ?2",
        )?;
        let rows = stmt.query_map(params![blob(device), to_i64(*ts)?], |r| {
            Ok((
                device_from_row(r.get(0)?)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?;
        for row in rows {
            let (author, payload, sig) = row?;
            if view.admitted.contains(&author) {
                tx.execute(
                    "INSERT OR REPLACE INTO removed (device, ts, payload, sig) VALUES (?1, ?2, ?3, ?4)",
                    params![blob(device), to_i64(*ts)?, payload, sig],
                )?;
                break;
            }
        }
    }
    tx.execute("DELETE FROM members", [])?;
    for device in view.admitted.iter().chain(view.removed.keys()) {
        tx.execute(
            "INSERT OR REPLACE INTO members (device, active) VALUES (?1, ?2)",
            params![blob(device), view.is_member(device)],
        )?;
    }
    Ok(())
}

/// State before a batch, to report what the batch changed.
struct Before {
    active: BTreeSet<DeviceId>,
}

impl Before {
    fn load(conn: &Connection) -> Result<Self> {
        Ok(Self {
            active: active_set(conn)?,
        })
    }
}

fn append_in_tx(
    tx: &Transaction<'_>,
    me: DeviceId,
    secret: &SecretKey,
    body: OpBody,
) -> Result<(Op, Outcome)> {
    let before = Before::load(tx)?;
    let mut clock = load_hlc(tx)?;
    let now_ms = hlc::wall_ms();
    let circle = circle_id(tx)?;
    let mut outcome = Outcome::default();
    let mut dirty = false;
    let ts = clock.tick(now_ms);
    let (contig, tip) = chain_of(tx, &me)?;
    let op = Op::create(secret, contig + 1, ts, tip, body)?;
    if op.author != me {
        return Err(Error::InvalidState(
            "secret key does not belong to this store".into(),
        ));
    }
    commit_op(tx, &circle, &op, &mut outcome, &mut dirty)?;
    save_hlc(tx, &clock)?;
    if dirty {
        evaluate_members(tx)?;
    }
    finish_outcome(tx, me, &before, &mut outcome)?;
    Ok((op, outcome))
}

/// Appends `op` to its author's verified log and applies its effects. The
/// caller has checked that it links to the current end of that log.
fn commit_op(
    tx: &Transaction<'_>,
    circle: &CircleId,
    op: &Op,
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
        OpBody::MemberAdd {
            circle: c,
            device,
            name,
            platform,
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

/// Commits waiting operations of `author` for as long as the next one
/// links to the end of its log.
fn drain(
    tx: &Transaction<'_>,
    circle: &CircleId,
    author: &DeviceId,
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<()> {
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
            return Ok(());
        };
        let op = Op::from_stored(payload, sig)?;
        commit_op(tx, circle, &op, outcome, dirty)?;
    }
}

#[allow(clippy::too_many_arguments)]
fn ingest_one(
    tx: &Transaction<'_>,
    me: DeviceId,
    circle: &CircleId,
    op: &Op,
    from: Option<DeviceId>,
    now_ms: u64,
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<()> {
    let (mut contig, mut tip) = chain_of(tx, &op.author)?;
    // The author itself presents an operation of its log that the copy
    // held here contradicts: its word counts. (Nobody else's does.)
    let own_word = from == Some(op.author) && op.author != me;
    let contradicts = if op.seq <= contig {
        hash_at(tx, &op.author, op.seq)? != Some(op.hash)
    } else {
        op.seq == contig + 1 && op.prev != tip
    };
    if contradicts && own_word {
        forget_log(tx, me, &op.author)?;
        outcome.rewound.push(op.author);
        (contig, tip) = (0, ZERO);
    }
    if op.seq <= contig {
        // Held already, or another version nobody can vouch for.
        return Ok(());
    }
    if op.seq == contig + 1 && op.prev == tip {
        commit_op(tx, circle, op, outcome, dirty)?;
        drain(tx, circle, &op.author, outcome, dirty)?;
    } else {
        // A gap: wait.
        stash(tx, op, now_ms, outcome)?;
    }
    Ok(())
}

/// Commits what waited for the operations of this batch, and drops what
/// waits from removed devices. Then lets the clock follow.
fn settle(
    tx: &Transaction<'_>,
    circle: &CircleId,
    now_ms: u64,
    outcome: &mut Outcome,
    dirty: &mut bool,
) -> Result<()> {
    tx.execute(
        "DELETE FROM pending WHERE author IN (SELECT device FROM removed)",
        [],
    )?;
    let waiting = devices(tx, "SELECT DISTINCT author FROM pending")?;
    for author in waiting {
        drain(tx, circle, &author, outcome, dirty)?;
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
    // Deliveries to removed devices do not go on, and their kept
    // retractions go.
    outcome.cancelled.extend(msgs::cancel_to_removed(tx, me)?);
    Ok(())
}

#[path = "store_msgs.rs"]
mod msgs;
pub use msgs::{MsgOutcome, Verdict};

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
