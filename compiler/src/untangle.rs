// SPDX-License-Identifier: Apache-2.0
//! Routes all nets together, for boards where one after the other does not work.
//!
//! Tracks may cross at first. Every round makes that more expensive, most of all
//! where it keeps happening, until each net has a way of its own. This is known as
//! negotiated congestion (McMurchie and Ebeling, PathFinder, 1995). Nothing here
//! depends on the clock, so the same board always gives the same tracks.
use crate::{
    board::*,
    geometry::{bounds, meets, Seg},
    lang::Pt,
};
use std::{cmp::Reverse, collections::BinaryHeap};

type Rect = (Pt, Pt);
pub type Path = Vec<(Pt, usize)>;

/// What a net asks for.
pub struct Job {
    pub net: usize,
    pub width: i64,
    pub prefer: usize,
    pub vias: usize,
    pub avoid: Vec<Rect>,
}
/// Sizes that hold for every via.
#[derive(Clone, Copy)]
pub struct Via {
    pub radius: i64,
    pub drill: i64,
    pub spacing: i64,
}

const VIA: i64 = 3_000_000;
const BEND: i64 = 350_000;
const ROUNDS: usize = 120;
/// Steps of the search on one board, so that a hopeless one ends.
const EFFORT: usize = 60_000_000;

/// Something to keep away from.
#[derive(Clone, Copy)]
enum Thing {
    /// Square corners, also at a distance.
    Box(Rect),
    /// Everything within a radius of a line along an axis, or of a point.
    Round(Rect, i64),
    /// A track drawn by hand at an angle.
    Slant(Seg),
}
#[derive(Clone, Copy)]
struct Block {
    thing: Thing,
    /// 0 is all of them.
    face: usize,
    gap: i64,
    /// Of a via, whose hole also needs room.
    hole: bool,
}
/// How many things are in the way of each step, for tracks of one width and clearance.
struct Class {
    radius: i64,
    gap: i64,
    fixed: Vec<[u16; 3]>,
    tracks: Vec<[u16; 3]>,
}
const RIGHT: usize = 0;
const DOWN: usize = 1;
const THROUGH: usize = 2;

struct Field {
    xs: Vec<i64>,
    ys: Vec<i64>,
    layers: usize,
    via: Via,
    /// No via here, whatever the net.
    solid: Vec<bool>,
    past: Vec<i64>,
}
struct Memory {
    cost: Vec<i64>,
    from: Vec<u32>,
    seen: Vec<u32>,
    now: u32,
    steps: usize,
}
type Node = (usize, usize, usize);
type Line = Vec<Node>;

fn overlap(a: Rect, b: Rect, m: i64) -> bool {
    a.0 .0 < b.1 .0 + m && b.0 .0 < a.1 .0 + m && a.0 .1 < b.1 .1 + m && b.0 .1 < a.1 .1 + m
}
fn within(a: Rect, b: Rect, m: i64) -> bool {
    let x = (a.0 .0 - b.1 .0).max(b.0 .0 - a.1 .0).max(0) as i128;
    let y = (a.0 .1 - b.1 .1).max(b.0 .1 - a.1 .1).max(0) as i128;
    x * x + y * y < i128::from(m).pow(2)
}

impl Field {
    fn cell(&self, x: usize, y: usize, face: usize) -> usize {
        (y * self.xs.len() + x) * self.layers + face - 1
    }
    fn at(&self, n: Node) -> Pt {
        (self.xs[n.0], self.ys[n.1])
    }
    fn add(&self, radius: i64, gap: i64, map: &mut [[u16; 3]], b: &Block, more: bool) {
        let gap = gap.max(b.gap);
        let (rect, own) = match b.thing {
            Thing::Box(r) => (r, 0),
            Thing::Round(r, own) => (r, own),
            Thing::Slant(s) => (
                (
                    (s.a.0.min(s.b.0), s.a.1.min(s.b.1)),
                    (s.a.0.max(s.b.0), s.a.1.max(s.b.1)),
                ),
                s.r,
            ),
        };
        let holes = if b.hole {
            self.via.drill + self.via.spacing
        } else {
            0
        };
        let reach = (own + gap + radius.max(self.via.radius)).max(holes);
        let hit = |p: Pt, q: Pt, r: i64| match b.thing {
            Thing::Box(k) => overlap((p, q), k, r + gap),
            Thing::Round(k, own) => within((p, q), k, own + r + gap),
            Thing::Slant(s) => meets(
                Seg {
                    a: p,
                    b: q,
                    r,
                    face: s.face,
                },
                s,
                gap,
            ),
        };
        let first = |v: &[i64], lo: i64| v.partition_point(|&k| k <= lo).saturating_sub(1);
        let end = |v: &[i64], hi: i64| v.partition_point(|&k| k < hi);
        let faces = if b.face == 0 {
            1..=self.layers
        } else {
            b.face..=b.face
        };
        for y in first(&self.ys, rect.0 .1 - reach)..end(&self.ys, rect.1 .1 + reach) {
            for x in first(&self.xs, rect.0 .0 - reach)..end(&self.xs, rect.1 .0 + reach) {
                let p = (self.xs[x], self.ys[y]);
                let right = x + 1 < self.xs.len() && hit(p, (self.xs[x + 1], p.1), radius);
                let down = y + 1 < self.ys.len() && hit(p, (p.0, self.ys[y + 1]), radius);
                let through = hit(p, p, self.via.radius) || b.hole && within((p, p), rect, holes);
                let mut count = |cell: usize, k: usize| {
                    let v = &mut map[cell][k];
                    *v = if more { *v + 1 } else { *v - 1 }
                };
                for face in faces.clone() {
                    let cell = self.cell(x, y, face);
                    if right {
                        count(cell, RIGHT)
                    }
                    if down {
                        count(cell, DOWN)
                    }
                }
                // A via goes through every layer, so one count is enough.
                if through {
                    count(self.cell(x, y, 1), THROUGH)
                }
            }
        }
    }
    /// The cell and direction of the step between two neighbours.
    fn step(&self, a: Node, b: Node) -> (usize, usize) {
        if a.2 != b.2 {
            (self.cell(a.0, a.1, 1), THROUGH)
        } else if a.1 == b.1 {
            (self.cell(a.0.min(b.0), a.1, a.2), RIGHT)
        } else {
            (self.cell(a.0, a.1.min(b.1), a.2), DOWN)
        }
    }
    /// The copper of a net that is found, for the others to stay away from.
    fn blocks(&self, lines: &[Line], radius: i64, gap: i64) -> Vec<Block> {
        let mut out = vec![];
        for line in lines {
            let mut i = 0;
            while i + 1 < line.len() {
                let (a, mut b) = (line[i], line[i + 1]);
                i += 1;
                if a.2 != b.2 {
                    let p = self.at(a);
                    out.push(Block {
                        thing: Thing::Round((p, p), self.via.radius),
                        face: 0,
                        gap,
                        hole: true,
                    });
                    continue;
                }
                while i + 1 < line.len()
                    && line[i + 1].2 == a.2
                    && (line[i + 1].0 == b.0) == (a.0 == b.0)
                {
                    i += 1;
                    b = line[i]
                }
                let (p, q) = (self.at(a), self.at(b));
                out.push(Block {
                    thing: Thing::Round(
                        ((p.0.min(q.0), p.1.min(q.1)), (p.0.max(q.0), p.1.max(q.1))),
                        radius,
                    ),
                    face: a.2,
                    gap,
                    hole: false,
                })
            }
        }
        out
    }
}

/// How a search treats the tracks of others.
#[derive(Clone, Copy)]
enum Others {
    Cost(i64),
    Wall,
}
struct Ask<'a> {
    class: &'a Class,
    prefer: usize,
    others: Others,
    via: i64,
    /// Vias that are left for this net.
    left: usize,
    /// The ones it has.
    vias: Vec<Pt>,
}

impl Field {
    /// The cheapest way from what is connected to any pad that is not.
    fn search(
        &self,
        m: &mut Memory,
        ask: &Ask,
        starts: &[Node],
        ends: &[(Pt, usize)],
        levels: usize,
    ) -> Option<Line> {
        let (w, l) = (self.xs.len(), self.layers);
        let id = |n: Node, dir: usize, k: usize| (self.cell(n.0, n.1, n.2) * 2 + dir) * levels + k;
        let node = |s: usize| {
            let c = s / levels / 2;
            ((c / l) % w, c / l / w, c % l + 1)
        };
        let size = self.solid.len() * l * 2 * levels;
        if size > u32::MAX as usize {
            return None;
        }
        if m.cost.len() < size {
            m.cost.resize(size, 0);
            m.from.resize(size, 0);
            m.seen.resize(size, 0);
        }
        m.now += 1;
        let guess = |p: Pt| {
            ends.iter()
                .map(|(q, _)| (p.0 - q.0).abs() + (p.1 - q.1).abs())
                .min()
                .unwrap_or(0)
        };
        let mut heap = BinaryHeap::new();
        for &n in starts {
            for dir in 0..2 {
                let s = id(n, dir, 0);
                m.seen[s] = m.now;
                m.cost[s] = 0;
                m.from[s] = s as u32;
                heap.push(Reverse((guess(self.at(n)), 0i64, s)))
            }
        }
        let apart = i128::from((self.via.drill + self.via.spacing).max(2 * self.via.radius));
        while let Some(Reverse((_, cost, s))) = heap.pop() {
            if m.cost[s] != cost {
                continue;
            }
            m.steps += 1;
            let u = node(s);
            let p = self.at(u);
            if ends.iter().any(|&(q, f)| q == p && (f == 0 || f == u.2)) {
                let mut line = vec![u];
                let mut k = s;
                while m.from[k] as usize != k {
                    k = m.from[k] as usize;
                    let n = node(k);
                    if *line.last().unwrap() != n {
                        line.push(n)
                    }
                }
                line.reverse();
                return Some(line);
            }
            let level = s % levels;
            let dir = s / levels % 2;
            let mut offer = |t: usize, g: i64, h: i64| {
                if m.seen[t] != m.now || g < m.cost[t] {
                    m.seen[t] = m.now;
                    m.cost[t] = g;
                    m.from[t] = s as u32;
                    heap.push(Reverse((g + h, g, t)))
                }
            };
            for (dx, dy, turn) in [(1, 0, 0), (-1, 0, 0), (0, 1, 1), (0, -1, 1)] {
                let (Some(x), Some(y)) = (u.0.checked_add_signed(dx), u.1.checked_add_signed(dy))
                else {
                    continue;
                };
                if x >= w || y >= self.ys.len() {
                    continue;
                }
                let v = (x, y, u.2);
                let (cell, k) = self.step(u, v);
                if ask.class.fixed[cell][k] > 0 {
                    continue;
                }
                let crowd = i64::from(ask.class.tracks[cell][k]);
                let q = self.at(v);
                let length = (q.0 - p.0).abs() + (q.1 - p.1).abs();
                let mut g = cost + length;
                if u.2 != ask.prefer {
                    g += length / 3
                }
                if dir != turn {
                    g += BEND
                }
                match ask.others {
                    Others::Wall if crowd > 0 => continue,
                    Others::Wall => {}
                    Others::Cost(c) => g += crowd * c + self.past[self.cell(v.0, v.1, v.2)],
                }
                offer(id(v, turn, level), g, guess(q))
            }
            let here = self.cell(u.0, u.1, 1);
            if ask.left == 0
                || levels > 1 && level + 1 == levels
                || self.solid[here / l]
                || ask.class.fixed[here][THROUGH] > 0
                || ask.vias.iter().any(|&v| dist(v, p) < apart * apart)
            {
                continue;
            }
            let crowd = i64::from(ask.class.tracks[here][THROUGH]);
            let extra = match ask.others {
                Others::Wall if crowd > 0 => continue,
                Others::Wall => 0,
                Others::Cost(c) => crowd * 2 * c,
            };
            // Vias on the way here are not in the list yet.
            let (mut k, mut tight) = (s, false);
            loop {
                let prev = m.from[k] as usize;
                if prev == k {
                    break;
                }
                let (a, b) = (node(k), node(prev));
                if a.2 != b.2 && dist(self.at(a), p) < apart * apart {
                    tight = true;
                    break;
                }
                k = prev
            }
            if tight {
                continue;
            }
            let next = if levels > 1 { level + 1 } else { 0 };
            for face in (1..=l).filter(|&f| f != u.2) {
                let v = (u.0, u.1, face);
                let g = cost + ask.via + extra + self.past[self.cell(v.0, v.1, face)];
                for turn in 0..2 {
                    let t = id(v, turn, next);
                    if m.seen[t] != m.now || g < m.cost[t] {
                        m.seen[t] = m.now;
                        m.cost[t] = g;
                        m.from[t] = s as u32;
                        heap.push(Reverse((g + guess(p), g, t)))
                    }
                }
            }
        }
        None
    }
    /// A tree through all pads of a net.
    fn connect(
        &self,
        m: &mut Memory,
        class: &Class,
        job: &Job,
        pads: &[(Pt, usize)],
        others: Others,
    ) -> Option<Vec<Line>> {
        // If the first lines take all vias, look again with dearer ones.
        for price in [1, 4, 16] {
            let mut ask = Ask {
                class,
                prefer: job.prefer,
                others,
                via: VIA * price,
                left: job.vias,
                vias: vec![],
            };
            let mut todo = pads.to_vec();
            let mut tree = vec![];
            let mut lines = vec![];
            let enter = |tree: &mut Vec<Node>, (p, face): (Pt, usize)| {
                let x = self.xs.binary_search(&p.0).unwrap();
                let y = self.ys.binary_search(&p.1).unwrap();
                tree.extend(
                    (1..=self.layers)
                        .filter(|&f| face == 0 || f == face)
                        .map(|f| (x, y, f)),
                )
            };
            enter(&mut tree, todo.remove(0));
            while !todo.is_empty() {
                let changes = |l: &Line| l.windows(2).filter(|w| w[0].2 != w[1].2).count();
                let mut line = self.search(m, &ask, &tree, &todo, 1);
                if line.as_ref().is_some_and(|l| changes(l) > ask.left) {
                    line = self.search(m, &ask, &tree, &todo, ask.left + 1)
                }
                let Some(line) = line else { break };
                ask.left -= changes(&line);
                for w in line.windows(2).filter(|w| w[0].2 != w[1].2) {
                    ask.vias.push(self.at(w[0]));
                    tree.extend((1..=self.layers).map(|f| (w[0].0, w[0].1, f)))
                }
                let &last = line.last().unwrap();
                let i = todo
                    .iter()
                    .position(|&(p, f)| p == self.at(last) && (f == 0 || f == last.2))
                    .unwrap();
                enter(&mut tree, todo.remove(i));
                tree.extend(line.iter().copied());
                tree.sort_unstable();
                tree.dedup();
                lines.push(line)
            }
            if todo.is_empty() {
                return Some(lines);
            }
        }
        None
    }
    fn price(&self, lines: &[Line], prefer: usize) -> i64 {
        let mut sum = 0;
        for l in lines {
            for w in l.windows(2) {
                let (p, q) = (self.at(w[0]), self.at(w[1]));
                let length = (q.0 - p.0).abs() + (q.1 - p.1).abs();
                sum += if w[0].2 != w[1].2 {
                    VIA
                } else if w[0].2 != prefer {
                    length + length / 3
                } else {
                    length
                }
            }
            for w in l.windows(3) {
                let same = w[0].2 == w[1].2 && w[1].2 == w[2].2;
                if same && (w[0].0 == w[1].0) != (w[1].0 == w[2].0) {
                    sum += BEND
                }
            }
        }
        sum
    }
}

/// Lines to route on: through every pad, midway between pads, and evenly in between.
fn axis(pads: &[Rect], centers: Vec<i64>, across: bool, limit: i64, margin: i64) -> Vec<i64> {
    let pick = |p: Pt| if across { p.1 } else { p.0 };
    let mut lines = centers;
    lines.sort_unstable();
    lines.dedup();
    let mut wanted = vec![margin, limit - margin];
    let mut sides: Vec<Pt> = pads.iter().map(|r| (pick(r.0), pick(r.1))).collect();
    sides.sort_unstable();
    sides.dedup();
    for (i, a) in sides.iter().enumerate() {
        if let Some(b) = sides[i + 1..].iter().find(|b| b.0 > a.1) {
            if b.0 - a.1 < 2_500_000 {
                wanted.push((a.1 + b.0) / 2)
            }
        }
    }
    let pitch = 250_000.max(limit / 240);
    wanted.extend((1..limit / pitch).map(|i| i * pitch));
    for v in wanted {
        let i = lines.partition_point(|&k| k < v);
        let near = |k: Option<&i64>| k.is_some_and(|k| (k - v).abs() < 60_000);
        if !near(lines.get(i)) && !near(i.checked_sub(1).and_then(|i| lines.get(i))) {
            lines.insert(i, v)
        }
    }
    lines
}

/// Lines for every job, or the job that has no way even through the tracks of others.
/// `Err(None)` means that they kept getting in each other's way.
pub fn solve(b: &Board, jobs: &[Job], via: Via) -> Result<Vec<Vec<Path>>, Option<usize>> {
    let edge = b.d.edge.unwrap_or(b.gap());
    let pads: Vec<_> = b
        .features
        .iter()
        .filter(|f| matches!(f.shape, Shape::Pad(_)))
        .collect();
    let mine: Vec<Vec<(Pt, usize)>> = jobs
        .iter()
        .map(|j| {
            pads.iter()
                .filter(|f| f.net == j.net)
                .map(|f| (f.at, f.layer))
                .collect()
        })
        .collect();
    let rects: Vec<Rect> = pads.iter().map(|f| bounds(f)).collect();
    let margin = edge + jobs.iter().map(|j| j.width / 2).max().unwrap_or(0);
    let ends = || mine.iter().flatten();
    let xs = axis(
        &rects,
        ends().map(|p| p.0 .0).collect(),
        false,
        b.d.size.0,
        margin,
    );
    let ys = axis(
        &rects,
        ends().map(|p| p.0 .1).collect(),
        true,
        b.d.size.1,
        margin,
    );
    let cells = xs.len() * ys.len();
    let mut f = Field {
        xs,
        ys,
        layers: b.layers,
        via,
        solid: vec![false; cells],
        past: vec![0; cells * b.layers],
    };
    // Where a via is never possible.
    for (y, &q) in f.ys.iter().enumerate() {
        for (x, &p) in f.xs.iter().enumerate() {
            let at = ((p, q), (p, q));
            let m = edge + via.radius;
            f.solid[y * f.xs.len() + x] = p < m
                || q < m
                || p + m > b.d.size.0
                || q + m > b.d.size.1
                || rects.iter().any(|&r| overlap(at, r, via.radius))
                || b.holes()
                    .chain(
                        b.features
                            .iter()
                            .filter(|f| f.drill > 0)
                            .map(|f| (f.at, f.drill)),
                    )
                    .any(|(c, d)| {
                        4 * dist(c, (p, q)) < i128::from(d + via.drill + 2 * via.spacing).pow(2)
                    })
        }
    }
    let own: Vec<Vec<Block>> = jobs
        .iter()
        .map(|j| {
            pads.iter()
                .filter(|f| f.net == j.net)
                .map(|f| Block {
                    thing: Thing::Box(bounds(f)),
                    face: f.layer,
                    gap: b.limits[f.net].1,
                    hole: false,
                })
                .collect()
        })
        .collect();
    let mut fixed: Vec<Block> = vec![];
    for (at, d) in b.holes() {
        let r = d / 2;
        fixed.push(Block {
            thing: Thing::Box(((at.0 - r, at.1 - r), (at.0 + r, at.1 + r))),
            face: 0,
            gap: b.gap(),
            hole: false,
        })
    }
    for k in &b.features {
        let gap = b.limits[k.net].1;
        if let Shape::Trace(pts) = &k.shape {
            fixed.extend(pts.windows(2).map(|w| Block {
                thing: Thing::Slant(Seg {
                    a: w[0],
                    b: w[1],
                    r: k.corner,
                    face: k.layer,
                }),
                face: k.layer,
                gap,
                hole: false,
            }))
        } else {
            fixed.push(Block {
                thing: Thing::Box(bounds(k)),
                face: k.layer,
                gap,
                hole: false,
            })
        }
    }
    let mut classes: Vec<Class> = vec![];
    let mut of = vec![];
    for j in jobs {
        let (radius, gap) = (j.width / 2, b.limits[j.net].1);
        let known = classes
            .iter()
            .position(|c| c.radius == radius && c.gap == gap);
        of.push(known.unwrap_or_else(|| {
            let mut map = vec![[0; 3]; cells * b.layers];
            for k in &fixed {
                f.add(radius, gap, &mut map, k, true)
            }
            for (_, area) in b.mounts() {
                // The body of a mount has its room already.
                let k = Block {
                    thing: Thing::Box(area),
                    face: 0,
                    gap: 0,
                    hole: false,
                };
                f.add(radius, 0, &mut map, &k, true)
            }
            for y in 0..f.ys.len() {
                for x in 0..f.xs.len() {
                    let m = edge + radius;
                    let (p, q) = (f.xs[x], f.ys[y]);
                    let out = |p: i64, limit: i64| p < m || p + m > limit;
                    let (ox, oy) = (out(p, b.d.size.0), out(q, b.d.size.1));
                    let next =
                        |v: &[i64], i: usize, limit| v.get(i + 1).is_none_or(|&k| out(k, limit));
                    for face in 1..=b.layers {
                        let c = f.cell(x, y, face);
                        map[c][RIGHT] += u16::from(ox || oy || next(&f.xs, x, b.d.size.0));
                        map[c][DOWN] += u16::from(ox || oy || next(&f.ys, y, b.d.size.1));
                    }
                }
            }
            classes.push(Class {
                radius,
                gap,
                fixed: map,
                tracks: vec![[0; 3]; cells * b.layers],
            });
            classes.len() - 1
        }))
    }
    let mut memory = Memory {
        cost: vec![],
        from: vec![],
        seen: vec![],
        now: 0,
        steps: 0,
    };
    let mut lines: Vec<Vec<Line>> = vec![vec![]; jobs.len()];
    let around = |f: &Field, c: &mut Class, i: usize, begin: bool| {
        let (r, g) = (c.radius, c.gap);
        for k in &own[i] {
            f.add(r, g, &mut c.fixed, k, !begin)
        }
        for &rect in &jobs[i].avoid {
            let k = Block {
                thing: Thing::Box(rect),
                face: 0,
                gap: 0,
                hole: false,
            };
            // It needs no clearance beyond the copper itself.
            f.add(r, 0, &mut c.fixed, &k, begin)
        }
    };
    let publish = |f: &Field, classes: &mut [Class], i: usize, lines: &[Line], more: bool| {
        let blocks = f.blocks(lines, jobs[i].width / 2, b.limits[jobs[i].net].1);
        for c in classes {
            for k in &blocks {
                f.add(c.radius, c.gap, &mut c.tracks, k, more)
            }
        }
    };
    // Short nets first. They have the fewest ways to go.
    let spread = |i: usize| {
        let x = mine[i].iter().map(|p| p.0 .0);
        let y = mine[i].iter().map(|p| p.0 .1);
        x.clone().max().unwrap() - x.min().unwrap() + y.clone().max().unwrap() - y.min().unwrap()
    };
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by_key(|&i| (spread(i), i));
    let mut done = false;
    let mut crowd = 200_000i64;
    for round in 0..ROUNDS {
        let mut quiet = true;
        for &i in &order {
            let c = of[i];
            if round > 0 {
                publish(&f, &mut classes, i, &lines[i], false);
                let mut free = true;
                for l in &lines[i] {
                    for w in l.windows(2) {
                        let (cell, k) = f.step(w[0], w[1]);
                        if classes[c].tracks[cell][k] > 0 {
                            free = false;
                            for n in w {
                                let cell = f.cell(n.0, n.1, n.2);
                                f.past[cell] += 60_000
                            }
                        }
                    }
                }
                if free {
                    publish(&f, &mut classes, i, &lines[i], true);
                    continue;
                }
            }
            quiet = false;
            around(&f, &mut classes[c], i, true);
            let found = f.connect(
                &mut memory,
                &classes[c],
                &jobs[i],
                &mine[i],
                Others::Cost(crowd),
            );
            around(&f, &mut classes[c], i, false);
            lines[i] = found.ok_or(Some(i))?;
            publish(&f, &mut classes, i, &lines[i], true)
        }
        if quiet {
            done = true;
            break;
        }
        if memory.steps > EFFORT {
            break;
        }
        crowd = (crowd * 3 / 2).min(20_000_000);
        let n = order.len();
        order.rotate_left((n / 3).max(1) % n)
    }
    if !done {
        return Err(None);
    }
    // All have a way now. Take out the detours that are no longer needed.
    for _ in 0..3 {
        let mut better = false;
        for i in 0..jobs.len() {
            let c = of[i];
            publish(&f, &mut classes, i, &lines[i], false);
            around(&f, &mut classes[c], i, true);
            let found = f.connect(&mut memory, &classes[c], &jobs[i], &mine[i], Others::Wall);
            around(&f, &mut classes[c], i, false);
            if let Some(l) = found {
                if f.price(&l, jobs[i].prefer) < f.price(&lines[i], jobs[i].prefer) {
                    lines[i] = l;
                    better = true
                }
            }
            publish(&f, &mut classes, i, &lines[i], true)
        }
        if !better {
            break;
        }
    }
    Ok(lines
        .iter()
        .map(|net| {
            net.iter()
                .map(|l| l.iter().map(|&n| (f.at(n), n.2)).collect())
                .collect()
        })
        .collect())
}
