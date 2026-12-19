//! Tests for the device roster (docs/architecture/membership.md; described
//! under "Roster simulator" in docs/development/testing.md):
//!
//! 1. `merge_order_property`: random sets of valid records merged in random
//!    orders and batch splits give the same members and verdicts.
//! 2. A user-action simulator: 3–5 devices, each a real `Roster` with its own
//!    key and skewed wall clock, an in-memory transport (internet on/off,
//!    bluetooth-only links, a delayed mailbox), random pairings (sometimes cut
//!    off), removals, leaves, wipes, sessions exactly as the real ones, then a
//!    settle phase; the guarantees are checked along the way (see `world.rs`).
//!    Real cases come first as fixed scenarios.
//!
//! Environment:
//! - `FERRYBEAM_SIM_RUNS`: number of random sequences (default 300; the
//!   property test runs a quarter as many cases).
//! - `FERRYBEAM_SIM_SEED`: run just this seed and print its trace.
//! - `FERRYBEAM_SIM_KEEP_GOING`: do not stop at the first failing sequence;
//!   print every failing seed and count failures by kind.
//! - `FERRYBEAM_SIM_TRACE`: print the trace of every fixed scenario.
//!
//! On failure the seed and the full action trace are printed.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use ferrybeam_core::roster;
use ferrybeam_core::types::DeviceId;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{RngExt, SeedableRng};

#[path = "roster_sim/random.rs"]
mod random;
#[path = "roster_sim/world.rs"]
mod world;

use random::*;
use roster::{Hello, Profile, Record, Roster};
use world::*;

const DEFAULT_RUNS: u64 = 300;
const SEED_BASE: u64 = 0x2026_1124;

fn runs() -> u64 {
    std::env::var("FERRYBEAM_SIM_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_RUNS)
}

/// The seeds to run: one fixed seed from the environment, or `n` from the base.
fn seeds(n: u64) -> Vec<u64> {
    match std::env::var("FERRYBEAM_SIM_SEED") {
        Ok(s) => vec![s.parse().expect("FERRYBEAM_SIM_SEED must be a number")],
        Err(_) => (0..n).map(|i| SEED_BASE + i).collect(),
    }
}

fn panic_text(e: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = e.downcast_ref::<String>() {
        s.clone()
    } else if let Some(s) = e.downcast_ref::<&str>() {
        s.to_string()
    } else {
        "panic".into()
    }
}

/// Runs `f` for one seed; on a panic prints the seed and trace, then fails.
fn run_seed<T>(seed: u64, what: &str, f: impl FnOnce(Rc<RefCell<Vec<String>>>) -> T) -> T {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let res = catch_unwind(AssertUnwindSafe(|| f(trace.clone())));
    let verbose = std::env::var("FERRYBEAM_SIM_SEED").is_ok();
    match res {
        Ok(v) => {
            if verbose {
                println!("{what} seed {seed} trace:\n{}", trace.borrow().join("\n"));
            }
            v
        }
        Err(e) => {
            panic!(
                "{what} failed for seed {seed} (rerun: FERRYBEAM_SIM_SEED={seed})\n{}\n\
                 ---- trace ----\n{}\n---- end of trace ----",
                panic_text(&*e),
                trace.borrow().join("\n")
            );
        }
    }
}

// ======================================================================
// 1. Merge-order property
// ======================================================================

static SPLIT_SKIPPED: AtomicU64 = AtomicU64::new(0);

/// What an observer concludes from a set of records.
#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    members: Vec<DeviceId>,
    verdicts: Vec<&'static str>,
    profiles: Vec<(DeviceId, u64)>,
}

fn snapshot(r: &Roster, ids: &[DeviceId]) -> Snapshot {
    let mut profiles: Vec<(DeviceId, u64)> = r.hello().profiles.iter().map(profile_key).collect();
    profiles.sort();
    Snapshot {
        members: r.members(),
        verdicts: ids.iter().map(|id| verdict_name(r.verdict(id))).collect(),
        profiles,
    }
}

fn hello_of(records: &[Record], profiles: &[Profile]) -> Hello {
    Hello {
        records: records.to_vec(),
        profiles: profiles.to_vec(),
    }
}

/// Builds a record set by letting a random world run (pairings, cut-off
/// pairings, removals, leaves, wipes, renames, a stranger with forged
/// records, clocks hours apart and sometimes one more than 24 h ahead), then
/// checks that every identity, starting from an empty roster, reaches the
/// same result however the set is ordered and split.
fn property_case(seed: u64, trace: Rc<RefCell<Vec<String>>>) {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut w = random_world(&mut rng, seed, trace);
    w.lenient = true;
    w.collect = Some((Vec::new(), Vec::new()));
    if rng.random_bool(0.5) {
        // One device writes records from far in the future.
        let i = rng.random_range(0..w.devs.len() - 1);
        let skew = rng.random_range(25 * HOUR..40 * HOUR) as i64;
        w.set_skew(i, skew);
    }
    for _ in 0..rng.random_range(15..40) {
        random_step(&mut w, &mut rng);
    }
    let (mut recs, mut profs) = w.collect.take().unwrap();
    let mut seen = std::collections::HashSet::new();
    recs.retain(|r| seen.insert((writer(r), subject(r), stamp(r), is_removed(r))));
    let mut seen = std::collections::HashSet::new();
    profs.retain(|p| seen.insert(profile_key(p)));
    let mut ids: Vec<DeviceId> = w
        .all_ids
        .iter()
        .chain(w.outsiders.iter())
        .copied()
        .collect();
    ids.sort();
    w.log(format!(
        "property: {} records, {} profiles, {} identities",
        recs.len(),
        profs.len(),
        ids.len()
    ));
    let now = w.t;
    let full = hello_of(&recs, &profs);
    for obs in &ids {
        let name = w.name(obs);
        let key = &w.keys[obs];
        let mut reference = Roster::new(*obs, 0);
        reference.merge(key, &full, now);
        let want = snapshot(&reference, &ids);
        // Merging the same set again changes nothing. (If the set removes the
        // observer, it resets each time and ends up in the same empty state.)
        let again = reference.merge(key, &full, now);
        // (An observer the set removes is on its own: it takes the set in
        // again and wipes it again, ending where it was.)
        if !is_out(&reference) {
            assert!(
                !again.changed && !again.removed_self,
                "{name}: merging the same set twice changed the roster"
            );
        }
        assert_eq!(
            snapshot(&reference, &ids),
            want,
            "{name}: second merge differs"
        );
        // Any order inside one batch.
        for k in 0..3 {
            let mut r2 = recs.clone();
            r2.shuffle(&mut rng);
            let mut p2 = profs.clone();
            p2.shuffle(&mut rng);
            let mut r = Roster::new(*obs, 0);
            r.merge(key, &hello_of(&r2, &p2), now);
            let got = snapshot(&r, &ids);
            assert_eq!(got, want, "{name}: shuffled single batch #{k} differs");
        }
        // Any split into batches, then the full set again until nothing
        // changes (in the real system every session resends the whole
        // roster). A record from a writer not yet known is dropped (merge rule step 3),
        // so without the final full merges the result may legitimately lag.
        //
        // One deliberate exception: when an early batch says the observer
        // was removed but the whole set says it is back, the observer leaves
        // the group in between (it is on its own) and from then on ignores the records
        // it wrote before that moment, so it can end up elsewhere. That is
        // the "left at" rule working as designed, not an ordering bug; such
        // splits are counted and skipped.
        for k in 0..3 {
            let mut r2 = recs.clone();
            r2.shuffle(&mut rng);
            let mut p2 = profs.clone();
            p2.shuffle(&mut rng);
            let parts = rng.random_range(2..=6);
            let mut r = Roster::new(*obs, 0);
            let mut went_out = false;
            for b in 0..parts {
                let rs = &r2[b * r2.len() / parts..(b + 1) * r2.len() / parts];
                let ps = &p2[b * p2.len() / parts..(b + 1) * p2.len() / parts];
                r.merge(key, &hello_of(rs, ps), now);
                went_out |= r.own_removal().is_some();
            }
            if went_out && reference.own_removal().is_none() {
                SPLIT_SKIPPED.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            for rounds in 0.. {
                assert!(rounds < 10, "{name}: full merges keep changing the roster");
                let m = r.merge(key, &full, now);
                // A removed observer resets on every merge; that is a fixpoint too.
                if !m.changed || m.removed_self {
                    break;
                }
            }
            let got = snapshot(&r, &ids);
            assert_eq!(
                got, want,
                "{name}: split into {parts} batches (#{k}) differs"
            );
        }
    }
}

#[test]
fn merge_order_property() {
    SPLIT_SKIPPED.store(0, Ordering::Relaxed);
    let n = (runs() / 4).max(1);
    let start = Instant::now();
    let seeds = seeds(n);
    for &seed in &seeds {
        run_seed(seed, "merge_order_property", |t| property_case(seed, t));
    }
    println!(
        "merge_order_property: {} cases in {:.1}s ({} splits skipped: observer left in between)",
        seeds.len(),
        start.elapsed().as_secs_f64(),
        SPLIT_SKIPPED.load(Ordering::Relaxed)
    );
}

// ======================================================================
// 2. Fixed scenarios (real cases first)
// ======================================================================

fn id(w: &World, label: &str) -> DeviceId {
    w.devs[w.i(label)].id
}

fn settle_and_check(w: &mut World) {
    w.settle();
    w.check_strangers();
    w.check_converged();
}

/// 2026-11-24: Mac removes iPhone, 9 s later iPhone (in airplane mode)
/// removes Mac. Next day Pixel (fresh) pairs with Mac, then iPhone scans
/// Mac's code. All three must end up members. Run twice:
/// the old mail about iPhone's removal arrives after, or before, the re-pair.
#[test]
fn scenario_2026_11_24_mutual_remove_then_repair() {
    for mail_first in [false, true] {
        let mut w = World::with(&["Mac", "iPhone", "Pixel"]);
        let (mac, iph, pix) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"));
        w.pair(iph, mac, Stop::No);
        w.expect_members("Mac", &["iPhone"]);
        w.advance(HOUR);
        w.set_online(iph, false);
        w.remove(mac, id(&w, "iPhone"));
        w.advance(9 * SEC);
        w.remove(iph, id(&w, "Mac"));
        w.expect_members("Mac", &[]);
        w.expect_members("iPhone", &[]);
        w.advance(11 * HOUR);
        w.pair(pix, mac, Stop::No);
        w.expect_members("Mac", &["Pixel"]);
        w.set_online(iph, true);
        if mail_first {
            // iPhone fetches Mac's old mail: learns it was removed, resets.
            w.deliver_mail();
            w.expect_members("iPhone", &[]);
        }
        w.pair(iph, mac, Stop::No);
        w.expect_members("Mac", &["iPhone", "Pixel"]);
        w.expect_members("iPhone", &["Mac", "Pixel"]);
        w.expect_members("Pixel", &["Mac", "iPhone"]);
        // The old mail must not undo the new pairing (G5).
        w.deliver_mail();
        settle_and_check(&mut w);
        w.expect_members("Mac", &["iPhone", "Pixel"]);
        w.expect_members("iPhone", &["Mac", "Pixel"]);
        w.expect_members("Pixel", &["Mac", "iPhone"]);
    }
}

/// 2026-11-23: iPhone is removed while it can reach Mac only over bluetooth.
/// It connects, learns it was removed, resets, then scans Mac's code over
/// bluetooth and is back.
#[test]
fn scenario_2026_11_23_removed_over_bluetooth_then_repair() {
    let mut w = World::with(&["Mac", "iPhone", "Pixel"]);
    let (mac, iph, pix) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"));
    w.pair(iph, mac, Stop::No);
    w.pair(pix, mac, Stop::No);
    w.expect_members("iPhone", &["Mac", "Pixel"]);
    w.set_online(iph, false);
    w.set_ble(iph, mac, true);
    w.remove(mac, id(&w, "iPhone"));
    w.expect_members("Pixel", &["Mac"]);
    w.expect_members("iPhone", &["Mac", "Pixel"]);
    // Mac's bluetooth still recognizes iPhone (it is in the roster, removed).
    assert!(w.can_dial(iph, mac));
    w.advance(MIN);
    w.session(iph, mac, "reconnect");
    w.expect_members("iPhone", &[]);
    w.advance(MIN);
    w.pair(iph, mac, Stop::No);
    w.expect_members("iPhone", &["Mac", "Pixel"]);
    w.expect_members("Mac", &["iPhone", "Pixel"]);
    w.expect_members("Pixel", &["Mac", "iPhone"]);
    // Back online, the old removal mail arrives: no effect (G5).
    w.set_online(iph, true);
    w.deliver_mail();
    w.expect_members("iPhone", &["Mac", "Pixel"]);
    settle_and_check(&mut w);
    w.expect_members("Mac", &["iPhone", "Pixel"]);
    w.expect_members("iPhone", &["Mac", "Pixel"]);
}

/// A removed device that never learned it and kept its old
/// roster re-pairs with a different member. Run with Pixel knowing about the
/// removal and with Pixel having been offline when it happened.
#[test]
fn scenario_removed_device_with_old_roster_repairs_elsewhere() {
    for pixel_knows in [true, false] {
        let mut w = World::with(&["Mac", "iPhone", "Pixel"]);
        let (mac, iph, pix) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"));
        w.pair(iph, mac, Stop::No);
        w.pair(pix, mac, Stop::No);
        w.set_online(iph, false);
        if !pixel_knows {
            w.set_online(pix, false);
        }
        w.remove(mac, id(&w, "iPhone"));
        w.expect_members(
            "Pixel",
            if pixel_knows {
                &["Mac"]
            } else {
                &["Mac", "iPhone"]
            },
        );
        w.advance(HOUR);
        w.set_online(mac, false);
        w.set_ble(iph, pix, true);
        w.pair(iph, pix, Stop::No);
        w.expect_members("iPhone", &["Mac", "Pixel"]);
        w.expect_members("Pixel", &["Mac", "iPhone"]);
        w.set_online(mac, true);
        w.set_online(pix, true);
        w.set_online(iph, true);
        w.deliver_mail();
        w.expect_members("iPhone", &["Mac", "Pixel"]);
        settle_and_check(&mut w);
        w.expect_members("Mac", &["iPhone", "Pixel"]);
        w.expect_members("iPhone", &["Mac", "Pixel"]);
        w.expect_members("Pixel", &["Mac", "iPhone"]);
    }
}

/// Pairing: two devices that each have a group pair; the groups merge.
#[test]
fn scenario_two_groups_merge() {
    let mut w = World::with(&["A", "B", "C", "D"]);
    let s = w.add_stranger();
    let (a, b, c, d) = (w.i("A"), w.i("B"), w.i("C"), w.i("D"));
    w.pair(b, a, Stop::No);
    w.pair(d, c, Stop::No);
    w.stranger_fake(s, id(&w, "C"));
    w.session(s, c, "stranger");
    w.pair(c, a, Stop::No);
    w.expect_members("A", &["B", "C", "D"]);
    w.expect_members("C", &["A", "B", "D"]);
    w.check_strangers();
    settle_and_check(&mut w);
    for (me, others) in [
        ("A", ["B", "C", "D"]),
        ("B", ["A", "C", "D"]),
        ("C", ["A", "B", "D"]),
        ("D", ["A", "B", "C"]),
    ] {
        w.expect_members(me, &others);
    }
}

/// Four devices join one group by ordinary pairings: B scans A, C scans A,
/// D scans B. Everybody must end up listing the other three (G1, G2).
///
/// Found by this simulator on 2026-11-24: with only the newest record per
/// device kept, every row in B's roster was written by someone else, so D
/// (which only knows B) could accept none of them and never recognized A
/// and C, while they listed D. The design now keeps the newest record per
/// (subject, writer), so the record that introduced a device is never lost.
#[test]
fn scenario_four_devices_ordinary_pairings() {
    let mut w = World::with(&["A", "B", "C", "D"]);
    let (a, b, c, d) = (w.i("A"), w.i("B"), w.i("C"), w.i("D"));
    w.pair(b, a, Stop::No);
    w.pair(c, a, Stop::No);
    w.pair(d, b, Stop::No);
    settle_and_check(&mut w);
    for (me, others) in [
        ("A", ["B", "C", "D"]),
        ("B", ["A", "C", "D"]),
        ("C", ["A", "B", "D"]),
        ("D", ["A", "B", "C"]),
    ] {
        w.expect_members(me, &others);
    }
}

/// A pairing cut off after step 4: the joiner is done, the host stored
/// nothing; the joiner's next connection completes it.
#[test]
fn scenario_pairing_cut_after_step_4_completes_on_next_session() {
    let mut w = World::with(&["Mac", "iPhone"]);
    let (mac, iph) = (w.i("Mac"), w.i("iPhone"));
    w.set_online(mac, false);
    w.set_ble(iph, mac, true);
    w.pair(iph, mac, Stop::After4);
    w.expect_members("iPhone", &["Mac"]);
    w.expect_members("Mac", &[]);
    w.session(iph, mac, "reconnect");
    w.expect_members("Mac", &["iPhone"]);
}

/// Clocks hours apart (slight errors are absorbed; 24 h is the
/// hard limit): Pixel, whose clock is 3 h ahead, removes iPhone; 30 minutes
/// later iPhone, which never heard about it, scans Mac's code. Mac knows the
/// removal; its `E1` must still be newer than Pixel's record (G1).
#[test]
fn scenario_repair_after_removal_by_fast_clock() {
    let mut w = World::with(&["Mac", "iPhone", "Pixel"]);
    let (mac, iph, pix) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"));
    w.set_skew(pix, 3 * HOUR as i64);
    w.pair(iph, mac, Stop::No);
    w.pair(pix, mac, Stop::No);
    w.set_online(iph, false);
    w.remove(pix, id(&w, "iPhone"));
    w.expect_members("Mac", &["Pixel"]);
    w.advance(30 * MIN);
    w.set_ble(iph, mac, true);
    w.pair(iph, mac, Stop::No);
    w.expect_members("Mac", &["iPhone", "Pixel"]);
    w.expect_members("iPhone", &["Mac", "Pixel"]);
    w.set_online(iph, true);
    settle_and_check(&mut w);
    w.expect_members("Pixel", &["Mac", "iPhone"]);
}

/// Same writer, same stamp, different status (found by this simulator on
/// 2026-11-24). When `pair_host_accept` did not move the host's clock and the
/// host's clock ran ahead of its wall clock (it saw a record from a device a
/// minute ahead), the next record it wrote got the very stamp its `E1` had.
/// Here the pairing is cut after step 4 (iPhone keeps `E1` = "iPhone
/// present"), then Mac removes iPhone. Fixed twice over in the design: the
/// host reserves `E1`'s stamp, and on equal (stamp, writer) "removed" wins.
/// Expected: the removal holds everywhere and iPhone is on its own (G4).
#[test]
fn scenario_same_stamp_after_cut_pairing() {
    let mut w = World::with(&["Mac", "iPhone", "Pixel"]);
    let (mac, iph, pix) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"));
    w.set_skew(pix, MIN as i64);
    w.pair(pix, mac, Stop::No);
    w.pair(iph, mac, Stop::No);
    w.advance(SEC);
    w.pair(iph, mac, Stop::After4);
    w.remove(mac, id(&w, "iPhone"));
    w.deliver_mail();
    w.session(iph, mac, "reconnect");
    settle_and_check(&mut w);
    w.expect_members("iPhone", &[]);
    w.expect_members("Mac", &["Pixel"]);
    w.expect_members("Pixel", &["Mac"]);
}

/// Leaving: a device leaves while offline (nobody can be told), later an old
/// member connects to it and learns from the device's answer (the record
/// that says it left) instead of pulling it back into the group (found by
/// this simulator on 2026-11-24: `reset` used to drop that record).
#[test]
fn scenario_leave_while_offline_then_old_member_connects() {
    let mut w = World::with(&["Mac", "iPhone", "Pixel"]);
    let (mac, iph, pix) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"));
    w.pair(iph, mac, Stop::No);
    w.pair(pix, mac, Stop::No);
    w.set_online(iph, false);
    w.leave(iph);
    w.expect_members("iPhone", &[]);
    w.advance(HOUR);
    w.set_online(iph, true);
    w.session(mac, iph, "reconnect");
    w.session(pix, iph, "reconnect");
    w.expect_members("iPhone", &[]);
    w.expect_members("Mac", &["Pixel"]);
    w.expect_members("Pixel", &["Mac"]);
}

/// A device that removed someone, later left, and paired again must not see
/// the removed device come back. Old Phone scans Mac's code, then iPad scans
/// Mac's code; iPad removes the old Phone (which is then wiped and sold).
/// Later iPad leaves and pairs with Mac again; "old Phone removed" was
/// written by iPad before it left. Found 2026-11-24 while devices ignored
/// their own records from before they left: iPad listed the old Phone again
/// while Mac did not (G2).
#[test]
fn scenario_own_removal_of_another_survives_leave_and_repair() {
    let mut w = World::with(&["Mac", "iPad", "OldPhone"]);
    let (mac, ipad, old) = (w.i("Mac"), w.i("iPad"), w.i("OldPhone"));
    w.pair(old, mac, Stop::No);
    w.pair(ipad, mac, Stop::No);
    w.advance(HOUR);
    w.remove(ipad, id(&w, "OldPhone"));
    w.wipe(old, 0);
    w.advance(HOUR);
    w.leave(ipad);
    w.expect_members("Mac", &[]);
    w.advance(HOUR);
    w.pair(ipad, mac, Stop::No);
    settle_and_check(&mut w);
    w.expect_members("Mac", &["iPad"]);
    w.expect_members("iPad", &["Mac"]);
}

/// After re-pairing, a device must recognize members it once introduced
/// itself. iPhone scans Mac's code (iPhone writes "Mac present"), Pixel
/// scans iPhone's code. Mac removes iPhone; iPhone learns it and is on its
/// own. Then iPhone scans Pixel's code. In Pixel's roster the only record
/// that introduces Mac is iPhone's own old "Mac present" (Mac never wrote
/// about Pixel). Found 2026-11-24 while devices ignored their own records
/// from before they left: iPhone never recognized Mac while Mac and Pixel
/// listed it (G1, G2).
#[test]
fn scenario_repair_needs_own_old_introduction() {
    let mut w = World::with(&["Mac", "iPhone", "Pixel"]);
    let (mac, iph, pix) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"));
    w.pair(iph, mac, Stop::No);
    w.pair(pix, iph, Stop::No);
    w.advance(HOUR);
    w.remove(mac, id(&w, "iPhone"));
    w.deliver_mail();
    w.expect_members("iPhone", &[]);
    w.advance(HOUR);
    w.pair(iph, pix, Stop::No);
    settle_and_check(&mut w);
    w.expect_members("Mac", &["iPhone", "Pixel"]);
    w.expect_members("iPhone", &["Mac", "Pixel"]);
    w.expect_members("Pixel", &["Mac", "iPhone"]);
}

/// The baseline for removal (guarantee 4): a device removed from the group,
/// which has learned it (its roster is wiped) and then pairs only with a
/// fresh device, never becomes a member of the old group again, as long as
/// every old member learned the removal before it re-pairs. Mac removes
/// iPhone; Pixel hears at once, iPhone over bluetooth; iPhone then pairs with
/// a fresh device (Other). Mail variants: (0) iPhone's mail is fetched only
/// after the new pairing; (1) Mac's "you were removed" is fetched
/// before it; (2) as (1), plus an older mail from Pixel (a rename, sent
/// while iPhone was offline but still a member) fetched before it. Variant
/// (2) holds because a device on its own that takes rows in wipes them again
/// (roster.rs `settle`); without that, the old mail would ride along into
/// the new pairing and the old group would take iPhone back.
fn removed_device_paired_with_fresh_device(variant: u32) {
    let mut w = World::with(&["Mac", "iPhone", "Pixel", "Other"]);
    let (mac, iph, pix, other) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"), w.i("Other"));
    w.log(format!("variant {variant}"));
    w.pair(iph, mac, Stop::No);
    w.pair(pix, mac, Stop::No);
    w.set_online(iph, false);
    w.set_ble(iph, mac, true);
    if variant == 2 {
        w.rename(pix, "Pixel, renamed");
    }
    w.remove(mac, id(&w, "iPhone"));
    w.expect_members("Pixel", &["Mac"]);
    w.session(iph, mac, "reconnect");
    w.expect_members("iPhone", &[]);
    w.set_ble(iph, mac, false);
    if variant > 0 {
        w.set_online(iph, true);
        w.deliver_mail();
        w.set_online(iph, false);
    }
    w.set_ble(iph, other, true);
    w.pair(other, iph, Stop::No);
    w.set_online(iph, true);
    settle_and_check(&mut w);
    w.expect_members("Mac", &["Pixel"]);
    w.expect_members("Pixel", &["Mac"]);
    w.expect_members("iPhone", &["Other"]);
    w.expect_members("Other", &["iPhone"]);
}

#[test]
fn scenario_removed_device_paired_with_fresh_device_stays_out() {
    for variant in 0..3 {
        removed_device_paired_with_fresh_device(variant);
    }
}

/// Accepted behavior ("a device that left may be merged back"): a removed
/// device that joined another group meets an old member that never heard of the removal, and the two
/// groups become one. Mac, iPhone and Pixel are a group. Pixel is off;
/// iPhone is off the internet but near Mac over bluetooth. Mac removes
/// iPhone, iPhone learns it over bluetooth and is on its own, then pairs
/// with a fresh device (Other). Pixel, back online and unaware, connects to
/// iPhone. Whatever the outcome, everybody must end consistent (G2); with
/// the rules on main all four end up in one group.
#[test]
fn scenario_removed_device_in_new_group_meets_unaware_old_member() {
    let mut w = World::with(&["Mac", "iPhone", "Pixel", "Other"]);
    let (mac, iph, pix, other) = (w.i("Mac"), w.i("iPhone"), w.i("Pixel"), w.i("Other"));
    w.pair(iph, mac, Stop::No);
    w.pair(pix, mac, Stop::No);
    w.expect_members("Pixel", &["Mac", "iPhone"]);
    w.set_online(pix, false);
    w.set_online(iph, false);
    w.set_ble(iph, mac, true);
    w.remove(mac, id(&w, "iPhone"));
    w.session(iph, mac, "reconnect");
    w.expect_members("iPhone", &[]);
    w.set_ble(iph, mac, false);
    w.set_ble(iph, other, true);
    w.pair(other, iph, Stop::No);
    w.expect_members("iPhone", &["Other"]);
    w.set_online(pix, true);
    w.set_online(iph, true);
    w.session(pix, iph, "reconnect");
    settle_and_check(&mut w);
    w.expect_members("Mac", &["Other", "Pixel", "iPhone"]);
    w.expect_members("Pixel", &["Mac", "Other", "iPhone"]);
    w.expect_members("iPhone", &["Mac", "Other", "Pixel"]);
    w.expect_members("Other", &["Mac", "Pixel", "iPhone"]);
}

/// Accepted behavior ("a device that left may be merged back"), found
/// 2026-11-24: two devices that both left a group pair with each other and an old mail brings the old group
/// back. C scans B, A scans B; A goes offline and B's roster waits in A's
/// mailbox. C leaves, A leaves while offline. Then A scans C's code; A
/// fetches the old mail. Everybody must end consistent (G2).
#[test]
fn scenario_two_former_members_pair_and_old_mail_arrives() {
    let mut w = World::with(&["A", "B", "C"]);
    let (a, b, c) = (w.i("A"), w.i("B"), w.i("C"));
    w.pair(c, b, Stop::No);
    w.pair(a, b, Stop::No);
    w.set_online(a, false);
    w.rename(b, "B, renamed");
    w.leave(c);
    w.leave(a);
    w.advance(HOUR);
    w.set_ble(a, c, true);
    w.pair(a, c, Stop::No);
    w.expect_members("A", &["C"]);
    w.set_online(a, true);
    w.deliver_mail();
    settle_and_check(&mut w);
    assert!(w.members(a).contains(&id(&w, "C")) && w.members(c).contains(&id(&w, "A")));
}

/// An old member learns from a device on its own, even when the removal was
/// written by a device it never heard of. Phone and Laptop are a pair. Phone
/// is off for days; meanwhile, with no internet (so no mailbox), Tablet scans
/// Laptop's code over bluetooth and later removes both old devices; Laptop
/// learns it over bluetooth and is on its own. Phone comes back and dials
/// Laptop. Found 2026-11-24 when Laptop answered with Tablet's record, which
/// Phone could not take in (merge rule step 3); now Laptop's answer carries its own
/// "I am removed". Expected (G2/G4): Phone ends with an empty list.
#[test]
fn scenario_old_member_learns_from_device_on_its_own() {
    let mut w = World::with(&["Phone", "Laptop", "Tablet"]);
    let (phone, laptop, tablet) = (w.i("Phone"), w.i("Laptop"), w.i("Tablet"));
    w.pair(phone, laptop, Stop::No);
    w.set_online(phone, false);
    w.set_online(laptop, false);
    w.set_online(tablet, false);
    w.set_ble(laptop, tablet, true);
    w.advance(DAY);
    w.pair(tablet, laptop, Stop::No);
    w.advance(HOUR);
    w.remove(tablet, id(&w, "Phone"));
    w.remove(tablet, id(&w, "Laptop"));
    w.session(laptop, tablet, "reconnect");
    w.expect_members("Laptop", &[]);
    w.set_ble(laptop, tablet, false);
    w.set_online(laptop, true);
    w.set_online(tablet, true);
    w.advance(DAY);
    w.set_online(phone, true);
    w.session(phone, laptop, "reconnect");
    w.expect_members("Phone", &[]);
    settle_and_check(&mut w);
    w.expect_members("Phone", &[]);
    w.expect_members("Laptop", &[]);
    w.expect_members("Tablet", &[]);
}

// ======================================================================
// 3. Random user-action sequences
// ======================================================================

fn random_sequence(seed: u64, trace: Rc<RefCell<Vec<String>>>) -> Vec<(String, String)> {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut w = random_world(&mut rng, seed, trace);
    for _ in 0..rng.random_range(30..80) {
        random_step(&mut w, &mut rng);
    }
    w.settle();
    w.check_strangers();
    w.check_converged();
    if !w.strict() {
        let spread = fmt_skew(w.spread() as i64);
        w.notes.push(("clock spread over 24h".into(), spread));
    }
    std::mem::take(&mut w.notes)
}

#[test]
fn random_user_sequences() {
    let start = Instant::now();
    let seeds = seeds(runs());
    // kind -> (count, first seed, first description)
    let mut notes: BTreeMap<String, (u64, u64, String)> = BTreeMap::new();
    // With FERRYBEAM_SIM_KEEP_GOING, failures are counted by kind instead of
    // stopping at the first one (to see how many seeds a problem affects).
    let keep_going = std::env::var("FERRYBEAM_SIM_KEEP_GOING").is_ok();
    let mut failures: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for &seed in &seeds {
        let got = if keep_going {
            let r = catch_unwind(AssertUnwindSafe(|| {
                run_seed(seed, "random_user_sequences", |t| random_sequence(seed, t))
            }));
            match r {
                Ok(v) => v,
                Err(e) => {
                    let text = panic_text(&*e);
                    let line = text.lines().nth(1).unwrap_or("?").to_string();
                    let kind = line.split(": ").nth(1).unwrap_or(&line).to_string();
                    println!("  failed seed {seed}: {line}");
                    failures.entry(kind).or_insert((0, seed)).0 += 1;
                    continue;
                }
            }
        } else {
            run_seed(seed, "random_user_sequences", |t| random_sequence(seed, t))
        };
        for (kind, msg) in got {
            let e = notes.entry(kind).or_insert((0, seed, msg));
            e.0 += 1;
        }
    }
    println!(
        "random_user_sequences: {} sequences in {:.1}s",
        seeds.len(),
        start.elapsed().as_secs_f64()
    );
    for (kind, (count, seed, msg)) in &notes {
        println!("  note {kind}: {count} (first: seed {seed}: {msg})");
    }
    for (kind, (count, seed)) in &failures {
        println!("  FAILED {kind}: {count} (first: seed {seed})");
    }
    assert!(failures.is_empty(), "some sequences failed");
}
