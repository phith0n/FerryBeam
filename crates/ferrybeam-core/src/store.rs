//! SQLite storage: the device roster, the messages, the deliveries and the
//! local state of files.
//!
//! All state lives in one database file. The roster (who is a member, see
//! [`crate::roster`]) is held in memory and written to the `roster` and
//! `profiles` tables in the same transaction as what a change of it causes
//! (deliveries to devices that are out are cancelled). Every membership
//! decision is made by [`Roster`]; this module only stores its rows.
//! Messages (texts, file entries, retractions) live in `msgs` and travel
//! between their author and recipients only (see the `msgs` submodule and
//! `docs/architecture/messaging.md`).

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
    roster::{self, Hello, Profile, Record, Roster, Status},
    types::{
        ConnState, DeviceId, FileItem, FileState, ItemContent, ItemId, Platform, TimelineItem,
    },
};

/// Layout of the database. A database with any other layout is refused
/// (the user deletes the data directory).
const SCHEMA_VERSION: i64 = 7;

const SCHEMA: &str = r#"
CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
-- The roster: the newest membership record each writer wrote about each
-- device (status 1 = present, 2 = removed), as signed. `current`: this is
-- the newest record about its subject, the one that says what it is now.
CREATE TABLE roster (
    subject BLOB NOT NULL,
    writer BLOB NOT NULL,
    status INTEGER NOT NULL,
    stamp INTEGER NOT NULL,
    sig BLOB NOT NULL,
    current INTEGER NOT NULL,
    PRIMARY KEY (subject, writer)
) WITHOUT ROWID;
-- The newest profile each device wrote about itself. `live`: part of the
-- roster now. The others are kept for their names only (messages of
-- devices this one was in a group with still show who wrote them).
CREATE TABLE profiles (
    subject BLOB PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    relay_url TEXT NOT NULL,
    stamp INTEGER NOT NULL,
    sig BLOB NOT NULL,
    live INTEGER NOT NULL
) WITHOUT ROWID;
-- Every message this device holds (its own and those sent to it), with
-- the signed bytes and the fields shown in the timeline.
CREATE TABLE msgs (
    author BLOB NOT NULL,
    stamp INTEGER NOT NULL,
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
-- Devices the roster has to be mailed to (it changed while they were not
-- connected). Messages wait in `deliveries`.
CREATE TABLE outbox (recipient BLOB PRIMARY KEY, added_ms INTEGER NOT NULL) WITHOUT ROWID;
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

/// Most direct addresses remembered per peer.
const MAX_PEER_ADDRS: usize = 8;

/// A device of the roster with what its profile says.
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
    /// When it joined (see [`Roster::joined_ms`]).
    pub joined_ms: Option<u64>,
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

/// What a change of the roster did.
#[derive(Debug, Default)]
pub struct RosterOutcome {
    /// The roster is not what it was (members, or a profile).
    pub changed: bool,
    /// Devices that became members.
    pub added_members: Vec<DeviceId>,
    /// Devices that stopped being members.
    pub removed_members: Vec<DeviceId>,
    /// This device was in a group and is on its own now.
    pub left_group: bool,
    /// This device's messages whose deliveries were cancelled because the
    /// recipient is not a member any more.
    pub cancelled: Vec<ItemId>,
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
    /// The roster as stored. Locked before `conn` where both are needed.
    roster: Mutex<Roster>,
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
        let conn = crate::sys::db::open(path)?;
        let root = path
            .parent()
            .map(crate::sys::fs::absolute)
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
        match meta_get(&conn, "device")? {
            None => meta_set(&conn, "device", me.as_bytes())?,
            Some(owner) if owner == me.as_bytes() => {}
            Some(_) => {
                return Err(Error::Storage(
                    "the database belongs to a different device key".into(),
                ))
            }
        }
        let roster = load_roster(&conn, me)?;
        Ok(Self {
            conn: Mutex::new(Some(conn)),
            roster: Mutex::new(roster),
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

    // ------------------------------------------------------------ roster

    fn roster(&self) -> MutexGuard<'_, Roster> {
        // The roster is replaced as a whole after its rows were stored, so
        // a poisoned lock still guards a consistent value.
        self.roster.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Applies `change` to the roster and stores the result together with
    /// what follows from it (deliveries to devices that are not members any
    /// more are cancelled), all or nothing.
    fn change_roster<T>(
        &self,
        change: impl FnOnce(&mut Roster) -> T,
    ) -> Result<(T, RosterOutcome)> {
        let mut held = self.roster();
        let mut next = held.clone();
        let value = change(&mut next);
        let mut outcome = RosterOutcome::default();
        if next == *held {
            // Still fails once the database is closed.
            drop(self.lock()?);
            return Ok((value, outcome));
        }
        let rows_changed = next.hello() != held.hello();
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        save_roster(&tx, &next)?;
        if rows_changed {
            let before: BTreeSet<DeviceId> = held.members().into_iter().collect();
            let after: BTreeSet<DeviceId> = next.members().into_iter().collect();
            outcome.changed = true;
            outcome.added_members = after.difference(&before).copied().collect();
            outcome.removed_members = before.difference(&after).copied().collect();
            outcome.left_group = !held.known().is_empty() && next.known().is_empty();
            outcome.cancelled = if outcome.left_group {
                clear_group_state(&tx, self.me)?
            } else {
                msgs::cancel_to_non_members(&tx, self.me)?
            };
        }
        tx.commit()?;
        *held = next;
        Ok((value, outcome))
    }

    /// On the first start: writes this device's profile. Returns true when
    /// it did.
    pub fn init_profile(&self, secret: &SecretKey, name: &str, platform: Platform) -> Result<bool> {
        if self.roster().profile(&self.me).is_some() {
            return Ok(false);
        }
        self.set_profile(secret, name, platform, None, hlc::wall_ms())?;
        Ok(true)
    }

    fn row(roster: &Roster, device: DeviceId) -> MemberRow {
        let profile = roster.profile(&device);
        MemberRow {
            device,
            active: roster.is_member(&device),
            name: profile
                .map(|p| p.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| device.short()),
            platform: profile.map(Profile::platform).unwrap_or(Platform::Cli),
            relay_url: profile.and_then(|p| p.relay_url.clone()),
            joined_ms: roster.joined_ms(&device),
        }
    }

    /// This device and every device the roster has a record about (members
    /// and removed ones), by name.
    pub fn all_members(&self) -> Result<Vec<MemberRow>> {
        drop(self.lock()?);
        let roster = self.roster();
        let mut rows: Vec<MemberRow> = std::iter::once(self.me)
            .chain(roster.known())
            .map(|d| Self::row(&roster, d))
            .collect();
        rows.sort_by(|a, b| a.name.cmp(&b.name).then(a.device.cmp(&b.device)));
        Ok(rows)
    }

    /// Members only (this device included).
    pub fn active_members(&self) -> Result<Vec<MemberRow>> {
        Ok(self
            .all_members()?
            .into_iter()
            .filter(|m| m.active)
            .collect())
    }

    /// One row: this device, or a device the roster has a record about.
    pub fn member(&self, device: &DeviceId) -> Result<Option<MemberRow>> {
        drop(self.lock()?);
        let roster = self.roster();
        let listed = *device == self.me || roster.record(device).is_some();
        Ok(listed.then(|| Self::row(&roster, *device)))
    }

    /// True when `device` is a member (this device is).
    pub fn is_active_member(&self, device: &DeviceId) -> Result<bool> {
        drop(self.lock()?);
        Ok(self.roster().is_member(device))
    }

    /// What the roster says about `peer`.
    pub fn verdict(&self, peer: &DeviceId) -> roster::Verdict {
        self.roster().verdict(peer)
    }

    /// The whole roster, as sent to other devices.
    pub fn roster_hello(&self) -> Hello {
        self.roster().hello()
    }

    /// What goes into the mailbox of `recipient` when the roster changed:
    /// all of it for a member; for a device that is not one (it was just
    /// removed) only the record that says so. A removed device must not
    /// get the group's roster by mail: it may read it after it joined
    /// another group, and would carry this one along.
    pub fn roster_for_mail(&self, recipient: &DeviceId) -> Hello {
        let roster = self.roster();
        if roster.is_member(recipient) {
            return roster.hello();
        }
        Hello {
            records: roster.record(recipient).cloned().into_iter().collect(),
            profiles: Vec::new(),
        }
    }

    /// The record that says this device was removed or left, while it has
    /// not been paired again (see [`Roster::own_removal`]).
    pub fn own_removal(&self) -> Option<Record> {
        self.roster().own_removal().cloned()
    }

    /// Every device the roster has a record about: the members first, then
    /// the removed ones, the most recently removed first.
    pub fn known_devices(&self) -> Vec<DeviceId> {
        let roster = self.roster();
        let mut removed: Vec<(u64, DeviceId)> = roster
            .known()
            .into_iter()
            .filter(|d| !roster.is_member(d))
            .map(|d| (roster.record(&d).map(|r| r.stamp).unwrap_or(0), d))
            .collect();
        removed.sort_by(|a, b| b.cmp(a));
        let mut out = roster.members();
        out.extend(removed.into_iter().map(|(_, d)| d));
        out
    }

    /// Takes in a roster (or rows of one) received from another device or
    /// the mailbox: "The merge rule" in `docs/architecture/membership.md`.
    pub fn merge_roster(
        &self,
        secret: &SecretKey,
        hello: &Hello,
        now_ms: u64,
    ) -> Result<RosterOutcome> {
        self.check_key(secret)?;
        Ok(self.change_roster(|r| r.merge(secret, hello, now_ms))?.1)
    }

    /// Writes this device's profile (name, platform, relay url).
    pub fn set_profile(
        &self,
        secret: &SecretKey,
        name: &str,
        platform: Platform,
        relay_url: Option<&str>,
        now_ms: u64,
    ) -> Result<RosterOutcome> {
        if name.len() > roster::MAX_DEVICE_NAME_BYTES {
            return Err(Error::TooLarge("device name is too long".into()));
        }
        if relay_url.is_some_and(|u| u.len() > roster::MAX_URL_BYTES) {
            return Err(Error::TooLarge("relay url is too long".into()));
        }
        self.check_key(secret)?;
        Ok(self
            .change_roster(|r| r.set_profile(secret, name, platform, relay_url, now_ms))?
            .1)
    }

    fn check_key(&self, secret: &SecretKey) -> Result<()> {
        if DeviceId::from(secret.public()) != self.me {
            return Err(Error::InvalidState(
                "secret key does not belong to this store".into(),
            ));
        }
        Ok(())
    }

    /// Removes `device` from the group. `None`: it is not a member (or is
    /// this device), nothing changed.
    pub fn remove_member(
        &self,
        secret: &SecretKey,
        device: &DeviceId,
        now_ms: u64,
    ) -> Result<Option<(Record, RosterOutcome)>> {
        self.check_key(secret)?;
        let (record, outcome) = self.change_roster(|r| r.remove(secret, device, now_ms))?;
        Ok(record.map(|r| (r, outcome)))
    }

    /// Leaves the group: this device is on its own afterwards. Returns the
    /// record to show the devices that were members.
    pub fn leave(&self, secret: &SecretKey, now_ms: u64) -> Result<(Record, RosterOutcome)> {
        self.check_key(secret)?;
        self.change_roster(|r| r.leave(secret, now_ms))
    }

    /// Pairing, the device that showed the code, step 1 (of the roster only
    /// the clock moves): see [`Roster::pair_host_accept`].
    pub fn pair_host_accept(
        &self,
        secret: &SecretKey,
        joiner: &DeviceId,
        req: &Hello,
        now_ms: u64,
    ) -> Result<(Hello, Record)> {
        self.check_key(secret)?;
        Ok(self
            .change_roster(|r| r.pair_host_accept(secret, joiner, req, now_ms))?
            .0)
    }

    /// Pairing, the device that used the code: see
    /// [`Roster::pair_joiner_commit`]. Returns `E2`.
    pub fn pair_joiner_commit(
        &self,
        secret: &SecretKey,
        host: &DeviceId,
        accept: &Hello,
        e1: &Record,
        now_ms: u64,
    ) -> Result<(Record, RosterOutcome)> {
        self.check_key(secret)?;
        self.change_roster(|r| r.pair_joiner_commit(secret, host, accept, e1, now_ms))
    }

    /// Pairing, the device that showed the code, once the joiner confirmed:
    /// see [`Roster::pair_host_commit`].
    pub fn pair_host_commit(
        &self,
        secret: &SecretKey,
        req: &Hello,
        e1: &Record,
        e2: &Record,
        now_ms: u64,
    ) -> Result<RosterOutcome> {
        self.check_key(secret)?;
        Ok(self
            .change_roster(|r| r.pair_host_commit(secret, req, e1, e2, now_ms))?
            .1)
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

    /// Notes that the roster has to be mailed to `recipients`.
    pub fn outbox_add(&self, recipients: &[DeviceId], now_ms: u64) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO outbox (recipient, added_ms) VALUES (?1, ?2) \
                 ON CONFLICT (recipient) DO UPDATE SET added_ms = excluded.added_ms",
            )?;
            for r in recipients.iter().filter(|r| **r != self.me) {
                stmt.execute(params![blob(r), to_i64(now_ms)?])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The devices the roster waits to be mailed to, with the time each was
    /// noted (Unix milliseconds).
    pub fn outbox(&self) -> Result<Vec<(DeviceId, u64)>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT recipient, added_ms FROM outbox ORDER BY recipient")?;
        let rows = stmt.query_map([], |r| {
            Ok((device_from_row(r.get(0)?)?, r.get::<_, i64>(1)? as u64))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Number of things still waiting to be handed over: rosters to mail
    /// plus messages (one per item and recipient).
    pub fn outbox_len(&self) -> Result<u64> {
        let conn = self.lock()?;
        let n: i64 = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM outbox) + (SELECT COUNT(*) FROM deliveries WHERE state = 1)",
            [],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    /// The roster reached `recipient` (or need not be mailed to it).
    pub fn outbox_clear(&self, recipient: &DeviceId) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM outbox WHERE recipient = ?1", [blob(recipient)])?;
        Ok(())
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

fn sig_from_row(bytes: Vec<u8>) -> rusqlite::Result<[u8; 64]> {
    bytes.try_into().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Blob,
            "signature must be 64 bytes".into(),
        )
    })
}

/// Reads the roster as stored.
fn load_roster(conn: &Connection, me: DeviceId) -> Result<Roster> {
    let last = meta_get(conn, "roster_hlc")?
        .and_then(|b| <[u8; 8]>::try_from(b.as_slice()).ok())
        .map(u64::from_be_bytes)
        .unwrap_or(0);
    let mut records = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT subject, status, stamp, writer, sig FROM roster")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                device_from_row(r.get(0)?)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)? as u64,
                device_from_row(r.get(3)?)?,
                sig_from_row(r.get(4)?)?,
            ))
        })?;
        for row in rows {
            let (subject, status, stamp, writer, signature) = row?;
            let status = Status::from_code(status as u32)
                .ok_or_else(|| Error::Storage("corrupt roster row".into()))?;
            records.push(Record {
                subject,
                status,
                stamp,
                writer,
                signature,
            });
        }
    }
    let mut profiles = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT subject, name, platform, relay_url, stamp, sig FROM profiles WHERE live = 1",
        )?;
        let rows = stmt.query_map([], |r| {
            let relay: String = r.get(3)?;
            Ok(Profile {
                subject: device_from_row(r.get(0)?)?,
                name: r.get(1)?,
                platform: r.get(2)?,
                relay_url: (!relay.is_empty()).then_some(relay),
                stamp: r.get::<_, i64>(4)? as u64,
                signature: sig_from_row(r.get(5)?)?,
            })
        })?;
        for row in rows {
            profiles.push(row?);
        }
    }
    Ok(Roster::restore(me, last, records, profiles))
}

/// Writes the whole roster (it is small: two rows per device).
fn save_roster(tx: &Transaction<'_>, roster: &Roster) -> Result<()> {
    let hello = roster.hello();
    tx.execute("DELETE FROM roster", [])?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO roster (subject, status, stamp, writer, sig, current) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for r in &hello.records {
            stmt.execute(params![
                blob(&r.subject),
                r.status.code(),
                to_i64(r.stamp)?,
                blob(&r.writer),
                r.signature.as_slice(),
                roster.record(&r.subject) == Some(r)
            ])?;
        }
    }
    tx.execute("UPDATE profiles SET live = 0", [])?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR REPLACE INTO profiles (subject, name, platform, relay_url, stamp, sig, live) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)",
        )?;
        for p in &hello.profiles {
            stmt.execute(params![
                blob(&p.subject),
                p.name,
                p.platform,
                p.relay_url.as_deref().unwrap_or_default(),
                to_i64(p.stamp)?,
                p.signature.as_slice()
            ])?;
        }
    }
    meta_set(tx, "roster_hlc", &roster.hlc_last().to_be_bytes())
}

/// Name and platform of every device this store has heard of, as last
/// seen (also devices this one was in a group with before: their old
/// messages keep their names). For members this is their current one.
type Names = BTreeMap<DeviceId, (String, Platform)>;

fn member_names(conn: &Connection) -> Result<Names> {
    let mut stmt = conn.prepare("SELECT subject, name, platform FROM profiles")?;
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

/// The members as stored (the other devices; this device only when another
/// one wrote a record about it).
fn active_set(conn: &Connection) -> Result<BTreeSet<DeviceId>> {
    devices(
        conn,
        "SELECT subject FROM roster WHERE current = 1 AND status = 1",
    )
}

/// The devices the roster lists as removed.
fn removed_set(conn: &Connection) -> Result<BTreeSet<DeviceId>> {
    devices(
        conn,
        "SELECT subject FROM roster WHERE current = 1 AND status = 2",
    )
}

/// Forgets what belonged to the group being left (not the messages).
/// Deliveries that did not get through are cancelled; returns their
/// messages.
fn clear_group_state(tx: &Transaction<'_>, me: DeviceId) -> Result<Vec<ItemId>> {
    for table in [
        "peer_addrs",
        "outbox",
        // Retractions kept from the members of the group being left.
        "retracts",
    ] {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    msgs::cancel_all_undelivered(tx, me)
}

#[path = "store_msgs.rs"]
mod msgs;
pub use msgs::{MsgOutcome, Verdict};

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
