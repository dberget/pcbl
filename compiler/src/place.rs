// SPDX-License-Identifier: Apache-2.0
//! Bounded deterministic search over footprint origins and quarter turns.
use crate::{
    board::{add, dist, rotate, turned},
    lang::*,
};
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap as Map;

type Pose = (Pt, usize);
type Placed = Map<String, Pose>;
type Parts<'a> = Map<String, &'a Part>;
/// Where a part is, and on which sides.
type Taken = (Rect, u8);
#[derive(Clone, Copy)]
struct Rect {
    lo: Pt,
    hi: Pt,
}
impl Rect {
    fn shifted(self, p: Pt) -> Self {
        Self {
            lo: add(self.lo, p),
            hi: add(self.hi, p),
        }
    }
    fn fits(self, d: &Design, occupied: &[Taken], gap: i64, sides: u8) -> bool {
        let e = d.edge.unwrap_or(d.fab["min_clearance"]);
        self.lo.0 >= e
            && self.lo.1 >= e
            && self.hi.0 <= d.size.0 - e
            && self.hi.1 <= d.size.1 - e
            && occupied.iter().all(|(r, on)| {
                on & sides == 0
                    || self.hi.0 + gap <= r.lo.0
                    || self.lo.0 >= r.hi.0 + gap
                    || self.hi.1 + gap <= r.lo.1
                    || self.lo.1 >= r.hi.1 + gap
            })
    }
}
/// The sides that a part needs for itself: 1 for the front, 2 for the back, 3 for both.
pub fn sides(p: &Part, rot: usize) -> u8 {
    let through = !p.holes.is_empty() || p.pads.iter().any(|a| a.drill > 0 || a.back);
    match rot {
        _ if through => 3,
        0..=3 => 1,
        _ => 2,
    }
}
fn envelope(p: &Part, rot: usize) -> Rect {
    let mut rect = Rect {
        lo: (0, 0),
        hi: (0, 0),
    };
    let mut include = |at: Pt, (w, h): Pt| {
        let (w, h) = ((w + 1) / 2, (h + 1) / 2);
        for dx in [-w, w] {
            for dy in [-h, h] {
                let (x, y) = rotate(add(at, (dx, dy)), rot);
                rect.lo.0 = rect.lo.0.min(x);
                rect.lo.1 = rect.lo.1.min(y);
                rect.hi.0 = rect.hi.0.max(x);
                rect.hi.1 = rect.hi.1.max(y);
            }
        }
    };
    if let Some(wh) = p.body {
        include(p.offset, wh)
    }
    for &(at, d) in &p.holes {
        include(at, (d, d))
    }
    for pad in &p.pads {
        include(pad.at, pad.size)
    }
    rect
}
fn target<'a>(parts: &Parts, key: &'a str) -> Result<(&'a str, Pt)> {
    if parts.contains_key(key) {
        return Ok((key, (0, 0)));
    }
    let (id, pin) = key
        .rsplit_once('.')
        .with_context(|| format!("unknown placement target {key}"))?;
    let part = parts
        .get(id)
        .with_context(|| format!("unknown component {id}"))?;
    let n = part
        .pins
        .iter()
        .find(|p| {
            p.num == pin
                || (p.alias == pin && part.pins.iter().filter(|v| v.alias == pin).count() == 1)
        })
        .with_context(|| format!("unknown placement pin {key}"))?;
    let mut pads = part.pads.iter().filter(|a| a.num == n.num);
    let at = pads.next().context("pin without a pad")?.at;
    ensure!(pads.next().is_none(), "ambiguous placement anchor {key}");
    Ok((id, at))
}
fn location(parts: &Parts, placed: &Placed, key: &str) -> Result<Pt> {
    let (id, offset) = target(parts, key)?;
    let (at, r) = placed
        .get(id)
        .with_context(|| format!("missing placement for {id}"))?;
    Ok(add(*at, rotate(offset, *r)))
}
fn dependencies(goal: &Goal) -> Vec<&str> {
    match goal {
        Goal::Between(a, b) => vec![a, b],
        Goal::Near(a, _) => vec![a],
        _ => vec![],
    }
}
fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b)
    }
    a
}

/// Positions to try for one part.
const BEST: usize = 128;
/// Positions that a variant tries for one part.
const SPREAD: usize = 32;
/// Other placements to try if the first one fails.
pub const VARIANTS: usize = 16;

struct Search<'a> {
    d: &'a Design,
    parts: Parts<'a>,
    order: Vec<String>,
    gap: i64,
    /// 0 takes the best positions, the others take some from all over the board.
    variant: usize,
    remaining: usize,
    deepest: usize,
    /// Two anchors with no point of the 1 nm grid on the line between them.
    empty: std::cell::Cell<bool>,
    /// Two parts whose pads a rule keeps apart, and how far.
    apart: Vec<(String, String, i64)>,
}
impl Search<'_> {
    fn candidates(&self, id: &str, placed: &Placed, occupied: &[Taken]) -> Result<Vec<Pose>> {
        let spec = &self.d.top.intents[id];
        let (w, h) = self.d.size;
        let center = (w / 2, h / 2);
        let edge = self.d.edge.unwrap_or(self.d.fab["min_clearance"]);
        let resolve = |s: &str| location(&self.parts, placed, s);
        // Score a pose by its distance to connected terminals already fixed.
        let mut wires = vec![];
        for net in &self.d.top.nets {
            for pin in &net.pins {
                if !pin.starts_with(&format!("{id}.")) {
                    continue;
                }
                if let Ok((_, offset)) = target(&self.parts, pin) {
                    for other in &net.pins {
                        if let Ok(q) = resolve(other) {
                            wires.push((offset, q))
                        }
                    }
                }
            }
        }
        let pads: Vec<_> = self.parts[id].pads.iter().map(|p| p.at).collect();
        // Pads that a rule keeps this part away from.
        let mut avoid = vec![];
        for (a, b, far) in &self.apart {
            let other = match id {
                _ if id == a => b,
                _ if id == b => a,
                _ => continue,
            };
            if let Some(&(at, r)) = placed.get(other) {
                let all = self.parts[other].pads.iter();
                avoid.extend(all.map(|p| (add(at, rotate(p.at, r)), i128::from(*far).pow(2))))
            }
        }
        let mut choices = vec![];
        let mut taken = vec![];
        let first = 4 * usize::from(spec.back);
        let on = sides(self.parts[id], first);
        for r in first..first + 4 {
            if spec.rot.is_some_and(|v| v != r) {
                continue;
            }
            let rect = envelope(self.parts[id], r);
            let (mut sx, mut sy, mut own) = (0, 0, 0);
            for &(p, q) in &wires {
                let p = rotate(p, r);
                let (x, y) = (i128::from(p.0 - q.0), i128::from(p.1 - q.1));
                (sx, sy, own) = (sx + x, sy + y, own + x * x + y * y)
            }
            let mut propose = |at: Pt, ideal: Pt| {
                if !rect.shifted(at).fits(self.d, occupied, self.gap, on) {
                    return;
                }
                let near = |&(q, far): &(Pt, i128)| {
                    pads.iter().any(|&p| dist(add(at, rotate(p, r)), q) < far)
                };
                if avoid.iter().any(near) {
                    return;
                }
                // The sum of dist(at + rotate(p, r), q), multiplied out.
                let (x, y) = (i128::from(at.0), i128::from(at.1));
                let wire = wires.len() as i128 * (x * x + y * y) + 2 * (x * sx + y * sy) + own;
                choices.push((dist(at, ideal) + wire, r, at));
            };
            match &spec.goal {
                Goal::Center => propose(center, center),
                Goal::Edge(side) => {
                    let vertical = matches!(side.as_str(), "left" | "right");
                    let n = if vertical { h } else { w };
                    let step = 250000.max(n / 1024);
                    for k in -(n / 2 / step)..=n / 2 / step {
                        let t = n / 2 + k * step;
                        let at = match side.as_str() {
                            "left" => (edge - rect.lo.0, t),
                            "right" => (w - edge - rect.hi.0, t),
                            "top" => (t, edge - rect.lo.1),
                            _ => (t, h - edge - rect.hi.1),
                        };
                        propose(
                            at,
                            if vertical {
                                (at.0, center.1)
                            } else {
                                (center.0, at.1)
                            },
                        )
                    }
                }
                Goal::Between(a, b) => {
                    let p = resolve(a)?;
                    let q = resolve(b)?;
                    let dx = q.0 - p.0;
                    let dy = q.1 - p.1;
                    let n = gcd(dx.abs(), dy.abs());
                    self.empty.set(n == 1);
                    if n > 1 {
                        let mid = ((p.0 + q.0) / 2, (p.1 + q.1) / 2);
                        let steps = n.min(256);
                        for k in 1..steps {
                            let m = k * n / steps;
                            propose((p.0 + m * (dx / n), p.1 + m * (dy / n)), mid)
                        }
                    }
                }
                Goal::Auto | Goal::Near(..) => {
                    let (origin, rad) = match &spec.goal {
                        Goal::Near(key, limit) => (resolve(key)?, *limit),
                        _ => (center, w.max(h)),
                    };
                    let pitch = (rad / 32).clamp(1, 250000).max(rad / 64);
                    let nx = rad.min(w) / pitch;
                    let ny = rad.min(h) / pitch;
                    for j in -ny..=ny {
                        // What is in the way in this row, from left to right.
                        let y = origin.1 + j * pitch;
                        let (top, bottom) = (y + rect.lo.1, y + rect.hi.1);
                        if top < edge || bottom > h - edge {
                            continue;
                        }
                        taken.clear();
                        taken.extend(
                            occupied
                                .iter()
                                .filter(|(o, there)| {
                                    there & on != 0
                                        && bottom + self.gap > o.lo.1
                                        && top < o.hi.1 + self.gap
                                })
                                .map(|(o, _)| {
                                    let (l, r) = (o.lo.0 - self.gap, o.hi.0 + self.gap);
                                    (l - rect.hi.0 - origin.0, r - rect.lo.0 - origin.0)
                                }),
                        );
                        taken.sort_unstable();
                        let mut next = 0;
                        let mut until = i64::MIN;
                        for i in -nx..=nx {
                            let x = i * pitch;
                            while next < taken.len() && taken[next].0 < x {
                                until = until.max(taken[next].1);
                                next += 1
                            }
                            let at = add(origin, (x, j * pitch));
                            if x >= until && dist(origin, at) <= i128::from(rad).pow(2) {
                                propose(at, origin)
                            }
                        }
                    }
                }
            }
        }
        if self.variant == 0 && choices.len() > BEST {
            // No pose comes up twice, so the best ones are all that is needed.
            choices.select_nth_unstable(BEST);
            choices.truncate(BEST)
        }
        choices.sort_unstable();
        choices.dedup();
        if self.variant > 0 && choices.len() > SPREAD {
            // Squares, so that most are still near the best one.
            let n = choices.len();
            let mut some: Vec<_> = (0..SPREAD)
                .map(|k| {
                    let k = k + (self.variant - 1) % 5;
                    let far = k * k * n / (SPREAD + 4).pow(2);
                    choices[(far + k * (self.variant - 1)) % n]
                })
                .collect();
            some.dedup();
            choices = some
        }
        Ok(choices
            .into_iter()
            .take(BEST)
            .map(|(_, r, p)| (p, r))
            .collect())
    }
    fn visit(&mut self, k: usize, placed: &mut Placed, occupied: &mut Vec<Taken>) -> Result<bool> {
        if k == self.order.len() {
            return Ok(true);
        }
        if self.remaining == 0 {
            return Ok(false);
        }
        self.remaining -= 1;
        self.deepest = self.deepest.max(k);
        let id = self.order[k].clone();
        for (at, r) in self.candidates(&id, placed, occupied)? {
            placed.insert(id.clone(), (at, r));
            let part = self.parts[&id];
            occupied.push((envelope(part, r).shifted(at), sides(part, r)));
            if self.visit(k + 1, placed, occupied)? {
                return Ok(true);
            }
            placed.remove(&id);
            occupied.pop();
            if self.remaining == 0 {
                break;
            }
        }
        Ok(false)
    }
}
/// The order to place the parts in: each after those that it has to be close to.
fn sequence(s: &Scope, parts: &Parts, placed: &Placed, large: bool) -> Result<Vec<String>> {
    let mut order: Vec<String> = vec![];
    while order.len() < s.intents.len() {
        let next = s
            .intents
            .iter()
            .filter(|(id, _)| !order.contains(id))
            .filter(|(_, p)| {
                dependencies(&p.goal).iter().all(|key| {
                    let id = target(&parts, key).unwrap().0;
                    placed.contains_key(id) || order.iter().any(|n| n.as_str() == id)
                })
            })
            .min_by_key(|(id, p)| {
                let kind = match p.goal {
                    Goal::Center => 0,
                    Goal::Edge(_) => 1,
                    Goal::Between(..) => 2,
                    Goal::Near(..) => 3,
                    Goal::Auto => 4,
                };
                let r = envelope(parts[*id], 0);
                let area = i128::from(r.hi.0 - r.lo.0) * i128::from(r.hi.1 - r.lo.1);
                (kind, if large { -area } else { 0 })
            });
        let Some((id, _)) = next else {
            bail!(
                "cyclic or unplaced anchors for {:?}",
                s.intents
                    .keys()
                    .filter(|id| !order.contains(id))
                    .collect::<Vec<_>>()
            )
        };
        order.push(id.clone());
    }
    Ok(order)
}
pub fn solve(d: &mut Design, variant: usize) -> Result<()> {
    let s = &d.top;
    if s.intents.is_empty() {
        return Ok(());
    }
    ensure!(
        s.intents.len() <= 256,
        "placement search limited to 256 free components"
    );
    let mut parts = Parts::new();
    let mut placed = s.places.clone();
    let mut occupied = vec![];
    for (id, ty, _) in &s.uses {
        if let Some(part) = d.parts.get(ty) {
            parts.insert(id.clone(), part);
            if let Some(&(at, r)) = placed.get(id) {
                occupied.push((envelope(part, r).shifted(at), sides(part, r)))
            }
        } else if let Some(m) = d.modules.get(ty) {
            let (org, turn) = s.places.get(id).context("module requires a fixed origin")?;
            for (local, t, _) in &m.uses {
                let part = d.parts.get(t).context("unknown module part")?;
                let &(off, r) = m.places.get(local).context("missing module placement")?;
                let name = format!("{id}.{local}");
                let at = add(*org, rotate(off, *turn));
                let r = turned(r, *turn);
                parts.insert(name.clone(), part);
                placed.insert(name, (at, r));
                occupied.push((envelope(part, r).shifted(at), sides(part, r)))
            }
        } else {
            bail!("unknown part {ty}")
        }
    }
    for (id, spec) in &s.intents {
        ensure!(parts.contains_key(id), "unknown placement component {id}");
        for key in dependencies(&spec.goal) {
            target(&parts, key)?;
        }
    }
    let order = sequence(s, &parts, &placed, false)?;
    let gap = spacing(d);
    // Each part keeps half of the gap around it for itself. None of that overlaps.
    let area = |(w, h): Pt| i128::from(w) * i128::from(h);
    let taken = |side: u8| -> i128 {
        let on = |p: &Placement| if p.back { 4 } else { 0 };
        let here = s
            .intents
            .iter()
            .filter(|(id, p)| sides(parts[*id], on(p)) & side != 0);
        here.map(|(id, _)| {
            let r = envelope(parts[id], 0);
            area((r.hi.0 - r.lo.0 + gap, r.hi.1 - r.lo.1 + gap))
        })
        .sum()
    };
    let taken = taken(1).max(taken(2));
    let e = gap - 2 * d.edge.unwrap_or(d.fab["min_clearance"]);
    let there = area(((d.size.0 + e).max(0), (d.size.1 + e).max(0)));
    ensure!(
        taken <= there,
        "no fit for all parts: with {} mm between them they take {} mm², and the board has {} mm² for them",
        crate::explain::mm(gap),
        taken / 1_000_000_000_000 + 1,
        there / 1_000_000_000_000
    );
    let mut apart = vec![];
    for (_, rule) in &s.rules {
        if let Rule::Check(e) = rule {
            e.apart(&mut apart)
        }
    }
    apart.retain(|(a, b, _)| a != b && parts.contains_key(a) && parts.contains_key(b));
    let mut search = Search {
        d,
        parts,
        order,
        gap,
        variant,
        remaining: 1024,
        deepest: 0,
        empty: Default::default(),
        apart,
    };
    let mut found = search.visit(0, &mut placed, &mut occupied)?;
    let stuck = search.order[search.deepest].clone();
    if variant == 0 && search.remaining == 0 {
        // It ran out of tries near the best positions. Large parts first leaves
        // more room for them.
        search.order = sequence(s, &search.parts, &s.places, true)?;
        for v in 0..=VARIANTS {
            if found {
                break;
            }
            search.variant = v;
            search.remaining = 512;
            found = search.visit(0, &mut placed, &mut occupied)?
        }
    }
    if !found {
        let id = &stuck;
        let p = &s.intents[id];
        if let (Goal::Between(a, b), true) = (&p.goal, search.empty.get()) {
            bail!(
                "{}:{}: no point on the 1 nm grid lies exactly between {a} and {b}. Move one of them a little, such as to a whole 0.01 mm",
                p.site.file,
                p.site.line
            )
        }
        bail!(
            "{}:{}: no fit for {id} {}. Parts keep {} mm apart and off the edge. Allow more distance or a larger board, or place its neighbours further away",
            p.site.file,
            p.site.line,
            match &p.goal {
                Goal::Edge(side) => format!("on the {side} edge"),
                Goal::Near(key, limit) =>
                    format!("within {} mm of {key}", crate::explain::mm(*limit)),
                Goal::Between(a, b) => format!("between {a} and {b}"),
                Goal::Center => "in the center".into(),
                Goal::Auto => "anywhere".into(),
            },
            crate::explain::mm(gap)
        )
    }
    for id in d.top.intents.keys() {
        d.top.places.insert(id.clone(), placed[id]);
    }
    Ok(())
}
/// Whether a rule about a distance is what failed.
pub fn misplaced(e: &anyhow::Error) -> bool {
    let said = format!("{e:#}");
    said.contains(" mm, and has to be ") || said.contains(" mm away, and the limit is ")
}
pub fn spacing(d: &Design) -> i64 {
    d.classes
        .values()
        .map(|v| v.1)
        .chain(
            ["min_part_spacing", "min_clearance", "min_hole_spacing"]
                .iter()
                .filter_map(|k| d.fab.get(*k).copied()),
        )
        .max()
        .unwrap()
}
pub fn footprint(part: &Part, r: usize, at: Pt) -> (Pt, Pt) {
    let rect = envelope(part, r).shifted(at);
    (rect.lo, rect.hi)
}
