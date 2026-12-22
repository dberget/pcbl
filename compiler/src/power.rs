// SPDX-License-Identifier: Apache-2.0
//! Currents, heat and loads in the worst case.
//!
//! A net with a known voltage may be anywhere in its range. The nets between are
//! bounded from both sides: each bound starts at the ends of all voltages, and only
//! moves inwards as far as Kirchhoff's law allows with the most helpful neighbours
//! and tolerances. So a bound can be too wide, but not too narrow, also if the
//! rounds run out. For parts in one line it is exact.
use crate::{
    board::Board,
    diagnostics::Diagnostics,
    explain::{decimal, pin},
    lang::Range,
};
use anyhow::{bail, Context, Result};
use std::{collections::BTreeMap, fmt::Write};

/// More than anything here. Nothing limits it.
pub const NONE: i128 = 1 << 100;
/// A billion volts. What gets there is not limited by anything on the board.
const HUGE: i128 = 1 << 50;
/// If the value of a resistor does not say it, in percent.
const TOLERANCE: i64 = 5;
const ROUNDS: usize = 400;

struct Element {
    part: usize,
    /// From the first to the second, as an LED conducts.
    ends: [usize; 2],
    /// Milliohms, for a resistor.
    ohms: Option<(i128, i128)>,
    /// Microvolts lost while it conducts.
    drop: (i128, i128),
    both: bool,
}
pub struct Report {
    pub table: String,
    /// Nanoamperes out of each net, or why that is not known.
    pub loads: Vec<Result<i128, String>>,
    /// The most that one track of each net may have to carry, if it is known.
    pub tracks: Vec<Option<i128>>,
}

/// How wide a track has to be to get at most 10 °C warmer, for copper of 35 um on an
/// outer layer: IPC-2221, I = 0.048 dT^0.44 A^0.725. In nanoamperes and nanometres.
const WIDTHS: [(i128, i128); 16] = [
    (0, 0),
    (100_000_000, 13_000),
    (250_000_000, 45_000),
    (500_000_000, 116_000),
    (1_000_000_000, 301_000),
    (1_500_000_000, 526_000),
    (2_000_000_000, 782_000),
    (3_000_000_000, 1_368_000),
    (4_000_000_000, 2_033_000),
    (6_000_000_000, 3_557_000),
    (8_000_000_000, 5_289_000),
    (10_000_000_000, 7_195_000),
    (15_000_000_000, 12_586_000),
    (20_000_000_000, 18_716_000),
    (25_000_000_000, 25_462_000),
    (30_000_000_000, 32_741_000),
];
/// Straight lines between the points of the table are never below the curve. Inner
/// layers cool half as well, so a board that has them needs 2.61 times the width.
pub fn width(amps: i128, layers: usize) -> Option<i64> {
    let k = WIDTHS.iter().position(|w| w.0 >= amps)?;
    let (b, y) = WIDTHS[k];
    let w = if k == 0 {
        0
    } else {
        let (a, x) = WIDTHS[k - 1];
        x + up((amps - a) * (y - x), b - a)
    };
    let w = if layers > 2 { up(w * 261, 100) } else { w };
    i64::try_from(w).ok()
}
pub fn milliamps(v: i128) -> String {
    told(v, "mA")
}

/// 4k7, 4.7k, 470, 0R1 and 4.7 kOhm in milliohms, with the tolerance around them.
fn ohms(value: &str) -> Option<(i128, i128)> {
    let mut words = value.split_whitespace();
    let word = words.next()?;
    let scale = |c: char| match c {
        'm' => Some(1),
        'R' | 'r' | 'Ω' => Some(1000),
        'k' | 'K' => Some(1_000_000),
        'M' => Some(1_000_000_000),
        _ => None,
    };
    let word = word.trim_end_matches("Ohm").trim_end_matches("ohm");
    let (digits, by) = match word.find(|c| scale(c).is_some()) {
        None => (word.to_string(), 1000),
        Some(i) => {
            let c = word[i..].chars().next()?;
            let rest = word[i + c.len_utf8()..].trim_end_matches(['Ω', 'R']);
            let head = &word[..i];
            let text = if rest.is_empty() {
                head.to_string()
            } else {
                format!("{head}.{rest}")
            };
            (text, scale(c)?)
        }
    };
    let by = match words.next() {
        Some("mOhm") if by == 1000 => 1,
        Some("kOhm") => by * 1000,
        Some("MOhm") => by * 1_000_000,
        Some("Ohm" | "Ω") => by,
        // Better no value than a wrong one.
        Some(w) if w.to_lowercase().ends_with("ohm") || w.ends_with('Ω') => return None,
        _ => by,
    };
    let (whole, part) = digits.split_once('.').unwrap_or((&digits, ""));
    let good = |s: &str| s.len() <= 9 && s.chars().all(|c| c.is_ascii_digit());
    if whole.is_empty() || !good(whole) || !good(part) {
        return None;
    }
    let ten = 10i128.pow(part.len() as u32);
    let r = format!("{whole}{part}").parse::<i128>().ok()? * by;
    let near = value
        .split_whitespace()
        .find_map(|w| w.strip_suffix('%'))
        .map(|w| w.trim_start_matches(['±', '+', '-']))
        .and_then(|w| crate::lang::scaled(w, 1000).ok())
        .unwrap_or(TOLERANCE * 1000);
    let near = i128::from(near);
    let all = ten * 100_000;
    let low = r * (100_000 - near).max(0) / all;
    // Without resistance it is a wire, which this cannot count.
    (low > 0).then(|| (low, (r * (100_000 + near) + all - 1) / all))
}

fn up(a: i128, b: i128) -> i128 {
    -(-a).div_euclid(b)
}
/// Microvolts over milliohms in nanoamperes, never too little.
fn amps(v: i128, r: i128) -> i128 {
    up(v * 1_000_000, r)
}
/// Nanowatts from microvolts and nanoamperes, never too little.
fn watts(v: i128, i: i128) -> i128 {
    if v == 0 || i == 0 {
        0
    } else if v >= HUGE || i >= NONE {
        NONE
    } else {
        v.checked_mul(i)
            .map_or(NONE, |w| up(w, 1_000_000).min(NONE))
    }
}
fn told(v: i128, unit: &str) -> String {
    if v >= NONE {
        return "no limit".into();
    }
    // Rounded up, so that a refusal never shows two equal numbers.
    let v = if v % 1000 == 0 {
        v
    } else {
        v / 1000 * 1000 + 1000
    };
    format!("{} {unit}", decimal(v, 6))
}

struct Solver {
    parts: Vec<Element>,
    /// What each net touches.
    at: Vec<Vec<usize>>,
    free: Vec<bool>,
    low: Vec<i128>,
    high: Vec<i128>,
    /// The most through each part, forwards and backwards.
    most: Vec<[i128; 2]>,
}
impl Solver {
    /// The highest voltage that a free net can have if its neighbours are at `limit`.
    /// Seen upside down, this also gives the lowest.
    fn reach(&self, n: usize, limit: &[i128], flip: bool, floor: i128) -> i128 {
        let can = |v: i128| {
            let mut sum = 0i128;
            for &e in &self.at[n] {
                let e = &self.parts[e];
                let into = (e.ends[1] == n) != flip;
                let other = limit[e.ends[usize::from(e.ends[0] == n)]];
                if let Some((lo, hi)) = e.ohms {
                    let d = other - v;
                    sum = sum.saturating_add(amps(d, if d > 0 { lo } else { hi }))
                } else if into || e.both {
                    if v <= other - e.drop.0 {
                        return true;
                    }
                } else if v > other + e.drop.1 {
                    sum = sum.saturating_sub(NONE)
                }
            }
            sum >= 0
        };
        let (mut a, mut b) = (floor, limit[n]);
        if can(b) {
            return b;
        }
        while b - a > 1 {
            let m = a + (b - a) / 2;
            if can(m) {
                a = m
            } else {
                b = m
            }
        }
        b
    }
    fn solve(&mut self) {
        let turn = |v: &[i128]| v.iter().map(|x| -x).collect::<Vec<_>>();
        for flip in [false, true] {
            let mut limit = if flip {
                turn(&self.low)
            } else {
                self.high.clone()
            };
            let floors = if flip {
                turn(&self.high)
            } else {
                self.low.clone()
            };
            for _ in 0..ROUNDS {
                let mut same = true;
                for n in (0..limit.len()).filter(|&n| self.free[n]) {
                    let v = self.reach(n, &limit, flip, floors[n]);
                    same &= v == limit[n];
                    limit[n] = v
                }
                if same {
                    break;
                }
            }
            if flip {
                self.low = turn(&limit)
            } else {
                self.high = limit
            }
        }
        for v in &mut self.high {
            if *v > HUGE {
                *v = NONE
            }
        }
        for v in &mut self.low {
            if *v < -HUGE {
                *v = -NONE
            }
        }
        self.most = (0..self.parts.len())
            .map(|i| [self.through(i, 0), self.through(i, 1)])
            .collect();
        // What goes through a part also has to get to it.
        for _ in 0..8 {
            for n in (0..self.free.len()).filter(|&n| self.free[n]) {
                for &e in &self.at[n] {
                    for out in 0..2 {
                        // Direction 0 leaves the first end.
                        let sum = |leaves: bool| {
                            self.at[n]
                                .iter()
                                .filter(|&&k| k != e)
                                .map(|&k| {
                                    let first = self.parts[k].ends[0] == n;
                                    self.most[k][usize::from(first != leaves)]
                                })
                                .sum::<i128>()
                        };
                        let leaves = (self.parts[e].ends[0] == n) == (out == 0);
                        let m = sum(!leaves);
                        self.most[e][out] = self.most[e][out].min(m)
                    }
                }
            }
        }
    }
    /// By its own voltages, and by those at the ends of the line that it is in.
    fn through(&self, i: usize, back: usize) -> i128 {
        let e = &self.parts[i];
        if e.ohms.is_none() && back == 1 && !e.both {
            return 0;
        }
        let limit = |from: usize, to: usize, drop: i128, r: i128| {
            let v = self.high[from] - self.low[to] - drop;
            if v <= 0 {
                0
            } else if r == 0 || v >= HUGE {
                NONE
            } else {
                amps(v, r)
            }
        };
        let cost = |e: &Element| (e.drop.0, e.ohms.map_or(0, |r| r.0));
        let (mut drop, mut r) = cost(e);
        let (from, to) = (e.ends[back], e.ends[1 - back]);
        let own = limit(from, to, drop, r);
        let mut line = [from, to];
        for (side, end) in line.iter_mut().enumerate() {
            let mut last = i;
            // A ring has no ends. No line is longer than all parts.
            for _ in 0..self.parts.len() {
                let [a, b] = self.at[*end][..] else { break };
                if !self.free[*end] {
                    break;
                }
                let k = if a == last { b } else { a };
                let next = &self.parts[k];
                if k == i {
                    break;
                }
                // Backwards through a diode nothing flows.
                if next.ohms.is_none() && !next.both && next.ends[1 - side] != *end {
                    return 0;
                }
                let (d, q) = cost(next);
                (drop, r) = (drop + d, r + q);
                *end = next.ends[usize::from(next.ends[0] == *end)];
                last = k
            }
        }
        own.min(limit(line[0], line[1], drop, r))
    }
    /// Into the parts at a net, or out of them.
    fn flow(&self, n: usize, out: bool) -> i128 {
        self.at[n]
            .iter()
            .map(|&k| self.most[k][usize::from((self.parts[k].ends[0] == n) != out)])
            .sum::<i128>()
            .min(NONE)
    }
}

/// Whether a design says anything that this could check.
fn asked(b: &Board) -> bool {
    let pins = b.pins.iter().map(|p| &p.pin);
    let parts = b.instances.iter().map(|p| &b.d.parts[&p.ty]);
    pins.clone()
        .any(|p| p.most.is_some() || p.draws.is_some() || p.from.is_some())
        || parts
            .clone()
            .any(|p| p.current.is_some() || p.power.is_some() || p.drops.is_some())
        || b.d.top.nets.iter().any(|n| n.most.is_some())
}

fn solver(b: &Board, rails: &[Option<Range>]) -> Result<Solver> {
    let n = b.names.len();
    let mut parts = vec![];
    let mut loose = vec![false; n];
    let mut wild = vec![false; n];
    let mut pins = vec![vec![]; b.instances.len()];
    for (i, p) in b.pins.iter().enumerate() {
        pins[p.part].push(i)
    }
    for (i, inst) in b.instances.iter().enumerate() {
        let part = &b.d.parts[&inst.ty];
        let nets: Vec<_> = pins[i].iter().map(|&q| b.pins[q].net).collect();
        let two = pins[i].len() == 2;
        match part.kind.as_str() {
            // Behind a net that moves, a capacitor lifts the other end with it.
            "capacitor" => {
                let still = |n: usize| {
                    rails[n] == Some((0, 0))
                        || rails[n].is_some()
                            && b.pins
                                .iter()
                                .any(|p| p.net == n && p.reason == 0 && p.pin.dir == "Power")
                };
                if nets.iter().filter(|&&n| !still(n)).count() > 1
                    || nets.iter().any(|&n| rails[n].is_some() && !still(n))
                {
                    nets.iter().for_each(|&n| wild[n] = true)
                }
            }
            "resistor" if two => match ohms(&inst.value) {
                Some(r) => parts.push(Element {
                    part: i,
                    ends: [nets[0], nets[1]],
                    ohms: Some(r),
                    drop: (0, 0),
                    both: true,
                }),
                None => nets.iter().for_each(|&n| wild[n] = true),
            },
            "led" | "diode" if two => {
                let end = |names: &[&str]| {
                    pins[i].iter().position(|&q| {
                        let p = &b.pins[q].pin;
                        [&p.num, &p.alias]
                            .iter()
                            .any(|s| names.contains(&s.to_uppercase().as_str()))
                    })
                };
                let (a, k) = (end(&["A", "ANODE"]), end(&["K", "C", "CATHODE", "KATHODE"]));
                let (first, both) = match (a, k) {
                    (Some(a), Some(k)) if a != k => (a, false),
                    _ => (0, true),
                };
                let drop = part.drops.map_or((0, NONE), |d| (d.0.into(), d.1.into()));
                parts.push(Element {
                    part: i,
                    ends: [nets[first], nets[1 - first]],
                    ohms: None,
                    drop,
                    both,
                })
            }
            // Energy in a coil can lift a net above every supply.
            "inductor" => nets.iter().for_each(|&n| wild[n] = true),
            _ => {
                for &q in &pins[i] {
                    let p = &b.pins[q].pin;
                    if p.dir != "Input" || p.draws.is_some() {
                        loose[b.pins[q].net] = true
                    }
                }
            }
        }
    }
    // Any net that current from there can reach may be as high.
    loop {
        let mut same = true;
        for e in &parts {
            let [p, q] = e.ends;
            for (p, q) in [(p, q), (q, p)] {
                if wild[p] && rails[p].is_none() && rails[q].is_none() && !wild[q] {
                    wild[q] = true;
                    same = false
                }
            }
        }
        if same {
            break;
        }
    }
    let known = || rails.iter().flatten();
    let bottom = known().map(|v| v.0).min().unwrap_or(0).into();
    let top = known().map(|v| v.1).max().unwrap_or(0).into();
    let mut s = Solver {
        at: vec![vec![]; n],
        free: vec![false; n],
        low: vec![bottom; n],
        high: vec![top; n],
        most: vec![],
        parts,
    };
    for (i, e) in s.parts.iter().enumerate() {
        if e.ends[0] != e.ends[1] {
            e.ends.iter().for_each(|&k| s.at[k].push(i))
        }
    }
    for k in 0..n {
        if let Some((lo, hi)) = rails[k] {
            (s.low[k], s.high[k]) = (lo.into(), hi.into())
        } else if wild[k] || known().next().is_none() {
            (s.low[k], s.high[k]) = (-NONE, NONE)
        } else {
            // A chip or a plug may hold it at any voltage that the board has.
            s.free[k] = !loose[k]
        }
    }
    s.solve();
    Ok(s)
}

struct Loads<'a> {
    b: &'a Board<'a>,
    s: &'a Solver,
    rails: &'a [Option<Range>],
    /// What each net may have lost at the far end of a cable.
    fall: &'a [i128],
    on: Vec<Vec<usize>>,
    done: BTreeMap<usize, Result<i128, String>>,
}
impl Loads<'_> {
    /// All that a net has to supply, with what goes on through regulators and
    /// outputs of chips.
    fn of(&mut self, n: usize) -> Result<i128, String> {
        if let Some(v) = self.done.get(&n) {
            return v.clone();
        }
        let b = self.b;
        self.done.insert(
            n,
            Err(format!(
                "the supply of net {} depends on itself",
                b.names[n]
            )),
        );
        let v = self.sum(n);
        self.done.insert(n, v.clone());
        v
    }
    fn sum(&mut self, n: usize) -> Result<i128, String> {
        let b = self.b;
        let mut sum = self.s.flow(n, true);
        for q in self.on[n].clone() {
            let t = &b.pins[q];
            let own = &t.pin;
            if t.reason != 0 || own.drives.is_some() && own.dir == "Power" {
                continue;
            }
            match own.draws {
                Some(i) => sum += i128::from(i),
                None if own.dir == "Power" => {
                    return Err(format!(
                        "how much {} takes is not known. Add draws to that pin, as in draws 10 mA",
                        pin(b, q)
                    ))
                }
                None => {}
            }
            if own.dir != "Power" {
                continue;
            }
            for (i, p) in b.pins.iter().enumerate() {
                if p.part != t.part || p.reason != 0 || p.net == n {
                    continue;
                }
                let is = |name: &String| *name == own.num || *name == own.alias;
                if p.pin.dir == "Power" {
                    match &p.pin.from {
                        Some((input, share)) if is(input) => {
                            let load = self.of(p.net)?;
                            sum += match share {
                                None => load,
                                Some(_) if load >= NONE => NONE,
                                Some(share) => {
                                    // The same power at a lower voltage is more current.
                                    let low = self.rails[n].map_or(0, |v| v.0.into())
 - self.fall.get(n).copied().unwrap_or(0);
                                    let high = self.rails[p.net].map_or(0, |v| v.0.abs().max(v.1.abs()));
                                    if low <= 0 && self.fall.get(n).is_some_and(|f| *f > 0) {
    return Err(format!(
        "nothing is left of net {} after the cable. Its regulator takes more current as the voltage falls, and then the cable loses more",
        b.names[n]
    ));
}
if low <= 0 || high <= 0 {
                                        return Err(format!(
                                            "the voltages of {} and {} have to be known, and the lowest of {} above 0 V",
 b.names[n], b.names[p.net], b.names[n]
                                        ));
                                    }
                                    load.checked_mul(i128::from(high) * 100_000)
                                        .map_or(NONE, |v| up(v, low * i128::from(*share)))
                                }
                            }
                        }
                        None if p.pin.drives.is_some() => {
                            return Err(format!(
                                "{} does not say which input it comes from. Add it to that pin, as in from VIN, or from VIN at 85% if it switches",
                                pin(b, i)
                            ))
                        }
                        _ => {}
                    }
                } else if matches!(p.pin.dir.as_str(), "Output" | "Bidirectional") {
                    let limits = p.pin.drives.as_ref().or(p.pin.accepts.as_ref());
                    let supply = limits.and_then(|l| l.1.pin.as_ref());
                    // An output passes on what its supply gives it.
                    if supply.map_or(self.rails[n] != Some((0, 0)), is) {
                        sum += self.signal(i)?.0
                    }
                }
            }
        }
        Ok(sum.min(NONE))
    }
    /// What one pin has to give to its net, or to take from it.
    fn signal(&mut self, me: usize) -> Result<(i128, i128), String> {
        let b = self.b;
        let n = b.pins[me].net;
        if self.on[n]
            .iter()
            .any(|&q| q != me && b.pins[q].pin.dir == "Power")
        {
            // Tied to a supply it gives nothing, unless it is that supply.
            return Ok(if b.pins[me].pin.drives.is_some() {
                (self.of(n)?, self.s.flow(n, false))
            } else {
                (0, 0)
            });
        }
        let others = self.on[n].iter().filter(|&&q| q != me);
        let drawn = others.filter_map(|&q| b.pins[q].pin.draws);
        let gives = self.s.flow(n, true) + drawn.map(i128::from).sum::<i128>();
        Ok((gives.min(NONE), self.s.flow(n, false)))
    }
}

/// `fall` is what the nets may have lost at the far end of a cable.
pub fn check(b: &Board, rails: &[Option<Range>], fall: &[i128]) -> Result<Option<Report>> {
    if !asked(b) {
        return Ok(None);
    }
    let s = solver(b, rails)?;
    let mut on = vec![vec![]; b.names.len()];
    for (i, p) in b.pins.iter().enumerate() {
        if p.reason == 0 {
            on[p.net].push(i)
        }
    }
    let mut loads = Loads {
        b,
        s: &s,
        rails,
        fall,
        on,
        done: BTreeMap::new(),
    };
    let mut errors = Diagnostics::default();
    let mut table = String::from("what,worst,limit\n");
    let mut row = |what: &str, v: i128, unit: &str, limit: Option<i64>| {
        let most = limit.map_or(String::new(), |l| told(l.into(), unit));
        writeln!(table, "{what},{},{most}", told(v, unit)).unwrap();
        limit.is_some_and(|l| v > l.into())
    };
    let mut simple = vec![false; b.instances.len()];
    for (e, most) in s.parts.iter().zip(&s.most) {
        simple[e.part] = true;
        let inst = &b.instances[e.part];
        let part = &b.d.parts[&inst.ty];
        let name = &inst.name;
        let i = if e.ends[0] == e.ends[1] {
            0
        } else {
            most[0].max(most[1])
        };
        if row(&format!("current through {name}"), i, "mA", part.current) {
            let limit = told(part.current.unwrap().into(), "mA");
            errors.add(if i >= NONE {
                format!("nothing limits the current through {name}, which takes at most {limit}. Put a resistor in line with it")
            } else {
                format!(
                    "{name} takes at most {limit}, but {} can flow through it · too much current",
                    told(i, "mA")
                )
            })
        }
        let heat = (0..2)
            .map(|d| {
                let span = s.high[e.ends[d]] - s.low[e.ends[1 - d]];
                let v = match e.ohms {
                    // Ohm's law, or the nets at both ends.
                    Some((_, r)) => {
                        let own = most[d].checked_mul(r).map_or(NONE, |v| up(v, 1_000_000));
                        span.max(0).min(own)
                    }
                    None => e.drop.1,
                };
                watts(v, most[d])
            })
            .max()
            .unwrap();
        let heat = if i == 0 { 0 } else { heat };
        if (e.ohms.is_some() || part.power.is_some())
            && row(&format!("heat in {name}"), heat, "mW", part.power)
        {
            errors.add(format!(
                "{name} takes at most {}, but can get {} · too much heat",
                told(part.power.unwrap().into(), "mW"),
                told(heat, "mW")
            ))
        }
    }
    for (i, p) in b.pins.iter().enumerate() {
        let Some(most) = p.pin.most.filter(|_| p.reason == 0) else {
            continue;
        };
        let supply = p.pin.dir == "Power" || p.pin.dir == "Passive";
        let v = if supply {
            loads.of(p.net)
        } else {
            loads.signal(i).map(|v| v.0.max(v.1))
        };
        let v = match v {
            Ok(v) => v,
            Err(e) => {
                errors.add(format!("cannot tell what {} has to supply: {e}", pin(b, i)));
                continue;
            }
        };
        if row(&format!("current of {}", pin(b, i)), v, "mA", Some(most)) {
            errors.add(format!(
                "{} is good for {}, but {} · too much current",
                pin(b, i),
                told(most.into(), "mA"),
                if v >= NONE {
                    format!("nothing limits the current of net {}", b.names[p.net])
                } else {
                    format!("net {} can ask for {}", b.names[p.net], told(v, "mA"))
                }
            ))
        }
    }
    for (n, net) in b.d.top.nets.iter().enumerate() {
        let Some(most) = net.most else { continue };
        match loads.of(n) {
            Ok(v) => {
                if row(&format!("load of net {}", b.names[n]), v, "mA", Some(most)) {
                    errors.add(format!(
                        "net {} gives at most {}, but {} · too much current",
                        b.names[n],
                        told(most.into(), "mA"),
                        if v >= NONE {
                            "nothing limits what its parts take".into()
                        } else {
                            format!("its parts can take {}", told(v, "mA"))
                        }
                    ))
                }
            }
            Err(e) => errors.add(format!("cannot tell the load of net {}: {e}", b.names[n])),
        }
    }
    for (i, inst) in b.instances.iter().enumerate() {
        let part = &b.d.parts[&inst.ty];
        if simple[i] {
            continue;
        }
        if part.current.is_some() {
            errors.add(format!(
                "{}: a current in rated is for resistors, LEDs and diodes with two pins and a value that can be read. Write up to on the pins of part {}",
                inst.name, inst.ty
            ))
        }
        let Some(most) = part.power else { continue };
        let heat = (|| -> Result<i128> {
            let (mut sum, mut any) = (0, false);
            for (q, t) in b.pins.iter().enumerate().filter(|(_, t)| t.part == i) {
                let volts = |n: usize| {
                    rails[n]
                        .with_context(|| format!("the voltage of net {} is not known", b.names[n]))
                };
                if let Some(d) = t.pin.draws.filter(|_| t.reason == 0) {
                    sum += watts(i128::from(volts(t.net)?.1).abs(), d.into());
                    any = true
                }
                if t.pin.dir == "Power" && t.pin.drives.is_some() && t.pin.from.is_none() {
                    bail!("{} does not say which input it comes from. Add it to that pin, as in from VIN", pin(b, q))
                }
                if let Some((from, share)) = t.pin.from.as_ref().filter(|_| t.reason == 0) {
                    let input = b.pins[b.lookup(&format!("{}.{from}", inst.name))?].net;
                    let v = volts(input)?.1 - volts(t.net)?.0;
                    match loads.of(t.net) {
                        Ok(l) => {
                            sum += match share {
                                None => watts(v.max(0).into(), l),
                                Some(share) => {
                                    let v = volts(t.net)?;
                                    let out = watts(v.0.abs().max(v.1.abs()).into(), l);
                                    out.checked_mul(i128::from(100_000 - share))
                                        .filter(|_| out < NONE)
                                        .map_or(NONE, |v| up(v, (*share).into()))
                                }
                            }
                        }
                        Err(e) => bail!("cannot tell what {} has to supply: {e}", pin(b, q)),
                    }
                    any = true
                }
            }
            anyhow::ensure!(
                any,
                "{}",
                if part.kind == "resistor" {
                    format!("its value {:?} is no resistance above 0", inst.value)
                } else {
                    "none of its pins has draws or from".into()
                }
            );
            Ok(sum)
        })();
        match heat {
            Ok(v) => {
                if row(&format!("heat in {}", inst.name), v, "mW", Some(most)) {
                    errors.add(format!(
                        "{} takes at most {}, but can get {} · too much heat",
                        inst.name,
                        told(most.into(), "mW"),
                        told(v, "mW")
                    ))
                }
            }
            Err(e) => errors.add(format!("cannot tell the heat in {}: {e:#}", inst.name)),
        }
    }
    errors.finish()?;
    let nets = 0..b.names.len();
    let all: Vec<_> = nets.clone().map(|n| loads.of(n)).collect();
    // All that chips draw comes back through ground, and what flows into their outputs.
    let supply = |n: usize| loads.on[n].iter().any(|&q| b.pins[q].pin.dir == "Power");
    let mut back = Some(0);
    for t in b.pins.iter().filter(|t| t.reason == 0) {
        back = match t.pin.draws {
            Some(i) => back.map(|v| v + i128::from(i)),
            None if t.pin.dir == "Power" && t.pin.accepts.is_some() => None,
            None => back,
        }
    }
    for n in nets.clone().filter(|&n| !supply(n)) {
        let chip = |&q: &usize| matches!(b.pins[q].pin.dir.as_str(), "Output" | "Bidirectional");
        if loads.on[n].iter().any(chip) {
            back = back.map(|v| v + s.flow(n, false))
        }
    }
    let tracks: Vec<_> = nets
        .map(|n| {
            let into = s.flow(n, false);
            let v = if rails[n] == Some((0, 0)) {
                back? + into
            } else {
                into.max(*all[n].as_ref().ok()?)
            };
            (v < NONE).then_some(v)
        })
        .collect();
    for (n, v) in tracks.iter().enumerate().take(b.d.top.nets.len()) {
        let v = v.map_or("not known".into(), |v| told(v, "mA"));
        writeln!(table, "tracks of net {},{v},", b.names[n]).unwrap()
    }
    Ok(Some(Report {
        table,
        loads: all,
        tracks,
    }))
}

#[test]
fn values() {
    for (text, low, high) in [
        ("4k7 1%", 4_653_000, 4_747_000),
        ("100", 95_000, 105_000),
        ("4.7 kOhm 1%", 4_653_000, 4_747_000),
        ("0R1 0603 10%", 90, 110),
        ("1M", 950_000_000, 1_050_000_000),
        ("100 mOhm 1%", 99, 101),
        ("100mOhm 1%", 99, 101),
    ] {
        assert_eq!(ohms(text), Some((low, high)), "{text}")
    }
    for text in ["", "0", "0R", "10u", "k", "a lot", "5 GOhm", "5 uOhm"] {
        assert_eq!(ohms(text), None, "{text}")
    }
}

/// Random circuits at random points inside of all tolerances, solved in another way:
/// every choice of diodes that conduct, by elimination. Nothing may be above a bound.
#[test]
fn inside() {
    let mut seed = 7u64;
    let mut next = move |n: i64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as i64
    };
    let (mut points, mut closest) = (0, 0f64);
    for _ in 0..400 {
        // Nets 0 to 2 have a voltage, the others are free.
        let n = 4 + next(3) as usize;
        let mut low = vec![0i128; n];
        let mut high = vec![6_000_000; n];
        high[0] = 0;
        for k in 1..3 {
            low[k] = (next(3_000) * 1000).into();
            high[k] = low[k] + i128::from(next(3_000) * 1000)
        }
        let mut parts = vec![];
        for part in 0..n + next(4) as usize {
            // Each free net has a resistor.
            let a = if part + 3 < n {
                part + 3
            } else {
                next(n as i64) as usize
            };
            let b = (a + 1 + next(n as i64 - 1) as usize) % n;
            let r = i128::from(1000 * (50 + next(5000)));
            let d = i128::from(next(2500) * 1000);
            let led = part + 3 >= n && next(2) == 0;
            parts.push(Element {
                part,
                ends: [a, b],
                ohms: (!led).then_some((r * 9 / 10, r * 11 / 10)),
                drop: if led { (d, d + 500_000) } else { (0, 0) },
                both: !led,
            })
        }
        let mut at = vec![vec![]; n];
        for (i, e) in parts.iter().enumerate() {
            e.ends.iter().for_each(|&k| at[k].push(i))
        }
        let free = (0..n).map(|k| k > 2).collect();
        let (bottom, top) = (low.iter().min().copied(), high[..3].iter().max().copied());
        for k in 3..n {
            (low[k], high[k]) = (bottom.unwrap(), top.unwrap())
        }
        let (from, to) = (low.clone(), high.clone());
        let mut s = Solver {
            parts,
            at,
            free,
            low,
            high,
            most: vec![],
        };
        s.solve();
        for _ in 0..60 {
            let mut within = |a: i128, b: i128| {
                // Often at an end, where the worst case mostly is.
                let t = [0, 1000, next(1001)][next(3) as usize];
                a as f64 + (b - a) as f64 * t as f64 / 1000.0
            };
            let volts: Vec<_> = (0..3).map(|k| within(from[k], to[k]) / 1e6).collect();
            let values: Vec<_> = s
                .parts
                .iter()
                .map(|e| match e.ohms {
                    Some(r) => within(r.0, r.1) / 1e3,
                    None => within(e.drop.0, e.drop.1) / 1e6,
                })
                .collect();
            let leds: Vec<_> = (0..s.parts.len())
                .filter(|&i| s.parts[i].ohms.is_none())
                .collect();
            'state: for on in 0..1usize << leds.len() {
                // Unknown are all voltages, then the current of each LED.
                let m = n + leds.len();
                let mut g = vec![vec![0f64; m + 1]; m];
                for (i, e) in s.parts.iter().enumerate() {
                    let [a, b] = e.ends;
                    if e.ohms.is_some() {
                        let y = 1.0 / values[i];
                        for (p, q) in [(a, b), (b, a)] {
                            g[p][p] += y;
                            g[p][q] -= y
                        }
                    }
                }
                for (j, &i) in leds.iter().enumerate() {
                    let [a, b] = s.parts[i].ends;
                    (g[a][n + j], g[b][n + j]) = (1.0, -1.0);
                    if on >> j & 1 == 1 {
                        (g[n + j][a], g[n + j][b], g[n + j][m]) = (1.0, -1.0, values[i])
                    } else {
                        g[n + j][n + j] = 1.0
                    }
                }
                for k in 0..3 {
                    g[k] = vec![0.0; m + 1];
                    (g[k][k], g[k][m]) = (1.0, volts[k])
                }
                for c in 0..m {
                    let p = (c..m)
                        .max_by(|&x, &y| g[x][c].abs().total_cmp(&g[y][c].abs()))
                        .unwrap();
                    if g[p][c].abs() < 1e-9 {
                        continue 'state;
                    }
                    g.swap(c, p);
                    for r in (0..m).filter(|&r| r != c) {
                        let f = g[r][c] / g[c][c];
                        for k in c..=m {
                            g[r][k] -= f * g[c][k]
                        }
                    }
                }
                let x: Vec<_> = (0..m).map(|k| g[k][m] / g[k][k]).collect();
                // An LED that is on without a current would hold up a net that floats.
                let agrees = leds.iter().enumerate().all(|(j, &i)| {
                    let [a, b] = s.parts[i].ends;
                    (x[n + j] > 1e-10 || on >> j & 1 == 0) && x[a] - x[b] <= values[i] + 1e-9
                });
                if !agrees {
                    continue;
                }
                points += 1;
                for (i, e) in s.parts.iter().enumerate() {
                    let [a, b] = e.ends;
                    let amps = match leds.iter().position(|&k| k == i) {
                        Some(j) => x[n + j],
                        None => (x[a] - x[b]) / values[i],
                    } * 1e9;
                    for (d, amps) in [amps, -amps].into_iter().enumerate() {
                        let most = s.most[i][d] as f64;
                        assert!(amps <= most + 2.0, "{amps} nA, but the bound is {most}");
                        if amps > 1000.0 {
                            closest = closest.max(amps / most)
                        }
                    }
                }
                for k in 3..n {
                    let v = x[k] * 1e6;
                    assert!(
                        s.low[k] as f64 - 2.0 <= v && v <= s.high[k] as f64 + 2.0,
                        "net {k} at {v} uV is not from {} to {}, LEDs {:?}",
                        s.low[k],
                        s.high[k],
                        &x[n..]
                    )
                }
                break;
            }
        }
    }
    assert!(
        points > 10_000 && closest > 0.99,
        "{points} points, {closest}"
    )
}
