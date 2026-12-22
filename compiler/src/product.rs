// SPDX-License-Identifier: Apache-2.0
//! Joins boards and cables into one circuit and checks it as a whole.
//!
//! Every board has passed on its own by then. What can still be wrong is what one
//! board takes for granted about the other: its supply, its levels, its ground,
//! and which pin of the plug is which.
use crate::{
    board::{self, Board, Feature, Shape},
    diagnostics::Diagnostics,
    explain::{mm, volts},
    export,
    lang::{
        product::{Cable, Order, Product},
        Bound, Design, Limits, Net, Range,
    },
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

/// Between two boards in the drawing.
const APART: i64 = 14_000_000;

/// A net of one board.
type Local = (usize, usize);
/// One wire, by the pins at its ends.
struct Wire {
    cable: usize,
    ends: [(usize, usize); 2],
}

/// The number of the part `name` on a board, and its pins in the order of the connector.
fn connector(boards: &[(String, Board)], end: &(String, String)) -> Result<(usize, Vec<usize>)> {
    let i = boards
        .iter()
        .position(|b| b.0 == end.0)
        .with_context(|| format!("there is no board {}", end.0))?;
    let b = &boards[i].1;
    let k = b
        .instances
        .iter()
        .position(|p| p.name == end.1)
        .with_context(|| format!("board {} has no part {}", end.0, end.1))?;
    ensure!(
        b.d.parts[&b.instances[k].ty].kind == "connector",
        "{}.{} is not a connector",
        end.0,
        end.1
    );
    Ok((
        i,
        (0..b.pins.len()).filter(|&q| b.pins[q].part == k).collect(),
    ))
}
/// A pin by its number or its name.
fn pin(b: &Board, pins: &[usize], key: &str, end: &(String, String)) -> Result<usize> {
    let by = |f: &dyn Fn(usize) -> bool| {
        let mut all = pins.iter().copied().filter(|&q| f(q));
        all.next().filter(|_| all.next().is_none())
    };
    by(&|q| b.pins[q].pin.num == key)
        .or_else(|| by(&|q| b.pins[q].pin.alias == key))
        .with_context(|| format!("{}.{} has no single pin {key}", end.0, end.1))
}

/// The wires of a cable. Every pin at both ends has to be accounted for.
fn wires(
    boards: &[(String, Board)],
    k: usize,
    c: &Cable,
    taken: &mut BTreeSet<(usize, usize)>,
) -> Result<Vec<Wire>> {
    let ends = [
        connector(boards, &c.ends[0])?,
        connector(boards, &c.ends[1])?,
    ];
    let at = |e: usize| &boards[ends[e].0].1;
    let name = |e: usize, q: usize| format!("{}.{}", c.ends[e].0, at(e).pin_name(q));
    let mut pairs = vec![];
    match &c.order {
        Order::Wires(list) => {
            for (p, q) in list {
                pairs.push([
                    pin(at(0), &ends[0].1, p, &c.ends[0])?,
                    pin(at(1), &ends[1].1, q, &c.ends[1])?,
                ])
            }
        }
        order => {
            // Plugs count their pins from 1.
            let count = |e: usize| -> Result<Vec<usize>> {
                (1..=ends[e].1.len())
                    .map(|n| {
                        let n = n.to_string();
                        ends[e]
                            .1
                            .iter()
                            .copied()
                            .find(|&q| at(e).pins[q].pin.num == n)
                            .with_context(|| {
                                format!(
                                    "the pins of {}.{} are not numbered from 1, so write wire 1 to 3; for each",
                                    c.ends[e].0, c.ends[e].1
                                )
                            })
                    })
                    .collect()
            };
            let (a, mut b) = (count(0)?, count(1)?);
            ensure!(
                a.len() == b.len(),
                "{}.{} has {} pins, but {}.{} has {}",
                c.ends[0].0,
                c.ends[0].1,
                a.len(),
                c.ends[1].0,
                c.ends[1].1,
                b.len()
            );
            if *order == Order::Flipped {
                b.reverse()
            }
            pairs.extend(a.into_iter().zip(b).map(|(p, q)| [p, q]))
        }
    }
    let mut open = BTreeSet::new();
    for (key, _) in &c.open {
        let found = (0..2).find_map(|e| {
            let key = key.strip_prefix(&format!("{}.{}.", c.ends[e].0, c.ends[e].1))?;
            pin(at(e), &ends[e].1, key, &c.ends[e]).ok().map(|q| (e, q))
        });
        let (e, q) = found.with_context(|| {
            format!(
                "{key} is not a pin of this cable. Write it as {}.{}.1",
                c.ends[0].0, c.ends[0].1
            )
        })?;
        ensure!(open.insert((e, q)), "unused {key} is there twice");
    }
    // A straight cable has all wires. Those to an unused pin are left out.
    if !matches!(c.order, Order::Wires(_)) {
        pairs.retain(|w| !(0..2).any(|e| open.contains(&(e, w[e]))));
    }
    let mut errors = Diagnostics::default();
    for e in 0..2 {
        for &q in &ends[e].1 {
            let n = pairs.iter().filter(|w| w[e] == q).count();
            let unused = open.contains(&(e, q));
            if n > 1 {
                errors.add(format!("{} has {n} wires", name(e, q)))
            } else if n == 1 && unused {
                errors.add(format!("{} is unused, but has a wire", name(e, q)))
            } else if n == 1 && at(e).pins[q].reason != 0 {
                errors.add(format!(
                    "{0} is unused on its board, but has a wire. Write unused {0}: \"reason\"; and the same for the other end",
                    name(e, q)
                ))
            } else if n == 0 && !unused && at(e).pins[q].reason == 0 {
                errors.add(format!(
                    "{}, net {}, has no wire. Add one, or write unused {}: \"reason\";",
                    name(e, q),
                    at(e).names[at(e).pins[q].net],
                    name(e, q)
                ))
            }
            if !taken.insert((ends[e].0, q)) {
                errors.add(format!("{} already has another cable", name(e, q)))
            }
        }
    }
    errors.finish()?;
    Ok(pairs
        .into_iter()
        .map(|w| Wire {
            cable: k,
            ends: [(ends[0].0, w[0]), (ends[1].0, w[1])],
        })
        .collect())
}

/// A low is at most the higher, and a high at least the lower of two promises.
fn levels(a: &Limits, b: &Limits) -> Option<Limits> {
    let pick = |x: &Bound, y: &Bound, more: bool| {
        let same = x.pin == y.pin && x.factor == y.factor;
        same.then(|| {
            if (x.offset > y.offset) == more {
                x.clone()
            } else {
                y.clone()
            }
        })
    };
    Some((pick(&a.0, &b.0, true)?, pick(&a.1, &b.1, false)?))
}

/// The voltage of a joined net, from what each board says about its part of it.
fn agree(said: &[(String, Range)], driven: bool) -> Result<Option<Range>> {
    let Some((_, start)) = said.first() else {
        return Ok(None);
    };
    // All of them against all, so that their order does not matter.
    for (i, (name, r)) in said.iter().enumerate() {
        for (other, q) in &said[..i] {
            // A wide range may hold 0 V, but ground is only joined to ground.
            let ground = (*r == (0, 0)) != (*q == (0, 0));
            ensure!(
                r.0 <= q.1 && q.0 <= r.1 && !ground,
                "{other} is {}, but {name} is {} · the boards do not agree on this voltage",
                volts(*q),
                volts(*r)
            )
        }
    }
    let mut v = *start;
    for (_, r) in &said[1..] {
        // Something that drives the net has to please everybody. Otherwise
        // either board may be right, so the parts have to stand both.
        v = if driven {
            (v.0.max(r.0), v.1.min(r.1))
        } else {
            (v.0.min(r.0), v.1.max(r.1))
        }
    }
    Ok(Some(v))
}

/// The files of the whole product. `boards` have their final copper.
pub fn link(p: &Product, mut boards: Vec<(String, Board)>) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut errors = Diagnostics::default();
    let mut taken = BTreeSet::new();
    let mut all = vec![];
    for (k, c) in p.cables.iter().enumerate() {
        match wires(&boards, k, c, &mut taken) {
            Ok(w) => all.extend(w),
            Err(e) => errors.add(format!("product:{}: cable {}: {e:#}", c.line, c.name)),
        }
    }
    errors.finish()?;
    let mut errors = Diagnostics::default();

    // Which nets are one.
    let mut ids: BTreeMap<Local, usize> = BTreeMap::new();
    let mut root: Vec<usize> = vec![];
    for (i, (_, b)) in boards.iter().enumerate() {
        for n in 0..b.names.len() {
            ids.insert((i, n), root.len());
            root.push(root.len())
        }
    }
    fn find(root: &[usize], mut k: usize) -> usize {
        while root[k] != k {
            k = root[k]
        }
        k
    }
    let net = |boards: &[(String, Board)], (i, q): (usize, usize)| (i, boards[i].1.pins[q].net);
    let used = |boards: &[(String, Board)], (i, q): (usize, usize)| boards[i].1.pins[q].reason == 0;
    for w in &all {
        if w.ends.iter().all(|&e| used(&boards, e)) {
            let (a, b) = (
                find(&root, ids[&net(&boards, w.ends[0])]),
                find(&root, ids[&net(&boards, w.ends[1])]),
            );
            root[a.max(b)] = a.min(b)
        }
    }
    let mut groups: BTreeMap<usize, Vec<Local>> = BTreeMap::new();
    for (&l, &k) in &ids {
        groups.entry(find(&root, k)).or_default().push(l)
    }
    let full = |(i, n): Local| format!("{}.{}", boards[i].0, boards[i].1.names[n]);
    for g in groups.values() {
        for w in g.windows(2).filter(|w| w[0].0 == w[1].0) {
            errors.add(format!(
                "the cables join {} and {}, two nets of one board",
                full(w[0]),
                full(w[1])
            ))
        }
    }

    // A wire between two nets with other names is fine, unless each of
    // them has its namesake at the other end of the same cable.
    let short = |l: Local| {
        let n = &boards[l.0].1.names[l.1];
        n.rsplit('.').next().unwrap_or(n).to_string()
    };
    for (k, c) in p.cables.iter().enumerate() {
        let mine: Vec<[Local; 2]> = all
            .iter()
            .filter(|w| w.cable == k && w.ends.iter().all(|&e| used(&boards, e)))
            .map(|w| [net(&boards, w.ends[0]), net(&boards, w.ends[1])])
            .collect();
        for w in &mine {
            let (x, y) = (short(w[0]), short(w[1]));
            let namesake =
                mine.iter().any(|v| short(v[1]) == x) || mine.iter().any(|v| short(v[0]) == y);
            if x != y && namesake && !c.crossed.contains(&(x.clone(), y.clone())) {
                errors.add(format!(
                    "product:{}: cable {} joins {} to {}. If that is right, write cross {x} to {y};",
                    c.line,
                    c.name,
                    full(w[0]),
                    full(w[1])
                ))
            }
        }
        for (x, y) in &c.crossed {
            if !mine.iter().any(|w| short(w[0]) == *x && short(w[1]) == *y) {
                errors.add(format!(
                    "product:{}: cable {} has no wire from {x} to {y}",
                    c.line, c.name
                ))
            }
        }
        let ground = mine.iter().any(|w| {
            w.iter()
                .any(|&(i, n)| boards[i].1.d.top.nets.get(n).and_then(|n| n.volts) == Some((0, 0)))
        });
        if !ground && c.isolated.is_none() {
            errors.add(format!(
                "product:{}: cable {} has no ground, a wire with a net at 0 V. If that is right, write isolated: \"reason\";",
                c.line, c.name
            ))
        }
    }
    let mut reached = BTreeSet::from([0]);
    loop {
        let before = reached.len();
        for w in &all {
            let [a, b] = [w.ends[0].0, w.ends[1].0];
            if reached.contains(&a) || reached.contains(&b) {
                reached.extend([a, b])
            }
        }
        if reached.len() == before {
            break;
        }
    }
    for (i, (name, _)) in boards.iter().enumerate() {
        if !reached.contains(&i) {
            errors.add(format!("no cable goes from {} to {name}", boards[0].0))
        }
    }

    // One circuit of all of them.
    let real = |g: &Vec<Local>| g.iter().any(|&(i, n)| n < boards[i].1.d.top.nets.len());
    let mut order: Vec<&Vec<Local>> = groups.values().collect();
    order.sort_by_key(|g| (!real(g), g[0]));
    let mut names: Vec<String> = vec![];
    let mut merged = Design {
        name: p.name.clone(),
        fab: boards[0].1.d.fab.clone(),
        ..Default::default()
    };
    let label = |g: &Vec<Local>| boards[g[0].0].1.names[g[0].1].clone();
    let mut to = BTreeMap::new();
    for (k, g) in order.iter().enumerate() {
        let name = if order.iter().filter(|o| label(o) == label(g)).count() > 1 {
            full(g[0])
        } else {
            label(g)
        };
        to.extend(g.iter().map(|&l| (l, k)));
        names.push(name.clone());
        if !real(g) {
            continue;
        }
        let nets: Vec<(Local, &Net)> = g
            .iter()
            .filter_map(|&(i, n)| Some(((i, n), boards[i].1.d.top.nets.get(n)?)))
            .collect();
        let said: Vec<_> = nets
            .iter()
            .filter_map(|(l, n)| Some((full(*l), n.volts?)))
            .collect();
        // What drives the net decides, by its own levels or those that its board
        // gives to the net. The other boards only said what they expect.
        let source = g.iter().find(|&&(i, n)| {
            let pins = &boards[i].1.pins;
            pins.iter()
                .any(|q| q.net == n && q.reason == 0 && q.pin.drives.is_some())
        });
        let volts = match agree(&said, source.is_some()) {
            // The one that says how much current there is has the supply.
            Ok(v) => match nets
                .iter()
                .filter(|n| n.1.most.is_some())
                .collect::<Vec<_>>()[..]
            {
                [only] if source.is_none() && only.1.volts.is_some() => only.1.volts,
                _ => v,
            },
            Err(e) => {
                errors.add(format!("{e:#}"));
                None
            }
        };
        let mut sure = nets
            .iter()
            .filter(|(l, _)| source.is_none_or(|s| s == l))
            .filter_map(|(_, n)| n.levels.clone());
        let first = sure.next();
        merged.top.nets.push(Net {
            name,
            volts,
            levels: sure.fold(first, |a, b| levels(&a?, &b)),
            most: nets.iter().filter_map(|(_, n)| n.most).min(),
            ..Default::default()
        })
    }
    errors.finish()?;
    let mut left = 0;
    let mut shift = vec![];
    for (name, b) in &boards {
        shift.push(left);
        left += b.d.size.0 + APART;
        merged.size.0 = left - APART;
        merged.size.1 = merged.size.1.max(b.d.size.1);
        for (ty, part) in &b.d.parts {
            merged.parts.insert(format!("{name}/{ty}"), part.clone());
        }
    }
    let mut errors = Diagnostics::default();
    let mut cases = vec![];
    let mut facts = vec![];
    for c in &p.cases {
        let ends = p.cables.iter().flat_map(|k| &k.ends);
        let cabled = ends.filter(|e| e.0 == c.board).map(|e| e.1.clone());
        let made = boards
            .iter()
            .find(|b| b.0 == c.board)
            .with_context(|| format!("there is no board {}", c.board))
            .and_then(|b| crate::case::make(c, &b.1, &cabled.collect()));
        match made {
            Ok(m) => {
                cases.extend(m.files);
                facts.push(m.facts)
            }
            Err(e) => errors.add(format!("product:{}: case {}: {e:#}", c.line, c.name)),
        }
    }
    let mut held = vec![];
    for c in &p.brackets {
        match crate::bracket::make(c, &p.things, &boards) {
            Ok(m) => {
                cases.extend(m.files);
                held.push(m.facts)
            }
            Err(e) => errors.add(format!("product:{}: bracket {}: {e:#}", c.line, c.name)),
        }
    }
    errors.finish()?;
    let table = table(p, &boards, &all);
    let mut lines = vec![];
    for w in &all {
        let spot = |(i, q): (usize, usize)| {
            let at = boards[i].1.pins[q].locations[0];
            (at.0 + shift[i], at.1)
        };
        lines.push((
            to[&net(&boards, w.ends[0])],
            spot(w.ends[0]),
            spot(w.ends[1]),
            p.cables[w.cable].name.clone(),
        ))
    }
    let outlines: Vec<_> = boards
        .iter()
        .zip(&shift)
        .map(|((name, b), x)| (name.clone(), b.d.name.clone(), *x, b.d.size))
        .collect();
    // The simulator counts the load of a cable on each net.
    let mut reach: BTreeMap<usize, i64> = BTreeMap::new();
    for w in &all {
        *reach.entry(to[&net(&boards, w.ends[0])]).or_default() += p.cables[w.cable].length
    }
    let taken = boards
        .iter_mut()
        .map(|(_, b)| std::mem::take(&mut b.features))
        .collect();
    let whole = board::join(&merged, &boards, taken, &shift, names, &to)?;
    let (rails, mut report) = whole.check_electrical()?;
    if let Some(c) = p
        .cables
        .iter()
        .find(|c| c.gauge.is_some() && report.is_none())
    {
        bail!(
            "product:{}: cable {} has a gauge, but no pin says what it draws",
            c.line,
            c.name
        )
    }
    // A regulator that switches takes more current as its voltage falls, and then
    // the cable loses more. Go on until that settles, with 1 mV to spare.
    let mut fall = vec![0; whole.names.len()];
    let mut left = 100;
    while let Some(r) = &report {
        let next = lost(p, &whole, &rails, r, &all, &|w| {
            to[&net(&boards, w.ends[0])]
        })?;
        if next.iter().zip(&fall).all(|(a, b)| a <= b) {
            break;
        }
        ensure!(
            left > 0,
            "the cables lose so much voltage that the current behind them has no end. Take thicker or shorter ones"
        );
        left -= 1;
        fall = next
            .iter()
            .map(|v| if *v > 0 { v + 1000 } else { 0 })
            .collect();
        report = crate::power::check(&whole, &rails, &fall)?
    }
    // On its own a board does not know what goes on through its plugs.
    let mut errors = Diagnostics::default();
    let mut told = BTreeSet::new();
    for f in &whole.features {
        let Some(amps) = report.as_ref().and_then(|r| r.tracks[f.net]) else {
            continue;
        };
        let need = crate::power::width(amps, whole.layers).unwrap_or(i64::MAX);
        if matches!(f.shape, Shape::Trace(_)) && f.span() < need && told.insert(f.net) {
            errors.add(format!(
                "a track of net {} is {} mm wide, but with all boards it may carry {}, which needs {} mm. Set trace_width in the netclass of that net",
                whole.names[f.net],
                mm(f.span()),
                crate::power::milliamps(amps),
                mm(need)
            ))
        }
    }
    errors.finish()?;
    let svg = drawing(&whole, &outlines, &lines);
    let page = page(p, &outlines, &table, &svg);
    let mut files = BTreeMap::from([
        ("board.net.json".to_string(), netlist(&whole, &reach)?),
        ("board.svg".into(), svg),
        ("board.html".into(), page),
        ("wires.csv".into(), csv(&table)),
        ("product.json".into(), summary(p, &table, facts, held)),
    ])
    .into_iter()
    .map(|(name, text)| (name, text.into_bytes()))
    .collect::<BTreeMap<_, _>>();
    files.extend(cases);
    if let Some(r) = report {
        files.insert("board.power.csv".into(), r.table.into_bytes());
    }
    Ok(files)
}

/// Milliohms of one meter of copper wire at 50 °C, rounded up.
pub fn copper(gauge: i64) -> Option<i128> {
    Some(match gauge {
        18 => 24,
        20 => 38,
        22 => 60,
        24 => 95,
        26 => 150,
        28 => 239,
        30 => 379,
        _ => return None,
    })
}

/// The voltage that is left at the far end of each cable. All of the load is taken
/// to go through every cable of the net, and to come back through their grounds.
fn lost(
    p: &Product,
    b: &Board,
    rails: &[Option<Range>],
    report: &crate::power::Report,
    all: &[Wire],
    of: &dyn Fn(&Wire) -> usize,
) -> Result<Vec<i128>> {
    let mut errors = Diagnostics::default();
    let ground = |n: usize| rails[n] == Some((0, 0));
    // Micro-volts for one net, from all cables with a known gauge.
    let loss = |n: usize, load: i128| -> i128 {
        p.cables
            .iter()
            .enumerate()
            .filter_map(|(k, c)| {
                let count = all.iter().filter(|w| w.cable == k && of(w) == n).count() as i128;
                let ohms = copper(c.gauge?)? * i128::from(c.length);
                // Nanoamperes, milliohms per meter and nanometers.
                (count > 0).then(|| load.saturating_mul(ohms) / (count * 1_000_000_000_000_000) + 1)
            })
            .sum()
    };
    let mut nets: Vec<usize> = all
        .iter()
        .filter(|w| p.cables[w.cable].gauge.is_some())
        .map(of)
        .collect();
    nets.sort();
    nets.dedup();
    let mut back = 0;
    for &n in nets.iter().filter(|&&n| !ground(n)) {
        match &report.loads[n] {
            Ok(v) if *v >= crate::power::NONE => errors.add(format!(
                "nothing limits the current that the cables carry for net {}",
                b.names[n]
            )),
            Ok(v) => back += v,
            Err(e) => errors.add(format!(
                "cannot tell what the cables carry for net {}: {e}",
                b.names[n]
            )),
        }
    }
    errors.finish()?;
    let mut errors = Diagnostics::default();
    let back: i128 = nets
        .iter()
        .filter(|&&n| ground(n))
        .map(|&n| loss(n, back))
        .max()
        .unwrap_or(0);
    let mut fall = vec![0; b.names.len()];
    let home = |q: usize| {
        b.instances[b.pins[q].part]
            .name
            .split('.')
            .next()
            .unwrap_or("")
            .to_string()
    };
    for &n in nets.iter().filter(|&&n| !ground(n)) {
        let (Some((low, _)), Ok(load)) = (rails[n], &report.loads[n]) else {
            continue;
        };
        let away = loss(n, *load) + back;
        fall[n] = away;
        let source = (0..b.pins.len())
            .find(|&q| b.pins[q].net == n && b.pins[q].pin.drives.is_some())
            .map(home);
        for (q, t) in b.pins.iter().enumerate() {
            let Some((need, _)) = &t.pin.accepts else {
                continue;
            };
            if t.net != n
                || t.pin.dir != "Power"
                || t.reason != 0
                || need.pin.is_some()
                || Some(home(q)) == source
            {
                continue;
            }
            let left = i128::from(low) - away;
            if left < need.offset.into() {
                let left = i64::try_from(left).unwrap_or(i64::MIN / 2);
                errors.add(format!(
                    "{} needs {}, but only {} may be left after the cable · too much voltage lost",
                    crate::explain::pin(b, q),
                    volts((need.offset, need.offset)),
                    volts((left, left))
                ))
            }
        }
    }
    errors.finish()?;
    Ok(fall)
}

fn netlist(b: &Board, reach: &BTreeMap<usize, i64>) -> Result<String> {
    let mut v: serde_json::Value = serde_json::from_str(&crate::firmware::netlist(b))?;
    for (&n, &length) in reach {
        v["nets"][n]["cable_nm"] = json!(length)
    }
    Ok(format!("{v:#}\n"))
}

struct Row {
    cable: String,
    length: i64,
    ends: [(String, String); 2],
}
fn table(p: &Product, boards: &[(String, Board)], all: &[Wire]) -> Vec<Row> {
    all.iter()
        .map(|w| Row {
            cable: p.cables[w.cable].name.clone(),
            length: p.cables[w.cable].length,
            ends: w.ends.map(|(i, q)| {
                let b = &boards[i].1;
                (
                    format!("{}.{}", boards[i].0, b.pin_name(q)),
                    b.names[b.pins[q].net].clone(),
                )
            }),
        })
        .collect()
}
fn csv(rows: &[Row]) -> String {
    let mut s = String::from("cable,length_mm,from,from_net,to,to_net\n");
    for r in rows {
        let [(a, x), (b, y)] = &r.ends;
        writeln!(s, "{},{},{a},{x},{b},{y}", r.cable, mm(r.length)).unwrap()
    }
    s
}
fn summary(
    p: &Product,
    rows: &[Row],
    cases: Vec<serde_json::Value>,
    brackets: Vec<serde_json::Value>,
) -> String {
    let wires: Vec<_> = rows
        .iter()
        .map(|r| {
            let [(a, x), (b, y)] = &r.ends;
            json!({"cable": r.cable, "from": a, "from_net": x, "to": b, "to_net": y})
        })
        .collect();
    let cables: Vec<_> = p
        .cables
        .iter()
        .map(|c| {
            json!({"name": c.name, "length_nm": c.length,
                "from": format!("{}.{}", c.ends[0].0, c.ends[0].1),
                "to": format!("{}.{}", c.ends[1].0, c.ends[1].1),
                "unused": c.open, "crossed": c.crossed, "isolated": c.isolated})
        })
        .collect();
    let boards: Vec<_> = p.boards.iter().map(|b| &b.name).collect();
    let v = json!({"schema": "pcbl.product.v1", "product": p.name, "boards": boards,
        "cables": cables, "wires": wires, "cases": cases, "brackets": brackets});
    format!("{v:#}\n")
}

type Outline = (String, String, i64, (i64, i64));
/// The drawing of all boards, with an outline for each and a line for each wire.
fn drawing(
    b: &Board,
    outlines: &[Outline],
    lines: &[(usize, (i64, i64), (i64, i64), String)],
) -> String {
    let svg = export::svg(b);
    let (start, rest) = svg.split_once("<rect width=").unwrap();
    let rest = rest.split_once("/>").unwrap().1;
    let mut s = start.to_string();
    for (name, board, x, (w, h)) in outlines {
        write!(
            s,
            r##"<rect x="{0}" width="{1}" height="{2}" fill="url(#grid)" stroke="#ebc263" stroke-width=".05"/><text x="{0}" y="{3}" font-family="monospace" font-size="1.2" fill="#ebc263">{name} · {board}</text>"##,
            mm(*x),
            mm(*w),
            mm(*h),
            mm(h + 1_400_000)
        )
        .unwrap()
    }
    s += rest.trim_end().strip_suffix("</svg>").unwrap();
    s += r#"<g fill="none" stroke-width=".35" stroke-linecap="round" opacity=".85">"#;
    let colors = [
        "#ff8f70", "#8fd3ff", "#ffd86b", "#9be59b", "#d9a7ff", "#f5f5f5",
    ];
    for (i, (net, p, q, cable)) in lines.iter().enumerate() {
        let bend = (q.0 - p.0) / 2;
        write!(
            s,
            r#"<g data-net="{net}"><title>{cable} · {}</title><path stroke="{}" d="M{} {} C{} {} {} {} {} {}"/></g>"#,
            b.names[*net],
            colors[i % colors.len()],
            mm(p.0),
            mm(p.1),
            mm(p.0 + bend),
            mm(p.1),
            mm(q.0 - bend),
            mm(q.1),
            mm(q.0),
            mm(q.1)
        )
        .unwrap()
    }
    // Room for the names below the boards.
    let (w, h) = b.d.size;
    let old = format!(
        "viewBox=\"-1 -1 {} {}\"",
        mm(w + 2_000_000),
        mm(h + 2_000_000)
    );
    let new = format!(
        "viewBox=\"-1 -1 {} {}\"",
        mm(w + 2_000_000),
        mm(h + 3_000_000)
    );
    s.replacen(&old, &new, 1) + "</g></svg>\n"
}
fn page(p: &Product, outlines: &[Outline], rows: &[Row], svg: &str) -> String {
    let mut boards = String::new();
    for (name, board, _, (w, h)) in outlines {
        write!(
            boards,
            "<li><a href=\"{name}/board.html\">{name}</a>: {board}, {} × {} mm</li>",
            mm(*w),
            mm(*h)
        )
        .unwrap()
    }
    for c in &p.cases {
        write!(
            boards,
            "<li><a href=\"{0}.html\">{0}</a>: a case for {1}</li>",
            c.name, c.board
        )
        .unwrap()
    }
    for c in &p.brackets {
        write!(
            boards,
            "<li><a href=\"{0}.html\">{0}</a>: a bracket</li>",
            c.name
        )
        .unwrap()
    }
    let mut wires = String::new();
    for r in rows {
        let [(a, x), (b, y)] = &r.ends;
        write!(
            wires,
            "<tr><td>{}</td><td>{} mm</td><td>{a}</td><td>{x}</td><td>{b}</td><td>{y}</td></tr>",
            r.cable,
            mm(r.length)
        )
        .unwrap()
    }
    format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{0}</title>
<style>body{{margin:0;padding:24px;background:#0b1019;color:#dbe4ee;font:15px/1.5 system-ui}}a{{color:#8fd3ff}}svg{{width:100%;max-height:75vh}}table{{border-collapse:collapse}}td,th{{padding:4px 14px 4px 0;text-align:left;border-bottom:1px solid #263242}}.wide{{overflow-x:auto}}</style>
<h1>{0}</h1><ul>{boards}</ul>{svg}<h2>Wires</h2><div class=\"wide\"><table><tr><th>Cable</th><th>Length</th><th>From</th><th>Net</th><th>To</th><th>Net</th></tr>{wires}</table></div></html>\n",
        p.name
    )
}

/// Move the copper of one board to its place among the others.
pub fn moved(mut f: Feature, x: i64, net: usize, part: usize, layers: (usize, usize)) -> Feature {
    f.net = net;
    f.at.0 += x;
    if f.layer == layers.0 {
        f.layer = layers.1
    }
    match &mut f.shape {
        Shape::Trace(p) => p.iter_mut().for_each(|p| p.0 += x),
        Shape::Pad(k) => *k += part,
        _ => {}
    }
    f
}
