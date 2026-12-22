//! Unit tests of the store: the roster as stored, settings, files, messages.
//!
//! The merge rules themselves are tested in `roster.rs`; here the same
//! situations go through the database, with what a change of the roster
//! does to deliveries.

use super::*;
use crate::proto;

struct Dev {
    sk: SecretKey,
    id: DeviceId,
    store: Store,
}

fn dev(name: &str) -> Dev {
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    let store = Store::open_in_memory(id).unwrap();
    assert!(store.init_profile(&sk, name, Platform::Cli).unwrap());
    Dev { sk, id, store }
}

fn now() -> u64 {
    hlc::wall_ms()
}

impl Dev {
    fn remove(&self, other: &DeviceId) -> RosterOutcome {
        self.store
            .remove_member(&self.sk, other, now())
            .unwrap()
            .expect("a member")
            .1
    }

    /// Pairs with `host` the way `pair.rs` does: this device used a code
    /// `host` showed.
    fn join(&self, host: &Dev) {
        let req = self.store.roster_hello();
        let (accept, e1) = host
            .store
            .pair_host_accept(&host.sk, &self.id, &req, now())
            .unwrap();
        let (e2, _) = self
            .store
            .pair_joiner_commit(&self.sk, &host.id, &accept, &e1, now())
            .unwrap();
        host.store
            .pair_host_commit(&host.sk, &req, &e1, &e2, now())
            .unwrap();
        assert!(self.active().contains(&host.id) && host.active().contains(&self.id));
    }

    /// Takes in `from`'s roster, as at the start of a session.
    fn pull(&self, from: &Dev) -> RosterOutcome {
        self.store
            .merge_roster(&self.sk, &from.store.roster_hello(), now())
            .unwrap()
    }

    fn active(&self) -> BTreeSet<DeviceId> {
        self.store
            .active_members()
            .unwrap()
            .into_iter()
            .map(|m| m.device)
            .collect()
    }
}

/// Full exchange in both directions.
fn sync(a: &Dev, b: &Dev) {
    for _ in 0..2 {
        a.pull(b);
        b.pull(a);
    }
}

fn sync_all(devs: &[&Dev]) {
    for _ in 0..2 {
        for a in devs {
            for b in devs {
                if a.id != b.id {
                    a.pull(b);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- roster

#[test]
fn first_start_writes_the_profile_once() {
    let a = dev("a");
    assert!(!a.store.init_profile(&a.sk, "other", Platform::Ios).unwrap());
    let rows = a.store.active_members().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].device, rows[0].name.as_str()), (a.id, "a"));
    assert!(a.store.roster_hello().records.is_empty());
    // Another device's key is refused.
    let other = SecretKey::generate();
    assert!(a
        .store
        .set_profile(&other, "x", Platform::Cli, None, now())
        .is_err());
}

#[test]
fn pairing_removal_and_leaving_go_through_the_database() {
    let (a, b, c) = (dev("a"), dev("b"), dev("c"));
    b.join(&a);
    c.join(&a);
    let outcome = b.pull(&a);
    assert!(outcome.changed);
    assert_eq!(outcome.added_members, vec![c.id]);
    assert_eq!(b.active().len(), 3);
    assert_eq!(b.store.member(&c.id).unwrap().unwrap().name, "c");
    // A removes C: C is listed as removed, nothing is said twice.
    let outcome = a.remove(&c.id);
    assert_eq!(outcome.removed_members, vec![c.id]);
    assert!(a
        .store
        .remove_member(&a.sk, &c.id, now())
        .unwrap()
        .is_none());
    assert!(!a.store.is_active_member(&c.id).unwrap());
    assert_eq!(a.store.verdict(&c.id), roster::Verdict::Removed);
    assert_eq!(a.store.known_devices(), vec![b.id, c.id]);
    assert_eq!(a.store.all_members().unwrap().len(), 3);
    // By mail a member gets the roster, the removed device only the record
    // that says so (alone it is enough for C: it knows A).
    assert_eq!(a.store.roster_for_mail(&b.id), a.store.roster_hello());
    let for_c = a.store.roster_for_mail(&c.id);
    assert!(for_c.profiles.is_empty());
    assert_eq!(for_c.records.len(), 1);
    assert_eq!(
        (for_c.records[0].subject, for_c.records[0].status),
        (c.id, Status::Removed)
    );
    assert!(a.store.roster_for_mail(&dev("x").id).is_empty());
    // C hears of it and is on its own; hearing it again says nothing.
    let outcome = c.pull(&a);
    assert!(outcome.changed && outcome.left_group);
    assert_eq!(c.active().len(), 1);
    assert!(c.store.own_removal().is_some());
    let again = c.pull(&a);
    assert!(!again.changed && !again.left_group);
    // B leaves.
    b.pull(&a);
    let (record, outcome) = b.store.leave(&b.sk, now()).unwrap();
    assert!(outcome.left_group);
    assert_eq!(b.store.own_removal(), Some(record.clone()));
    let shown = Hello {
        records: vec![record],
        profiles: vec![],
    };
    assert_eq!(
        a.store
            .merge_roster(&a.sk, &shown, now())
            .unwrap()
            .removed_members,
        vec![b.id]
    );
    assert_eq!(a.active().len(), 1);
    // Pairing again brings a removed device back.
    c.join(&a);
    assert!(c.store.own_removal().is_none());
}

#[test]
fn an_unconfirmed_pairing_leaves_nothing_on_the_host() {
    let (a, b) = (dev("a"), dev("b"));
    let before = a.store.roster_hello();
    a.store
        .pair_host_accept(&a.sk, &b.id, &b.store.roster_hello(), now())
        .unwrap();
    assert_eq!(a.store.roster_hello(), before);
    assert_eq!(a.store.verdict(&b.id), roster::Verdict::Unknown);
}

// ---------------------------------------------------------------- basics

#[test]
fn settings_and_peer_addresses_roundtrip() {
    let a = dev("a");
    a.store.set_setting("k", Some("v1")).unwrap();
    a.store.set_setting("k", Some("v2")).unwrap();
    assert_eq!(a.store.setting("k").unwrap().as_deref(), Some("v2"));
    a.store.set_setting("k", None).unwrap();
    assert_eq!(a.store.setting("k").unwrap(), None);
    let peer = DeviceId::from_bytes([9; 32]);
    for i in 0..(MAX_PEER_ADDRS as u64 + 4) {
        a.store
            .remember_peer_addr(&peer, &format!("10.0.0.{i}:1000"), i)
            .unwrap();
    }
    assert_eq!(a.store.peer_addrs(&peer).unwrap().len(), MAX_PEER_ADDRS);
}

#[test]
fn database_survives_reopen_and_closes_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let a = dev("a");
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    let (hello, own);
    {
        let store = Store::open(&path, id).unwrap();
        store.init_profile(&sk, "b", Platform::Cli).unwrap();
        let b = Dev {
            sk: sk.clone(),
            id,
            store,
        };
        b.join(&a);
        let c = dev("c");
        c.join(&a);
        b.pull(&a);
        b.remove(&c.id);
        hello = b.store.roster_hello();
        own = b.store.msg_count().unwrap();
        b.store.close();
        assert!(matches!(b.store.active_members(), Err(Error::Shutdown)));
        b.store.close(); // closing twice is fine
    }
    let store = Store::open(&path, id).unwrap();
    assert_eq!(store.roster_hello(), hello);
    assert_eq!(store.active_members().unwrap().len(), 2);
    assert_eq!(store.msg_count().unwrap(), own);
    // What is written next is newer than everything stored.
    let newest = hello.records.iter().map(|r| r.stamp).max().unwrap();
    let (record, _) = store.remove_member(&sk, &a.id, 1).unwrap().unwrap();
    assert!(record.stamp > newest);
    store.close();
    // Another device's key does not open it.
    let other = DeviceId::from(SecretKey::generate().public());
    assert!(matches!(Store::open(&path, other), Err(Error::Storage(_))));
    // No handle is left: the file and its companions can be removed.
    std::fs::remove_file(&path).unwrap();
    assert!(!dir.path().join("t.db-wal").exists());
    std::fs::remove_dir(dir.path()).unwrap();
}

#[test]
fn kept_files_are_stored_relative_to_the_data_directory() {
    let root = std::env::temp_dir().join("fb-codec").join("data");
    let codec = PathCodec::new(root.clone());
    let inside = root
        .join("files")
        .join("received")
        .join("ab-1")
        .join("照片.jpg");
    let text = codec.encode(&inside).unwrap();
    assert_eq!(text, "files/received/ab-1/照片.jpg");
    assert_eq!(codec.decode(&text), Some(inside.clone()));
    // The same text resolves under a moved data directory.
    let moved = PathCodec::new(std::env::temp_dir().join("elsewhere"));
    assert_eq!(
        moved.decode(&text),
        Some(
            std::env::temp_dir()
                .join("elsewhere")
                .join("files/received/ab-1/照片.jpg")
        )
    );
    // Outside `files/` (or the data directory) stays absolute.
    for outside in [
        root.join("identity.key"),
        root.join("files"),
        std::env::temp_dir().join("desktop").join("a.txt"),
        root.join("files").join("..").join("identity.key"),
    ] {
        let text = codec.encode(&outside).unwrap();
        assert!(Path::new(&text).is_absolute(), "{outside:?} -> {text}");
        assert_eq!(codec.decode(&text), Some(outside));
    }
    // Malformed relative text never leaves the data directory.
    for bad in [
        "",
        "files",
        "identity.key",
        "files/../identity.key",
        "files/./x",
        "files//x",
        "files/a\\..\\..\\x",
        "files/C:x",
        "other/x",
        "../files/x",
    ] {
        assert_eq!(codec.decode(bad), None, "{bad:?}");
    }
}

/// A database with another layout is refused, with a message that says
/// what to do.
#[test]
fn other_layouts_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ferrybeam.db");
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    {
        let store = Store::open(&path, id).unwrap();
        store.init_profile(&sk, "a", Platform::Cli).unwrap();
        store.close();
    }
    assert!(Store::open(&path, id).is_ok());
    for other in [1, 99] {
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", other).unwrap();
        }
        match Store::open(&path, id) {
            Err(Error::Storage(message)) => assert!(message.contains("delete the data directory")),
            result => panic!("layout {other}: {result:?}"),
        }
    }
}

// ------------------------------------------------- layouts of released versions
//
// `tests/data/store-v<layout>.sql` is a database as a released version left
// it, as SQL text. The file of a released layout is never written again: a
// new layout gets a new file, and the old ones must keep opening.

/// Every layout a released version wrote.
const RELEASED_LAYOUTS: [i64; 1] = [7];

fn layout_fixture(layout: i64) -> String {
    format!(
        "{}/tests/data/store-v{layout}.sql",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// The devices of the fixture (fixed seeds): this one, a member, and one
/// that was removed.
fn layout_keys() -> [SecretKey; 3] {
    [0xa1, 0xb2, 0xc3].map(|seed| SecretKey::from_bytes(&[seed; 32]))
}

/// The file of the fixture, relative to the data directory.
const LAYOUT_FILE: [&str; 4] = ["files", "received", "b2-1", "photo.jpg"];

/// A value as an SQL literal.
fn sql_literal(value: rusqlite::types::ValueRef<'_>) -> String {
    use rusqlite::types::ValueRef;
    match value {
        ValueRef::Null => "NULL".into(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Text(t) => format!("'{}'", String::from_utf8_lossy(t).replace('\'', "''")),
        ValueRef::Blob(b) => {
            let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
            format!("X'{hex}'")
        }
    }
}

/// The whole database as SQL text: layout number, tables, indexes, rows.
fn sql_dump(conn: &Connection) -> String {
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let mut out = format!("PRAGMA user_version = {version};\n");
    let mut tables = Vec::new();
    let mut stmt = conn
        .prepare("SELECT type, name, sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY rowid")
        .unwrap();
    let mut rows = stmt.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        if row.get::<_, String>(0).unwrap() == "table" {
            tables.push(row.get::<_, String>(1).unwrap());
        }
        out += &format!("{};\n", row.get::<_, String>(2).unwrap());
    }
    for table in tables {
        let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<String> = (0..columns)
                .map(|i| sql_literal(row.get_ref(i).unwrap()))
                .collect();
            out += &format!("INSERT INTO {table} VALUES ({});\n", values.join(", "));
        }
    }
    out
}

/// The tables and indexes of a database with their columns, whatever SQL
/// made them (a migration and a new database word the same column
/// differently).
fn layout_of(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT type, name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    let names: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut out = Vec::new();
    for (kind, name) in names {
        // A table's columns in any order; an index's in its own.
        let sql = if kind == "table" {
            format!(
                "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{name}') ORDER BY name"
            )
        } else {
            format!("SELECT name FROM pragma_index_info('{name}') ORDER BY seqno")
        };
        let mut stmt = conn.prepare(&sql).unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<String> = (0..columns)
                .map(|i| sql_literal(row.get_ref(i).unwrap()))
                .collect();
            out.push(format!("{kind} {name}: {}", values.join(" ")));
        }
    }
    out
}

/// Writes the fixture of the layout this code writes:
/// `cargo test -p ferrybeam-core --lib write_layout_fixture -- --ignored`.
/// Run it once, when a layout is new; it refuses to replace a file.
#[test]
#[ignore]
fn write_layout_fixture() {
    let target = layout_fixture(SCHEMA_VERSION);
    assert!(
        !Path::new(&target).exists(),
        "{target} is the layout of a released version and stays as it is"
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ferrybeam.db");
    let [sk, phone, tablet] = layout_keys();
    let id = DeviceId::from(sk.public());
    let store = Store::open(&path, id).unwrap();
    store
        .init_profile(&sk, "Laptop", Platform::Windows)
        .unwrap();
    let me = Dev { sk, id, store };
    let member = |sk: SecretKey, name: &str, platform| {
        let id = DeviceId::from(sk.public());
        let store = Store::open_in_memory(id).unwrap();
        store.init_profile(&sk, name, platform).unwrap();
        Dev { sk, id, store }
    };
    let phone = member(phone, "Phone", Platform::Android);
    let tablet = member(tablet, "Old tablet", Platform::Ios);
    phone.join(&me);
    tablet.join(&me);
    me.remove(&tablet.id);
    phone.pull(&me);

    me.say(SendTo::All, "from the laptop");
    let text = phone.say(SendTo::All, "from the phone");
    let file = phone
        .store
        .send_msgs(
            &phone.sk,
            &SendTo::Devices(vec![me.id]),
            vec![(
                MsgBody::File {
                    name: "photo.jpg".into(),
                    size: 5,
                    mime: "image/jpeg".into(),
                    batch_id: None,
                    rel_path: None,
                    blake3: [0x5a; 32],
                },
                None,
            )],
        )
        .unwrap()
        .remove(0);
    me.hear(&[text, file.clone()], Some(phone.id));
    let saved: PathBuf = LAYOUT_FILE.iter().fold(dir.path().into(), |p, s| p.join(s));
    me.store
        .set_file_done(&file.id(), &saved, 5, 1, &[0x5a; 32], ConnState::Direct)
        .unwrap();
    me.store.set_setting("slow_files", Some("never")).unwrap();

    let dump = sql_dump(&me.store.lock().unwrap());
    std::fs::write(target, dump).unwrap();
}

/// A database a released version left still opens, with what the user had
/// in it, has every table and column a new database has, and goes on being
/// written to. If this fails, the layout changed without a migration:
/// installed users would be told to delete the data directory, or run
/// into a column that is not there.
#[test]
fn databases_of_released_versions_still_open() {
    for layout in RELEASED_LAYOUTS {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ferrybeam.db");
        let sql = std::fs::read_to_string(layout_fixture(layout)).unwrap();
        Connection::open(&path)
            .unwrap()
            .execute_batch(&sql)
            .unwrap();
        let [sk, phone, tablet] = layout_keys();
        let id = DeviceId::from(sk.public());
        let (phone, tablet) = (phone.public().into(), tablet.public().into());
        let store = Store::open(&path, id).unwrap_or_else(|e| panic!("layout {layout}: {e}"));
        let new = Store::open_in_memory(id).unwrap();
        assert_eq!(
            layout_of(&store.lock().unwrap()),
            layout_of(&new.lock().unwrap()),
            "layout {layout}"
        );

        // The devices: this one, a member, a removed one.
        let members: Vec<_> = store
            .all_members()
            .unwrap()
            .into_iter()
            .map(|m| (m.device, m.name, m.platform, m.active))
            .collect();
        assert_eq!(
            members,
            [
                (id, "Laptop".to_string(), Platform::Windows, true),
                (tablet, "Old tablet".to_string(), Platform::Ios, false),
                (phone, "Phone".to_string(), Platform::Android, true),
            ]
        );
        let hello = store.roster_hello();
        assert!(!hello.records.is_empty() && hello.records.iter().all(Record::verify));
        assert!(!hello.profiles.is_empty() && hello.profiles.iter().all(Profile::verify));

        // The messages, oldest first: a text of this device, a text and a
        // file of the member.
        let mut items = store.timeline(&Scope::Everything, None, 10).unwrap();
        items.reverse();
        let [mine, theirs, file] = items.as_slice() else {
            panic!("layout {layout}: {items:?}");
        };
        assert!(mine.is_mine && mine.to_all);
        assert!(
            matches!(&mine.content, ItemContent::Text { text } if text == "from the laptop"),
            "{mine:?}"
        );
        assert_eq!(mine.deliveries.len(), 1);
        assert_eq!(
            (mine.deliveries[0].device, mine.deliveries[0].state),
            (phone, DeliveryState::Waiting)
        );
        assert!(!theirs.is_mine && theirs.author_name == "Phone");
        assert!(
            matches!(&theirs.content, ItemContent::Text { text } if text == "from the phone"),
            "{theirs:?}"
        );
        // The received file is found under the data directory, wherever
        // that is now.
        let saved: PathBuf = LAYOUT_FILE
            .iter()
            .fold(store.root().into(), |p, s| p.join(s));
        match &file.content {
            ItemContent::File(f) => {
                assert_eq!((f.name.as_str(), f.size), ("photo.jpg", 5));
                assert_eq!((f.state, f.internal), (FileState::Done, true));
                assert_eq!(f.local_path.as_ref(), Some(&saved));
            }
            other => panic!("layout {layout}: {other:?}"),
        }
        assert_eq!(
            store.setting("slow_files").unwrap().as_deref(),
            Some("never")
        );
        // What is stored of each message is still what its author signed.
        let msgs = store.all_msgs().unwrap();
        assert_eq!(msgs.len(), 3);
        for msg in &msgs {
            assert_eq!(Msg::verify(&msg.to_signed()).unwrap(), *msg);
        }

        // It goes on being used: a new message is newer than the old ones.
        let sent = store
            .send_msgs(
                &sk,
                &SendTo::All,
                vec![(MsgBody::Text { text: "new".into() }, None)],
            )
            .unwrap();
        assert!(sent[0].stamp > file.hlc);
        assert_eq!(store.msg_count().unwrap(), 4);
        store.close();
    }
}

// ---------------------------------------------------------------- messages
//
// Properties every honest device keeps (`docs/architecture/messaging.md`);
// tests that cover one say so in their name (`p1_` ... `p8_`):
//
// 1. It keeps only messages that verify, come from a member, name this
//    device and, on a direct connection, come from their author.
// 2. It sends only to members; once it knows of a removal it neither sends
//    to nor accepts from the removed device.
// 3. It serves a file only to the recipients of its message that are
//    members; any other request gets the answer for a missing message.
// 4. Every file, from whichever device, is checked against the hash its
//    author signed.
// 5. A deleted message does not come back through resends or replays.
// 6. A retraction counts only when it comes from a party to the message.
// 7. Messages, retractions and answers signed by a removed device have no
//    effect on a device that knows of the removal.
// 8. Leaving keeps the messages; cancelled deliveries are not sent later.
//
// The end-to-end tests in `tests/messages.rs` and `tests/transfer.rs` cover
// them again over real connections.

use super::msgs::{MAX_RETRACTS_PER_SENDER, RETRACT_TTL_MS};
use crate::msg::{Msg, MsgBody};
use crate::types::{DeliveryState, Scope, SendTo};

impl Dev {
    /// Sends a text (through the store, as `Node::send_text` does).
    fn say(&self, to: SendTo, text: &str) -> Msg {
        self.store
            .send_msgs(
                &self.sk,
                &to,
                vec![(MsgBody::Text { text: text.into() }, None)],
            )
            .unwrap()
            .remove(0)
    }

    /// Takes in messages that came on a direct connection with `via`
    /// (`None`: from the mailbox) and returns the answers.
    fn hear(&self, msgs: &[Msg], via: Option<DeviceId>) -> Vec<Verdict> {
        self.store
            .receive_msgs(msgs, via, now())
            .unwrap()
            .verdicts
            .into_iter()
            .map(|(_, v)| v)
            .collect()
    }

    fn says(&self, scope: Scope) -> Vec<String> {
        self.store
            .timeline(&scope, None, 500)
            .unwrap()
            .into_iter()
            .rev()
            .filter_map(|i| match i.content {
                ItemContent::Text { text } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn holds(&self, id: &ItemId) -> bool {
        self.store.item(id).unwrap().is_some()
    }

    fn delivery(&self, msg: &Msg, to: &DeviceId) -> DeliveryState {
        self.store
            .deliveries(msg.stamp)
            .unwrap()
            .into_iter()
            .find(|d| d.device == *to)
            .map(|d| d.state)
            .expect("a delivery")
    }

    /// Signs a message by hand (what a device that does not follow the
    /// rules can send).
    fn forge_msg(&self, stamp: u64, to: Vec<DeviceId>, body: MsgBody) -> Msg {
        let mut to = to;
        to.sort();
        Msg::create(&self.sk, stamp, to, false, body).unwrap()
    }
}

/// Three devices in one group, each with the whole roster.
fn trio() -> (Dev, Dev, Dev) {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    (a, b, c)
}

#[test]
fn sending_needs_somebody_to_send_to() {
    let a = dev("a");
    // Alone: nobody to send to.
    assert!(matches!(
        a.store.send_msgs(
            &a.sk,
            &SendTo::All,
            vec![(MsgBody::Text { text: "x".into() }, None)]
        ),
        Err(Error::NoRecipients)
    ));
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let text = || vec![(MsgBody::Text { text: "x".into() }, None)];
    // Only this device named: nobody.
    assert!(matches!(
        a.store
            .send_msgs(&a.sk, &SendTo::Devices(vec![a.id]), text()),
        Err(Error::NoRecipients)
    ));
    // A device that is not a member.
    assert!(matches!(
        a.store
            .send_msgs(&a.sk, &SendTo::Devices(vec![dev("x").id]), text()),
        Err(Error::NotMember)
    ));
    // Duplicates and this device itself are dropped.
    let msg = a
        .store
        .send_msgs(&a.sk, &SendTo::Devices(vec![b.id, a.id, b.id]), text())
        .unwrap()
        .remove(0);
    assert_eq!(msg.recipients, vec![b.id]);
    assert!(!msg.to_all);
}

/// "All devices" is the members at the moment of sending; a device that
/// joins later is not on the list.
#[test]
fn to_all_means_the_members_at_that_moment() {
    let (a, b, c) = trio();
    let first = a.say(SendTo::All, "before d");
    let mut expected = vec![b.id, c.id];
    expected.sort();
    assert_eq!(first.recipients, expected);
    assert!(first.to_all);
    let d = dev("d");
    d.join(&a);
    let second = a.say(SendTo::All, "after d");
    assert!(second.recipients.contains(&d.id));
    assert!(!first.recipients.contains(&d.id));
    // Both ends know the message by the same id, and stamps grow.
    assert_eq!(
        b.hear(std::slice::from_ref(&first), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(b.store.item(&first.id()).unwrap().unwrap().id, first.id());
    assert!(second.stamp > first.stamp);
}

/// Property 1: only messages with a valid signature, from a member, for
/// this device, of this circle are kept; on a direct connection the author
/// has to be the device at the other end.
#[test]
fn p1_only_what_is_meant_for_this_device_is_kept() {
    let (a, b, c) = trio();
    // For c only: b refuses it.
    let to_c = a.say(SendTo::Devices(vec![c.id]), "for c");
    assert_eq!(
        b.hear(std::slice::from_ref(&to_c), Some(a.id)),
        vec![Verdict::Refused]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&to_c), None),
        vec![Verdict::Refused]
    );
    assert!(!b.holds(&to_c.id()));
    // From a, but brought by c (no device passes on another's messages).
    let to_b = a.say(SendTo::Devices(vec![b.id]), "for b");
    assert_eq!(
        b.hear(std::slice::from_ref(&to_b), Some(c.id)),
        vec![Verdict::Refused]
    );
    assert!(!b.holds(&to_b.id()));
    // The mailbox has no such check: signature and membership decide.
    assert_eq!(
        b.hear(std::slice::from_ref(&to_b), None),
        vec![Verdict::Received]
    );
    assert!(b.holds(&to_b.id()));
    // From a device that is not a member (and was never removed: it may
    // be a member this device has not heard of yet): not taken, and not
    // answered, so a real member would send it again later.
    let x = dev("x");
    let stranger = x.forge_msg(5, vec![b.id], MsgBody::Text { text: "hi".into() });
    assert_eq!(
        b.hear(std::slice::from_ref(&stranger), Some(x.id)),
        vec![Verdict::Later]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&stranger), None),
        vec![Verdict::Later]
    );
    assert!(!b.holds(&stranger.id()));
    // "From" this device itself.
    let own = b.forge_msg(6, vec![a.id], MsgBody::Text { text: "me".into() });
    assert_eq!(b.hear(&[own], None), vec![Verdict::Refused]);
    // A tampered signature does not even get this far.
    let mut bad = a.say(SendTo::Devices(vec![b.id]), "x").to_signed();
    bad.signature[1] ^= 1;
    assert!(Msg::verify(&bad).is_err());
    assert_eq!(b.says(Scope::Everything), vec!["for b"]);
}

/// Messages a device held when it left its group stay; what was not
/// delivered is cancelled.
#[test]
fn leaving_keeps_messages_and_cancels_deliveries() {
    let (a, b, c) = trio();
    let got = b.say(SendTo::Devices(vec![a.id]), "to a");
    a.hear(std::slice::from_ref(&got), Some(b.id));
    let mine = a.say(SendTo::All, "to everybody");
    a.store
        .apply_acks(&b.id, &[(mine.id(), proto::MsgAckState::Received)])
        .unwrap();
    assert_eq!(a.delivery(&mine, &b.id), DeliveryState::Delivered);
    assert_eq!(a.delivery(&mine, &c.id), DeliveryState::Waiting);
    let cancelled = a.store.leave(&a.sk, now()).unwrap().1.cancelled;
    assert_eq!(cancelled, vec![mine.id()]);
    assert_eq!(
        a.delivery(&mine, &b.id),
        DeliveryState::Delivered,
        "delivered stays"
    );
    assert_eq!(a.delivery(&mine, &c.id), DeliveryState::Cancelled);
    assert!(a.store.outgoing_to(&c.id).unwrap().is_empty());
    assert_eq!(a.says(Scope::Everything), vec!["to a", "to everybody"]);
    // The names of the group it left are still known.
    let item = a.store.item(&got.id()).unwrap().unwrap();
    assert_eq!(item.author_name, "b");
    assert_eq!(item.recipients[0].name, "a");
}

/// Properties 2 and 7: once a device knows another was removed, nothing
/// more goes to it (undelivered messages are cancelled) and nothing it
/// sends is taken in.
#[test]
fn p2_p7_a_removed_device_gets_nothing_and_is_not_heard() {
    let (a, b, c) = trio();
    let to_c = a.say(SendTo::All, "before");
    let early = c.say(SendTo::Devices(vec![a.id]), "c wrote this before");
    a.remove(&c.id);
    assert_eq!(a.delivery(&to_c, &c.id), DeliveryState::Cancelled);
    assert_eq!(a.delivery(&to_c, &b.id), DeliveryState::Waiting);
    assert!(a.store.outgoing_to(&c.id).unwrap().is_empty());
    // New messages to all do not name it.
    assert_eq!(a.say(SendTo::All, "after").recipients, vec![b.id]);
    assert!(matches!(
        a.store.send_msgs(
            &a.sk,
            &SendTo::Devices(vec![c.id]),
            vec![(MsgBody::Text { text: "x".into() }, None)]
        ),
        Err(Error::NotMember)
    ));
    // What c sends (before or after) is not taken in, directly or by mail.
    let late = c.say(SendTo::Devices(vec![a.id]), "c after");
    for msg in [early, late] {
        assert_eq!(
            a.hear(std::slice::from_ref(&msg), Some(c.id)),
            vec![Verdict::Refused]
        );
        assert_eq!(
            a.hear(std::slice::from_ref(&msg), None),
            vec![Verdict::Refused]
        );
        assert!(!a.holds(&msg.id()));
    }
    // Nor are its retractions or answers.
    let r = c.forge_msg(
        u64::MAX >> 2,
        vec![a.id],
        MsgBody::Retract { target: to_c.id() },
    );
    assert_eq!(a.hear(&[r], None), vec![Verdict::Refused]);
    assert!(a.holds(&to_c.id()));
    let changed = a
        .store
        .apply_acks(&c.id, &[(to_c.id(), proto::MsgAckState::Received)])
        .unwrap();
    assert!(changed.is_empty());
    assert_eq!(a.delivery(&to_c, &c.id), DeliveryState::Cancelled);
    // b, who has not learned of the removal yet, still hears c.
    let to_b = c.say(SendTo::Devices(vec![b.id]), "for b");
    assert_eq!(b.hear(&[to_b], Some(c.id)), vec![Verdict::Received]);
}

/// The state of a delivery only moves forward.
#[test]
fn deliveries_only_move_forward() {
    let (a, b, c) = trio();
    let text = a.say(SendTo::All, "t");
    let ack =
        |who: &Dev, msg: &Msg, state| a.store.apply_acks(&who.id, &[(msg.id(), state)]).unwrap();
    use proto::MsgAckState::*;
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Waiting);
    assert_eq!(
        a.store.mark_mailed(&b.id, &[text.stamp]).unwrap(),
        vec![text.id()]
    );
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Sent);
    assert_eq!(ack(&b, &text, Received), vec![text.id()]);
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Delivered);
    // Not back to mailed, not on to fetched (it is no file), not refused.
    assert!(a
        .store
        .mark_mailed(&b.id, &[text.stamp])
        .unwrap()
        .is_empty());
    assert!(ack(&b, &text, FileDone).is_empty());
    assert!(ack(&b, &text, Refused).is_empty());
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Delivered);
    // Only a recipient's own answer counts: b cannot answer for c.
    assert!(a
        .store
        .apply_acks(&b.id, &[(ItemId::new(a.id, text.stamp), Received)])
        .unwrap()
        .is_empty());
    assert_eq!(a.delivery(&text, &c.id), DeliveryState::Waiting);
    // Answers about messages of others do nothing.
    let other = b.say(SendTo::Devices(vec![c.id]), "b to c");
    assert!(a
        .store
        .apply_acks(&c.id, &[(other.id(), Received)])
        .unwrap()
        .is_empty());
    // A file goes on to fetched.
    let source = LocalSource {
        path: PathBuf::from(if cfg!(windows) {
            "C:\\data\\f.bin"
        } else {
            "/data/f.bin"
        }),
        size: 3,
        mtime_ns: 1,
    };
    let file = a
        .store
        .send_msgs(
            &a.sk,
            &SendTo::Devices(vec![b.id]),
            vec![(
                MsgBody::File {
                    name: "f.bin".into(),
                    size: 3,
                    mime: "application/octet-stream".into(),
                    batch_id: None,
                    rel_path: None,
                    blake3: [7; 32],
                },
                Some(source),
            )],
        )
        .unwrap()
        .remove(0);
    assert_eq!(
        a.store.file(&file.id()).unwrap().unwrap().state,
        FileState::Local
    );
    // A file's entry acknowledged: still on its way to the user.
    assert_eq!(ack(&b, &file, Received), vec![file.id()]);
    assert_eq!(a.delivery(&file, &b.id), DeliveryState::Sent);
    assert_eq!(ack(&b, &file, FileDone), vec![file.id()]);
    assert_eq!(a.delivery(&file, &b.id), DeliveryState::Delivered);
    assert!(ack(&b, &file, Received).is_empty(), "no step back");
    // Refused is final; expiring touches only what still waits.
    let refused = a.say(SendTo::Devices(vec![c.id]), "r");
    assert_eq!(ack(&c, &refused, Refused), vec![refused.id()]);
    assert!(ack(&c, &refused, Received).is_empty());
    let mailed = a.say(SendTo::Devices(vec![c.id]), "m");
    a.store.mark_mailed(&c.id, &[mailed.stamp]).unwrap();
    let waiting = a.say(SendTo::Devices(vec![c.id]), "w");
    let expired = a
        .store
        .expire_deliveries(now() + 1000, std::time::Duration::from_millis(1))
        .unwrap();
    assert!(expired.contains(&waiting.id()) && expired.contains(&text.id()));
    assert_eq!(a.delivery(&waiting, &c.id), DeliveryState::Expired);
    assert_eq!(
        a.delivery(&mailed, &c.id),
        DeliveryState::Sent,
        "mailed never expires"
    );
    assert_eq!(a.delivery(&refused, &c.id), DeliveryState::Refused);
    // Expired is final too.
    assert!(ack(&c, &waiting, Received).is_empty());
    assert!(!a.store.any_waiting(&[waiting.id(), mailed.id()]).unwrap());
}

/// Property 5: a message deleted here stays deleted, however often (and
/// by whatever way) it arrives again.
#[test]
fn p5_a_deleted_message_does_not_come_back() {
    let (a, b, _c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id]), "once");
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    b.store.delete_msg(&msg.id()).unwrap();
    assert!(!b.holds(&msg.id()));
    assert!(b.store.is_gone(&msg.id()).unwrap());
    // Again directly, again from the mailbox, twice in one batch: answered
    // as received (the sender is done) but not stored.
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(
        b.hear(&[msg.clone(), msg.clone()], None),
        vec![Verdict::Received, Verdict::Received]
    );
    assert!(!b.holds(&msg.id()));
    assert!(b.says(Scope::Everything).is_empty());
    assert!(matches!(
        b.store.delete_msg(&msg.id()),
        Err(Error::NotFound(_))
    ));
    // The author deletes its own copy: undelivered deliveries go with it.
    let unsent = a.say(SendTo::All, "never sent");
    a.store.delete_msg(&unsent.id()).unwrap();
    assert!(a
        .store
        .outgoing_to(&b.id)
        .unwrap()
        .iter()
        .all(|m| m.id() != unsent.id()));
    assert!(!a.store.any_waiting(&[unsent.id()]).unwrap());
}

/// A message held twice under one id with different content: the second is
/// refused and changes nothing.
#[test]
fn a_different_message_under_a_known_id_is_refused() {
    let (a, b, _c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id]), "first");
    b.hear(std::slice::from_ref(&msg), Some(a.id));
    let rival = a.forge_msg(
        msg.stamp,
        vec![b.id],
        MsgBody::Text {
            text: "second".into(),
        },
    );
    assert_eq!(b.hear(&[rival], Some(a.id)), vec![Verdict::Refused]);
    assert_eq!(b.hear(&[msg], Some(a.id)), vec![Verdict::Received]);
    assert_eq!(b.says(Scope::Everything), vec!["first"]);
}

/// "Delete from every device", and retractions arriving in every order.
#[test]
fn retractions_take_effect_in_any_order() {
    let (a, b, c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id, c.id]), "withdraw me");
    b.hear(std::slice::from_ref(&msg), Some(a.id));
    // b deletes it everywhere: the retraction goes to a and c.
    let (_, retract) = b.store.delete_everywhere(&b.sk, &msg.id()).unwrap();
    let retract = retract.expect("others to tell");
    let mut others = vec![a.id, c.id];
    others.sort();
    assert_eq!(retract.recipients, others);
    assert!(!b.holds(&msg.id()));
    // It is not shown anywhere.
    assert!(b.says(Scope::Everything).is_empty());
    // a holds the message: it goes, and so do its undelivered deliveries.
    assert_eq!(
        a.hear(std::slice::from_ref(&retract), Some(b.id)),
        vec![Verdict::Received]
    );
    assert!(!a.holds(&msg.id()));
    assert!(a.store.outgoing_to(&c.id).unwrap().is_empty());
    // c gets the retraction before the message: it is kept, and the message
    // never appears.
    assert_eq!(
        c.hear(std::slice::from_ref(&retract), None),
        vec![Verdict::Received]
    );
    assert_eq!(c.store.saved_retracts().unwrap(), 1);
    assert_eq!(
        c.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(!c.holds(&msg.id()));
    assert_eq!(c.store.saved_retracts().unwrap(), 0);
    assert!(c.store.is_gone(&msg.id()).unwrap());
    // Duplicates of either change nothing.
    assert_eq!(
        c.hear(&[retract.clone(), msg.clone()], None),
        vec![Verdict::Received; 2]
    );
    assert!(!c.holds(&msg.id()));
    assert_eq!(c.store.saved_retracts().unwrap(), 0);
    // A retraction of something deleted here already does nothing either.
    assert_eq!(a.hear(&[retract], Some(b.id)), vec![Verdict::Received]);
}

/// Property 6: only a party to a message can withdraw it.
#[test]
fn p6_a_retraction_by_somebody_else_does_nothing() {
    let (a, b, c) = trio();
    let private = a.say(SendTo::Devices(vec![b.id]), "a and b only");
    b.hear(std::slice::from_ref(&private), Some(a.id));
    // c (a member, but not a party) tries to withdraw it from b.
    let r = c.forge_msg(
        1 << 40,
        vec![b.id],
        MsgBody::Retract {
            target: private.id(),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&r), Some(c.id)),
        vec![Verdict::Received]
    );
    assert!(b.holds(&private.id()));
    // The same retraction arriving first is kept, but does not stop the
    // message.
    let later = a.say(SendTo::Devices(vec![b.id]), "later");
    // (A retraction is written after its target: its stamp is later.)
    let r2 = c.forge_msg(
        later.stamp + 1,
        vec![b.id],
        MsgBody::Retract { target: later.id() },
    );
    b.hear(&[r2], None);
    assert_eq!(b.store.saved_retracts().unwrap(), 1);
    b.hear(std::slice::from_ref(&later), Some(a.id));
    assert!(b.holds(&later.id()));
    // c cannot use "delete everywhere" on what it does not hold.
    assert!(matches!(
        c.store.delete_everywhere(&c.sk, &private.id()),
        Err(Error::NotFound(_))
    ));
    // The recipient can withdraw the author's message from the author.
    let (_, r) = b.store.delete_everywhere(&b.sk, &private.id()).unwrap();
    assert_eq!(a.hear(&[r.unwrap()], Some(b.id)), vec![Verdict::Received]);
    assert!(!a.holds(&private.id()));
}

/// Retractions kept for messages that did not arrive are limited per
/// sender (oldest dropped) and in age.
#[test]
fn saved_retractions_are_bounded() {
    let (a, b, _c) = trio();
    let r = |i: u64| {
        a.forge_msg(
            1_000 + i,
            vec![b.id],
            MsgBody::Retract {
                target: ItemId::new(a.id, 10_000_000 + i),
            },
        )
    };
    let n = MAX_RETRACTS_PER_SENDER as u64 + 10;
    let batch: Vec<Msg> = (0..n).map(r).collect();
    for chunk in batch.chunks(500) {
        b.hear(chunk, None);
    }
    assert_eq!(
        b.store.saved_retracts().unwrap(),
        MAX_RETRACTS_PER_SENDER as u64
    );
    // The oldest were dropped (they arrived first; same millisecond is
    // possible, so only the count is certain), and age ends the rest.
    b.store.prune_retracts(now() + RETRACT_TTL_MS + 1).unwrap();
    assert_eq!(b.store.saved_retracts().unwrap(), 0);
}

/// The timeline in its three scopes, paged newest first, and the
/// conversation list.
#[test]
fn timeline_scopes_and_conversations() {
    let (a, b, c) = trio();
    let ids: Vec<ItemId> = (0..25)
        .map(|i| a.say(SendTo::Devices(vec![b.id]), &format!("m{i:02}")).id())
        .collect();
    let page1 = a.store.timeline(&Scope::Everything, None, 10).unwrap();
    assert_eq!(page1.len(), 10);
    assert_eq!(page1[0].id, ids[24]);
    let page2 = a
        .store
        .timeline(&Scope::Everything, Some(&page1[9].id), 10)
        .unwrap();
    assert_eq!(page2[0].id, ids[14]);
    let page3 = a
        .store
        .timeline(&Scope::Everything, Some(&page2[9].id), 10)
        .unwrap();
    assert_eq!(page3.len(), 5);
    assert!(a
        .store
        .timeline(&Scope::Everything, Some(&page3[4].id), 10)
        .unwrap()
        .is_empty());
    assert!(page1
        .iter()
        .all(|i| i.is_mine && i.author_name == "a" && !i.to_all));
    assert!(matches!(
        a.store
            .timeline(&Scope::Everything, Some(&ItemId::new(a.id, 9999)), 10),
        Err(Error::NotFound(_))
    ));
    // Recipients and deliveries come with each item.
    let item = &page1[0];
    assert_eq!(item.recipients.len(), 1);
    assert_eq!(item.recipients[0].device, b.id);
    assert_eq!(item.recipients[0].name, "b");
    assert!(!item.recipients[0].is_self);
    assert_eq!(item.deliveries.len(), 1);
    assert_eq!(item.deliveries[0].state, DeliveryState::Waiting);

    let to_all = a.say(SendTo::All, "everybody");
    // Gamma has seen it (its clock follows), so its reply sorts after.
    c.hear(std::slice::from_ref(&to_all), Some(a.id));
    let from_c = c.say(SendTo::Devices(vec![a.id]), "c to a");
    a.hear(std::slice::from_ref(&from_c), Some(c.id));
    assert_eq!(a.says(Scope::All), vec!["everybody"]);
    assert_eq!(a.says(Scope::With(c.id)), vec!["c to a"]);
    assert_eq!(a.says(Scope::With(b.id)).len(), 25);
    assert_eq!(a.says(Scope::Everything).len(), 27);
    let received = a.store.item(&from_c.id()).unwrap().unwrap();
    assert!(!received.is_mine && received.deliveries.is_empty());
    assert!(received.recipients[0].is_self);
    // Conversations: "all devices" (two other members), then c and b, most
    // recent first.
    let list = a.store.conversations().unwrap();
    let scopes: Vec<Scope> = list.iter().map(|c| c.scope).collect();
    assert_eq!(
        scopes,
        vec![Scope::With(c.id), Scope::All, Scope::With(b.id)]
    );
    assert_eq!(list[0].last.as_ref().unwrap().id, from_c.id());
    assert_eq!(list[1].last.as_ref().unwrap().id, to_all.id());
    assert!(list.iter().all(|c| c.is_member));
    assert_eq!(list[2].name, "b");
    // A device that left keeps its conversation, marked as not a member;
    // with one other member "all devices" stays while it has messages.
    a.remove(&c.id);
    let list = a.store.conversations().unwrap();
    let gone = list.iter().find(|x| x.scope == Scope::With(c.id)).unwrap();
    assert!(!gone.is_member);
    assert_eq!(gone.name, "c");
    assert_eq!(gone.platform, Some(Platform::Cli), "kept after the removal");
    assert!(list.iter().any(|x| x.scope == Scope::All));
}

/// Receiving a message moves the clock: a reply sorts after it.
#[test]
fn a_reply_sorts_after_what_it_answers() {
    let (a, b, _c) = trio();
    // a's clock runs ahead (as if its clock were a few seconds fast).
    let ahead = a.forge_msg(
        hlc::compose(now() + 5_000, 0),
        vec![b.id],
        MsgBody::Text { text: "q".into() },
    );
    b.hear(std::slice::from_ref(&ahead), Some(a.id));
    let reply = b.say(SendTo::Devices(vec![a.id]), "a");
    assert!(reply.stamp > ahead.stamp);
    assert_eq!(b.says(Scope::Everything), vec!["q", "a"]);
}

/// A file message's recipients are what serving it checks.
#[test]
fn file_recipients_are_known_to_every_party() {
    let (a, b, c) = trio();
    let file = a
        .store
        .send_msgs(
            &a.sk,
            &SendTo::Devices(vec![b.id, c.id]),
            vec![(
                MsgBody::File {
                    name: "f".into(),
                    size: 1,
                    mime: String::new(),
                    batch_id: None,
                    rel_path: None,
                    blake3: [1; 32],
                },
                None,
            )],
        )
        .unwrap()
        .remove(0);
    let out = b
        .store
        .receive_msgs(std::slice::from_ref(&file), Some(a.id), now())
        .unwrap();
    assert_eq!(out.files, vec![file.id()]);
    assert_eq!(
        b.store.file(&file.id()).unwrap().unwrap().state,
        FileState::Remote
    );
    assert_eq!(
        b.store.file_meta(&file.id()).unwrap().unwrap().blake3,
        Some([1; 32])
    );
    let mut both = vec![b.id, c.id];
    both.sort();
    assert_eq!(b.store.file_recipients(&file.id()).unwrap(), Some(both));
    assert_eq!(
        c.store.file_recipients(&file.id()).unwrap(),
        None,
        "not held"
    );
    b.store
        .set_file_state(&file.id(), FileState::Downloading, None, None)
        .unwrap();
    assert_eq!(b.store.active_files().unwrap(), vec![file.id()]);
    b.store
        .set_relay_choice(&file.id(), RelayChoice::Wait)
        .unwrap();
    assert_eq!(
        b.store.file(&file.id()).unwrap().unwrap().relay_choice,
        RelayChoice::Wait
    );
    // Deleted here: no longer listed as an active download.
    b.store.delete_msg(&file.id()).unwrap();
    assert!(b.store.active_files().unwrap().is_empty());
    assert_eq!(b.store.file_recipients(&file.id()).unwrap(), None);
}

// ---------------------------------------------------------------- review fixes
//
// One test (at least) per finding of the security review of the message
// model that was fixed.

/// A message of `sk` signed by hand from raw fields (bodies `Msg::create`
/// refuses to build).
fn raw_msg(
    sk: &SecretKey,
    stamp: u64,
    to: &[DeviceId],
    body: Option<proto::msg_payload::Body>,
) -> proto::SignedMsg {
    use prost::Message;
    let mut to = to.to_vec();
    to.sort();
    let payload = proto::MsgPayload {
        author: sk.public().as_bytes().to_vec(),
        stamp,
        recipients: to.iter().map(|d| d.as_bytes().to_vec()).collect(),
        to_all: false,
        body,
    }
    .encode_to_vec();
    let mut input = crate::msg::MSG_DOMAIN.to_vec();
    input.extend_from_slice(&payload);
    let signature = sk.sign(&input).to_bytes().to_vec();
    proto::SignedMsg { payload, signature }
}

/// M1: a text over 1 MiB, or a file entry over a field limit, is malformed
/// and refused before it gets anywhere; a body of a kind this version does
/// not know is acknowledged and not kept (nothing invisible piles up).
#[test]
fn m1_oversized_bodies_are_refused_and_unknown_ones_not_kept() {
    let (a, b, c) = trio();
    let long = raw_msg(
        &c.sk,
        hlc::compose(now(), 0),
        &[b.id],
        Some(proto::msg_payload::Body::Text(proto::TextBody {
            text: "x".repeat(crate::msg::MAX_TEXT_BYTES + 100),
        })),
    );
    assert!(matches!(Msg::verify(&long), Err(Error::Protocol(_))));
    let unknown = Msg::verify(&raw_msg(&c.sk, hlc::compose(now(), 1), &[b.id], None)).unwrap();
    assert_eq!(unknown.body, MsgBody::Unknown);
    let before = b.store.msg_count().unwrap();
    for via in [Some(c.id), None] {
        assert_eq!(
            b.hear(std::slice::from_ref(&unknown), via),
            vec![Verdict::Received]
        );
    }
    assert_eq!(b.store.msg_count().unwrap(), before, "not kept");
    let out = b
        .store
        .receive_msgs(std::slice::from_ref(&unknown), None, now())
        .unwrap();
    assert_eq!(out.accepted, 0, "nothing new");
    let _ = a;
}

/// L3: made-up recipients do not become conversations, and have no name.
#[test]
fn l3_made_up_recipients_make_no_conversations() {
    let (a, b, c) = trio();
    let mut to: Vec<DeviceId> = (0..20)
        .map(|_| DeviceId::from(SecretKey::generate().public()))
        .collect();
    to.push(b.id);
    let msg = c.forge_msg(
        hlc::compose(now(), 0),
        to,
        MsgBody::Text {
            text: "spam".into(),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(c.id)),
        vec![Verdict::Received]
    );
    let list = b.store.conversations().unwrap();
    // "All devices", a and c only.
    assert_eq!(
        list.len(),
        3,
        "{:?}",
        list.iter().map(|c| c.scope).collect::<Vec<_>>()
    );
    let item = b.store.item(&msg.id()).unwrap().unwrap();
    assert_eq!(item.recipients.len(), 21, "the list is shown as it is");
    let unknown: Vec<_> = item.recipients.iter().filter(|r| !r.is_self).collect();
    assert!(unknown
        .iter()
        .all(|r| r.name.is_empty() && r.platform.is_none()));
    let _ = a;
}

/// L4: a retraction of a message "from the future" (its stamp later than
/// the retraction's own, beyond a small margin) is not kept: predicted ids
/// cannot be blocked ahead. An honest retraction that came first still is.
#[test]
fn l4_retractions_of_future_messages_are_not_kept() {
    let (a, b, c) = trio();
    let ahead = hlc::compose(now() + 10_000, 0);
    let early = c.forge_msg(
        hlc::compose(now(), 0),
        vec![b.id],
        MsgBody::Retract {
            target: ItemId::new(a.id, ahead),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&early), Some(c.id)),
        vec![Verdict::Received]
    );
    assert_eq!(b.store.saved_retracts().unwrap(), 0, "dropped");
    // The honest case: c saw the message, withdraws it, b gets the
    // retraction first.
    let msg = a.say(SendTo::Devices(vec![b.id, c.id]), "seen by c");
    c.hear(std::slice::from_ref(&msg), Some(a.id));
    let (_, r) = c.store.delete_everywhere(&c.sk, &msg.id()).unwrap();
    let r = r.unwrap();
    assert!(r.stamp > msg.stamp);
    b.hear(std::slice::from_ref(&r), None);
    assert_eq!(b.store.saved_retracts().unwrap(), 1);
    b.hear(std::slice::from_ref(&msg), Some(a.id));
    assert!(!b.holds(&msg.id()));
}

/// H6: what is still owed to a recipient is known at the moment of
/// writing to the connection (the session checks it before each frame).
#[test]
fn h6_what_is_owed_follows_deletion_and_answers() {
    let (a, b, _c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id]), "x");
    assert!(a.store.owes(&b.id, msg.stamp).unwrap());
    a.store.mark_mailed(&b.id, &[msg.stamp]).unwrap();
    assert!(
        a.store.owes(&b.id, msg.stamp).unwrap(),
        "mailed: sent again to confirm"
    );
    a.store
        .apply_acks(&b.id, &[(msg.id(), proto::MsgAckState::Received)])
        .unwrap();
    assert!(!a.store.owes(&b.id, msg.stamp).unwrap());
    let other = a.say(SendTo::Devices(vec![b.id]), "y");
    a.store.delete_msg(&other.id()).unwrap();
    assert!(!a.store.owes(&b.id, other.stamp).unwrap());
}

/// H1: a retraction kept for later acts only while its sender is a member,
/// and the retractions of a device that is out for good are dropped.
#[test]
fn h1_kept_retractions_of_a_removed_party_do_nothing() {
    let (a, b, c) = trio();
    let old = a.say(SendTo::All, "written before anybody knew");
    let r = c.forge_msg(
        old.stamp + 1,
        vec![a.id, b.id],
        MsgBody::Retract { target: old.id() },
    );
    b.hear(std::slice::from_ref(&r), None);
    assert_eq!(b.store.saved_retracts().unwrap(), 1);
    b.remove(&c.id);
    assert_eq!(b.store.saved_retracts().unwrap(), 0, "dropped with c");
    assert_eq!(
        b.hear(std::slice::from_ref(&old), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(b.holds(&old.id()));
}
