//! Plans ("Plus"): which devices a plan covers, activation codes, and what
//! the admin commands read and write.
//!
//! A plan covers a group of devices, not an account. Two devices belong
//! together when each has the other in its `allow` list. A plan starts on
//! the device that redeems a code (or is granted one) and spreads to the
//! devices that belong with a covered one. A device leaves a plan when a
//! covered device reports that it was removed, or when it says it left.

use ferrybeam_api::types::DeviceId;
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use crate::db::{ms, Db, DbError};

const DAY_MS: u64 = 86_400_000;
/// Longest accepted code, counted after [`normalize_code`].
const MAX_CODE_CHARS: usize = 64;
/// Characters of generated codes: Crockford base32, which has no I, L, O, U.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Length of a generated code (75 bits).
const CODE_CHARS: usize = 15;
/// Most devices one plan covers: a full `allow` list and the device itself.
const PLAN_MAX_DEVICES: i64 = 65;

/// Identifies a plan. Random; never reused.
pub type PlanId = [u8; 16];

/// The form codes are stored and compared in: upper case, without dashes
/// and spaces, with the letters people confuse mapped to digits. `None`
/// when `raw` cannot be a code.
pub fn normalize_code(raw: &str) -> Option<String> {
    let mut out = String::new();
    for c in raw.chars() {
        match c.to_ascii_uppercase() {
            // Dashes and spaces of any kind, as pasted text has them.
            '-' | '\u{2010}'..='\u{2015}' => {}
            c if c.is_whitespace() => {}
            'I' | 'L' => out.push('1'),
            'O' => out.push('0'),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ => return None,
        }
        if out.len() > MAX_CODE_CHARS {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A code for people to read and type: groups of five, joined by dashes.
pub fn format_code(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    chars
        .chunks(5)
        .map(|group| group.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

/// A new random code in stored form.
pub fn generate_code() -> Result<String, DbError> {
    let mut bytes = [0u8; CODE_CHARS];
    random(&mut bytes)?;
    // 256 is a multiple of 32, so every character is equally likely.
    Ok(bytes
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(b & 31)] as char)
        .collect())
}

fn random(bytes: &mut [u8]) -> Result<(), DbError> {
    SystemRandom::new()
        .fill(bytes)
        .map_err(|_| DbError::Task("the system's random source failed".into()))
}

fn new_plan_id() -> Result<PlanId, DbError> {
    let mut id = [0u8; 16];
    random(&mut id)?;
    Ok(id)
}

/// Result of [`Db::redeem_code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedeemOutcome {
    /// The code was applied; the caller's plan now ends at this time.
    Redeemed {
        /// End of the plan, Unix milliseconds.
        expires_at_ms: u64,
    },
    /// Unknown code, past its redeem-by date or used up.
    InvalidCode,
    /// The caller is not registered.
    NotRegistered,
}

/// A batch of codes to create with [`Db::create_codes`].
#[derive(Debug, Clone)]
pub struct NewCodes {
    /// The codes, in stored form (see [`generate_code`]).
    pub codes: Vec<String>,
    /// Days of plan one redemption adds.
    pub days: u32,
    /// How many different plans may redeem each code.
    pub max_uses: u32,
    /// Last moment a code can be redeemed; `None` = no deadline.
    pub redeem_by_ms: Option<u64>,
    /// Free text for the operator (campaign, who it was given to).
    pub note: Option<String>,
}

/// One activation code, see [`Db::list_codes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRow {
    /// The code in stored form.
    pub code: String,
    /// Days of plan one redemption adds.
    pub days: u32,
    /// How many different plans may redeem it.
    pub max_uses: u32,
    /// How many did.
    pub uses: u32,
    /// Last moment it can be redeemed.
    pub redeem_by_ms: Option<u64>,
    /// The operator's note.
    pub note: Option<String>,
    /// When it was created.
    pub created_at_ms: u64,
}

/// One plan with the devices it covers, see [`Db::list_plans`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    /// The plan.
    pub id: PlanId,
    /// When it ends (it may be in the past).
    pub expires_at_ms: u64,
    /// How it started: `code` or `grant`.
    pub source: String,
    /// The operator's note.
    pub note: Option<String>,
    /// When it was created.
    pub created_at_ms: u64,
    /// The devices it covers, oldest first.
    pub members: Vec<PlanMember>,
}

/// One device covered by a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanMember {
    /// The device.
    pub device: DeviceId,
    /// Its platform, while it is registered.
    pub platform: Option<String>,
    /// When it was last seen, while it is registered.
    pub last_seen_ms: Option<u64>,
    /// When the plan started to cover it.
    pub joined_at_ms: u64,
}

fn key(device: &DeviceId) -> &[u8] {
    device.as_bytes().as_slice()
}

fn device_at(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<DeviceId> {
    let bytes: Vec<u8> = row.get(index)?;
    DeviceId::from_slice(&bytes).map_err(|_| {
        rusqlite::Error::InvalidColumnType(index, "device".into(), rusqlite::types::Type::Blob)
    })
}

fn plan_id_at(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<PlanId> {
    let bytes: Vec<u8> = row.get(index)?;
    PlanId::try_from(bytes.as_slice()).map_err(|_| {
        rusqlite::Error::InvalidColumnType(index, "plan".into(), rusqlite::types::Type::Blob)
    })
}

/// The plan a device belongs to and when it ends, whether it has ended or not.
fn plan_of(c: &Connection, device: &DeviceId) -> rusqlite::Result<Option<(PlanId, u64)>> {
    c.query_row(
        "SELECT p.id, p.expires_at_ms FROM plan_members m JOIN plans p ON p.id = m.plan
         WHERE m.device = ?1",
        params![key(device)],
        |row| Ok((plan_id_at(row, 0)?, row.get::<_, i64>(1)? as u64)),
    )
    .optional()
}

/// The plan that covers a device at `now_ms`.
fn active_plan_of(
    c: &Connection,
    device: &DeviceId,
    now_ms: u64,
) -> rusqlite::Result<Option<(PlanId, u64)>> {
    Ok(plan_of(c, device)?.filter(|(_, expires)| *expires > now_ms))
}

/// The devices that belong with `device`: each lists the other.
fn peers(c: &Connection, device: &DeviceId) -> rusqlite::Result<Vec<DeviceId>> {
    let mut stmt = c.prepare_cached(
        "SELECT a.sender FROM allow a
         JOIN allow b ON b.device = a.sender AND b.sender = a.device
         WHERE a.device = ?1",
    )?;
    let rows = stmt.query_map(params![key(device)], |row| device_at(row, 0))?;
    rows.collect()
}

/// Updates the plans after `device` registered, redeemed or was granted. A
/// device that says it `left` goes out of its plan first. Then it and the
/// devices that belong with it join, and the devices it reports as
/// `removed` go out of the plan it is in. Returns when the plan that covers
/// `device` now ends.
///
/// Nobody leaves a plan because of what the `allow` lists look like: the
/// server cannot tell who removed whom from them.
pub(crate) fn settle(
    c: &Connection,
    device: &DeviceId,
    removed: &[DeviceId],
    left: bool,
    now_ms: u64,
) -> rusqlite::Result<Option<u64>> {
    if left {
        c.execute(
            "DELETE FROM plan_members WHERE device = ?1",
            params![key(device)],
        )?;
    }
    join(c, device, now_ms)?;
    // After joining: the caller may have come into the plan just now, and a
    // device it reports may have come along with it.
    if !left {
        if let Some((plan, _)) = plan_of(c, device)? {
            let mut freed = 0;
            for out in removed.iter().filter(|out| *out != device) {
                freed += c.execute(
                    "DELETE FROM plan_members WHERE device = ?1 AND plan = ?2",
                    params![key(out), plan.as_slice()],
                )?;
            }
            if freed > 0 {
                // A full plan has room again for a device that waited.
                join(c, device, now_ms)?;
            }
        }
    }
    Ok(active_plan_of(c, device, now_ms)?.map(|(_, expires)| expires))
}

/// Lets the plan of `device`, or of a device that belongs with it, cover
/// `device` and the devices that belong with it and have no plan running,
/// up to [`PLAN_MAX_DEVICES`].
fn join(c: &Connection, device: &DeviceId, now_ms: u64) -> rusqlite::Result<Option<u64>> {
    let peers = peers(c, device)?;
    let mut plan = active_plan_of(c, device, now_ms)?;
    if plan.is_none() {
        for peer in &peers {
            let theirs = active_plan_of(c, peer, now_ms)?;
            if theirs.is_some_and(|(_, expires)| plan.is_none_or(|(_, best)| expires > best)) {
                plan = theirs;
            }
        }
    }
    let Some((plan, _)) = plan else {
        return Ok(None);
    };
    let mut covered: i64 = c.query_row(
        "SELECT COUNT(*) FROM plan_members WHERE plan = ?1",
        params![plan.as_slice()],
        |row| row.get(0),
    )?;
    for joining in std::iter::once(device).chain(peers.iter()) {
        if active_plan_of(c, joining, now_ms)?.is_some() {
            continue;
        }
        if covered >= PLAN_MAX_DEVICES {
            break;
        }
        // Replaces what is left of a plan that has ended.
        c.execute(
            "INSERT OR REPLACE INTO plan_members (device, plan, joined_at_ms)
             VALUES (?1, ?2, ?3)",
            params![key(joining), plan.as_slice(), ms(now_ms)],
        )?;
        covered += 1;
    }
    Ok(active_plan_of(c, device, now_ms)?.map(|(_, expires)| expires))
}

/// The plan `device` belongs to, created (already ended) when it has none.
fn plan_for(
    c: &Connection,
    device: &DeviceId,
    source: &str,
    note: Option<&str>,
    now_ms: u64,
    new_id: &PlanId,
) -> rusqlite::Result<(PlanId, u64)> {
    if let Some(existing) = plan_of(c, device)? {
        return Ok(existing);
    }
    c.execute(
        "INSERT INTO plans (id, expires_at_ms, source, note, created_at_ms)
         VALUES (?1, 0, ?2, ?3, ?4)",
        params![new_id.as_slice(), source, note, ms(now_ms)],
    )?;
    c.execute(
        "INSERT INTO plan_members (device, plan, joined_at_ms) VALUES (?1, ?2, ?3)",
        params![key(device), new_id.as_slice(), ms(now_ms)],
    )?;
    Ok((*new_id, 0))
}

/// Adds `days` to the plan of `device`, counted from now when it has ended.
/// A plan that had ended starts again with `device` alone: who it covered
/// before does not carry over (devices that belong with it join again).
fn extend(
    c: &Connection,
    plan: &PlanId,
    device: &DeviceId,
    expires_at_ms: u64,
    days: u32,
    now_ms: u64,
) -> rusqlite::Result<u64> {
    if expires_at_ms <= now_ms {
        c.execute(
            "DELETE FROM plan_members WHERE plan = ?1 AND device <> ?2",
            params![plan.as_slice(), key(device)],
        )?;
    }
    let until = expires_at_ms
        .max(now_ms)
        .saturating_add(u64::from(days) * DAY_MS);
    c.execute(
        "UPDATE plans SET expires_at_ms = ?2 WHERE id = ?1",
        params![plan.as_slice(), ms(until)],
    )?;
    Ok(until)
}

fn redeem(
    c: &Connection,
    device: &DeviceId,
    code: &str,
    now_ms: u64,
    new_id: &PlanId,
) -> rusqlite::Result<RedeemOutcome> {
    let registered = c
        .query_row(
            "SELECT 1 FROM devices WHERE id = ?1",
            params![key(device)],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !registered {
        return Ok(RedeemOutcome::NotRegistered);
    }
    let found = c
        .query_row(
            "SELECT days, max_uses, uses, redeem_by_ms FROM codes WHERE code = ?1",
            params![code],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, u32>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((days, max_uses, uses, redeem_by)) = found else {
        return Ok(RedeemOutcome::InvalidCode);
    };
    // A device that belongs with a covered one extends that plan.
    settle(c, device, &[], false, now_ms)?;
    if let Some((plan, expires)) = plan_of(c, device)? {
        let used = c
            .query_row(
                "SELECT 1 FROM code_uses WHERE code = ?1 AND plan = ?2",
                params![code, plan.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if used {
            // Asked again, for example after a lost answer: the code stays
            // applied once. Invalid once that plan has ended.
            return Ok(if expires > now_ms {
                RedeemOutcome::Redeemed {
                    expires_at_ms: expires,
                }
            } else {
                RedeemOutcome::InvalidCode
            });
        }
    }
    if uses >= max_uses || redeem_by.is_some_and(|deadline| deadline <= ms(now_ms)) {
        return Ok(RedeemOutcome::InvalidCode);
    }
    let (plan, expires) = plan_for(c, device, "code", None, now_ms, new_id)?;
    let until = extend(c, &plan, device, expires, days, now_ms)?;
    c.execute(
        "INSERT INTO code_uses (code, plan, device, used_at_ms) VALUES (?1, ?2, ?3, ?4)",
        params![code, plan.as_slice(), key(device), ms(now_ms)],
    )?;
    c.execute(
        "UPDATE codes SET uses = uses + 1 WHERE code = ?1",
        params![code],
    )?;
    // The devices that belong with this one come along at once.
    join(c, device, now_ms)?;
    Ok(RedeemOutcome::Redeemed {
        expires_at_ms: until,
    })
}

impl Db {
    /// When the plan that covers `device` ends; `None` when none covers it now.
    pub async fn plan_expiry(&self, device: DeviceId, now_ms: u64) -> Result<Option<u64>, DbError> {
        self.call(move |c| Ok(active_plan_of(c, &device, now_ms)?.map(|(_, expires)| expires)))
            .await
    }

    /// Applies an activation code (in stored form) to the caller's plan,
    /// starting one when it has none.
    pub async fn redeem_code(
        &self,
        device: DeviceId,
        code: String,
        now_ms: u64,
    ) -> Result<RedeemOutcome, DbError> {
        let new_id = new_plan_id()?;
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let outcome = redeem(&tx, &device, &code, now_ms, &new_id)?;
            tx.commit()?;
            Ok(outcome)
        })
        .await
    }

    /// Gives `device` (registered or not) `days` of plan without a code,
    /// extending the plan it has. Returns when the plan ends.
    pub async fn grant_plan(
        &self,
        device: DeviceId,
        days: u32,
        note: Option<String>,
        now_ms: u64,
    ) -> Result<u64, DbError> {
        let new_id = new_plan_id()?;
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            settle(&tx, &device, &[], false, now_ms)?;
            let (plan, expires) =
                plan_for(&tx, &device, "grant", note.as_deref(), now_ms, &new_id)?;
            let until = extend(&tx, &plan, &device, expires, days, now_ms)?;
            join(&tx, &device, now_ms)?;
            tx.commit()?;
            Ok(until)
        })
        .await
    }

    /// Ends the plan `device` belongs to and forgets which devices it
    /// covered. Returns whether there was one.
    pub async fn revoke_plan(&self, device: DeviceId) -> Result<bool, DbError> {
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let Some((plan, _)) = plan_of(&tx, &device)? else {
                return Ok(false);
            };
            tx.execute(
                "DELETE FROM plan_members WHERE plan = ?1",
                params![plan.as_slice()],
            )?;
            tx.execute("DELETE FROM plans WHERE id = ?1", params![plan.as_slice()])?;
            tx.commit()?;
            Ok(true)
        })
        .await
    }

    /// Every plan with its devices, the one that ends last first.
    pub async fn list_plans(&self) -> Result<Vec<PlanRow>, DbError> {
        self.call(|c| {
            let mut plans: Vec<PlanRow> = {
                let mut stmt = c.prepare(
                    "SELECT id, expires_at_ms, source, note, created_at_ms FROM plans
                     ORDER BY expires_at_ms DESC, id",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(PlanRow {
                        id: plan_id_at(row, 0)?,
                        expires_at_ms: row.get::<_, i64>(1)? as u64,
                        source: row.get(2)?,
                        note: row.get(3)?,
                        created_at_ms: row.get::<_, i64>(4)? as u64,
                        members: Vec::new(),
                    })
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut stmt = c.prepare(
                "SELECT m.device, d.platform, d.last_seen_ms, m.joined_at_ms
                 FROM plan_members m LEFT JOIN devices d ON d.id = m.device
                 WHERE m.plan = ?1 ORDER BY m.joined_at_ms, m.device",
            )?;
            for plan in &mut plans {
                let rows = stmt.query_map(params![plan.id.as_slice()], |row| {
                    Ok(PlanMember {
                        device: device_at(row, 0)?,
                        platform: row.get(1)?,
                        last_seen_ms: row.get::<_, Option<i64>>(2)?.map(|t| t as u64),
                        joined_at_ms: row.get::<_, i64>(3)? as u64,
                    })
                })?;
                plan.members = rows.collect::<rusqlite::Result<_>>()?;
            }
            Ok(plans)
        })
        .await
    }

    /// Stores new activation codes. Fails as a whole when one exists already.
    pub async fn create_codes(&self, batch: NewCodes, now_ms: u64) -> Result<(), DbError> {
        self.call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            {
                let mut insert = tx.prepare(
                    "INSERT INTO codes (code, days, max_uses, uses, redeem_by_ms, note, created_at_ms)
                     VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6)",
                )?;
                for code in &batch.codes {
                    insert.execute(params![
                        code,
                        batch.days,
                        batch.max_uses,
                        batch.redeem_by_ms.map(ms),
                        batch.note,
                        ms(now_ms)
                    ])?;
                }
            }
            tx.commit()
        })
        .await
    }

    /// Every activation code, newest first.
    pub async fn list_codes(&self) -> Result<Vec<CodeRow>, DbError> {
        self.call(|c| {
            let mut stmt = c.prepare(
                "SELECT code, days, max_uses, uses, redeem_by_ms, note, created_at_ms FROM codes
                 ORDER BY created_at_ms DESC, code",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(CodeRow {
                    code: row.get(0)?,
                    days: row.get(1)?,
                    max_uses: row.get(2)?,
                    uses: row.get(3)?,
                    redeem_by_ms: row.get::<_, Option<i64>>(4)?.map(|t| t as u64),
                    note: row.get(5)?,
                    created_at_ms: row.get::<_, i64>(6)? as u64,
                })
            })?;
            rows.collect()
        })
        .await
    }
}
