//! The device roster: who is a member of this person's group of devices
//! (`docs/roster-design.md`).
//!
//! A roster holds signed records, each saying that a device is "present" or
//! "removed": the newest one per pair of (device it is about, device that
//! wrote it). What a device is now is what the newest of the records about
//! it says. It also holds the newest profile each device wrote about
//! itself. Merging keeps the newer of two records with the same key and
//! nothing else, so devices that hold the same records hold the same
//! roster, whatever the order and the path the records arrived by.
//!
//! This module does no IO, is not async and never reads the system clock:
//! the wall time is always the `now_ms` argument. Pairing, the session
//! handshake and the mailbox only carry records here and act on the result,
//! so every membership decision of the program is made in this file.

use std::collections::{BTreeMap, BTreeSet};

use iroh::{SecretKey, Signature};

use crate::{
    hlc::{physical_ms, Hlc},
    proto,
    types::{DeviceId, Platform},
};

/// Domain separation prefix of record signatures.
const RECORD_DOMAIN: &[u8] = b"ferrybeam/roster-record/1\0";
/// Domain separation prefix of profile signatures.
const PROFILE_DOMAIN: &[u8] = b"ferrybeam/roster-profile/1\0";
/// Records stamped further in the future than this are not taken in.
pub const MAX_FUTURE_MS: u64 = 24 * 60 * 60 * 1000;
/// Largest device name (bytes).
pub const MAX_DEVICE_NAME_BYTES: usize = 128;
/// Largest relay url (bytes).
pub const MAX_URL_BYTES: usize = 512;
/// Largest platform name (bytes).
const MAX_PLATFORM_BYTES: usize = 32;

/// What a membership record says about its subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// The device is a member.
    Present,
    /// The device was removed (or left).
    Removed,
}

impl Status {
    /// Wire and database code.
    pub fn code(self) -> u32 {
        match self {
            Status::Present => 1,
            Status::Removed => 2,
        }
    }

    /// Reads a wire or database code.
    pub fn from_code(code: u32) -> Option<Self> {
        match code {
            1 => Some(Status::Present),
            2 => Some(Status::Removed),
            _ => None,
        }
    }
}

fn sig_from(bytes: &[u8]) -> Option<[u8; 64]> {
    bytes.try_into().ok()
}

fn verify(writer: &DeviceId, input: &[u8], signature: &[u8; 64]) -> bool {
    writer
        .to_public()
        .is_ok_and(|key| key.verify(input, &Signature::from_bytes(signature)).is_ok())
}

/// A membership record: `writer` says `subject` is present or removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// Device the record is about.
    pub subject: DeviceId,
    /// Present or removed.
    pub status: Status,
    /// When it was written (hybrid logical clock of the writer).
    pub stamp: u64,
    /// Device that wrote it.
    pub writer: DeviceId,
    /// Ed25519 signature by `writer` over the other fields.
    pub signature: [u8; 64],
}

impl Record {
    fn signing_input(subject: &DeviceId, status: Status, stamp: u64, writer: &DeviceId) -> Vec<u8> {
        let mut m = Vec::with_capacity(RECORD_DOMAIN.len() + 73);
        m.extend_from_slice(RECORD_DOMAIN);
        m.extend_from_slice(subject.as_bytes());
        m.push(status.code() as u8);
        m.extend_from_slice(&stamp.to_be_bytes());
        m.extend_from_slice(writer.as_bytes());
        m
    }

    /// Writes and signs a record.
    pub fn sign(key: &SecretKey, subject: DeviceId, status: Status, stamp: u64) -> Record {
        let writer = DeviceId::from(key.public());
        let signature = key
            .sign(&Self::signing_input(&subject, status, stamp, &writer))
            .to_bytes();
        Record {
            subject,
            status,
            stamp,
            writer,
            signature,
        }
    }

    /// True when the signature is the writer's.
    pub fn verify(&self) -> bool {
        verify(
            &self.writer,
            &Self::signing_input(&self.subject, self.status, self.stamp, &self.writer),
            &self.signature,
        )
    }

    /// Wire form.
    pub fn to_proto(&self) -> proto::RosterRecord {
        proto::RosterRecord {
            subject: self.subject.as_bytes().to_vec(),
            status: self.status.code(),
            stamp: self.stamp,
            writer: self.writer.as_bytes().to_vec(),
            signature: self.signature.to_vec(),
        }
    }

    /// Reads the wire form (`None` when malformed). The signature is checked
    /// when the record is merged.
    pub fn from_proto(p: &proto::RosterRecord) -> Option<Record> {
        Some(Record {
            subject: DeviceId::from_slice(&p.subject).ok()?,
            status: Status::from_code(p.status)?,
            stamp: p.stamp,
            writer: DeviceId::from_slice(&p.writer).ok()?,
            signature: sig_from(&p.signature)?,
        })
    }

    /// Order of two records about one subject: the greater one says what
    /// the subject is now. With the same stamp and writer "removed" wins.
    fn rank(&self) -> (u64, DeviceId, Status) {
        (self.stamp, self.writer, self.status)
    }
}

/// A profile record: what a device says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// The device (also the writer).
    pub subject: DeviceId,
    /// User visible name.
    pub name: String,
    /// Platform name as written (see [`Profile::platform`]).
    pub platform: String,
    /// Relay url the device uses, if any.
    pub relay_url: Option<String>,
    /// When it was written.
    pub stamp: u64,
    /// Ed25519 signature by `subject` over the other fields.
    pub signature: [u8; 64],
}

impl Profile {
    fn signing_input(
        subject: &DeviceId,
        name: &str,
        platform: &str,
        relay_url: &str,
        stamp: u64,
    ) -> Vec<u8> {
        let mut m = Vec::new();
        m.extend_from_slice(PROFILE_DOMAIN);
        m.extend_from_slice(subject.as_bytes());
        m.extend_from_slice(&stamp.to_be_bytes());
        for part in [name, platform, relay_url] {
            m.extend_from_slice(&(part.len() as u32).to_be_bytes());
            m.extend_from_slice(part.as_bytes());
        }
        m
    }

    /// Writes and signs a profile.
    pub fn sign(
        key: &SecretKey,
        name: &str,
        platform: Platform,
        relay_url: Option<&str>,
        stamp: u64,
    ) -> Profile {
        let subject = DeviceId::from(key.public());
        let relay_url = relay_url.filter(|u| !u.is_empty());
        let signature = key
            .sign(&Self::signing_input(
                &subject,
                name,
                platform.as_str(),
                relay_url.unwrap_or_default(),
                stamp,
            ))
            .to_bytes();
        Profile {
            subject,
            name: name.to_string(),
            platform: platform.as_str().to_string(),
            relay_url: relay_url.map(str::to_string),
            stamp,
            signature,
        }
    }

    /// The platform (names this version does not know read as `Cli`).
    pub fn platform(&self) -> Platform {
        Platform::parse_lossy(&self.platform)
    }

    /// True when the signature is the subject's and the fields are within
    /// their limits.
    pub fn verify(&self) -> bool {
        let relay = self.relay_url.as_deref().unwrap_or_default();
        self.name.len() <= MAX_DEVICE_NAME_BYTES
            && self.platform.len() <= MAX_PLATFORM_BYTES
            && relay.len() <= MAX_URL_BYTES
            && verify(
                &self.subject,
                &Self::signing_input(&self.subject, &self.name, &self.platform, relay, self.stamp),
                &self.signature,
            )
    }

    /// Wire form.
    pub fn to_proto(&self) -> proto::RosterProfile {
        proto::RosterProfile {
            subject: self.subject.as_bytes().to_vec(),
            name: self.name.clone(),
            platform: self.platform.clone(),
            relay_url: self.relay_url.clone().unwrap_or_default(),
            stamp: self.stamp,
            signature: self.signature.to_vec(),
        }
    }

    /// Reads the wire form (`None` when malformed).
    pub fn from_proto(p: &proto::RosterProfile) -> Option<Profile> {
        Some(Profile {
            subject: DeviceId::from_slice(&p.subject).ok()?,
            name: p.name.clone(),
            platform: p.platform.clone(),
            relay_url: (!p.relay_url.is_empty()).then(|| p.relay_url.clone()),
            stamp: p.stamp,
            signature: sig_from(&p.signature)?,
        })
    }
}

/// A whole roster, or some rows of one: what devices send each other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hello {
    /// Membership records.
    pub records: Vec<Record>,
    /// Profile records.
    pub profiles: Vec<Profile>,
}

impl Hello {
    /// Wire form.
    pub fn to_proto(&self) -> proto::RosterHello {
        proto::RosterHello {
            records: self.records.iter().map(Record::to_proto).collect(),
            profiles: self.profiles.iter().map(Profile::to_proto).collect(),
        }
    }

    /// Reads the wire form; malformed rows are left out.
    pub fn from_proto(p: &proto::RosterHello) -> Hello {
        Hello {
            records: p.records.iter().filter_map(Record::from_proto).collect(),
            profiles: p.profiles.iter().filter_map(Profile::from_proto).collect(),
        }
    }

    /// True when it carries nothing.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty() && self.profiles.is_empty()
    }
}

/// What the roster says about a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Its newest record says "present" (or it is this device).
    Member,
    /// Its newest record says "removed".
    Removed,
    /// There is no record about it.
    Unknown,
}

/// Result of a merge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Merge {
    /// The roster is not what it was before.
    pub changed: bool,
    /// This device was in a group and is not any more: the newest record
    /// about it says "removed", and [`Roster::reset`] has been done.
    pub removed_self: bool,
}

/// The roster of one device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roster {
    me: DeviceId,
    /// By (subject, writer): the newest record that writer wrote about
    /// that subject.
    records: BTreeMap<(DeviceId, DeviceId), Record>,
    profiles: BTreeMap<DeviceId, Profile>,
    hlc: Hlc,
    /// Stamp of the "this device is removed" record it signed when it last
    /// left a group or learned that it was removed (0: never). Records it
    /// wrote up to then are dropped at that moment and afterwards taken in
    /// only from the device it pairs with, never from a session or the
    /// mailbox: a former member that has not heard cannot bring this
    /// device (or a group it joined since) back into the group it left.
    left_at: u64,
}

impl Roster {
    /// An empty roster (a device on its own).
    pub fn new(me: DeviceId, hlc_last: u64) -> Self {
        Self {
            me,
            records: BTreeMap::new(),
            profiles: BTreeMap::new(),
            hlc: Hlc::new(hlc_last),
            left_at: 0,
        }
    }

    /// Rebuilds a roster from stored rows (which were checked when they
    /// were taken in: no signature is verified here).
    pub fn restore(
        me: DeviceId,
        hlc_last: u64,
        left_at: u64,
        records: Vec<Record>,
        profiles: Vec<Profile>,
    ) -> Self {
        let mut roster = Self::new(me, hlc_last);
        roster.left_at = left_at;
        roster.follow(left_at);
        for r in records {
            roster.follow(r.stamp);
            roster.records.insert((r.subject, r.writer), r);
        }
        for p in profiles {
            roster.follow(p.stamp);
            roster.profiles.insert(p.subject, p);
        }
        roster
    }

    /// This device.
    pub fn me(&self) -> DeviceId {
        self.me
    }

    /// Last value of the roster's clock, for persistence.
    pub fn hlc_last(&self) -> u64 {
        self.hlc.last()
    }

    /// Stamp of the record that last took this device out of a group (0:
    /// never), for persistence.
    pub fn left_at(&self) -> u64 {
        self.left_at
    }

    /// The members other than this device, ordered by id.
    pub fn members(&self) -> Vec<DeviceId> {
        self.known()
            .into_iter()
            .filter(|d| self.is_member(d))
            .collect()
    }

    /// Every device there is a record about (present or removed) other than
    /// this device, ordered by id.
    pub fn known(&self) -> Vec<DeviceId> {
        let mut out: Vec<DeviceId> = self
            .records
            .keys()
            .map(|(subject, _)| *subject)
            .filter(|d| *d != self.me)
            .collect();
        out.dedup();
        out
    }

    /// What the roster says about `peer`.
    pub fn verdict(&self, peer: &DeviceId) -> Verdict {
        if *peer == self.me {
            return Verdict::Member;
        }
        match self.record(peer).map(|r| r.status) {
            Some(Status::Present) => Verdict::Member,
            Some(Status::Removed) => Verdict::Removed,
            None => Verdict::Unknown,
        }
    }

    /// True when `peer` is a member (this device included).
    pub fn is_member(&self, peer: &DeviceId) -> bool {
        self.verdict(peer) == Verdict::Member
    }

    /// The record that says what `device` is now: the newest of the
    /// records about it, if there is any.
    pub fn record(&self, device: &DeviceId) -> Option<&Record> {
        self.about(device).max_by_key(|r| r.rank())
    }

    /// Every record about `device` (one per writer).
    fn about(&self, device: &DeviceId) -> impl Iterator<Item = &Record> {
        let first = DeviceId::from_bytes([0; 32]);
        let last = DeviceId::from_bytes([0xff; 32]);
        self.records
            .range((*device, first)..=(*device, last))
            .map(|(_, r)| r)
    }

    /// The newest profile of `device`, if known.
    pub fn profile(&self, device: &DeviceId) -> Option<&Profile> {
        self.profiles.get(device)
    }

    /// The record that says this device was removed or left, while it has
    /// not been paired again.
    pub fn own_removal(&self) -> Option<&Record> {
        self.record(&self.me)
            .filter(|r| r.status == Status::Removed)
    }

    /// What a device on its own answers a device it does not know: when
    /// this device left a group or was removed from one, and `peer_hello`
    /// has records about it (the peer is a member of that group that has
    /// not heard), the "this device is removed" record it signed itself
    /// (see [`Roster::reset`]), alone. The peer knows its writer whatever
    /// else it knows. `None` otherwise.
    pub fn farewell_for(&self, peer_hello: &Hello) -> Option<Hello> {
        let farewell = self
            .own_removal()
            .and_then(|_| self.records.get(&(self.me, self.me)))?;
        peer_hello
            .records
            .iter()
            .any(|r| r.subject == self.me)
            .then(|| Hello {
                records: vec![farewell.clone()],
                profiles: Vec::new(),
            })
    }

    /// The whole roster.
    pub fn hello(&self) -> Hello {
        Hello {
            records: self.records.values().cloned().collect(),
            profiles: self.profiles.values().cloned().collect(),
        }
    }

    fn follow(&mut self, stamp: u64) {
        if stamp > self.hlc.last() {
            self.hlc = Hlc::new(stamp);
        }
    }

    fn grouped(&self) -> bool {
        self.records.keys().any(|(subject, _)| *subject != self.me)
    }

    fn insert(&mut self, record: Record) {
        self.records.insert((record.subject, record.writer), record);
    }

    /// Takes records in (section 3 of the design, without its last step:
    /// see [`Roster::settle`]). `trusted`: the device this one is pairing
    /// with, known for this merge although no record names it yet.
    fn take_in(
        &mut self,
        trusted: Option<&DeviceId>,
        records: &[&Record],
        profiles: &[Profile],
        now_ms: u64,
    ) -> bool {
        let limit = now_ms.saturating_add(MAX_FUTURE_MS);
        let mut changed = false;
        let mut known: BTreeSet<DeviceId> = self.records.keys().map(|(s, _)| *s).collect();
        known.insert(self.me);
        known.extend(trusted.copied());
        let mut pending: Vec<&Record> = records
            .iter()
            .copied()
            .filter(|r| physical_ms(r.stamp) <= limit)
            // Nobody writes itself back in.
            .filter(|r| !(r.writer == r.subject && r.status == Status::Present))
            // What this device wrote before it left a group comes back
            // only from the device it pairs with.
            .filter(|r| trusted.is_some() || !(r.writer == self.me && r.stamp <= self.left_at))
            .collect();
        // Records of one batch may introduce each other's writers: go over
        // them until nothing more is accepted. "Known" only grows.
        loop {
            let before = pending.len();
            pending.retain(|r| {
                if !known.contains(&r.writer) {
                    return true;
                }
                let newer = match self.records.get(&(r.subject, r.writer)) {
                    Some(held) if held == *r => return false,
                    Some(held) => r.rank() > held.rank(),
                    None => true,
                };
                if !r.verify() {
                    return false;
                }
                known.insert(r.subject);
                self.follow(r.stamp);
                if newer {
                    self.insert((*r).clone());
                    changed = true;
                }
                false
            });
            if pending.len() == before {
                break;
            }
        }
        if trusted.is_some() {
            // The device being paired with showed everything it has seen:
            // the rows written next must be newer than all of it, also
            // where this device does not know the writer.
            for r in pending.into_iter().filter(|r| r.verify()) {
                self.follow(r.stamp);
            }
        }
        for p in profiles {
            if p.subject == self.me
                || !known.contains(&p.subject)
                || physical_ms(p.stamp) > limit
                || self
                    .profiles
                    .get(&p.subject)
                    .is_some_and(|h| h.stamp >= p.stamp)
                || !p.verify()
            {
                continue;
            }
            self.follow(p.stamp);
            self.profiles.insert(p.subject, p.clone());
            changed = true;
        }
        changed
    }

    /// Last step of a merge: when the newest record about this device says
    /// "removed", it leaves the group. `was_grouped`: it was in one before
    /// the merge (a device already on its own stays as it was).
    fn settle(&mut self, key: &SecretKey, was_grouped: bool, changed: bool, now_ms: u64) -> Merge {
        if self.own_removal().is_some() {
            if was_grouped || self.grouped() {
                self.reset(key, now_ms);
            }
            return Merge {
                changed: was_grouped,
                removed_self: was_grouped,
            };
        }
        Merge {
            changed,
            removed_self: false,
        }
    }

    /// Takes in a roster, or rows of one, received from anywhere (a
    /// session, the mailbox). `key`: this device's, to sign that it is out
    /// should the merge show that it was removed.
    pub fn merge(&mut self, key: &SecretKey, hello: &Hello, now_ms: u64) -> Merge {
        let was_grouped = self.grouped();
        let records: Vec<&Record> = hello.records.iter().collect();
        let changed = self.take_in(None, &records, &hello.profiles, now_ms);
        self.settle(key, was_grouped, changed, now_ms)
    }

    /// Writes this device's profile.
    pub fn set_profile(
        &mut self,
        key: &SecretKey,
        name: &str,
        platform: Platform,
        relay_url: Option<&str>,
        now_ms: u64,
    ) -> Profile {
        let stamp = self.hlc.tick(now_ms);
        let profile = Profile::sign(key, name, platform, relay_url, stamp);
        self.profiles.insert(self.me, profile.clone());
        profile
    }

    /// Removes a member: writes "`subject` is removed". `None` (and nothing
    /// changes) when `subject` is not a member, or is this device.
    pub fn remove(&mut self, key: &SecretKey, subject: &DeviceId, now_ms: u64) -> Option<Record> {
        if *subject == self.me || self.verdict(subject) != Verdict::Member {
            return None;
        }
        let stamp = self.hlc.tick(now_ms);
        let record = Record::sign(key, *subject, Status::Removed, stamp);
        self.insert(record.clone());
        Some(record)
    }

    /// Leaves the group: writes "this device is removed" and resets. The
    /// caller sends the record to the devices that were members before.
    pub fn leave(&mut self, key: &SecretKey, now_ms: u64) -> Record {
        let stamp = self.hlc.tick(now_ms);
        let record = Record::sign(key, self.me, Status::Removed, stamp);
        self.insert(record.clone());
        self.reset(key, now_ms);
        record
    }

    /// Makes this device a device on its own: forgets every other device.
    /// Kept: its own profile and one record signed by itself that says
    /// "this device is removed" (the one written by [`Roster::leave`]; a
    /// device that was removed by another one writes it now). Its stamp is
    /// the moment this device left (see `left_at`). The next pairing writes
    /// newer records.
    pub fn reset(&mut self, key: &SecretKey, now_ms: u64) {
        let me = self.me;
        let farewell = match self.own_removal() {
            Some(r) if r.writer == me => r.clone(),
            _ => {
                let stamp = self.hlc.tick(now_ms);
                Record::sign(key, me, Status::Removed, stamp)
            }
        };
        self.records.clear();
        self.profiles.retain(|d, _| *d == me);
        self.left_at = self.left_at.max(farewell.stamp);
        self.insert(farewell);
    }

    /// Pairing, step 1 (the device that showed the code): takes the
    /// joiner's roster into a copy of this one and writes `E1` = "the
    /// joiner is present". Returns the copy's roster and `E1`. Of this
    /// roster itself only the clock moves (to the stamp of `E1`, so that
    /// whatever this device writes next is later); its rows change with
    /// [`Roster::pair_host_commit`].
    pub fn pair_host_accept(
        &mut self,
        key: &SecretKey,
        joiner: &DeviceId,
        req: &Hello,
        now_ms: u64,
    ) -> (Hello, Record) {
        let mut copy = self.clone();
        let records: Vec<&Record> = req.records.iter().collect();
        copy.take_in(Some(joiner), &records, &req.profiles, now_ms);
        let stamp = copy.hlc.tick(now_ms);
        let e1 = Record::sign(key, *joiner, Status::Present, stamp);
        copy.insert(e1.clone());
        self.hlc = copy.hlc;
        (copy.hello(), e1)
    }

    /// Pairing, step 2 (the device that used the code): takes in the
    /// host's roster and `E1`, writes `E2` = "the host is present". Pairing
    /// is complete for this device.
    pub fn pair_joiner_commit(
        &mut self,
        key: &SecretKey,
        host: &DeviceId,
        accept: &Hello,
        e1: &Record,
        now_ms: u64,
    ) -> Record {
        let was_grouped = self.grouped();
        let mut records: Vec<&Record> = accept.records.iter().collect();
        records.push(e1);
        self.take_in(Some(host), &records, &accept.profiles, now_ms);
        let stamp = self.hlc.tick(now_ms);
        let e2 = Record::sign(key, *host, Status::Present, stamp);
        self.insert(e2.clone());
        self.settle(key, was_grouped, true, now_ms);
        e2
    }

    /// Pairing, step 3 (the device that showed the code, once the joiner
    /// confirmed): takes in the joiner's roster with `E1` and `E2`.
    pub fn pair_host_commit(
        &mut self,
        key: &SecretKey,
        req: &Hello,
        e1: &Record,
        e2: &Record,
        now_ms: u64,
    ) -> Merge {
        let was_grouped = self.grouped();
        let mut records: Vec<&Record> = req.records.iter().collect();
        records.push(e1);
        records.push(e2);
        let changed = self.take_in(Some(&e1.subject), &records, &req.profiles, now_ms);
        self.settle(key, was_grouped, changed, now_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::compose;

    const T0: u64 = 1_800_000_000_000;

    struct Dev {
        key: SecretKey,
        id: DeviceId,
        roster: Roster,
    }

    fn dev(name: &str) -> Dev {
        let key = SecretKey::generate();
        let id = DeviceId::from(key.public());
        let mut roster = Roster::new(id, 0);
        roster.set_profile(&key, name, Platform::Cli, None, T0);
        Dev { key, id, roster }
    }

    /// `joiner` uses a code shown by `host`.
    fn pair(joiner: &mut Dev, host: &mut Dev, now: u64) {
        let req = joiner.roster.hello();
        let (accept, e1) = host
            .roster
            .pair_host_accept(&host.key, &joiner.id, &req, now);
        let e2 = joiner
            .roster
            .pair_joiner_commit(&joiner.key, &host.id, &accept, &e1, now);
        host.roster.pair_host_commit(&host.key, &req, &e1, &e2, now);
    }

    /// A session: both take in the other's roster.
    fn meet(a: &mut Dev, b: &mut Dev, now: u64) -> (Merge, Merge) {
        let (ha, hb) = (a.roster.hello(), b.roster.hello());
        let mb = b.roster.merge(&b.key, &ha, now);
        let ma = a.roster.merge(&a.key, &hb, now);
        // What changed travels back, as on a live session.
        let (ha, hb) = (a.roster.hello(), b.roster.hello());
        b.roster.merge(&b.key, &ha, now);
        a.roster.merge(&a.key, &hb, now);
        (ma, mb)
    }

    #[test]
    fn records_and_profiles_survive_the_wire() {
        let a = dev("a");
        let rec = Record::sign(&a.key, a.id, Status::Removed, compose(T0, 3));
        assert!(rec.verify());
        assert_eq!(Record::from_proto(&rec.to_proto()), Some(rec.clone()));
        let mut forged = rec.clone();
        forged.status = Status::Present;
        assert!(!forged.verify());
        let p = Profile::sign(&a.key, "名字", Platform::Ios, Some("https://r.example/"), 7);
        assert!(p.verify());
        assert_eq!(p.platform(), Platform::Ios);
        assert_eq!(Profile::from_proto(&p.to_proto()), Some(p.clone()));
        let mut forged = p;
        forged.name = "other".into();
        assert!(!forged.verify());
    }

    #[test]
    fn pairing_makes_both_members_and_carries_profiles() {
        let (mut a, mut b) = (dev("a"), dev("b"));
        pair(&mut a, &mut b, T0 + 1);
        assert_eq!(a.roster.members(), vec![b.id]);
        assert_eq!(b.roster.members(), vec![a.id]);
        assert_eq!(a.roster.profile(&b.id).map(|p| p.name.as_str()), Some("b"));
        assert_eq!(b.roster.profile(&a.id).map(|p| p.name.as_str()), Some("a"));
        assert_eq!(a.roster.verdict(&b.id), Verdict::Member);
        // A third device joins through one of them; the other learns it on
        // its next session.
        let mut c = dev("c");
        pair(&mut c, &mut a, T0 + 2);
        meet(&mut a, &mut b, T0 + 3);
        meet(&mut b, &mut c, T0 + 4);
        for d in [&a, &b, &c] {
            assert_eq!(d.roster.members().len(), 2);
        }
        assert_eq!(b.roster.profile(&c.id).map(|p| p.name.as_str()), Some("c"));
    }

    #[test]
    fn the_newest_record_wins_in_any_order() {
        let (a, b, c) = (dev("a"), dev("b"), dev("c"));
        let recs = [
            Record::sign(&a.key, b.id, Status::Present, compose(T0, 1)),
            Record::sign(&b.key, c.id, Status::Present, compose(T0, 2)),
            Record::sign(&c.key, b.id, Status::Removed, compose(T0, 3)),
            Record::sign(&a.key, b.id, Status::Present, compose(T0, 4)),
            Record::sign(&b.key, c.id, Status::Removed, compose(T0, 5)),
        ];
        let mut expect: Option<Roster> = None;
        // Every rotation, whole and one by one (repeated until settled).
        for shift in 0..recs.len() {
            let mut order = recs.to_vec();
            order.rotate_left(shift);
            let mut whole = Roster::new(a.id, 0);
            whole.merge(
                &a.key,
                &Hello {
                    records: order.clone(),
                    profiles: vec![],
                },
                T0,
            );
            let mut single = Roster::new(a.id, 0);
            for _ in 0..recs.len() {
                for r in &order {
                    single.merge(
                        &a.key,
                        &Hello {
                            records: vec![r.clone()],
                            profiles: vec![],
                        },
                        T0,
                    );
                }
            }
            assert_eq!(whole.hello(), single.hello());
            assert_eq!(whole.members(), vec![b.id]);
            assert_eq!(whole.verdict(&c.id), Verdict::Removed);
            if let Some(e) = &expect {
                assert_eq!(e.hello(), whole.hello());
            }
            expect = Some(whole);
        }
    }

    #[test]
    fn strangers_and_bad_records_are_dropped() {
        let (mut a, mut b) = (dev("a"), dev("b"));
        pair(&mut a, &mut b, T0);
        let (x, y) = (dev("x"), dev("y"));
        let before = a.roster.hello();
        // A stranger's records, also when they vouch for each other.
        let strangers = Hello {
            records: vec![
                Record::sign(&x.key, y.id, Status::Present, compose(T0 + 5, 0)),
                Record::sign(&y.key, x.id, Status::Present, compose(T0 + 5, 0)),
                Record::sign(&x.key, b.id, Status::Removed, compose(T0 + 5, 0)),
                Record::sign(&x.key, a.id, Status::Removed, compose(T0 + 5, 0)),
            ],
            profiles: vec![x.roster.profile(&x.id).cloned().unwrap()],
        };
        assert_eq!(a.roster.merge(&a.key, &strangers, T0 + 9), Merge::default());
        // Nobody writes itself in, and a forged signature counts for nothing.
        let mut forged = Record::sign(&b.key, x.id, Status::Present, compose(T0 + 5, 0));
        forged.subject = y.id;
        let bad = Hello {
            records: vec![
                Record::sign(&b.key, b.id, Status::Present, compose(T0 + 5, 0)),
                forged,
            ],
            profiles: vec![],
        };
        assert_eq!(a.roster.merge(&a.key, &bad, T0 + 9), Merge::default());
        assert_eq!(a.roster.hello(), before);
        // Introduced through a known writer, whatever the order in the batch.
        let chain = Hello {
            records: vec![
                Record::sign(&y.key, a.id, Status::Present, compose(T0 + 6, 0)),
                Record::sign(&x.key, y.id, Status::Present, compose(T0 + 6, 0)),
                Record::sign(&b.key, x.id, Status::Present, compose(T0 + 6, 0)),
            ],
            profiles: vec![x.roster.profile(&x.id).cloned().unwrap()],
        };
        let m = a.roster.merge(&a.key, &chain, T0 + 9);
        assert!(m.changed && !m.removed_self);
        assert_eq!(a.roster.members().len(), 3);
        assert_eq!(a.roster.record(&a.id).map(|r| r.writer), Some(y.id));
        // Both records about this device are kept, one per writer.
        assert_eq!(a.roster.about(&a.id).count(), 2);
        assert!(a.roster.profile(&x.id).is_some());
    }

    #[test]
    fn records_from_the_far_future_are_dropped_and_the_clock_follows_the_rest() {
        let (mut a, mut b) = (dev("a"), dev("b"));
        pair(&mut a, &mut b, T0);
        let far = Record::sign(
            &b.key,
            a.id,
            Status::Removed,
            compose(T0 + MAX_FUTURE_MS + 1, 0),
        );
        let near = Record::sign(
            &b.key,
            b.id,
            Status::Removed,
            compose(T0 + MAX_FUTURE_MS, 0),
        );
        let m = a.roster.merge(
            &a.key,
            &Hello {
                records: vec![far, near.clone()],
                profiles: vec![],
            },
            T0,
        );
        assert!(m.changed && !m.removed_self);
        assert_eq!(a.roster.verdict(&b.id), Verdict::Removed);
        // What this device writes next is newer than what it accepted,
        // although its own wall clock is a day behind.
        assert!(a.roster.hlc_last() >= near.stamp);
        pair(&mut b, &mut a, T0 + 1);
        assert_eq!(a.roster.members(), vec![b.id]);
        assert!(a.roster.record(&b.id).unwrap().stamp > near.stamp);
    }

    #[test]
    fn removal_takes_effect_and_the_removed_device_resets() {
        let (mut a, mut b, mut c) = (dev("a"), dev("b"), dev("c"));
        pair(&mut b, &mut a, T0);
        pair(&mut c, &mut a, T0 + 1);
        meet(&mut a, &mut b, T0 + 2);
        // Not a member: nothing happens.
        let x = dev("x");
        assert!(a.roster.remove(&a.key, &x.id, T0 + 3).is_none());
        let a_id = a.id;
        assert!(a.roster.remove(&a.key, &a_id, T0 + 3).is_none());
        assert!(a.roster.remove(&a.key, &c.id, T0 + 3).is_some());
        assert_eq!(a.roster.members(), vec![b.id]);
        assert_eq!(a.roster.verdict(&c.id), Verdict::Removed);
        assert!(a.roster.remove(&a.key, &c.id, T0 + 4).is_none());
        // B hears of it from A; C hears of it from B and is on its own.
        meet(&mut a, &mut b, T0 + 5);
        assert_eq!(b.roster.members(), vec![a.id]);
        let hello = b.roster.hello();
        let m = c.roster.merge(&c.key, &hello, T0 + 6);
        assert!(m.changed && m.removed_self);
        assert!(c.roster.members().is_empty() && c.roster.known().is_empty());
        assert!(c.roster.profile(&c.id).is_some() && c.roster.profile(&a.id).is_none());
        // Hearing it again changes nothing.
        assert_eq!(c.roster.merge(&c.key, &hello, T0 + 7), Merge::default());
        assert!(c.roster.own_removal().is_some());
        // It keeps one record: its own word that it is out, newer than the
        // removal it learned of.
        let kept = c.roster.hello().records;
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].subject, kept[0].writer), (c.id, c.id));
        assert_eq!(c.roster.left_at(), kept[0].stamp);
        assert!(kept[0].stamp > a.roster.record(&c.id).unwrap().stamp);
        // A member that had not heard (and does not know who removed C,
        // or anything else) learns it from that record alone.
        let mut late = Roster::new(b.id, 0);
        let intro = Hello {
            records: vec![Record::sign(&b.key, c.id, Status::Present, compose(T0, 1))],
            profiles: vec![],
        };
        late.merge(&b.key, &intro, T0 + 8);
        let shown = c.roster.farewell_for(&b.roster.hello()).unwrap();
        assert_eq!(shown.records, kept);
        assert!(late.merge(&b.key, &shown, T0 + 8).changed);
        assert_eq!(late.verdict(&c.id), Verdict::Removed);
    }

    #[test]
    fn leaving_holds_against_a_member_that_has_not_heard() {
        let (mut a, mut b) = (dev("a"), dev("b"));
        pair(&mut b, &mut a, T0);
        let stale = a.roster.hello();
        let left = b.roster.leave(&b.key, T0 + 1);
        assert!(b.roster.members().is_empty());
        // A did not get the record. It dials B: B stays out and shows A
        // why; A takes B off its list.
        assert_eq!(b.roster.merge(&b.key, &stale, T0 + 2), Merge::default());
        assert_eq!(b.roster.verdict(&a.id), Verdict::Unknown);
        assert_eq!(b.roster.hello().records, vec![left.clone()]);
        let shown = b.roster.farewell_for(&stale).unwrap();
        assert_eq!(shown.records, vec![left]);
        assert!(shown.profiles.is_empty());
        // A stranger is told nothing.
        assert!(b.roster.farewell_for(&dev("x").roster.hello()).is_none());
        assert!(a.roster.farewell_for(&stale).is_none());
        assert!(a.roster.merge(&a.key, &shown, T0 + 3).changed);
        assert!(a.roster.members().is_empty());
        assert_eq!(a.roster.verdict(&b.id), Verdict::Removed);
        // Pairing again brings B back.
        pair(&mut b, &mut a, T0 + 4);
        assert_eq!(a.roster.members(), vec![b.id]);
        assert_eq!(b.roster.members(), vec![a.id]);
        assert!(b.roster.own_removal().is_none());
    }

    #[test]
    fn pairing_wins_over_a_mutual_removal() {
        // 2026-11-23/24: Mac and iPhone removed each other while apart.
        let (mut mac, mut iphone, mut pixel) = (dev("mac"), dev("iphone"), dev("pixel"));
        pair(&mut iphone, &mut mac, T0);
        assert!(mac.roster.remove(&mac.key, &iphone.id, T0 + 10).is_some());
        assert!(iphone
            .roster
            .remove(&iphone.key, &mac.id, T0 + 19)
            .is_some());
        pair(&mut pixel, &mut mac, T0 + 100);
        // The iPhone scans the Mac's code: one pairing, both are members.
        pair(&mut iphone, &mut mac, T0 + 200);
        assert_eq!(mac.roster.members().len(), 2);
        assert_eq!(iphone.roster.verdict(&mac.id), Verdict::Member);
        let (m_mac, m_pixel) = meet(&mut mac, &mut pixel, T0 + 300);
        assert!(!m_mac.removed_self && !m_pixel.removed_self);
        meet(&mut pixel, &mut iphone, T0 + 400);
        for d in [&mac, &iphone, &pixel] {
            assert_eq!(d.roster.members().len(), 2, "{:?}", d.id);
        }
        // The other direction works as well (the removed one shows the code).
        assert!(mac.roster.remove(&mac.key, &iphone.id, T0 + 500).is_some());
        assert!(iphone
            .roster
            .remove(&iphone.key, &mac.id, T0 + 501)
            .is_some());
        pair(&mut mac, &mut iphone, T0 + 600);
        assert!(mac.roster.is_member(&iphone.id) && iphone.roster.is_member(&mac.id));
        assert!(mac.roster.own_removal().is_none() && iphone.roster.own_removal().is_none());
    }

    #[test]
    fn a_removed_device_that_did_not_know_pairs_again_at_once() {
        let (mut a, mut b) = (dev("a"), dev("b"));
        pair(&mut b, &mut a, T0);
        assert!(a.roster.remove(&a.key, &b.id, T0 + 1).is_some());
        // B still lists A. It uses a new code of A's.
        pair(&mut b, &mut a, T0 + 2);
        assert_eq!(a.roster.members(), vec![b.id]);
        assert_eq!(b.roster.members(), vec![a.id]);
        // And two groups become one.
        let (mut c, mut d) = (dev("c"), dev("d"));
        pair(&mut d, &mut c, T0 + 3);
        pair(&mut c, &mut a, T0 + 4);
        meet(&mut a, &mut b, T0 + 5);
        meet(&mut c, &mut d, T0 + 6);
        meet(&mut a, &mut d, T0 + 7);
        meet(&mut b, &mut c, T0 + 8);
        for x in [&a, &b, &c, &d] {
            assert_eq!(x.roster.members().len(), 3);
        }
    }

    #[test]
    fn a_host_keeps_nothing_until_the_joiner_confirms() {
        let (mut a, b) = (dev("a"), dev("b"));
        let before = a.roster.hello();
        let (accept, e1) = a
            .roster
            .pair_host_accept(&a.key, &b.id, &b.roster.hello(), T0 + 1);
        assert_eq!(a.roster.hello(), before);
        assert!(accept.records.contains(&e1));
        // The stamp of `E1` is taken: what the host writes next is later.
        assert_eq!(a.roster.hlc_last(), e1.stamp);
        // The joiner finished, the host never got the confirmation: on the
        // next session the host recognises its own `E1` and both agree.
        let mut b = b;
        b.roster
            .pair_joiner_commit(&b.key, &a.id, &accept, &e1, T0 + 1);
        assert_eq!(a.roster.verdict(&b.id), Verdict::Unknown);
        let m = a.roster.merge(&a.key, &b.roster.hello(), T0 + 2);
        assert!(m.changed);
        assert_eq!(a.roster.members(), vec![b.id]);
        assert_eq!(b.roster.members(), vec![a.id]);
    }

    #[test]
    fn restore_gives_back_the_same_roster() {
        let (mut a, mut b) = (dev("a"), dev("b"));
        pair(&mut b, &mut a, T0);
        let hello = a.roster.hello();
        let back = Roster::restore(
            a.id,
            a.roster.hlc_last(),
            a.roster.left_at(),
            hello.records,
            hello.profiles,
        );
        assert_eq!(back, a.roster);
    }

    /// 2026-11-24, found by the simulator: B uses A's code, C uses A's
    /// code, D uses B's code. D must come to know A and C: the records
    /// that introduced them are kept next to the newer ones.
    #[test]
    fn a_device_that_joins_later_knows_everybody() {
        let (mut a, mut b, mut c, mut d) = (dev("a"), dev("b"), dev("c"), dev("d"));
        pair(&mut b, &mut a, T0);
        pair(&mut c, &mut a, T0 + 1);
        pair(&mut d, &mut b, T0 + 2);
        meet(&mut d, &mut a, T0 + 3);
        meet(&mut d, &mut c, T0 + 4);
        meet(&mut a, &mut b, T0 + 5);
        meet(&mut a, &mut c, T0 + 6);
        for x in [&a, &b, &c, &d] {
            assert_eq!(x.roster.members().len(), 3, "{:?}", x.id);
        }
        assert_eq!(a.roster.hello(), d.roster.hello());
    }

    #[test]
    fn with_the_same_stamp_and_writer_removed_wins() {
        let (a, b) = (dev("a"), dev("b"));
        let stamp = compose(T0, 7);
        let present = Record::sign(&a.key, b.id, Status::Present, stamp);
        let removed = Record::sign(&a.key, b.id, Status::Removed, stamp);
        for order in [[&present, &removed], [&removed, &present]] {
            let mut r = Roster::new(a.id, 0);
            for rec in order {
                r.merge(
                    &a.key,
                    &Hello {
                        records: vec![rec.clone()],
                        profiles: vec![],
                    },
                    T0,
                );
            }
            assert_eq!(r.verdict(&b.id), Verdict::Removed);
        }
    }

    /// 2026-11-24, found by the simulator: the iPhone uses the Mac's code,
    /// the Pixel uses the iPhone's code, the Mac removes the iPhone, the
    /// iPhone pairs again through the Pixel. All the Pixel has to introduce
    /// the Mac is the iPhone's own old "the Mac is present": the iPhone
    /// takes it back from the device it pairs with, and only from there.
    #[test]
    fn a_device_that_comes_back_through_another_member_knows_the_group() {
        let (mut mac, mut iphone, mut pixel) = (dev("mac"), dev("iphone"), dev("pixel"));
        pair(&mut iphone, &mut mac, T0);
        pair(&mut pixel, &mut iphone, T0 + 1);
        let stale = pixel.roster.hello();
        assert!(mac.roster.remove(&mac.key, &iphone.id, T0 + 2).is_some());
        let told = mac.roster.hello();
        assert!(iphone.roster.merge(&iphone.key, &told, T0 + 3).removed_self);
        // An old member that has not heard does not bring it back.
        assert_eq!(
            iphone.roster.merge(&iphone.key, &stale, T0 + 4),
            Merge::default()
        );
        assert!(iphone.roster.members().is_empty());
        // Pairing does, with everybody the Pixel knows.
        pair(&mut iphone, &mut pixel, T0 + 5);
        assert_eq!(iphone.roster.verdict(&mac.id), Verdict::Member);
        assert_eq!(iphone.roster.members().len(), 2);
        meet(&mut pixel, &mut mac, T0 + 6);
        meet(&mut iphone, &mut mac, T0 + 7);
        for d in [&mac, &iphone, &pixel] {
            assert_eq!(d.roster.members().len(), 2, "{:?}", d.id);
        }
        assert_eq!(mac.roster.hello().records, iphone.roster.hello().records);
    }
}
