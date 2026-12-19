//! Random worlds and random user-level actions.

use std::cell::RefCell;
use std::rc::Rc;

use rand::rngs::StdRng;
use rand::RngExt;

use crate::world::*;

const LABELS: [&str; 5] = ["A", "B", "C", "D", "E"];

/// Clock error of one device: mostly a few seconds, occasionally hours,
/// rarely more than the 24 h acceptance window.
pub fn random_skew(rng: &mut StdRng) -> i64 {
    let roll = rng.random_range(0..100);
    let mag = if roll < 85 {
        rng.random_range(0..5 * SEC)
    } else if roll < 97 {
        rng.random_range(HOUR..6 * HOUR)
    } else {
        rng.random_range(25 * HOUR..30 * HOUR)
    };
    if rng.random_bool(0.5) {
        mag as i64
    } else {
        -(mag as i64)
    }
}

/// 3–5 devices with random clocks, plus one stranger.
pub fn random_world(rng: &mut StdRng, seed: u64, trace: Rc<RefCell<Vec<String>>>) -> World {
    let mut w = World::new(seed, trace);
    w.mail_delay_max = 5 * MIN;
    let n = rng.random_range(3..=5);
    for l in &LABELS[..n] {
        let skew = random_skew(rng);
        w.add_device(l, skew, false);
    }
    w.add_stranger();
    let clocks: Vec<String> = w
        .devs
        .iter()
        .map(|d| format!("{} {}", d.label, fmt_skew(d.skew)))
        .collect();
    w.log(format!("world: {}", clocks.join(", ")));
    w
}

fn group(w: &World) -> Vec<usize> {
    (0..w.devs.len()).filter(|&i| !w.devs[i].stranger).collect()
}

fn pick<T: Copy>(rng: &mut StdRng, v: &[T]) -> Option<T> {
    if v.is_empty() {
        None
    } else {
        Some(v[rng.random_range(0..v.len())])
    }
}

pub fn random_advance(rng: &mut StdRng) -> u64 {
    let roll = rng.random_range(0..100);
    if roll < 70 {
        rng.random_range(SEC..2 * MIN)
    } else if roll < 90 {
        rng.random_range(MIN..HOUR)
    } else if roll < 98 {
        rng.random_range(HOUR..12 * HOUR)
    } else {
        rng.random_range(DAY..4 * DAY)
    }
}

/// One random user-level action, followed by the always-on checks.
pub fn random_step(w: &mut World, rng: &mut StdRng) {
    // Real actions are never in the same millisecond; not traced.
    w.t += rng.random_range(20..3000);
    let g = group(w);
    let stranger = (0..w.devs.len()).find(|&i| w.devs[i].stranger);
    let roll = rng.random_range(0..100);
    match roll {
        // pair: any direction, any combination of groups
        0..=17 => {
            let mut cands = Vec::new();
            for &j in &g {
                for &h in &g {
                    if w.can_pair(j, h) {
                        cands.push((j, h));
                    }
                }
            }
            match pick(rng, &cands) {
                Some((j, h)) => {
                    let stop = match rng.random_range(0..10) {
                        0 => Stop::After3,
                        1 => Stop::After4,
                        _ => Stop::No,
                    };
                    w.pair(j, h, stop);
                }
                None => w.advance(random_advance(rng)),
            }
        }
        18..=24 => {
            let cands: Vec<usize> = g
                .iter()
                .copied()
                .filter(|&i| !w.members(i).is_empty())
                .collect();
            if let Some(by) = pick(rng, &cands) {
                let ms = w.members(by);
                let target = ms[rng.random_range(0..ms.len())];
                w.remove(by, target);
            }
        }
        25..=26 => {
            let cands: Vec<usize> = g
                .iter()
                .copied()
                .filter(|&i| !w.members(i).is_empty())
                .collect();
            if let Some(by) = pick(rng, &cands) {
                w.leave(by);
            }
        }
        27..=28 => {
            if let Some(i) = pick(rng, &g) {
                let skew = random_skew(rng);
                w.wipe(i, skew);
            }
        }
        29..=38 => {
            if let Some(i) = pick(rng, &g) {
                // Devices spend roughly a third of the time offline.
                let on = if w.devs[i].online {
                    rng.random_bool(0.4)
                } else {
                    rng.random_bool(0.9)
                };
                if on != w.devs[i].online {
                    w.set_online(i, on);
                }
            }
        }
        39..=45 => {
            if let (Some(a), Some(b)) = (pick(rng, &g), pick(rng, &g)) {
                if a != b {
                    let on = !w.ble_link(a, b);
                    w.set_ble(a, b, on);
                }
            }
        }
        46..=67 => {
            let mut cands = Vec::new();
            for &a in &g {
                for m in w.members(a) {
                    if let Some(b) = w.slot_of(&m) {
                        if w.can_dial(a, b) {
                            cands.push((a, b));
                        }
                    }
                }
            }
            match pick(rng, &cands) {
                Some((a, b)) => {
                    let (ca, cb) = w.session(a, b, "connect");
                    if ca {
                        w.propagate(a);
                    }
                    if cb {
                        w.propagate(b);
                    }
                }
                None => {
                    w.deliver_mail();
                }
            }
        }
        68..=75 => {
            w.log("mailbox: fetch".into());
            w.deliver_mail();
        }
        76..=78 => {
            if let Some(i) = pick(rng, &g) {
                let name = format!("{}-{}", w.devs[i].label, rng.random_range(0..1000));
                w.rename(i, &name);
            }
        }
        79..=92 => {
            let d = random_advance(rng);
            w.advance(d);
        }
        93..=98 => {
            if let (Some(s), Some(target)) = (stranger, pick(rng, &g)) {
                let tid = w.devs[target].id;
                match rng.random_range(0..3) {
                    0 => w.stranger_fake(s, tid),
                    1 => w.stranger_mail(s, tid),
                    _ => {
                        if w.devs[target].online {
                            w.session(s, target, "stranger");
                        }
                    }
                }
            }
        }
        _ => {
            if let Some(i) = pick(rng, &g) {
                let skew = random_skew(rng);
                w.set_skew(i, skew);
            }
        }
    }
    w.check_strangers();
    w.collect_now();
}
