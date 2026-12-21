// SPDX-License-Identifier: Apache-2.0
//! Choose pins. A part says which of its pins can do a job, a net asks for one
//! of them, and here each gets the pin that is easiest to route.
use crate::{
    board::{self, add, dist, rotate, Shape},
    geometry,
    lang::{Design, Pin, Pt},
    route,
};
use anyhow::{ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet};

/// A place in a net that asks for a pin.
struct Slot {
    net: usize,
    entry: usize,
    part: String,
    pool: String,
    pins: Vec<Pin>,
}
pub struct Pools {
    slots: Vec<Slot>,
    /// Pins of pools that nothing else in the source uses, by part.
    spare: BTreeSet<(String, String)>,
    /// How many pins the source itself marks as unused.
    unused: usize,
}
type Choice = Vec<usize>;
/// What a via and two crossing nets cost, as a length of track.
const VIA: i64 = 3_000_000;
const CROSSING: f64 = 6e6;
/// How many choices are routed.
const TRIES: usize = 24;

pub fn find(d: &Design) -> Result<Pools> {
    let mut slots = vec![];
    let mut taken = BTreeSet::new();
    let kinds: BTreeMap<_, _> = d.top.uses.iter().map(|(n, t, _)| (n, t)).collect();
    let entries = d.top.nets.iter().enumerate().flat_map(|(i, n)| {
        n.pins
            .iter()
            .enumerate()
            .map(move |(k, p)| (Some((i, k)), p))
    });
    for (at, key) in entries.chain(d.top.unused.iter().map(|u| (None, &u.0))) {
        let Some((name, pin)) = key.rsplit_once('.') else {
            continue;
        };
        let part = kinds.get(&name.to_string()).and_then(|t| d.parts.get(*t));
        let Some(part) = part else { continue };
        if let Some(q) = part.pins.iter().find(|q| q.num == pin || q.alias == pin) {
            taken.insert((name.to_string(), q.num.clone()));
            continue;
        }
        if let (Some(pool), Some((net, entry))) = (part.pools.get(pin), at) {
            slots.push(Slot {
                net,
                entry,
                part: name.into(),
                pool: pin.into(),
                pins: pool.clone(),
            })
        }
    }
    for s in &mut slots {
        s.pins
            .retain(|q| !taken.contains(&(s.part.clone(), q.num.clone())));
    }
    let spare = slots
        .iter()
        .map(|s| &s.part)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .flat_map(|name| {
            let pools = &d.parts[kinds[name]].pools;
            pools
                .values()
                .flatten()
                .map(|q| (name.clone(), q.num.clone()))
        })
        .filter(|k| !taken.contains(k))
        .collect();
    let p = Pools {
        slots,
        spare,
        unused: d.top.unused.len(),
    };
    if !p.slots.is_empty() {
        p.first()?;
    }
    Ok(p)
}

impl Pools {
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
    fn key(&self, i: usize, k: usize) -> (&str, &str) {
        (&self.slots[i].part, &self.slots[i].pins[k].num)
    }
    /// Give slot `i` a pin, moving others along if that is what it takes.
    fn seat(
        &self,
        i: usize,
        by: &mut BTreeMap<(String, String), usize>,
        c: &mut [usize],
        seen: &mut BTreeSet<(String, String)>,
    ) -> bool {
        for k in 0..self.slots[i].pins.len() {
            let (a, b) = self.key(i, k);
            let key = (a.to_string(), b.to_string());
            if !seen.insert(key.clone()) {
                continue;
            }
            let other = by.get(&key).copied();
            if other.is_none_or(|o| self.seat(o, by, c, seen)) {
                by.insert(key, i);
                c[i] = k;
                return true;
            }
        }
        false
    }
    /// Any choice that gives each slot its own pin.
    fn first(&self) -> Result<Choice> {
        let mut c = vec![0; self.slots.len()];
        let mut by = BTreeMap::new();
        for (i, s) in self.slots.iter().enumerate() {
            ensure!(
                self.seat(i, &mut by, &mut c, &mut BTreeSet::new()),
                "{}.{} has no pin left for all nets that ask for one",
                s.part,
                s.pool
            )
        }
        Ok(c)
    }
    /// Write a choice into the design, as if the source had named the pins.
    fn put(&self, d: &mut Design, c: &Choice) {
        d.chosen.clear();
        d.top.unused.truncate(self.unused);
        let mut left = self.spare.clone();
        for (s, &k) in self.slots.iter().zip(c) {
            let q = &s.pins[k];
            let key = format!("{}.{}", s.part, q.num);
            left.remove(&(s.part.clone(), q.num.clone()));
            d.top.nets[s.net].pins[s.entry] = key.clone();
            d.chosen.insert(key, q.clone());
        }
        for (part, pin) in left {
            d.top.unused.push((format!("{part}.{pin}"), LEFT.into()))
        }
    }
    /// Before parts are placed, any choice will do.
    pub fn start(&self, d: &mut Design) -> Result<()> {
        if !self.is_empty() {
            self.put(d, &self.first()?)
        }
        Ok(())
    }
    /// Route the most promising choices, and keep the best.
    pub fn solve(&self, d: &mut Design) -> Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let tries = self.promising(d)?;
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(tries.len());
        let mut results: Vec<(usize, Result<i64>)> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..workers)
                .map(|w| {
                    let (tries, mut d) = (&tries, d.clone());
                    s.spawn(move || {
                        let mut out = vec![];
                        for i in (w..tries.len()).step_by(workers) {
                            self.put(&mut d, &tries[i]);
                            out.push((i, cost(&d)))
                        }
                        out
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("a router stopped"))
                .collect()
        });
        // The same board every time, whatever the threads do.
        results.sort_by_key(|r| r.0);
        let best = results
            .iter()
            .filter_map(|(i, r)| r.as_ref().ok().map(|c| (*c, *i)))
            .min();
        // If none works, the first says why when it is built.
        self.put(d, &tries[best.map_or(0, |b| b.1)]);
        Ok(())
    }
    /// Choices with short, uncrossed connections, the best first.
    fn promising(&self, d: &Design) -> Result<Vec<Choice>> {
        let spot = |key: &str| -> Option<Pt> {
            let (name, pin) = key.rsplit_once('.')?;
            let ty = &d.top.uses.iter().find(|u| u.0 == name)?.1;
            let part = d.parts.get(ty)?;
            let &(at, rot) = d.top.places.get(name)?;
            let q = part.pins.iter().find(|q| q.num == pin || q.alias == pin)?;
            let pad = part.pads.iter().find(|a| a.num == q.num)?;
            Some(add(at, rotate(pad.at, rot)))
        };
        let asked: BTreeSet<_> = self.slots.iter().map(|s| (s.net, s.entry)).collect();
        // Where each slot has to go: the other pins of its net.
        let ends: Vec<Vec<Pt>> = self
            .slots
            .iter()
            .map(|s| {
                let pins = d.top.nets[s.net].pins.iter().enumerate();
                pins.filter(|(k, _)| !asked.contains(&(s.net, *k)))
                    .filter_map(|(_, p)| spot(p))
                    .collect()
            })
            .collect();
        let from: Vec<Vec<Pt>> = self
            .slots
            .iter()
            .map(|s| {
                s.pins
                    .iter()
                    .map(|q| spot(&format!("{}.{}", s.part, q.num)).context("part not placed"))
                    .collect()
            })
            .collect::<Result<_>>()?;
        let line = |i: usize, k: usize| {
            let a = from[i][k];
            ends[i].iter().min_by_key(|e| dist(a, **e)).map(|e| (a, *e))
        };
        let score = |c: &Choice| -> f64 {
            let lines: Vec<_> = c.iter().enumerate().map(|(i, &k)| line(i, k)).collect();
            let mut sum = 0.0;
            for (i, l) in lines.iter().enumerate() {
                let Some(l) = l else { continue };
                sum += (dist(l.0, l.1) as f64).sqrt();
                for m in lines[..i].iter().flatten() {
                    if crosses(*l, *m) {
                        sum += CROSSING
                    }
                }
            }
            sum
        };
        let mut found: BTreeMap<Choice, u64> = BTreeMap::new();
        let mut random = 0x9e37_79b9_7f4a_7c15u64;
        let mut dice = move |n: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % n as u64) as usize
        };
        let start = self.first()?;
        for round in 0..60 {
            let mut c = start.clone();
            // Begin somewhere else each time, then only go down.
            for _ in 0..round * 4 {
                let i = dice(c.len());
                let k = dice(self.slots[i].pins.len());
                if let Some(n) = self.moved(&c, i, k) {
                    c = n
                }
            }
            let mut now = score(&c);
            loop {
                let mut better = None;
                for i in 0..c.len() {
                    for k in 0..self.slots[i].pins.len() {
                        let Some(n) = self.moved(&c, i, k) else {
                            continue;
                        };
                        let s = score(&n);
                        found.entry(n.clone()).or_insert(s as u64);
                        if s + 1.0 < now {
                            now = s;
                            better = Some(n)
                        }
                    }
                }
                match better {
                    Some(n) => c = n,
                    None => break,
                }
            }
            found.insert(c.clone(), score(&c) as u64);
            if found.len() > 20_000 {
                break;
            }
        }
        let mut all: Vec<_> = found.into_iter().map(|(c, s)| (s, c)).collect();
        all.sort();
        Ok(all.into_iter().take(TRIES).map(|x| x.1).collect())
    }
    /// Slot `i` with its pin `k`. Whoever had that pin gets the old one.
    fn moved(&self, c: &Choice, i: usize, k: usize) -> Option<Choice> {
        if c[i] == k {
            return None;
        }
        let mut n = c.clone();
        n[i] = k;
        let key = self.key(i, k);
        if let Some(o) = (0..c.len()).find(|&o| o != i && self.key(o, c[o]) == key) {
            let old = self.key(i, c[i]);
            n[o] = (0..self.slots[o].pins.len()).find(|&j| self.key(o, j) == old)?
        }
        Some(n)
    }
}
/// The reason that pins get which no net asked for.
const LEFT: &str = "Not chosen from its pool";

fn crosses(a: (Pt, Pt), b: (Pt, Pt)) -> bool {
    let side = |p: Pt, q: Pt, r: Pt| {
        let v = i128::from(q.0 - p.0) * i128::from(r.1 - p.1)
            - i128::from(q.1 - p.1) * i128::from(r.0 - p.0);
        v.signum()
    };
    side(a.0, a.1, b.0) * side(a.0, a.1, b.1) < 0 && side(b.0, b.1, a.0) * side(b.0, b.1, a.1) < 0
}
/// Length of the tracks that the router draws, and its vias.
fn cost(d: &Design) -> Result<i64> {
    let mut b = board::elaborate(d)?;
    geometry::physical(&b)?;
    let start = b.features.len();
    route::solve(&mut b)?;
    geometry::physical(&b)?;
    let mut sum = 0;
    for f in &b.features[start..] {
        match &f.shape {
            Shape::Trace(p) => {
                sum += p
                    .windows(2)
                    .map(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs())
                    .sum::<i64>()
            }
            Shape::Via => sum += VIA,
            _ => {}
        }
    }
    Ok(sum)
}
/// Which pin each net got, to be printed.
pub fn told(d: &Design) -> String {
    let mut s = vec![];
    for n in &d.top.nets {
        for p in &n.pins {
            if let Some(q) = d.chosen.get(p) {
                s.push(format!(
                    "{} {}.{}",
                    n.name,
                    p.rsplit_once('.').unwrap().0,
                    q.alias
                ))
            }
        }
    }
    if s.is_empty() {
        return String::new();
    }
    format!(" · pins: {}", s.join(", "))
}
