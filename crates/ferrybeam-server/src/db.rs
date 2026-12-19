//! SQLite storage.
//!
//! One connection behind a mutex; every operation runs on the blocking thread
//! pool. The workload is tiny rows and short transactions, so a single writer
//! is not a bottleneck and it keeps every multi-statement operation atomic.
//!
//! Envelopes are stored and returned as opaque bytes; nothing here looks
//! inside them.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use ferrybeam_api::types::{DeviceId, PushProvider};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

/// `last_seen_ms` is only rewritten when it is older than this, to avoid a
/// write on every request.
const LAST_SEEN_GRANULARITY_MS: u64 = 60 * 60 * 1000;

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS devices (
    id            BLOB PRIMARY KEY,
    platform      TEXT NOT NULL,
    push_provider TEXT,
    push_token    TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    last_seen_ms  INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS allow (
    device BLOB NOT NULL,
    sender BLOB NOT NULL,
    PRIMARY KEY (device, sender)
) WITHOUT ROWID;

-- AUTOINCREMENT: ids are never reused, which `ack up_to_id` relies on.
CREATE TABLE IF NOT EXISTS mailbox (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    recipient      BLOB NOT NULL,
    sender         BLOB NOT NULL,
    received_at_ms INTEGER NOT NULL,
    payload        BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS mailbox_by_recipient ON mailbox (recipient, id);
CREATE INDEX IF NOT EXISTS mailbox_by_time ON mailbox (received_at_ms);

CREATE TABLE IF NOT EXISTS nonces (
    device        BLOB NOT NULL,
    nonce         BLOB NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    PRIMARY KEY (device, nonce)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS nonces_by_expiry ON nonces (expires_at_ms);
"#;

/// Storage errors.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// SQLite reported an error.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The blocking task was cancelled or panicked.
    #[error("database task failed: {0}")]
    Task(String),
    /// The database was written by a newer server version.
    #[error("database schema version {found} is newer than this server supports ({supported})")]
    SchemaTooNew {
        /// Version found in the file.
        found: i64,
        /// Newest version this binary understands.
        supported: i64,
    },
}

/// Where to send a push for a device.
#[derive(Clone, PartialEq, Eq)]
pub struct PushTarget {
    /// The push service.
    pub provider: PushProvider,
    /// The registration token (secret; never log in full).
    pub token: String,
    /// APNs: the app's bundle identifier (`apns-topic`). `None` for FCM.
    pub topic: Option<String>,
}

impl PushTarget {
    /// The `push_provider` column: the provider, for APNs followed by
    /// `:<topic>` (`apns-sandbox:app.ferrybeam.dev`). Keeps the topic
    /// without another column.
    fn column_value(&self) -> String {
        match &self.topic {
            Some(topic) => format!("{}:{topic}", self.provider.as_str()),
            None => self.provider.as_str().to_string(),
        }
    }

    /// Inverse of [`PushTarget::column_value`]; `None` for anything else.
    fn from_column(column: &str, token: String) -> Option<PushTarget> {
        let (provider, topic) = match column.split_once(':') {
            Some((provider, topic)) => (provider, Some(topic.to_string())),
            None => (column, None),
        };
        let provider = PushProvider::parse(provider)?;
        // APNs needs a topic, FCM has none.
        if provider.is_apns() != topic.is_some() {
            return None;
        }
        Some(PushTarget {
            provider,
            token,
            topic,
        })
    }
}

impl std::fmt::Debug for PushTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushTarget")
            .field("provider", &self.provider)
            .field("token", &ferrybeam_api::types::redact_token(&self.token))
            .field("topic", &self.topic)
            .finish()
    }
}

/// A new or replacement device registration.
#[derive(Debug, Clone)]
pub struct DeviceRecord {
    /// The device.
    pub id: DeviceId,
    /// Platform string (already validated).
    pub platform: String,
    /// Push registration, if any.
    pub push: Option<PushTarget>,
    /// Senders allowed to deliver to / wake this device (deduplicated).
    pub allow: Vec<DeviceId>,
}

/// Result of [`Db::upsert_device`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertOutcome {
    /// A new registration was created.
    Created,
    /// An existing registration was replaced.
    Updated,
    /// Refused: the server already holds `max_devices` registrations.
    DeviceLimitReached,
}

/// Result of [`Db::deliver`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliverOutcome {
    /// Stored; `push` is where to notify the recipient, if it can be notified.
    Stored {
        /// Id of the stored envelope.
        id: u64,
        /// The recipient's push registration.
        push: Option<PushTarget>,
    },
    /// The recipient is not registered.
    RecipientNotFound,
    /// The sender is not in the recipient's allow list.
    NotAllowed,
    /// Storing the envelope would exceed the recipient's mailbox size limit.
    MailboxFull,
}

/// Result of [`Db::wake_target`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WakeOutcome {
    /// Allowed; the recipient's push registration, if any.
    Allowed(Option<PushTarget>),
    /// The recipient is not registered.
    RecipientNotFound,
    /// The sender is not in the recipient's allow list.
    NotAllowed,
}

/// One stored envelope.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredMessage {
    /// Envelope id.
    pub id: u64,
    /// Who delivered it.
    pub sender: DeviceId,
    /// When it was stored, Unix milliseconds.
    pub received_at_ms: u64,
    /// The opaque envelope.
    pub payload: Vec<u8>,
}

/// What one cleanup pass removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanupStats {
    /// Expired envelopes deleted.
    pub expired_messages: u64,
    /// Expired nonces deleted.
    pub expired_nonces: u64,
    /// Inactive devices unregistered.
    pub inactive_devices: u64,
}

/// Handle to the database. Cheap to clone.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    /// Opens (creating if necessary) the database at `path`; `:memory:` gives
    /// a private in-memory database.
    pub fn open(path: &Path) -> Result<Db, DbError> {
        let in_memory = path.as_os_str() == ":memory:";
        let conn = if in_memory {
            Connection::open_in_memory()?
        } else {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                // Best effort; if it fails, opening the file reports the error.
                let _ = std::fs::create_dir_all(parent);
            }
            Connection::open(path)?
        };
        conn.busy_timeout(Duration::from_secs(5))?;
        if !in_memory {
            // WAL: readers do not block the writer, and a crash cannot corrupt
            // the file. NORMAL sync is durable across process crashes.
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "synchronous", "NORMAL")?;
        }

        let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if found > SCHEMA_VERSION {
            return Err(DbError::SchemaTooNew {
                found,
                supported: SCHEMA_VERSION,
            });
        }
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;

        Ok(Db {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    async fn call<R, F>(&self, f: F) -> Result<R, DbError>
    where
        R: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<R> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            // A poisoned lock only means another operation panicked; the
            // connection itself is still consistent (transactions roll back).
            let mut guard = conn.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut guard)
        })
        .await
        .map_err(|e| DbError::Task(e.to_string()))?
        .map_err(DbError::from)
    }

    /// Liveness probe.
    pub async fn ping(&self) -> Result<(), DbError> {
        self.call(|c| c.query_row("SELECT 1", [], |_| Ok(()))).await
    }

    /// Records a request nonce. Returns `false` when `(device, nonce)` was
    /// already recorded, i.e. the request is a replay.
    ///
    /// Also refreshes the device's `last_seen_ms` if it is registered.
    pub async fn record_nonce(
        &self,
        device: DeviceId,
        nonce: [u8; 16],
        expires_at_ms: u64,
        now_ms: u64,
    ) -> Result<bool, DbError> {
        self.call(move |c| {
            let inserted = c.execute(
                "INSERT OR IGNORE INTO nonces (device, nonce, expires_at_ms) VALUES (?1, ?2, ?3)",
                params![
                    device.as_bytes().as_slice(),
                    nonce.as_slice(),
                    ms(expires_at_ms)
                ],
            )?;
            if inserted == 1 {
                touch(c, &device, now_ms)?;
            }
            Ok(inserted == 1)
        })
        .await
    }

    /// Creates or replaces a registration.
    pub async fn upsert_device(
        &self,
        record: DeviceRecord,
        now_ms: u64,
        max_devices: u64,
    ) -> Result<UpsertOutcome, DbError> {
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let id = record.id.as_bytes().as_slice();
            let exists: bool = tx
                .query_row("SELECT 1 FROM devices WHERE id = ?1", params![id], |_| Ok(()))
                .optional()?
                .is_some();
            if !exists && max_devices > 0 {
                let count: i64 = tx.query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0))?;
                if count as u64 >= max_devices {
                    return Ok(UpsertOutcome::DeviceLimitReached);
                }
            }
            let (provider, token) = match &record.push {
                Some(push) => (Some(push.column_value()), Some(push.token.as_str())),
                None => (None, None),
            };
            tx.execute(
                "INSERT INTO devices
                     (id, platform, push_provider, push_token, created_at_ms, updated_at_ms, last_seen_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?5)
                 ON CONFLICT (id) DO UPDATE SET
                     platform = excluded.platform,
                     push_provider = excluded.push_provider,
                     push_token = excluded.push_token,
                     updated_at_ms = excluded.updated_at_ms,
                     last_seen_ms = excluded.last_seen_ms",
                params![id, record.platform, provider, token, ms(now_ms)],
            )?;
            tx.execute("DELETE FROM allow WHERE device = ?1", params![id])?;
            {
                let mut insert = tx.prepare_cached(
                    "INSERT OR IGNORE INTO allow (device, sender) VALUES (?1, ?2)",
                )?;
                for sender in &record.allow {
                    insert.execute(params![id, sender.as_bytes().as_slice()])?;
                }
            }
            tx.commit()?;
            Ok(if exists {
                UpsertOutcome::Updated
            } else {
                UpsertOutcome::Created
            })
        })
        .await
    }

    /// Removes a registration together with its allow list and mailbox.
    /// Returns whether the device was registered.
    pub async fn delete_device(&self, device: DeviceId) -> Result<bool, DbError> {
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let removed = remove_device(&tx, &device)?;
            tx.commit()?;
            Ok(removed)
        })
        .await
    }

    /// Whether a device is registered. Used by the relay callback; refreshes
    /// the device's `last_seen_ms`.
    pub async fn is_registered(&self, device: DeviceId, now_ms: u64) -> Result<bool, DbError> {
        self.call(move |c| {
            let exists = c
                .query_row(
                    "SELECT 1 FROM devices WHERE id = ?1",
                    params![device.as_bytes().as_slice()],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if exists {
                touch(c, &device, now_ms)?;
            }
            Ok(exists)
        })
        .await
    }

    /// Stores an envelope for `recipient` after checking registration, the
    /// allow list and the mailbox quota, all in one transaction.
    pub async fn deliver(
        &self,
        recipient: DeviceId,
        sender: DeviceId,
        payload: Vec<u8>,
        now_ms: u64,
        max_mailbox_bytes: u64,
        ttl_ms: u64,
    ) -> Result<DeliverOutcome, DbError> {
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let rcpt = recipient.as_bytes().as_slice();
            let push = match authorize(&tx, &recipient, &sender)? {
                Authorization::Allowed(push) => push,
                Authorization::RecipientNotFound => return Ok(DeliverOutcome::RecipientNotFound),
                Authorization::NotAllowed => return Ok(DeliverOutcome::NotAllowed),
            };
            // Expired envelopes do not count against the quota.
            tx.execute(
                "DELETE FROM mailbox WHERE recipient = ?1 AND received_at_ms <= ?2",
                params![rcpt, expiry_cutoff(now_ms, ttl_ms)],
            )?;
            let used: i64 = tx.query_row(
                "SELECT COALESCE(SUM(LENGTH(payload)), 0) FROM mailbox WHERE recipient = ?1",
                params![rcpt],
                |r| r.get(0),
            )?;
            if used as u64 + payload.len() as u64 > max_mailbox_bytes {
                // Keep the opportunistic expiry even though nothing is stored.
                tx.commit()?;
                return Ok(DeliverOutcome::MailboxFull);
            }
            tx.execute(
                "INSERT INTO mailbox (recipient, sender, received_at_ms, payload)
                 VALUES (?1, ?2, ?3, ?4)",
                params![rcpt, sender.as_bytes().as_slice(), ms(now_ms), payload],
            )?;
            let id = tx.last_insert_rowid() as u64;
            tx.commit()?;
            Ok(DeliverOutcome::Stored { id, push })
        })
        .await
    }

    /// Checks whether `sender` may wake `recipient` and returns its push target.
    pub async fn wake_target(
        &self,
        recipient: DeviceId,
        sender: DeviceId,
    ) -> Result<WakeOutcome, DbError> {
        self.call(move |c| {
            Ok(match authorize(c, &recipient, &sender)? {
                Authorization::Allowed(push) => WakeOutcome::Allowed(push),
                Authorization::RecipientNotFound => WakeOutcome::RecipientNotFound,
                Authorization::NotAllowed => WakeOutcome::NotAllowed,
            })
        })
        .await
    }

    /// Reads up to `limit` unexpired envelopes in ascending id order.
    ///
    /// Returns `None` when the device is not registered, otherwise the page
    /// and whether more envelopes remain after it.
    pub async fn read_mailbox(
        &self,
        recipient: DeviceId,
        limit: u32,
        now_ms: u64,
        ttl_ms: u64,
    ) -> Result<Option<(Vec<StoredMessage>, bool)>, DbError> {
        self.call(move |c| {
            let rcpt = recipient.as_bytes().as_slice();
            let registered = c
                .query_row("SELECT 1 FROM devices WHERE id = ?1", params![rcpt], |_| {
                    Ok(())
                })
                .optional()?
                .is_some();
            if !registered {
                return Ok(None);
            }
            let mut stmt = c.prepare_cached(
                "SELECT id, sender, received_at_ms, payload FROM mailbox
                 WHERE recipient = ?1 AND received_at_ms > ?2
                 ORDER BY id ASC LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![rcpt, expiry_cutoff(now_ms, ttl_ms), i64::from(limit) + 1],
                |row| {
                    let sender: Vec<u8> = row.get(1)?;
                    Ok(StoredMessage {
                        id: row.get::<_, i64>(0)? as u64,
                        sender: DeviceId::from_slice(&sender).map_err(|_| {
                            rusqlite::Error::InvalidColumnType(
                                1,
                                "sender".into(),
                                rusqlite::types::Type::Blob,
                            )
                        })?,
                        received_at_ms: row.get::<_, i64>(2)? as u64,
                        payload: row.get(3)?,
                    })
                },
            )?;
            let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            let more = messages.len() > limit as usize;
            messages.truncate(limit as usize);
            Ok(Some((messages, more)))
        })
        .await
    }

    /// Deletes the recipient's envelopes with `id <= up_to_id`.
    ///
    /// Returns `None` when the device is not registered, otherwise the number
    /// of deleted envelopes.
    pub async fn ack(&self, recipient: DeviceId, up_to_id: u64) -> Result<Option<u64>, DbError> {
        self.call(move |c| {
            let rcpt = recipient.as_bytes().as_slice();
            let registered = c
                .query_row("SELECT 1 FROM devices WHERE id = ?1", params![rcpt], |_| {
                    Ok(())
                })
                .optional()?
                .is_some();
            if !registered {
                return Ok(None);
            }
            let deleted = c.execute(
                "DELETE FROM mailbox WHERE recipient = ?1 AND id <= ?2",
                params![rcpt, ms(up_to_id)],
            )?;
            Ok(Some(deleted as u64))
        })
        .await
    }

    /// Clears a device's push token, but only if it still is `token` (the
    /// device may have registered a fresh one in the meantime).
    pub async fn clear_push_token(&self, device: DeviceId, token: String) -> Result<bool, DbError> {
        self.call(move |c| {
            let changed = c.execute(
                "UPDATE devices SET push_provider = NULL, push_token = NULL
                 WHERE id = ?1 AND push_token = ?2",
                params![device.as_bytes().as_slice(), token],
            )?;
            Ok(changed == 1)
        })
        .await
    }

    /// One cleanup pass: expired envelopes, expired nonces and (when
    /// `device_inactive_ms` is set) devices not seen for that long.
    pub async fn cleanup(
        &self,
        now_ms: u64,
        ttl_ms: u64,
        device_inactive_ms: Option<u64>,
    ) -> Result<CleanupStats, DbError> {
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let expired_messages = tx.execute(
                "DELETE FROM mailbox WHERE received_at_ms <= ?1",
                params![expiry_cutoff(now_ms, ttl_ms)],
            )? as u64;
            let expired_nonces = tx.execute(
                "DELETE FROM nonces WHERE expires_at_ms < ?1",
                params![ms(now_ms)],
            )? as u64;
            let mut inactive_devices = 0;
            if let Some(inactive_ms) = device_inactive_ms {
                let cutoff = ms(now_ms.saturating_sub(inactive_ms));
                let stale: Vec<Vec<u8>> = {
                    let mut stmt = tx.prepare("SELECT id FROM devices WHERE last_seen_ms < ?1")?;
                    let rows = stmt.query_map(params![cutoff], |r| r.get(0))?;
                    rows.collect::<rusqlite::Result<_>>()?
                };
                for id in stale {
                    if let Ok(device) = DeviceId::from_slice(&id) {
                        if remove_device(&tx, &device)? {
                            inactive_devices += 1;
                        }
                    }
                }
            }
            tx.commit()?;
            Ok(CleanupStats {
                expired_messages,
                expired_nonces,
                inactive_devices,
            })
        })
        .await
    }

    /// Row counts `(devices, mailbox, nonces)`. For tests and diagnostics.
    pub async fn counts(&self) -> Result<(u64, u64, u64), DbError> {
        self.call(|c| {
            let count = |table: &str| -> rusqlite::Result<u64> {
                c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
                    r.get::<_, i64>(0)
                })
                .map(|n| n as u64)
            };
            Ok((count("devices")?, count("mailbox")?, count("nonces")?))
        })
        .await
    }

    /// The device's stored push token. For tests and diagnostics.
    pub async fn push_target(&self, device: DeviceId) -> Result<Option<PushTarget>, DbError> {
        self.call(move |c| {
            Ok(c.query_row(
                "SELECT push_provider, push_token FROM devices WHERE id = ?1",
                params![device.as_bytes().as_slice()],
                read_push_target,
            )
            .optional()?
            .flatten())
        })
        .await
    }
}

/// SQLite integers are signed 64 bit; clamp instead of wrapping.
fn ms(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Envelopes with `received_at_ms <= cutoff` are expired (`received_at_ms +
/// ttl <= now`). Before one full TTL has passed since the epoch nothing can
/// be expired; `-1` then matches no row.
fn expiry_cutoff(now_ms: u64, ttl_ms: u64) -> i64 {
    now_ms.checked_sub(ttl_ms).map(ms).unwrap_or(-1)
}

fn touch(c: &Connection, device: &DeviceId, now_ms: u64) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE devices SET last_seen_ms = ?2 WHERE id = ?1 AND last_seen_ms < ?3",
        params![
            device.as_bytes().as_slice(),
            ms(now_ms),
            ms(now_ms.saturating_sub(LAST_SEEN_GRANULARITY_MS))
        ],
    )?;
    Ok(())
}

fn remove_device(c: &Connection, device: &DeviceId) -> rusqlite::Result<bool> {
    let id = device.as_bytes().as_slice();
    c.execute("DELETE FROM mailbox WHERE recipient = ?1", params![id])?;
    c.execute("DELETE FROM allow WHERE device = ?1", params![id])?;
    let removed = c.execute("DELETE FROM devices WHERE id = ?1", params![id])?;
    Ok(removed == 1)
}

fn read_push_target(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<PushTarget>> {
    let provider: Option<String> = row.get(0)?;
    let token: Option<String> = row.get(1)?;
    Ok(match (provider, token) {
        (Some(column), Some(token)) if !token.is_empty() => PushTarget::from_column(&column, token),
        _ => None,
    })
}

enum Authorization {
    Allowed(Option<PushTarget>),
    RecipientNotFound,
    NotAllowed,
}

/// Registration check first (404), allow list second (403).
fn authorize(
    c: &Connection,
    recipient: &DeviceId,
    sender: &DeviceId,
) -> rusqlite::Result<Authorization> {
    let rcpt = recipient.as_bytes().as_slice();
    let Some(push) = c
        .query_row(
            "SELECT push_provider, push_token FROM devices WHERE id = ?1",
            params![rcpt],
            read_push_target,
        )
        .optional()?
    else {
        return Ok(Authorization::RecipientNotFound);
    };
    let allowed = c
        .query_row(
            "SELECT 1 FROM allow WHERE device = ?1 AND sender = ?2",
            params![rcpt, sender.as_bytes().as_slice()],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(if allowed {
        Authorization::Allowed(push)
    } else {
        Authorization::NotAllowed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn record(n: u8, allow: &[u8], token: Option<&str>) -> DeviceRecord {
        DeviceRecord {
            id: id(n),
            platform: "cli".into(),
            push: token.map(|t| PushTarget {
                provider: PushProvider::Fcm,
                token: t.into(),
                topic: None,
            }),
            allow: allow.iter().map(|n| id(*n)).collect(),
        }
    }

    fn mem() -> Db {
        Db::open(Path::new(":memory:")).unwrap()
    }

    const TTL: u64 = 1_000;
    const MAX: u64 = 100;

    #[tokio::test]
    async fn apns_target_keeps_environment_and_topic() {
        let db = mem();
        let mut rec = record(1, &[2], None);
        let target = PushTarget {
            provider: PushProvider::ApnsSandbox,
            token: "ab01".into(),
            topic: Some("app.ferrybeam.dev".into()),
        };
        rec.push = Some(target.clone());
        db.upsert_device(rec, 10, 0).await.unwrap();
        assert_eq!(db.push_target(id(1)).await.unwrap(), Some(target));
        assert_eq!(PushTarget::from_column("apns", "t".into()), None);
        assert_eq!(PushTarget::from_column("fcm:x", "t".into()), None);
        assert_eq!(PushTarget::from_column("bogus", "t".into()), None);
    }

    #[tokio::test]
    async fn upsert_replaces_everything() {
        let db = mem();
        assert_eq!(
            db.upsert_device(record(1, &[2, 3, 3], Some("tok")), 10, 0)
                .await
                .unwrap(),
            UpsertOutcome::Created
        );
        assert_eq!(db.push_target(id(1)).await.unwrap().unwrap().token, "tok");
        assert!(matches!(
            db.wake_target(id(1), id(3)).await.unwrap(),
            WakeOutcome::Allowed(Some(_))
        ));

        assert_eq!(
            db.upsert_device(record(1, &[2], None), 20, 0)
                .await
                .unwrap(),
            UpsertOutcome::Updated
        );
        assert!(db.push_target(id(1)).await.unwrap().is_none());
        assert_eq!(
            db.wake_target(id(1), id(3)).await.unwrap(),
            WakeOutcome::NotAllowed
        );
        assert_eq!(
            db.wake_target(id(1), id(2)).await.unwrap(),
            WakeOutcome::Allowed(None)
        );
        assert_eq!(
            db.wake_target(id(9), id(2)).await.unwrap(),
            WakeOutcome::RecipientNotFound
        );
    }

    #[tokio::test]
    async fn device_limit_only_blocks_new_devices() {
        let db = mem();
        assert_eq!(
            db.upsert_device(record(1, &[], None), 1, 1).await.unwrap(),
            UpsertOutcome::Created
        );
        assert_eq!(
            db.upsert_device(record(2, &[], None), 1, 1).await.unwrap(),
            UpsertOutcome::DeviceLimitReached
        );
        assert_eq!(
            db.upsert_device(record(1, &[], None), 1, 1).await.unwrap(),
            UpsertOutcome::Updated
        );
    }

    #[tokio::test]
    async fn deliver_read_ack_cycle() {
        let db = mem();
        db.upsert_device(record(1, &[2], None), 0, 0).await.unwrap();

        assert_eq!(
            db.deliver(id(9), id(2), vec![1], 0, MAX, TTL)
                .await
                .unwrap(),
            DeliverOutcome::RecipientNotFound
        );
        assert_eq!(
            db.deliver(id(1), id(3), vec![1], 0, MAX, TTL)
                .await
                .unwrap(),
            DeliverOutcome::NotAllowed
        );

        let mut ids = Vec::new();
        for n in 0..5u8 {
            match db
                .deliver(id(1), id(2), vec![n; 10], n as u64, MAX, TTL)
                .await
                .unwrap()
            {
                DeliverOutcome::Stored { id, push } => {
                    assert!(push.is_none());
                    ids.push(id);
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(ids.windows(2).all(|w| w[0] < w[1]));

        let (page, more) = db.read_mailbox(id(1), 3, 10, TTL).await.unwrap().unwrap();
        assert_eq!(page.iter().map(|m| m.id).collect::<Vec<_>>(), ids[..3]);
        assert!(more);
        assert_eq!(page[0].payload, vec![0u8; 10]);
        assert_eq!(page[0].sender, id(2));

        assert_eq!(db.ack(id(1), ids[2]).await.unwrap(), Some(3));
        assert_eq!(db.ack(id(1), ids[2]).await.unwrap(), Some(0));
        let (page, more) = db.read_mailbox(id(1), 3, 10, TTL).await.unwrap().unwrap();
        assert_eq!(page.iter().map(|m| m.id).collect::<Vec<_>>(), ids[3..]);
        assert!(!more);

        // Unregistered reader.
        assert!(db.read_mailbox(id(7), 3, 10, TTL).await.unwrap().is_none());
        assert!(db.ack(id(7), 1).await.unwrap().is_none());

        // Ids are not reused after everything was deleted.
        assert_eq!(db.ack(id(1), u64::MAX).await.unwrap(), Some(2));
        match db
            .deliver(id(1), id(2), vec![0], 10, MAX, TTL)
            .await
            .unwrap()
        {
            DeliverOutcome::Stored { id, .. } => assert!(id > *ids.last().unwrap()),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn mailbox_quota_and_expiry() {
        let db = mem();
        db.upsert_device(record(1, &[2], None), 0, 0).await.unwrap();

        // Exactly at the limit is fine, one byte over is not.
        assert!(matches!(
            db.deliver(id(1), id(2), vec![0; 60], 0, MAX, TTL)
                .await
                .unwrap(),
            DeliverOutcome::Stored { .. }
        ));
        assert!(matches!(
            db.deliver(id(1), id(2), vec![0; 40], 500, MAX, TTL)
                .await
                .unwrap(),
            DeliverOutcome::Stored { .. }
        ));
        assert_eq!(
            db.deliver(id(1), id(2), vec![0; 1], 600, MAX, TTL)
                .await
                .unwrap(),
            DeliverOutcome::MailboxFull
        );

        // At t=999 the first envelope is still visible, at t=1000 it expired.
        let (page, _) = db.read_mailbox(id(1), 10, 999, TTL).await.unwrap().unwrap();
        assert_eq!(page.len(), 2);
        let (page, _) = db
            .read_mailbox(id(1), 10, 1000, TTL)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(page.len(), 1);

        // Expired envelopes no longer count against the quota.
        assert!(matches!(
            db.deliver(id(1), id(2), vec![0; 60], 1000, MAX, TTL)
                .await
                .unwrap(),
            DeliverOutcome::Stored { .. }
        ));
        assert_eq!(db.counts().await.unwrap().1, 2);

        let stats = db.cleanup(5000, TTL, None).await.unwrap();
        assert_eq!(stats.expired_messages, 2);
        assert_eq!(db.counts().await.unwrap().1, 0);
    }

    #[tokio::test]
    async fn nonces_are_single_use_until_cleaned() {
        let db = mem();
        assert!(db.record_nonce(id(1), [7; 16], 100, 0).await.unwrap());
        assert!(!db.record_nonce(id(1), [7; 16], 100, 0).await.unwrap());
        // Same nonce, other device: independent.
        assert!(db.record_nonce(id(2), [7; 16], 100, 0).await.unwrap());

        let stats = db.cleanup(100, TTL, None).await.unwrap();
        assert_eq!(stats.expired_nonces, 0);
        let stats = db.cleanup(101, TTL, None).await.unwrap();
        assert_eq!(stats.expired_nonces, 2);
    }

    #[tokio::test]
    async fn delete_device_clears_mailbox_and_allow_list() {
        let db = mem();
        db.upsert_device(record(1, &[2], None), 0, 0).await.unwrap();
        db.deliver(id(1), id(2), vec![1, 2, 3], 0, MAX, TTL)
            .await
            .unwrap();
        assert!(db.delete_device(id(1)).await.unwrap());
        assert!(!db.delete_device(id(1)).await.unwrap());
        assert_eq!(db.counts().await.unwrap(), (0, 0, 0));

        // Re-registering starts with an empty allow list.
        db.upsert_device(record(1, &[], None), 0, 0).await.unwrap();
        assert_eq!(
            db.deliver(id(1), id(2), vec![1], 0, MAX, TTL)
                .await
                .unwrap(),
            DeliverOutcome::NotAllowed
        );
    }

    #[tokio::test]
    async fn clear_push_token_only_if_unchanged() {
        let db = mem();
        db.upsert_device(record(1, &[], Some("new")), 0, 0)
            .await
            .unwrap();
        assert!(!db.clear_push_token(id(1), "old".into()).await.unwrap());
        assert!(db.push_target(id(1)).await.unwrap().is_some());
        assert!(db.clear_push_token(id(1), "new".into()).await.unwrap());
        assert!(db.push_target(id(1)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn inactive_devices_are_removed_and_activity_keeps_them() {
        let db = mem();
        let day = 24 * 3600 * 1000u64;
        db.upsert_device(record(1, &[], None), 0, 0).await.unwrap();
        db.upsert_device(record(2, &[], None), 0, 0).await.unwrap();
        db.upsert_device(record(3, &[], None), 0, 0).await.unwrap();

        // Device 2 makes a request on day 5, device 3 connects to the relay.
        assert!(db
            .record_nonce(id(2), [1; 16], 5 * day + 10, 5 * day)
            .await
            .unwrap());
        assert!(db.is_registered(id(3), 5 * day).await.unwrap());
        assert!(!db.is_registered(id(9), 5 * day).await.unwrap());

        let stats = db.cleanup(8 * day, TTL, Some(7 * day)).await.unwrap();
        assert_eq!(stats.inactive_devices, 1);
        assert!(!db.is_registered(id(1), 8 * day).await.unwrap());
        assert!(db.is_registered(id(2), 8 * day).await.unwrap());
        assert!(db.is_registered(id(3), 8 * day).await.unwrap());
    }

    #[tokio::test]
    async fn file_database_persists_and_rejects_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fb.sqlite");
        {
            let db = Db::open(&path).unwrap();
            db.upsert_device(record(1, &[2], Some("tok")), 0, 0)
                .await
                .unwrap();
            db.deliver(id(1), id(2), vec![9; 4], 0, MAX, TTL)
                .await
                .unwrap();
            assert!(db.record_nonce(id(1), [3; 16], 10_000, 0).await.unwrap());
        }
        {
            let db = Db::open(&path).unwrap();
            assert_eq!(db.counts().await.unwrap(), (1, 1, 1));
            // A replay after a restart is still detected.
            assert!(!db.record_nonce(id(1), [3; 16], 10_000, 0).await.unwrap());
        }
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(matches!(
            Db::open(&path),
            Err(DbError::SchemaTooNew { found: 99, .. })
        ));
    }
}
