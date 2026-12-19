//! TEMPORARY stand-in for `ferrybeam_core::roster::Roster` following the
//! design on main (docs/roster-design.md as of 8e7ba08), used until the
//! `roster-core` branch implements it. Records, profiles and the other types
//! are the real ones; only the `Roster` logic is re-done here, based on
//! roster-core 4475d0e plus:
//! - on leaving a group the device signs its own "I am removed" (also when
//!   someone else removed it) and keeps only that; its stamp is `left_at`;
//! - records it wrote up to `left_at` are taken in again only from the
//!   partner's roster during pairing, never through `merge`;
//! - the farewell is that self-signed record.
//!
//! Signing at reset needs the key, which §14's `merge` does not take; here
//! the roster holds it (`set_key`). Delete this file when `roster-core` has
//! the new rules.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use ferrybeam_core::hlc::{physical_ms, Hlc};
pub use ferrybeam_core::roster::{Hello, Merge, Profile, Record, Status, Verdict, MAX_FUTURE_MS};
use ferrybeam_core::types::{DeviceId, Platform};
use iroh::SecretKey;

fn rank(r: &Record) -> (u64, DeviceId, Status) {
    (r.stamp, r.writer, r.status)
}

#[derive(Clone)]
pub struct Roster {
    me: DeviceId,
    key: Option<SecretKey>,
    records: BTreeMap<(DeviceId, DeviceId), Record>,
    profiles: BTreeMap<DeviceId, Profile>,
    hlc: Hlc,
    left_at: u64,
}

impl Roster {
    pub fn new(me: DeviceId, hlc_last: u64) -> Self {
        Self {
            me,
            key: None,
            records: BTreeMap::new(),
            profiles: BTreeMap::new(),
            hlc: Hlc::new(hlc_last),
            left_at: 0,
        }
    }

    pub fn set_key(&mut self, key: SecretKey) {
        self.key = Some(key);
    }

    pub fn left_at(&self) -> u64 {
        self.left_at
    }

    pub fn members(&self) -> Vec<DeviceId> {
        self.known()
            .into_iter()
            .filter(|d| self.verdict(d) == Verdict::Member)
            .collect()
    }

    pub fn known(&self) -> Vec<DeviceId> {
        let mut out: Vec<DeviceId> = self
            .records
            .keys()
            .map(|(s, _)| *s)
            .filter(|d| *d != self.me)
            .collect();
        out.dedup();
        out
    }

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

    pub fn record(&self, device: &DeviceId) -> Option<&Record> {
        self.records
            .iter()
            .filter(|((s, _), _)| s == device)
            .map(|(_, r)| r)
            .max_by_key(|r| rank(r))
    }

    pub fn own_removal(&self) -> Option<&Record> {
        self.record(&self.me)
            .filter(|r| r.status == Status::Removed)
    }

    pub fn farewell_for(&self, peer_hello: &Hello) -> Option<Hello> {
        let removal = self.own_removal()?;
        peer_hello
            .records
            .iter()
            .any(|r| r.subject == self.me)
            .then(|| Hello {
                records: vec![removal.clone()],
                profiles: Vec::new(),
            })
    }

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
        self.records.keys().any(|(s, _)| *s != self.me)
    }

    fn insert(&mut self, r: Record) {
        self.records.insert((r.subject, r.writer), r);
    }

    /// `trusted`: the pairing partner (pairing merges also take back this
    /// device's own records from before it left).
    fn take_in(
        &mut self,
        trusted: Option<&DeviceId>,
        records: &[&Record],
        profiles: &[Profile],
        now_ms: u64,
    ) -> bool {
        let limit = now_ms.saturating_add(MAX_FUTURE_MS);
        let pairing = trusted.is_some();
        let mut changed = false;
        let mut known: BTreeSet<DeviceId> = self.records.keys().map(|(s, _)| *s).collect();
        known.insert(self.me);
        known.extend(trusted.copied());
        let left_at = self.left_at;
        let me = self.me;
        let mut pending: Vec<&Record> = records
            .iter()
            .copied()
            .filter(|r| physical_ms(r.stamp) <= limit)
            .filter(|r| !(r.writer == r.subject && r.status == Status::Present))
            .filter(|r| pairing || !(r.writer == me && r.stamp <= left_at))
            .collect();
        loop {
            let before = pending.len();
            pending.retain(|r| {
                if !known.contains(&r.writer) {
                    return true;
                }
                let newer = match self.records.get(&(r.subject, r.writer)) {
                    Some(held) if held == *r => return false,
                    Some(held) => rank(r) > rank(held),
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
        if pairing {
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

    fn settle(&mut self, was_grouped: bool, changed: bool, now_ms: u64) -> Merge {
        if self.own_removal().is_some() {
            if !was_grouped && self.own_removal().is_some_and(|r| r.writer == self.me) {
                // Already on its own: nothing new.
                self.reset_at(now_ms);
                return Merge::default();
            }
            self.reset_at(now_ms);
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

    pub fn merge(&mut self, hello: &Hello, now_ms: u64) -> Merge {
        let was_grouped = self.grouped();
        let records: Vec<&Record> = hello.records.iter().collect();
        let changed = self.take_in(None, &records, &hello.profiles, now_ms);
        self.settle(was_grouped, changed, now_ms)
    }

    pub fn set_profile(
        &mut self,
        key: &SecretKey,
        name: &str,
        platform: Platform,
        relay_url: Option<&str>,
        now_ms: u64,
    ) -> Profile {
        let stamp = self.hlc.tick(now_ms);
        let p = Profile::sign(key, name, platform, relay_url, stamp);
        self.profiles.insert(self.me, p.clone());
        p
    }

    pub fn remove(&mut self, key: &SecretKey, subject: &DeviceId, now_ms: u64) -> Option<Record> {
        if *subject == self.me || self.verdict(subject) != Verdict::Member {
            return None;
        }
        let r = Record::sign(key, *subject, Status::Removed, self.hlc.tick(now_ms));
        self.insert(r.clone());
        Some(r)
    }

    pub fn leave(&mut self, key: &SecretKey, now_ms: u64) -> Record {
        let r = Record::sign(key, self.me, Status::Removed, self.hlc.tick(now_ms));
        self.insert(r.clone());
        self.reset_at(now_ms);
        r
    }

    pub fn reset(&mut self) {
        self.reset_at(0);
    }

    /// Keeps the own profile and a self-signed "I am removed" (the newest
    /// record about this device, re-signed by it when someone else wrote
    /// it); its stamp becomes `left_at`.
    fn reset_at(&mut self, now_ms: u64) {
        let me = self.me;
        let removal = self.own_removal().cloned();
        self.records.clear();
        self.profiles.retain(|d, _| *d == me);
        let Some(removal) = removal else { return };
        let own = match (&self.key, removal.writer == me) {
            (_, true) | (None, _) => removal,
            (Some(key), false) => {
                let key = key.clone();
                Record::sign(&key, me, Status::Removed, self.hlc.tick(now_ms))
            }
        };
        self.left_at = self.left_at.max(own.stamp);
        self.insert(own);
    }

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
        let e2 = Record::sign(key, *host, Status::Present, self.hlc.tick(now_ms));
        self.insert(e2.clone());
        self.settle(was_grouped, true, now_ms);
        e2
    }

    pub fn pair_host_commit(
        &mut self,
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
        self.settle(was_grouped, changed, now_ms)
    }
}
