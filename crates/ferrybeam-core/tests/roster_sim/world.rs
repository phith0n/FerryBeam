//! The simulated world: devices (each a real `Roster` plus its own key and
//! wall clock), an in-memory transport (internet on/off per device, bluetooth
//! links between some pairs, a delayed server mailbox) and the user-level
//! actions of docs/roster-design.md §4–§5, with the §8 invariants checked as
//! the actions run.
//!
//! What the transport does is deliberately dumb: it only carries `Hello`s.
//! Every membership decision is made by the roster module under test.
//!
//! Clock skew and the invariants (see `World::strict`):
//! - G3 (strangers) holds for any skew.
//! - G1 (pairing succeeds), G2 (convergence), G4 and G5 rely on "exchange
//!   rosters, let the clock catch up, then write" (§4.1, §9.4). That works
//!   only while every record a device has seen is within the 24 h acceptance
//!   window of every other device, i.e. while the spread between the fastest
//!   and the slowest clock that ever wrote records stays under 24 h. Beyond
//!   that a joiner can drop the host's fresh `E1` as "too far in the future";
//!   the half-done pairing can leave the host listing a device that is on
//!   its own for good, even though the settle phase moves time 3 days ahead
//!   (skews are capped at ±30 h). Violations then are counted as
//!   "skew-exempt" notes instead of failing.
//! - G5 is checked twice: by stamps (the record that resets a device is never
//!   older than the record its last pairing wrote about it) and by wall time
//!   (a removal written, in real time, before the pairing by more than the
//!   clock spread can never win over the pairing).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use ferrybeam_core::types::{DeviceId, Platform};
use iroh::SecretKey;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

use crate::roster::{Hello, Merge, Profile, Record, Roster, Status, Verdict};

pub const SEC: u64 = 1_000;
pub const MIN: u64 = 60 * SEC;
pub const HOUR: u64 = 60 * MIN;
pub const DAY: u64 = 24 * HOUR;
/// 2026-11-24 00:00 UTC; any plausible wall clock works.
pub const T0: u64 = 1_795_478_400_000;
/// Clock spread below which the skew-dependent invariants are asserted.
/// The design's acceptance window is 24 h; one hour of margin.
pub const STRICT_SPREAD: u64 = 23 * HOUR;

// ---- the only places that look inside records (adapt here if §14 changes) ----

pub fn subject(r: &Record) -> DeviceId {
    r.subject
}
pub fn writer(r: &Record) -> DeviceId {
    r.writer
}
pub fn stamp(r: &Record) -> u64 {
    r.stamp
}
pub fn is_removed(r: &Record) -> bool {
    matches!(r.status, Status::Removed)
}
pub fn profile_key(p: &Profile) -> (DeviceId, u64) {
    (p.subject, p.stamp)
}
pub fn is_member(v: Verdict) -> bool {
    matches!(v, Verdict::Member)
}
pub fn is_unknown(v: Verdict) -> bool {
    matches!(v, Verdict::Unknown)
}
pub fn verdict_name(v: Verdict) -> &'static str {
    match v {
        Verdict::Member => "member",
        Verdict::Removed => "removed",
        Verdict::Unknown => "unknown",
    }
}
/// What a device that left or was removed answers a dialer it does not
/// know (§3 出组, §5): just the record that removed it, when the dialer is a
/// former member that has not heard.
pub fn farewell(r: &Roster, peer_hello: &Hello) -> Option<Hello> {
    r.farewell_for(peer_hello)
}

/// An empty roster for the device with this key.
pub fn fresh_roster(key: &SecretKey) -> Roster {
    let mut r = Roster::new(DeviceId::from(key.public()), 0);
    // Stand-in only: it signs "I am removed" itself when it leaves a group.
    r.set_key(key.clone());
    r
}

pub fn empty_hello() -> Hello {
    Hello {
        records: Vec::new(),
        profiles: Vec::new(),
    }
}

/// Where a pairing is cut off (§4.1): after step 3 the host has answered but
/// the joiner never gets it; after step 4 the joiner has committed but
/// `PairDone` never reaches the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    No,
    After3,
    After4,
}

pub struct Dev {
    /// Slot name ("Mac"); the slot keeps it across wipes.
    pub label: String,
    pub key: SecretKey,
    pub id: DeviceId,
    pub roster: Roster,
    /// Wall clock = true time + skew.
    pub skew: i64,
    pub online: bool,
    pub stranger: bool,
    /// Stranger only: forged-looking records it adds to every hello.
    pub fake: Vec<Record>,
    /// (stamp of the record the last completed pairing wrote about this
    /// device, true time of that pairing), for G5.
    pub last_pair: Option<(u64, u64)>,
    /// Reset (left or learned its removal) since its last completed pairing.
    pub reset_since_pair: bool,
    /// Host side of pairings cut after step 4: (stamp of `E2`, the joiner's
    /// "host is present"; true time of the pairing). The joiner's next connection completes
    /// them.
    pub pending_host: Vec<(u64, u64)>,
}

pub struct Mail {
    pub ready: u64,
    pub to: DeviceId,
    pub from: String,
    pub hello: Hello,
}

pub struct World {
    /// True time.
    pub t: u64,
    pub devs: Vec<Dev>,
    /// Bluetooth links between slots (smaller index first).
    pub ble: BTreeSet<(usize, usize)>,
    pub mail: Vec<Mail>,
    pub mail_delay_max: u64,
    pub names: HashMap<DeviceId, String>,
    /// Every identity ever created in the world (not the outside partner).
    pub all_ids: Vec<DeviceId>,
    /// Identities that took part in a pairing that got to step 4.
    pub legit: HashSet<DeviceId>,
    /// Identities that exist outside the world (the stranger's partner).
    pub outsiders: Vec<DeviceId>,
    /// (writer, subject, stamp) -> true time the record was written.
    pub written: HashMap<(DeviceId, DeviceId, u64), u64>,
    pub skew_min: i64,
    pub skew_max: i64,
    pub trace: Rc<RefCell<Vec<String>>>,
    /// Soft findings: (kind, description).
    pub notes: Vec<(String, String)>,
    pub rng: StdRng,
    /// For the merge-order property test: every record and profile seen.
    pub collect: Option<(Vec<Record>, Vec<Profile>)>,
    /// Never fail skew-dependent checks (the property test only uses the
    /// world to produce records).
    pub lenient: bool,
    pub print_trace: bool,
}

impl World {
    pub fn new(seed: u64, trace: Rc<RefCell<Vec<String>>>) -> Self {
        World {
            t: T0,
            devs: Vec::new(),
            ble: BTreeSet::new(),
            mail: Vec::new(),
            mail_delay_max: 0,
            names: HashMap::new(),
            all_ids: Vec::new(),
            legit: HashSet::new(),
            outsiders: Vec::new(),
            written: HashMap::new(),
            skew_min: 0,
            skew_max: 0,
            trace,
            notes: Vec::new(),
            rng: StdRng::seed_from_u64(seed ^ 0x6b65_7973),
            collect: None,
            lenient: false,
            print_trace: false,
        }
    }

    /// A world with the given devices, all online, clocks exact, no stranger.
    pub fn with(labels: &[&str]) -> Self {
        let mut w = World::new(1, Rc::new(RefCell::new(Vec::new())));
        w.print_trace = true;
        for l in labels {
            w.add_device(l, 0, false);
        }
        w
    }

    fn new_key(&mut self) -> SecretKey {
        let bytes: [u8; 32] = self.rng.random();
        SecretKey::from_bytes(&bytes)
    }

    pub fn add_device(&mut self, label: &str, skew: i64, stranger: bool) -> usize {
        let key = self.new_key();
        let id = DeviceId::from(key.public());
        self.names.insert(id, label.to_string());
        self.all_ids.push(id);
        if !stranger {
            self.note_skew(skew);
        }
        let roster = fresh_roster(&key);
        self.devs.push(Dev {
            label: label.to_string(),
            key,
            id,
            roster,
            skew,
            online: true,
            stranger,
            fake: Vec::new(),
            last_pair: None,
            reset_since_pair: false,
            pending_host: Vec::new(),
        });
        self.devs.len() - 1
    }

    /// Adds a stranger that has its own little group with a partner device
    /// living outside the world, so it has properly signed records to send.
    pub fn add_stranger(&mut self) -> usize {
        let s = self.add_device("Stranger", 0, true);
        let pk = self.new_key();
        let pid = DeviceId::from(pk.public());
        self.names.insert(pid, "Stranger-partner".into());
        self.outsiders.push(pid);
        let mut partner = fresh_roster(&pk);
        let now = self.now(s);
        let req = partner.hello();
        let d = &mut self.devs[s];
        let (acc, e1) = d.roster.pair_host_accept(&d.key, &pid, &req, now);
        let e2 = partner.pair_joiner_commit(&pk, &d.id, &acc, &e1, now);
        self.devs[s].roster.pair_host_commit(&req, &e1, &e2, now);
        s
    }

    fn note_skew(&mut self, skew: i64) {
        self.skew_min = self.skew_min.min(skew);
        self.skew_max = self.skew_max.max(skew);
    }

    pub fn set_skew(&mut self, i: usize, skew: i64) {
        self.log(format!(
            "clock: {} now off by {}",
            self.label(i),
            fmt_skew(skew)
        ));
        self.devs[i].skew = skew;
        self.note_skew(skew);
    }

    /// Spread between the fastest and slowest clock any device ever had.
    pub fn spread(&self) -> u64 {
        (self.skew_max - self.skew_min) as u64
    }

    pub fn strict(&self) -> bool {
        self.spread() < STRICT_SPREAD
    }

    // ---- small helpers ----

    pub fn log(&self, s: String) {
        self.trace.borrow_mut().push(s);
    }

    pub fn fail(&self, msg: String) -> ! {
        panic!("INVARIANT VIOLATED at t=+{}: {msg}", fmt_t(self.t));
    }

    /// Diagnosis for a disagreement between `a` and `b`: does one of them
    /// hold records the other wrote before it left a group (which that
    /// other one refuses to take back in a merge)?
    pub fn pre_exit_hint(&self, a: usize, b: usize) -> String {
        let mut out = Vec::new();
        for (x, y) in [(a, b), (b, a)] {
            let yid = self.devs[y].id;
            let left_at = self.devs[y].roster.left_at();
            if left_at == 0 {
                continue;
            }
            let held: Vec<String> = self.devs[x]
                .roster
                .hello()
                .records
                .iter()
                .filter(|r| writer(r) == yid && stamp(r) <= left_at)
                .map(|r| {
                    format!(
                        "{} {}",
                        self.name(&subject(r)),
                        if is_removed(r) { "removed" } else { "present" }
                    )
                })
                .collect();
            if !held.is_empty() {
                out.push(format!(
                    "{} holds {}'s pre-exit records [{}]",
                    self.label(x),
                    self.label(y),
                    held.join(", ")
                ));
            }
        }
        if out.is_empty() {
            String::new()
        } else {
            format!(" [{}]", out.join("; "))
        }
    }

    /// The two records were written (true time) closer together than the
    /// clock spread, so their stamps may order them either way.
    fn concurrent(&self, x: &Record, y: &Record) -> bool {
        let t = |r: &Record| {
            self.written
                .get(&(writer(r), subject(r), stamp(r)))
                .copied()
        };
        match (t(x), t(y)) {
            (Some(a), Some(b)) => a.abs_diff(b) <= self.spread() + SEC,
            _ => false,
        }
    }

    fn note_concurrent(&mut self, msg: String) {
        self.log(format!("  (concurrent within the clock spread: {msg})"));
        self.notes
            .push(("concurrent within the clock spread".into(), msg));
    }

    /// Asserts a skew-dependent invariant: fails only while clocks are within
    /// the design's window, otherwise records a note.
    fn skew_check(&mut self, ok: bool, kind: &str, msg: String) {
        if ok {
            return;
        }
        if self.strict() && !self.lenient {
            self.fail(format!("{kind}: {msg}"));
        }
        self.log(format!(
            "  (skew-exempt {kind}: {msg}; clock spread {})",
            fmt_skew(self.spread() as i64)
        ));
        self.notes.push((format!("skew-exempt {kind}"), msg));
    }

    pub fn now(&self, i: usize) -> u64 {
        (self.t as i64 + self.devs[i].skew).max(0) as u64
    }

    pub fn name(&self, id: &DeviceId) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| format!("?{}", id.short()))
    }

    pub fn label(&self, i: usize) -> String {
        self.name(&self.devs[i].id)
    }

    /// Slot index by slot label (for scenarios).
    pub fn i(&self, label: &str) -> usize {
        self.devs
            .iter()
            .position(|d| d.label == label)
            .unwrap_or_else(|| panic!("no device {label}"))
    }

    /// Slot currently holding this identity.
    pub fn slot_of(&self, id: &DeviceId) -> Option<usize> {
        self.devs.iter().position(|d| d.id == *id)
    }

    pub fn verdict(&self, i: usize, of: &DeviceId) -> Verdict {
        self.devs[i].roster.verdict(of)
    }

    pub fn members(&self, i: usize) -> Vec<DeviceId> {
        self.devs[i].roster.members()
    }

    pub fn member_names(&self, i: usize) -> String {
        let mut v: Vec<String> = self.members(i).iter().map(|m| self.name(m)).collect();
        v.sort();
        format!("[{}]", v.join(", "))
    }

    pub fn hello_of(&self, i: usize) -> Hello {
        let mut h = self.devs[i].roster.hello();
        h.records.extend(self.devs[i].fake.iter().cloned());
        h
    }

    fn net(&self, a: usize, b: usize) -> bool {
        self.devs[a].online && self.devs[b].online
    }

    pub fn ble_link(&self, a: usize, b: usize) -> bool {
        self.ble.contains(&(a.min(b), a.max(b)))
    }

    /// A pairing needs some link; over bluetooth the `INTRO` step lets
    /// unknown devices find each other.
    pub fn can_pair(&self, a: usize, b: usize) -> bool {
        a != b && (self.net(a, b) || self.ble_link(a, b))
    }

    /// `a` can open a session to `b`. Over the internet anyone can reach the
    /// acceptor; over bluetooth the acceptor's link layer only recognizes
    /// devices in its roster, member or removed (§5 蓝牙).
    pub fn can_dial(&self, a: usize, b: usize) -> bool {
        a != b
            && (self.net(a, b)
                || (self.ble_link(a, b) && !is_unknown(self.verdict(b, &self.devs[a].id))))
    }

    fn note_written(&mut self, r: &Record) {
        self.note_time(r);
        if let Some((recs, _)) = &mut self.collect {
            recs.push(r.clone());
        }
    }

    /// Remembers when a record was signed (not collected: it may never leave
    /// the device that signed it).
    fn note_time(&mut self, r: &Record) {
        self.written
            .entry((writer(r), subject(r), stamp(r)))
            .or_insert(self.t);
    }

    /// Property-test support: remember everything currently in any roster.
    pub fn collect_now(&mut self) {
        let Some((mut recs, mut profs)) = self.collect.take() else {
            return;
        };
        for i in 0..self.devs.len() {
            let h = self.hello_of(i);
            recs.extend(h.records);
            profs.extend(h.profiles);
        }
        self.collect = Some((recs, profs));
    }

    fn post(&mut self, from: usize, to: DeviceId, hello: Hello) {
        let delay = if self.mail_delay_max == 0 {
            0
        } else {
            self.rng.random_range(0..=self.mail_delay_max)
        };
        self.log(format!(
            "  mailbox: {} -> {} (ready in {}s)",
            self.label(from),
            self.name(&to),
            delay / SEC
        ));
        self.mail.push(Mail {
            ready: self.t + delay,
            to,
            from: self.label(from),
            hello,
        });
    }

    /// Merges a batch into device `i` and checks what the merge did.
    fn merge_into(&mut self, i: usize, batch: &Hello, ctx: &str) -> Merge {
        let me = self.devs[i].id;
        let now = self.now(i);
        let m = self.devs[i].roster.merge(batch, now);
        if m.removed_self {
            let culprit = batch
                .records
                .iter()
                .filter(|r| subject(r) == me && is_removed(r))
                .max_by_key(|r| (stamp(r), writer(r)))
                .cloned();
            let Some(r) = culprit else {
                self.fail(format!(
                    "{} reset after merging {ctx}, but that batch has no removal record about it",
                    self.label(i)
                ));
            };
            self.log(format!(
                "  {} learns it was removed (record by {} @{}), resets",
                self.label(i),
                self.name(&writer(&r)),
                fmt_stamp(stamp(&r))
            ));
            if !self.devs[i].reset_since_pair {
                if let Some((ps, pt)) = self.devs[i].last_pair {
                    self.skew_check(
                        stamp(&r) >= ps,
                        "G5",
                        format!(
                            "{} reset by a record @{} older than its last pairing's record @{}",
                            self.label(i),
                            fmt_stamp(stamp(&r)),
                            fmt_stamp(ps)
                        ),
                    );
                    if let Some(&tr) = self.written.get(&(writer(&r), subject(&r), stamp(&r))) {
                        let spread = self.spread();
                        self.skew_check(
                            tr + spread + SEC >= pt,
                            "G5",
                            format!(
                                "{} reset by a removal written {} before its last pairing \
                                 (clock spread only {})",
                                self.label(i),
                                fmt_dur(pt.saturating_sub(tr)),
                                fmt_skew(spread as i64)
                            ),
                        );
                    }
                }
            }
            if !self.members(i).is_empty() {
                self.fail(format!(
                    "{} reset but still lists {}",
                    self.label(i),
                    self.member_names(i)
                ));
            }
            self.devs[i].reset_since_pair = true;
            if let Some(own) = self.devs[i].roster.own_removal().cloned() {
                self.note_time(&own);
            }
        } else if !self.devs[i].pending_host.is_empty() {
            // Did a pairing cut after step 4 complete through this merge?
            let done = batch.records.iter().find_map(|r| {
                let hit = self.devs[i]
                    .pending_host
                    .iter()
                    .find(|(st, _)| *st == stamp(r))
                    .copied();
                hit.filter(|_| subject(r) == me && !is_removed(r))
                    .map(|h| (h, writer(r)))
            });
            if let Some(((st, at), joiner)) = done {
                // Taken in (the relay may have been another member).
                let held = self.devs[i]
                    .roster
                    .hello()
                    .records
                    .iter()
                    .any(|r| subject(r) == me && writer(r) == joiner && stamp(r) == st);
                if held {
                    self.log(format!("  {} completes the cut pairing", self.label(i)));
                    self.devs[i].pending_host.clear();
                    self.devs[i].last_pair = Some((st, at));
                    self.devs[i].reset_since_pair = false;
                }
            }
        }
        m
    }

    // ---- actions ----

    /// §4.1: `j` scans `h`'s code.
    pub fn pair(&mut self, j: usize, h: usize, stop: Stop) {
        assert!(!self.devs[j].stranger && !self.devs[h].stranger);
        let how = if self.net(j, h) {
            ""
        } else {
            " over bluetooth"
        };
        let cut = match stop {
            Stop::No => "",
            Stop::After3 => " [cut after step 3]",
            Stop::After4 => " [cut after step 4]",
        };
        self.log(format!(
            "pair: {} scans {}'s code{how}{cut}",
            self.label(j),
            self.label(h)
        ));
        let (jid, hid) = (self.devs[j].id, self.devs[h].id);
        let req = self.hello_of(j);
        let now_h = self.now(h);
        let (accept, e1) = {
            let d = &mut self.devs[h];
            d.roster.pair_host_accept(&d.key, &jid, &req, now_h)
        };
        // E1 goes out in PairAccept; with the cut after step 3 the joiner
        // never stores it, so it exists nowhere.
        self.note_time(&e1);
        if stop == Stop::After3 {
            self.log("  interrupted: nothing stored on either side".into());
            return;
        }
        let now_j = self.now(j);
        let e2 = {
            let d = &mut self.devs[j];
            d.roster
                .pair_joiner_commit(&d.key, &hid, &accept, &e1, now_j)
        };
        self.note_written(&e1);
        self.note_written(&e2);
        self.legit.insert(jid);
        self.legit.insert(hid);
        self.devs[j].last_pair = Some((stamp(&e1), self.t));
        let ok = is_member(self.verdict(j, &hid));
        self.devs[j].reset_since_pair = !ok;
        self.skew_check(
            ok,
            "G1",
            format!(
                "after step 4 {} does not list {} (verdict {})",
                self.label(j),
                self.label(h),
                verdict_name(self.verdict(j, &hid))
            ),
        );
        if stop == Stop::After4 {
            self.log(format!(
                "  interrupted: {} committed, {} stored nothing",
                self.label(j),
                self.label(h)
            ));
            // The link just broke; the joiner's next connection (a later
            // action) is what completes the pairing on the host.
            self.devs[h].pending_host.push((stamp(&e2), self.t));
            return;
        }
        let m = self.devs[h].roster.pair_host_commit(&req, &e1, &e2, now_h);
        self.devs[h].last_pair = Some((stamp(&e2), self.t));
        self.devs[h].reset_since_pair = m.removed_self;
        let ok =
            !m.removed_self && is_member(self.verdict(h, &jid)) && is_member(self.verdict(j, &hid));
        self.skew_check(
            ok,
            "G1",
            format!(
                "after pairing {} -> {} sees {} as {}, {} -> {} sees {} as {} (host removed_self={})",
                self.label(j),
                self.label(h),
                self.label(h),
                verdict_name(self.verdict(j, &hid)),
                self.label(h),
                self.label(j),
                self.label(j),
                verdict_name(self.verdict(h, &jid)),
                m.removed_self
            ),
        );
        self.log(format!(
            "  paired: {} {}, {} {}",
            self.label(j),
            self.member_names(j),
            self.label(h),
            self.member_names(h)
        ));
        self.propagate(j);
        self.propagate(h);
    }

    /// §4.2.
    pub fn remove(&mut self, by: usize, target: DeviceId) {
        self.log(format!(
            "remove: {} removes {}",
            self.label(by),
            self.name(&target)
        ));
        let now = self.now(by);
        let rec = {
            let d = &mut self.devs[by];
            d.roster.remove(&d.key, &target, now)
        };
        let Some(rec) = rec else {
            self.fail(format!(
                "remove() of member {} returned None",
                self.name(&target)
            ));
        };
        self.note_written(&rec);
        if !matches!(self.verdict(by, &target), Verdict::Removed)
            || self.members(by).contains(&target)
        {
            self.fail(format!(
                "G4: right after removing {} {} still has verdict {}",
                self.name(&target),
                self.label(by),
                verdict_name(self.verdict(by, &target))
            ));
        }
        self.propagate(by);
        if self.devs[by].online {
            let h = self.hello_of(by);
            self.post(by, target, h);
        }
    }

    /// §4.3.
    pub fn leave(&mut self, by: usize) {
        self.log(format!("leave: {} leaves", self.label(by)));
        let before = self.members(by);
        let now = self.now(by);
        let rec = {
            let d = &mut self.devs[by];
            d.roster.leave(&d.key, now)
        };
        self.note_written(&rec);
        if !self.members(by).is_empty() {
            self.fail(format!(
                "{} still has members after leave()",
                self.label(by)
            ));
        }
        self.devs[by].reset_since_pair = true;
        let batch = Hello {
            records: vec![rec],
            profiles: Vec::new(),
        };
        for m in before {
            let Some(ms) = self.slot_of(&m) else { continue };
            if self.can_dial(by, ms) {
                self.log(format!("  push: {} -> {}", self.label(by), self.label(ms)));
                let r = self.merge_into(ms, &batch, "a leave push");
                if r.changed && !r.removed_self {
                    self.propagate(ms);
                }
            } else if self.devs[by].online {
                self.post(by, m, batch.clone());
            }
        }
    }

    /// Data wiped / app reinstalled: a fresh identity with an empty roster.
    pub fn wipe(&mut self, i: usize, skew: i64) {
        let old = self.label(i);
        let key = self.new_key();
        let id = DeviceId::from(key.public());
        let gen = self
            .all_ids
            .iter()
            .filter(|x| self.names[x].starts_with(&self.devs[i].label))
            .count();
        let label = format!("{}#{}", self.devs[i].label, gen + 1);
        self.names.insert(id, label.clone());
        self.all_ids.push(id);
        self.note_skew(skew);
        self.log(format!("wipe: {old} reinstalled as {label}"));
        let d = &mut self.devs[i];
        d.roster = fresh_roster(&key);
        d.key = key;
        d.id = id;
        d.skew = skew;
        d.last_pair = None;
        d.reset_since_pair = false;
        d.pending_host.clear();
    }

    pub fn set_online(&mut self, i: usize, on: bool) {
        self.log(format!(
            "net: {} {}",
            self.label(i),
            if on { "online" } else { "offline" }
        ));
        self.devs[i].online = on;
    }

    pub fn set_ble(&mut self, a: usize, b: usize, on: bool) {
        self.log(format!(
            "bluetooth: {} <-> {} {}",
            self.label(a),
            self.label(b),
            if on { "in range" } else { "out of range" }
        ));
        let k = (a.min(b), a.max(b));
        if on {
            self.ble.insert(k);
        } else {
            self.ble.remove(&k);
        }
    }

    pub fn advance(&mut self, ms: u64) {
        self.log(format!("time: +{}", fmt_dur(ms)));
        self.t += ms;
    }

    pub fn rename(&mut self, i: usize, name: &str) {
        self.log(format!("rename: {} -> {name:?}", self.label(i)));
        let now = self.now(i);
        let p = {
            let d = &mut self.devs[i];
            d.roster.set_profile(&d.key, name, Platform::Cli, None, now)
        };
        if let Some((_, profs)) = &mut self.collect {
            profs.push(p);
        }
        self.propagate(i);
    }

    /// Stranger: signs "`target` is present" as if it had hosted a pairing.
    pub fn stranger_fake(&mut self, s: usize, target: DeviceId) {
        self.log(format!(
            "stranger: {} forges 'paired with {}'",
            self.label(s),
            self.name(&target)
        ));
        let now = self.now(s);
        let req = empty_hello();
        let (_, e1) = {
            let d = &mut self.devs[s];
            d.roster.pair_host_accept(&d.key, &target, &req, now)
        };
        self.note_written(&e1);
        self.devs[s].fake.push(e1);
    }

    pub fn stranger_mail(&mut self, s: usize, target: DeviceId) {
        self.log(format!(
            "stranger: {} mails its roster to {}",
            self.label(s),
            self.name(&target)
        ));
        let h = self.hello_of(s);
        self.post(s, target, h);
    }

    /// One connection, §5: `a` dials `b`. Returns (a changed, b changed).
    pub fn session(&mut self, a: usize, b: usize, why: &str) -> (bool, bool) {
        let how = if self.net(a, b) { "" } else { " (bluetooth)" };
        self.log(format!(
            "{why}: {} dials {}{how}",
            self.label(a),
            self.label(b)
        ));
        let (aid, bid) = (self.devs[a].id, self.devs[b].id);
        let ha = self.hello_of(a);
        let ctx = format!("{}'s hello", self.label(a));
        let mb = self.merge_into(b, &ha, &ctx);
        if mb.removed_self {
            self.log(format!("  {} closes", self.label(b)));
            return (false, true);
        }
        let vb = self.verdict(b, &aid);
        if is_unknown(vb) {
            // A device that left or was removed answers a former member that
            // has not heard with the record that removed it (§3 出组, §5).
            let Some(shown) = farewell(&self.devs[b].roster, &ha) else {
                self.log(format!(
                    "  {} does not know {}, closes without answering",
                    self.label(b),
                    self.label(a)
                ));
                return (false, mb.changed);
            };
            self.log(format!(
                "  {} does not know {}, shows the record that removed it and closes",
                self.label(b),
                self.label(a)
            ));
            let ctx = format!("{}'s farewell", self.label(b));
            let ma = self.merge_into(a, &shown, &ctx);
            if is_member(self.verdict(a, &bid)) {
                let msg = format!(
                    "{} still lists {} after being shown that it left / was removed",
                    self.label(a),
                    self.label(b)
                );
                // The "present" that beats the farewell may have been written
                // at nearly the same moment on a faster clock: then stamps,
                // not real time, decide (§9.4).
                let held = self.devs[a].roster.record(&bid).cloned();
                let concurrent = match (held, shown.records.first()) {
                    (Some(h), Some(f)) => self.concurrent(&h, f),
                    _ => false,
                };
                if concurrent && self.strict() {
                    self.note_concurrent(msg);
                } else {
                    self.skew_check(false, "G4", msg);
                }
            }
            return (ma.changed || ma.removed_self, mb.changed);
        }
        let hb = self.hello_of(b);
        let ctx = format!("{}'s hello", self.label(b));
        let ma = self.merge_into(a, &hb, &ctx);
        if matches!(vb, Verdict::Removed) {
            // b knows a is removed; b's roster includes everything a sent, so
            // a must find its own removal in b's answer and be (or stay) on
            // its own (G4).
            let msg = format!(
                "{} told {} it is removed, but {} still lists {}{}",
                self.label(b),
                self.label(a),
                self.label(a),
                self.member_names(a),
                self.pre_exit_hint(a, b)
            );
            let alone = self.members(a).is_empty();
            self.skew_check(alone, "G4", msg);
            return (ma.changed || ma.removed_self, mb.changed);
        }
        if ma.removed_self {
            return (true, mb.changed);
        }
        let va = self.verdict(a, &bid);
        if matches!(va, Verdict::Removed) {
            // a's hello carried b's removal, so b should have reset in step 2.
            let msg = format!(
                "{} sees {} as removed after the exchange, but {} still lists {}",
                self.label(a),
                self.label(b),
                self.label(b),
                self.member_names(b)
            );
            let alone = self.members(b).is_empty();
            self.skew_check(alone, "G4", msg);
        }
        let state = if is_member(va) { "open" } else { "closed" };
        if ma.changed || mb.changed {
            self.log(format!(
                "  session {state}; {} {}, {} {}",
                self.label(a),
                self.member_names(a),
                self.label(b),
                self.member_names(b)
            ));
        }
        (ma.changed, mb.changed)
    }

    /// After a roster change on `start`: exchange with every reachable member,
    /// mail every other member (§3 "合并之后", §5 信箱), and keep going for
    /// whoever changed in turn. Pushes are modelled as full sessions.
    pub fn propagate(&mut self, start: usize) {
        let mut queue = VecDeque::from([start]);
        let mut budget = 400;
        while let Some(d) = queue.pop_front() {
            budget -= 1;
            if budget == 0 {
                self.fail("propagation did not stop (push storm)".into());
            }
            if self.devs[d].stranger {
                continue;
            }
            for m in self.members(d) {
                // The roster may have changed under us during this loop.
                if !is_member(self.verdict(d, &m)) {
                    continue;
                }
                match self.slot_of(&m) {
                    Some(ms) if self.can_dial(d, ms) => {
                        let (cd, cm) = self.session(d, ms, "push");
                        if cd && !queue.contains(&d) {
                            queue.push_back(d);
                        }
                        if cm && !queue.contains(&ms) {
                            queue.push_back(ms);
                        }
                    }
                    Some(_) if self.devs[d].online => {
                        let h = self.hello_of(d);
                        self.post(d, m, h);
                    }
                    _ => {} // offline, or a wiped identity that will never read its mail
                }
            }
        }
    }

    /// Hands every ready mail to its recipient if it is online.
    /// Returns whether any roster changed.
    pub fn deliver_mail(&mut self) -> bool {
        let mut any = false;
        let mut i = 0;
        while i < self.mail.len() {
            if self.mail[i].ready > self.t {
                i += 1;
                continue;
            }
            match self.slot_of(&self.mail[i].to) {
                None => {
                    self.mail.remove(i);
                }
                Some(s) if !self.devs[s].online => i += 1,
                Some(s) => {
                    let m = self.mail.remove(i);
                    self.log(format!(
                        "mailbox: {} fetches mail from {}",
                        self.label(s),
                        m.from
                    ));
                    let ctx = format!("mail from {}", m.from);
                    let r = self.merge_into(s, &m.hello, &ctx);
                    if r.changed || r.removed_self {
                        any = true;
                        if !r.removed_self {
                            self.propagate(s);
                        }
                    }
                }
            }
        }
        any
    }

    // ---- invariants ----

    /// G3: identities that never got through a pairing appear nowhere.
    pub fn check_strangers(&self) {
        let outsiders: Vec<DeviceId> = self
            .all_ids
            .iter()
            .chain(self.outsiders.iter())
            .filter(|id| !self.legit.contains(id))
            .copied()
            .collect();
        for (i, d) in self.devs.iter().enumerate() {
            if d.stranger {
                continue;
            }
            let members = d.roster.members();
            if members.contains(&d.id) {
                self.fail(format!("{} lists itself as a member", self.label(i)));
            }
            for o in &outsiders {
                if *o != d.id && (!is_unknown(d.roster.verdict(o)) || members.contains(o)) {
                    self.fail(format!(
                        "G3: {} never paired, yet {} has it as {}",
                        self.name(o),
                        self.label(i),
                        verdict_name(d.roster.verdict(o))
                    ));
                }
            }
        }
    }

    /// Everyone online, no bluetooth, three days later; then sessions along
    /// every member link plus mailbox delivery until nothing changes.
    pub fn settle(&mut self) {
        self.log("--- settle: everyone online, +3 days, full-mesh sessions".into());
        for i in 0..self.devs.len() {
            self.devs[i].online = true;
        }
        self.ble.clear();
        self.t += 3 * DAY;
        for round in 0.. {
            if round == 40 {
                self.fail("settle: rosters still changing after 40 rounds".into());
            }
            let mut changed = self.deliver_mail();
            for a in 0..self.devs.len() {
                if self.devs[a].stranger {
                    continue;
                }
                for m in self.members(a) {
                    if !is_member(self.verdict(a, &m)) {
                        continue;
                    }
                    if let Some(b) = self.slot_of(&m) {
                        let (ca, cb) = self.session(a, b, "settle");
                        changed |= ca || cb;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        self.log("--- settled".into());
        for i in 0..self.devs.len() {
            if !self.devs[i].stranger {
                self.log(format!("  {} {}", self.label(i), self.member_names(i)));
            }
        }
    }

    /// G2 after settling: devices that list each other have identical
    /// lists, nobody lists a live device that does not list it back, and a
    /// device that left or was removed is not back in a group without
    /// pairing again (§3 出组).
    pub fn check_converged(&mut self) {
        let n = self.devs.len();
        let live: Vec<usize> = (0..n).filter(|&i| !self.devs[i].stranger).collect();
        for &i in &live {
            let d = &self.devs[i];
            if d.reset_since_pair && !d.roster.members().is_empty() {
                // Skew-dependent: a slow clock's own pairing records can be
                // older than the removal that reset it.
                let msg = format!(
                    "{} left or was removed and is back in a group {} without pairing",
                    self.label(i),
                    self.member_names(i)
                );
                self.skew_check(false, "G4", msg);
            }
        }
        for &a in &live {
            let ma = self.members(a);
            for &b in &live {
                let bid = self.devs[b].id;
                if a == b || !ma.contains(&bid) {
                    continue;
                }
                let aid = self.devs[a].id;
                let mb = self.members(b);
                let mut sa: Vec<DeviceId> = ma.clone();
                sa.push(aid);
                sa.sort();
                let mut sb = mb.clone();
                sb.push(bid);
                sb.sort();
                if sa != sb {
                    let kind = if mb.contains(&aid) {
                        "G2 diverged"
                    } else {
                        "G2 asymmetric"
                    };
                    let msg = format!(
                        "{kind}: {} {} vs {} {}{}",
                        self.label(a),
                        self.member_names(a),
                        self.label(b),
                        self.member_names(b),
                        self.pre_exit_hint(a, b)
                    );
                    let held = self.devs[a].roster.record(&bid).cloned();
                    let farewell = self.devs[b].roster.own_removal().cloned();
                    let concurrent = mb.is_empty()
                        && match (held, farewell) {
                            (Some(h), Some(f)) => self.concurrent(&h, &f),
                            _ => false,
                        };
                    if concurrent && self.strict() {
                        self.note_concurrent(msg);
                    } else {
                        self.skew_check(false, "G2", msg);
                    }
                }
            }
        }
    }

    /// Scenario helper: `label` lists exactly `expected` (labels of slots).
    pub fn expect_members(&self, label: &str, expected: &[&str]) {
        let i = self.i(label);
        let mut want: Vec<DeviceId> = expected.iter().map(|l| self.devs[self.i(l)].id).collect();
        want.sort();
        if self.members(i) != want {
            panic!(
                "{label} lists {}, expected [{}]\ntrace:\n{}",
                self.member_names(i),
                expected.join(", "),
                self.trace.borrow().join("\n")
            );
        }
    }
}

/// Scenario worlds print their trace when `FERRYBEAM_SIM_TRACE` is set.
impl Drop for World {
    fn drop(&mut self) {
        if self.print_trace && std::env::var("FERRYBEAM_SIM_TRACE").is_ok() {
            println!("---- trace ----\n{}", self.trace.borrow().join("\n"));
        }
    }
}

pub fn fmt_dur(ms: u64) -> String {
    if ms >= DAY {
        format!("{:.1}d", ms as f64 / DAY as f64)
    } else if ms >= HOUR {
        format!("{:.1}h", ms as f64 / HOUR as f64)
    } else if ms >= MIN {
        format!("{:.1}min", ms as f64 / MIN as f64)
    } else {
        format!("{}s", ms / SEC)
    }
}

pub fn fmt_skew(s: i64) -> String {
    let sign = if s < 0 { "-" } else { "+" };
    format!("{sign}{}", fmt_dur(s.unsigned_abs()))
}

/// Time since T0, for traces.
pub fn fmt_t(t: u64) -> String {
    fmt_dur(t.saturating_sub(T0))
}

/// A stamp as "+<time since T0>".
pub fn fmt_stamp(s: u64) -> String {
    let ms = ferrybeam_core::hlc::physical_ms(s);
    if ms >= T0 {
        format!("+{}", fmt_dur(ms - T0))
    } else {
        format!("-{}", fmt_dur(T0 - ms))
    }
}
