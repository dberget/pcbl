// SPDX-License-Identifier: Apache-2.0
//! Deterministic rectilinear A* on pad coordinates and a bounded routing grid.
//! All emitted features go through the same downstream checks as manual copper.
use crate::{
    area,
    board::*,
    geometry::{bounds, meets, Seg},
    lang::{Pt, RouteSpec, Site},
    untangle,
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap, HashMap},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
struct State {
    x: usize,
    y: usize,
    face: usize,
    vias: usize,
    dir: u8,
}
type Path = Vec<(Pt, usize)>;
type Rect = (Pt, Pt);
fn intersects((a, b): Rect, (c, d): Rect, g: i64) -> bool {
    a.0 < d.0 + g && c.0 < b.0 + g && a.1 < d.1 + g && c.1 < b.1 + g
}
fn box_of(p: Pt, q: Pt) -> Rect {
    ((p.0.min(q.0), p.1.min(q.1)), (p.0.max(q.0), p.1.max(q.1)))
}
struct Obstacle {
    rect: Rect,
    face: usize,
    clearance: i64,
    trace: Option<Seg>,
}
struct Grid {
    xs: Vec<i64>,
    ys: Vec<i64>,
    layers: usize,
    pref: usize,
    radius: i64,
    via: i64,
    drill: i64,
    edge: i64,
    size: Pt,
    obstacles: Vec<Obstacle>,
    no_via: Vec<Rect>,
    holes: Vec<(Pt, i64)>,
    spacing: i64,
    /// The obstacles that can matter in each square of the board.
    near: Vec<Vec<u32>>,
    /// Answers about vias: 0 is not asked yet, 1 free, 2 not.
    asked: RefCell<Vec<u8>>,
}
const SQUARE: i64 = 1_000_000;
impl Grid {
    fn square(&self, p: Pt) -> (usize, usize) {
        let k = |v: i64, limit: i64| (v.clamp(0, limit) / SQUARE) as usize;
        (k(p.0, self.size.0), k(p.1, self.size.1))
    }
    fn columns(&self) -> usize {
        (self.size.0 / SQUARE) as usize + 1
    }
    fn index(&mut self) {
        let rows = (self.size.1 / SQUARE) as usize + 1;
        let mut near = vec![vec![]; self.columns() * rows];
        for (i, ob) in self.obstacles.iter().enumerate() {
            let m = self.via.max(self.radius) + ob.trace.map_or(0, |t| t.r) + ob.clearance;
            let (a, b) = ob.rect;
            let (lo, hi) = (
                self.square((a.0 - m, a.1 - m)),
                self.square((b.0 + m, b.1 + m)),
            );
            for y in lo.1..=hi.1 {
                for x in lo.0..=hi.0 {
                    near[y * self.columns() + x].push(i as u32)
                }
            }
        }
        self.near = near;
        self.asked = RefCell::new(vec![0; self.xs.len() * self.ys.len()])
    }
    /// Whether a via fits at a crossing of the grid.
    fn opening(&self, x: usize, y: usize) -> bool {
        let k = y * self.xs.len() + x;
        let known = self.asked.borrow()[k];
        if known > 0 {
            return known == 1;
        }
        let p = (self.xs[x], self.ys[y]);
        let free = self.clear(p, p, 0);
        self.asked.borrow_mut()[k] = if free { 1 } else { 2 };
        free
    }
    fn new(b: &Board, net: usize, w: i64, pref: usize, avoid: &[Rect]) -> Self {
        let fab = &b.d.fab;
        let drill = fab["min_via_drill"];
        let via = (drill + 1) / 2 + fab["min_annular_ring"];
        let mut grid = Self {
            xs: vec![],
            ys: vec![],
            layers: b.layers,
            pref,
            radius: w / 2,
            via,
            drill,
            edge: b.d.edge.unwrap_or(b.gap()),
            size: b.d.size,
            obstacles: vec![],
            no_via: vec![],
            holes: vec![],
            spacing: fab.get("min_hole_spacing").copied().unwrap_or(0),
            near: vec![],
            asked: Default::default(),
        };
        for ((x, y), d) in b.holes() {
            let r = d / 2;
            grid.holes.push(((x, y), d));
            grid.obstacles.push(Obstacle {
                rect: ((x - r, y - r), (x + r, y + r)),
                face: 0,
                clearance: b.gap(),
                trace: None,
            });
        }
        for rect in avoid.iter().copied().chain(b.mounts().map(|m| m.1)) {
            grid.obstacles.push(Obstacle {
                rect,
                face: 0,
                clearance: 0,
                trace: None,
            })
        }
        for f in &b.features {
            if f.drill > 0 {
                grid.holes.push((f.at, f.drill))
            }
            if matches!(f.shape, Shape::Pad(_)) {
                grid.no_via.push(bounds(f));
                if f.net == net {
                    grid.xs.push(f.at.0);
                    grid.ys.push(f.at.1)
                }
            }
            if f.net == net {
                continue;
            }
            let gap = b.limits[f.net].1.max(b.limits[net].1);
            if let Shape::Trace(pts) = &f.shape {
                for pair in pts.windows(2) {
                    let s = Seg {
                        a: pair[0],
                        b: pair[1],
                        face: f.layer,
                        r: f.corner,
                    };
                    grid.obstacles.push(Obstacle {
                        face: f.layer,
                        clearance: gap,
                        rect: box_of(s.a, s.b),
                        trace: Some(s),
                    })
                }
            } else {
                grid.obstacles.push(Obstacle {
                    face: f.layer,
                    clearance: gap,
                    rect: bounds(f),
                    trace: None,
                })
            }
        }
        let pitch = 250000.max(b.d.size.0.max(b.d.size.1) / 180);
        for (axis, limit) in [(&mut grid.xs, b.d.size.0), (&mut grid.ys, b.d.size.1)] {
            let lo = grid.edge + grid.radius;
            axis.extend((0..=limit / pitch).map(|i| i * pitch));
            axis.extend([lo, limit - lo]);
            axis.sort_unstable();
            axis.dedup()
        }
        grid.index();
        grid
    }
    fn point(&self, s: State) -> Pt {
        (self.xs[s.x], self.ys[s.y])
    }
    fn clear(&self, p: Pt, q: Pt, face: usize) -> bool {
        let r = if face == 0 { self.via } else { self.radius };
        let (lo, hi) = box_of(p, q);
        let margin = self.edge + r;
        if lo.0 < margin
            || lo.1 < margin
            || hi.0 + margin > self.size.0
            || hi.1 + margin > self.size.1
        {
            return false;
        }
        if face == 0 {
            if self
                .no_via
                .iter()
                .any(|&rect| intersects((lo, hi), rect, r))
            {
                return false;
            }
            if self.holes.iter().any(|&(at, d)| {
                4 * dist(at, p) < i128::from(d + self.drill + 2 * self.spacing).pow(2)
            }) {
                return false;
            }
        }
        let (a, b) = (self.square(lo), self.square(hi));
        for ob in (a.1..=b.1)
            .flat_map(|y| (a.0..=b.0).map(move |x| (x, y)))
            .flat_map(|(x, y)| &self.near[y * self.columns() + x])
            .map(|&i| &self.obstacles[i as usize])
        {
            if face != 0 && ob.face != 0 && ob.face != face {
                continue;
            }
            let extra = ob.trace.map_or(0, |t| t.r);
            if !intersects((lo, hi), ob.rect, r + extra + ob.clearance) {
                continue;
            }
            if let Some(t) = ob.trace {
                if !meets(
                    Seg {
                        a: p,
                        b: q,
                        r,
                        face: t.face,
                    },
                    t,
                    ob.clearance,
                ) {
                    continue;
                }
            }
            return false;
        }
        true
    }
    fn find(
        &self,
        starts: &BTreeSet<(Pt, usize)>,
        b: &Feature,
        cap: usize,
        limit: usize,
    ) -> Result<Path> {
        self.seek(
            starts,
            |p| (b.at.0 - p.0).abs() + (b.at.1 - p.1).abs(),
            |p, u| p == b.at && b.faces(self.layers).contains(&u.face),
            cap,
            limit,
        )
    }
    /// The cheapest path to where `there` says yes. `estimate` is never more than
    /// what is left to go.
    fn seek(
        &self,
        starts: &BTreeSet<(Pt, usize)>,
        estimate: impl Fn(Pt) -> i64,
        there: impl Fn(Pt, State) -> bool,
        cap: usize,
        limit: usize,
    ) -> Result<Path> {
        let mut frontier = BinaryHeap::new();
        let mut visited = HashMap::new();
        for &(origin, face) in starts {
            let s = State {
                x: self.xs.binary_search(&origin.0).unwrap(),
                y: self.ys.binary_search(&origin.1).unwrap(),
                face,
                vias: 0,
                dir: 0,
            };
            if self.clear(origin, origin, face) {
                visited.insert(s, (0i64, s));
                frontier.push(Reverse((estimate(origin), 0i64, s)))
            }
        }
        while let Some(Reverse((_, cost, u))) = frontier.pop() {
            if visited[&u].0 != cost {
                continue;
            }
            let p = self.point(u);
            if there(p, u) {
                let mut nodes = vec![];
                let mut k = u;
                loop {
                    nodes.push((self.point(k), k.face));
                    let prev = visited[&k].1;
                    if prev == k {
                        break;
                    }
                    k = prev
                }
                nodes.reverse();
                return Ok(nodes);
            }
            ensure!(
                visited.len() < limit,
                "search exceeded {limit} routing states"
            );
            let mut offer = |s: State, step: i64| {
                let g = cost + step;
                if visited.get(&s).is_none_or(|v| g < v.0) {
                    visited.insert(s, (g, u));
                    frontier.push(Reverse((g + estimate(self.point(s)), g, s)))
                }
            };
            for (dx, dy, dir) in [(1, 0, 1), (-1, 0, 1), (0, 1, 2), (0, -1, 2)] {
                let Some(x) = u.x.checked_add_signed(dx) else {
                    continue;
                };
                let Some(y) = u.y.checked_add_signed(dy) else {
                    continue;
                };
                if x >= self.xs.len() || y >= self.ys.len() {
                    continue;
                }
                let s = State { x, y, dir, ..u };
                let q = self.point(s);
                if !self.clear(p, q, u.face) {
                    continue;
                }
                let step = (q.0 - p.0).abs() + (q.1 - p.1).abs();
                let bend = if u.dir != 0 && u.dir != dir {
                    350000
                } else {
                    0
                };
                let penalty = if u.face == self.pref { 0 } else { step / 3 };
                offer(s, step + penalty + bend)
            }
            drop(offer);
            if u.vias < cap && u.dir != 0 && self.opening(u.x, u.y) {
                // An earlier via on this branch has not been emitted yet.
                let mut k = u;
                let mut collision = false;
                while k.vias > 0 {
                    let prev = visited[&k].1;
                    if prev.face != k.face
                        && dist(self.point(k), p)
                            < i128::from((self.drill + self.spacing).max(2 * self.via)).pow(2)
                    {
                        collision = true;
                        break;
                    }
                    k = prev
                }
                if collision {
                    continue;
                }
                for face in 1..=self.layers {
                    if face == u.face {
                        continue;
                    }
                    let s = State {
                        face,
                        vias: u.vias + 1,
                        dir: 0,
                        ..u
                    };
                    let g = cost + 3000000;
                    if visited.get(&s).is_none_or(|v| g < v.0) {
                        visited.insert(s, (g, u));
                        frontier.push(Reverse((g + estimate(p), g, s)))
                    }
                }
            }
        }
        bail!("there is no free path with at most {cap} more vias")
    }
}

fn emit(b: &mut Board, site: Site, net: usize, width: i64, g: untangle::Via, path: Path) -> usize {
    let mut vias = 0;
    let mut points = vec![path[0].0];
    let trace = |pts: Vec<Pt>, layer| Feature {
        site,
        net,
        shape: Shape::Trace(pts),
        at: (0, 0),
        size: (width, width),
        corner: width / 2,
        drill: 0,
        layer,
        block: String::new(),
    };
    for pair in path.windows(2) {
        let (p, face) = pair[0];
        let (q, next) = pair[1];
        if face != next {
            if points.len() > 1 {
                b.features.push(trace(points, face))
            }
            points = vec![q];
            vias += 1;
            b.features.push(Feature {
                site,
                net,
                shape: Shape::Via,
                at: p,
                size: (2 * g.radius, 2 * g.radius),
                corner: g.radius,
                drill: g.drill,
                layer: 0,
                block: String::new(),
            });
        } else if p != q {
            if points.len() >= 2 {
                let a = points[points.len() - 2];
                if (a.0 == p.0 && p.0 == q.0) || (a.1 == p.1 && p.1 == q.1) {
                    points.pop();
                }
            }
            points.push(q)
        }
    }
    if points.len() > 1 {
        b.features.push(trace(points, path.last().unwrap().1))
    }
    vias
}
fn via(b: &Board) -> untangle::Via {
    let fab = &b.d.fab;
    let drill = fab["min_via_drill"];
    untangle::Via {
        radius: (drill + 1) / 2 + fab["min_annular_ring"],
        drill,
        spacing: fab.get("min_hole_spacing").copied().unwrap_or(0),
    }
}
/// What a net asks for, in numbers.
fn wish(b: &Board, net: usize, spec: &RouteSpec) -> Result<untangle::Job> {
    let min = b.limits[net].0;
    let width = b.width(net, spec);
    ensure!(
        width >= min && width % 2 == 0,
        "width must be even nm and at least {min} nm{}",
        b.why(net)
    );
    let pref = spec.prefer.as_deref().unwrap_or("F.Cu");
    let prefer = (1..=b.layers)
        .find(|&f| layer_name(f, b.layers) == pref)
        .with_context(|| format!("unknown layer {pref}"))?;
    let avoid = spec
        .avoid
        .iter()
        .map(|k| {
            b.d.top
                .keepouts
                .get(k)
                .copied()
                .with_context(|| format!("unknown keepout {k}"))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(untangle::Job {
        net,
        width,
        prefer,
        vias: spec.max_vias.unwrap_or(4),
        avoid,
    })
}
fn route_net(b: &mut Board, net: usize, site: Site, spec: &RouteSpec) -> Result<()> {
    let untangle::Job {
        width,
        prefer: face,
        vias: mut remaining,
        avoid,
        ..
    } = wish(b, net, spec)?;
    let mut todo: Vec<_> = (0..b.lands.len())
        .filter(|&i| b.features[i].net == net)
        .collect();
    ensure!(!todo.is_empty(), "no terminals");
    let mut tree = vec![todo.remove(0)];
    let mut starts = BTreeSet::new();
    while !todo.is_empty() {
        let terminal = &b.features[*tree.last().unwrap()];
        starts.extend(terminal.faces(b.layers).map(|face| (terminal.at, face)));
        let mut pairs = vec![];
        for &i in &tree {
            for &j in &todo {
                pairs.push((dist(b.features[i].at, b.features[j].at), i, j))
            }
        }
        pairs.sort_unstable();
        let grid = Grid::new(b, net, width, face, &avoid);
        let mut last = None;
        let mut joined = false;
        let mut targets = BTreeSet::new();
        for (_, i, j) in pairs.into_iter().filter(|p| targets.insert(p.2)).take(16) {
            match grid.find(&starts, &b.features[j], remaining, 250_000) {
                Ok(path) => {
                    starts.extend(path.iter().copied());
                    remaining -= emit(b, site, net, width, via(b), path);
                    tree.push(j);
                    todo.retain(|&v| v != j);
                    joined = true;
                    break;
                }
                Err(e) => {
                    last = Some(e.context(format!(
                        "{} to {}",
                        b.pin_name(b.lands[i].pin),
                        b.pin_name(b.lands[j].pin)
                    )))
                }
            }
        }
        if !joined {
            return Err(last.context("no terminal pairs")?);
        }
    }
    Ok(())
}
/// Whether the router is what failed.
pub fn gave_up(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains(": cannot route ")
}
/// All nets at once, after one by one has failed.
fn together(b: &mut Board, jobs: &[(usize, Site, &RouteSpec)]) -> Result<bool> {
    let wishes = jobs
        .iter()
        .map(|&(net, _, spec)| wish(b, net, spec))
        .collect::<Result<Vec<_>>>()?;
    let via = via(b);
    let Ok(found) = untangle::solve(b, &wishes, via) else {
        return Ok(false);
    };
    for ((job, wish), paths) in jobs.iter().zip(&wishes).zip(found) {
        for path in paths {
            emit(b, job.1, job.0, wish.width, via, path);
        }
    }
    Ok(true)
}
/// Joins the pads of a net to its pour on another layer, each with a short track and
/// a via.
fn stitch(b: &mut Board, net: usize, site: Site, spec: &RouteSpec) -> Result<()> {
    let job = wish(b, net, spec)?;
    let radius = via(b).radius;
    // Whether a pour of this net is there, with room for copper of this radius.
    let poured = |b: &Board, p: Pt, face: usize, r: i64| {
        let first = b.pours.iter().filter(|q| q.layer == face).find(|q| {
            let m = if q.net == net {
                r
            } else {
                r + b.limits[net].1.max(b.limits[q.net].1)
            };
            let around = [(0, 0), (-m, 0), (m, 0), (0, -m), (0, m)];
            let mut inside = around
                .iter()
                .map(|&d| q.area.is_empty() || area::covers(&q.area, add(p, d)));
            if q.net == net {
                inside.all(|i| i)
            } else {
                inside.any(|i| i)
            }
        });
        first.is_some_and(|q| q.net == net)
    };
    for i in 0..b.lands.len() {
        let pad = &b.features[i];
        if pad.net != net || pad.faces(b.layers).any(|f| poured(b, pad.at, f, 0)) {
            continue;
        }
        let grid = Grid::new(b, net, job.width, job.prefer, &job.avoid);
        let starts = pad.faces(b.layers).map(|f| (pad.at, f)).collect();
        // A via that is there already does as well.
        let known: BTreeSet<_> = b.features[b.lands.len()..]
            .iter()
            .filter(|f| f.net == net && matches!(f.shape, Shape::Via))
            .map(|f| f.at)
            .collect();
        let path = grid
            .seek(
                &starts,
                |_| 0,
                |p, u| poured(b, p, u.face, radius) || known.contains(&p),
                1,
                STITCH,
            )
            .with_context(|| format!("{} to its pour", b.pin_name(b.lands[i].pin)))?;
        emit(b, site, net, job.width, via(b), path);
    }
    Ok(())
}
/// Tracks between the pieces of a pour that other tracks have cut.
fn mend(b: &mut Board, net: usize, site: Site, spec: &RouteSpec) -> Result<()> {
    let job = wish(b, net, spec)?;
    for _ in 0..MENDS {
        let start = b.features.len();
        crate::geometry::fill(b)?;
        let pieces = crate::proof::pieces(b, net)?;
        b.features.truncate(start);
        // Pads and vias are where a track can start.
        let ends = |piece: &Vec<usize>| -> Vec<usize> {
            piece
                .iter()
                .copied()
                .filter(|&i| i < start && !matches!(b.features[i].shape, Shape::Trace(_)))
                .collect()
        };
        let mut pieces: Vec<_> = pieces.iter().map(ends).filter(|p| !p.is_empty()).collect();
        if pieces.len() < 2 {
            return Ok(());
        }
        pieces.sort_by_key(|p| p.len());
        let small = pieces.remove(0);
        let starts: BTreeSet<_> = small
            .iter()
            .flat_map(|&i| b.features[i].faces(b.layers).map(move |f| (i, f)))
            .map(|(i, f)| (b.features[i].at, f))
            .collect();
        let near = |j: usize| {
            let d = small
                .iter()
                .map(|&i| dist(b.features[i].at, b.features[j].at));
            d.min()
        };
        let mut others = pieces.concat();
        others.sort_by_key(|&j| near(j));
        let grid = Grid::new(b, net, job.width, job.prefer, &job.avoid);
        let path = others
            .iter()
            .take(4)
            .find_map(|&j| grid.find(&starts, &b.features[j], 2, STITCH).ok())
            .context("other tracks cut its pour into pieces")?;
        emit(b, site, net, job.width, via(b), path);
    }
    bail!("other tracks cut its pour into too many pieces")
}
/// States to look at for a way to a pour, and how often to join its pieces.
const STITCH: usize = 40_000;
const MENDS: usize = 12;
pub fn solve(b: &mut Board) -> Result<()> {
    let specs = &b.d.top.routes;
    if specs.is_empty() {
        return Ok(());
    }
    let manual: BTreeSet<_> = b.features[b.lands.len()..].iter().map(|f| f.net).collect();
    let poured: BTreeSet<_> = b.pours.iter().map(|p| p.net).collect();
    ensure!(
        !specs.contains_key("all") || !b.d.top.nets.iter().any(|n| n.name == "all"),
        "ambiguous route all: rename net all"
    );
    for (name, (_, spec)) in specs {
        for k in &spec.avoid {
            ensure!(b.d.top.keepouts.contains_key(k), "unknown keepout {k}")
        }
        if let Some(layer) = &spec.prefer {
            ensure!(
                (1..=b.layers).any(|f| layer_name(f, b.layers) == *layer),
                "unknown layer {layer}"
            )
        }
        ensure!(
            name == "all" || b.d.top.nets.iter().any(|n| n.name == *name),
            "unknown route net {name}"
        )
    }
    let mut jobs = vec![];
    let mut planes = vec![];
    for (net, n) in b.d.top.nets.iter().enumerate() {
        let explicit = specs.get(&n.name);
        if manual.contains(&net) {
            ensure!(
                explicit.is_none(),
                "{} mixes manual and declarative routing",
                n.name
            );
            continue;
        }
        if poured.contains(&net) {
            if let Some(&(site, ref spec)) = explicit {
                planes.push((net, site, spec))
            }
            continue;
        }
        if let Some(&(site, ref spec)) = explicit.or_else(|| specs.get("all")) {
            jobs.push((net, site, spec))
        }
    }
    // Route the least flexible nets first. Retry the reverse order on congestion.
    jobs.sort_by_key(|(_, _, r)| r.max_vias.unwrap_or(4));
    let failed = |b: &Board, net: usize, site: Site, spec: &RouteSpec, e: anyhow::Error| {
        e.context(format!(
            "{}:{}: cannot route {}{}. Allow more vias or a narrower track, move parts apart, or draw it yourself",
            site.file,
            site.line,
            b.names[net],
            if spec.avoid.is_empty() {
                String::new()
            } else {
                format!(" around {}", spec.avoid.join(" and "))
            }
        ))
    };
    // The ways to a pour are short and can go nowhere else, so they come first.
    for &(net, site, spec) in &planes {
        stitch(b, net, site, spec).map_err(|e| failed(b, net, site, spec, e))?
    }
    let whole = |b: &mut Board| -> Result<()> {
        for &(net, site, spec) in &planes {
            mend(b, net, site, spec).map_err(|e| failed(b, net, site, spec, e))?
        }
        Ok(())
    };
    let start = b.features.len();
    let mut first_failure = None;
    for _ in 0..2 {
        let mut failure = None;
        for &(net, site, spec) in &jobs {
            if let Err(e) = route_net(b, net, site, spec) {
                failure = Some(failed(b, net, site, spec, e));
                break;
            }
        }
        let Some(e) = failure.or_else(|| whole(b).err()) else {
            return Ok(());
        };
        b.features.truncate(start);
        if let Some(first) = first_failure {
            if together(b, &jobs)? {
                return whole(b);
            }
            return Err(e.context(format!(
                "initial order failed: {first:#}. Reverse order failed"
            )));
        }
        if jobs.len() < 2 {
            return Err(e);
        }
        first_failure = Some(e);
        jobs.reverse()
    }
    unreachable!()
}

// Capture solved geometry before polygon fill adds unrelated features.
pub fn plan(b: &Board, start: usize) -> Option<serde_json::Value> {
    use crate::lang::Goal;
    use serde_json::json;
    let s = &b.d.top;
    if s.intents.is_empty() && s.routes.is_empty() && s.keepouts.is_empty() {
        return None;
    }
    let placements=s.intents.iter().map(|(id,p)|{
 let (at,r)=s.places[id];
 let request=match &p.goal{
 Goal::Auto=>json!({"kind":"auto"}),
 Goal::Center=>json!({"kind":"center"}),
 Goal::Edge(side)=>json!({"kind":"edge","side":side}),
 Goal::Near(anchor,radius)=>json!({"kind":"near","anchor":anchor,"within_nm":radius}),
 Goal::Between(a,c)=>json!({"kind":"between","anchors":[a,c]})
 };
 crate::proof::pose(json!({"reference":id,"at_nm":at,"goal":request,"input":p.site.file,"line":p.site.line}),r)
 }).collect::<Vec<_>>();
    let mut routes = vec![];
    for (net, n) in s.nets.iter().enumerate() {
        let Some((site, spec)) = s.routes.get(&n.name).or_else(|| s.routes.get("all")) else {
            continue;
        };
        if b.features[b.lands.len()..start]
            .iter()
            .any(|f| f.net == net)
            || b.pours.iter().any(|p| p.net == net)
        {
            continue;
        }
        let mut length = 0i64;
        let mut vias = vec![];
        let mut ids = vec![];
        let mut layers = BTreeSet::new();
        for (i, f) in b
            .features
            .iter()
            .enumerate()
            .skip(start)
            .filter(|(_, f)| f.net == net)
        {
            ids.push(i);
            if let Shape::Trace(pts) = &f.shape {
                layers.insert(layer_name(f.layer, b.layers));
                for v in pts.windows(2) {
                    length += (v[0].0 - v[1].0).abs() + (v[0].1 - v[1].1).abs()
                }
            } else {
                vias.push(f.at)
            }
        }
        routes.push(json!({"net":n.name,"input":site.file,"line":site.line,"features":ids,"width_nm":b.width(net, spec),"length_nm":length,"vias_nm":vias,"max_vias":spec.max_vias.unwrap_or(4),"layers":layers,"prefer":spec.prefer.as_deref().unwrap_or("F.Cu"),"avoid":spec.avoid}));
    }
    Some(
        json!({"schema":"pcbl.plan.v1","placements":placements,"routes":routes,"keepouts_nm":s.keepouts,"pins":b.d.chosen.iter().map(|(k,q)|(k.clone(),q.alias.clone())).collect::<std::collections::BTreeMap<_,_>>()}),
    )
}
