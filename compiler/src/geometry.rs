// SPDX-License-Identifier: Apache-2.0
//! Integer geometry for proposing candidate contacts. Rattle rechecks the witnesses.
use crate::{board::*, diagnostics::Diagnostics, explain::*, lang::Pt};
use anyhow::{ensure, Result};
#[derive(Clone, Copy, Debug)]
pub struct Seg {
    pub a: Pt,
    pub b: Pt,
    pub r: i64,
    pub face: usize,
}
fn cross(a: Pt, b: Pt, p: Pt) -> i128 {
    (b.0 - a.0) as i128 * (p.1 - a.1) as i128 - (b.1 - a.1) as i128 * (p.0 - a.0) as i128
}
fn near(p: Pt, s: Seg, r: i64, inclusive: bool) -> bool {
    let len = dist(s.a, s.b);
    let rr = i128::from(r).pow(2) + i128::from(inclusive);
    let u = dist(s.a, p);
    let v = dist(s.b, p);
    if u + len <= v {
        u < rr
    } else if v + len <= u {
        v < rr
    } else {
        cross(s.a, s.b, p).pow(2) < rr * len
    }
}
pub fn meets(s: Seg, t: Seg, g: i64) -> bool {
    contact(s, t, g, false)
}
fn contact(s: Seg, t: Seg, g: i64, inclusive: bool) -> bool {
    if s.face != t.face {
        return false;
    }
    let r = s.r + t.r + g;
    let spans =
        |a: i64, b: i64, c: i64, d: i64| a.min(b) <= c.max(d) + r && c.min(d) <= a.max(b) + r;
    if !spans(s.a.0, s.b.0, t.a.0, t.b.0) || !spans(s.a.1, s.b.1, t.a.1, t.b.1) {
        return false;
    }
    let cuts = |u: Seg, v: Seg| cross(u.a, u.b, v.a).signum() * cross(u.a, u.b, v.b).signum() <= 0;
    let shared = |a: i64, b: i64, c: i64, d: i64| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    (shared(s.a.0, s.b.0, t.a.0, t.b.0)
        && shared(s.a.1, s.b.1, t.a.1, t.b.1)
        && cuts(s, t)
        && cuts(t, s))
        || near(s.a, t, r, inclusive)
        || near(s.b, t, r, inclusive)
        || near(t.a, s, r, inclusive)
        || near(t.b, s, r, inclusive)
}
pub fn bounds(f: &Feature) -> (Pt, Pt) {
    let (w, h) = f.size;
    let (x, y) = f.at;
    if let Shape::Trace(pts) = &f.shape {
        let x = pts.iter().map(|p| p.0);
        let y = pts.iter().map(|p| p.1);
        return (
            (
                x.clone().min().unwrap() - w / 2,
                y.clone().min().unwrap() - w / 2,
            ),
            (x.max().unwrap() + w / 2, y.max().unwrap() + w / 2),
        );
    }
    ((x - w / 2, y - h / 2), (x + w / 2, y + h / 2))
}
fn separation(p: Pt, wh: Pt, q: Pt, other: Pt) -> Pt {
    (
        2 * (p.0 - q.0).abs() - wh.0 - other.0,
        2 * (p.1 - q.1).abs() - wh.1 - other.1,
    )
}
pub fn physical(b: &Board) -> Result<()> {
    let edge = b.d.edge.unwrap_or(0);
    let mut errors = Diagnostics::default();
    let mut boxes = vec![];
    let mut drilled: Vec<_> = b
        .features
        .iter()
        .filter(|f| f.drill > 0)
        .map(|f| (f.at, f.drill))
        .collect();
    let apart = b.d.fab.get("min_hole_spacing").copied().unwrap_or(0);
    // Between round holes, rounded down.
    let space =
        |p, q, d: i64| mm((((dist(p, q) as f64).sqrt() + 1e-3) - d as f64 / 2.0).max(0.0) as i64);
    for (p, d) in b.holes() {
        let m = edge + d / 2;
        if !(p.0 >= m && p.1 >= m && p.0 + m <= b.d.size.0 && p.1 + m <= b.d.size.1) {
            errors.add(format!(
                "locating hole at {} is too close to the board's edge · it needs {} mm",
                spot(p),
                mm(edge)
            ))
        }
        for &(q, h) in &drilled {
            let limit = d + h + 2 * b.d.fab.get("min_hole_spacing").copied().unwrap_or(0);
            if 4 * dist(p, q) < i128::from(limit).pow(2) {
                errors.add(format!("locating hole at {} and the hole at {} are {} mm apart · hole spacing is {} mm", spot(p), spot(q), space(p, q, d + h), mm(apart)))
            }
        }
        drilled.push((p, d));
        for f in &b.features {
            let margin = d / 2 + b.gap() + f.corner;
            let clear = if let Shape::Trace(pts) = &f.shape {
                pts.windows(2).all(|v| {
                    !near(
                        p,
                        Seg {
                            a: v[0],
                            b: v[1],
                            r: 0,
                            face: 0,
                        },
                        margin,
                        false,
                    )
                })
            } else {
                let dx = ((p.0 - f.at.0).abs() - f.size.0 / 2 + f.corner).max(0);
                let dy = ((p.1 - f.at.1).abs() - f.size.1 / 2 + f.corner).max(0);
                dist((dx, dy), (0, 0)) >= i128::from(margin).pow(2)
            };
            if !clear {
                errors.add(format!(
                    "{} is closer than {} mm to the locating hole at {} · copper clearance",
                    label(b, f),
                    mm(b.gap()),
                    spot(p)
                ))
            }
        }
    }
    for (name, (lo, hi)) in b.mounts() {
        for f in b
            .features
            .iter()
            .filter(|f| f.layer <= 1 || f.layer == b.layers)
        {
            let touches = |(a, c): (Pt, Pt), r: i64| {
                a.0 - r < hi.0 && lo.0 < c.0 + r && a.1 - r < hi.1 && lo.1 < c.1 + r
            };
            let hit = match &f.shape {
                Shape::Trace(p) => p.windows(2).any(|w| {
                    let (x, y) = (w[0], w[1]);
                    // Exact for tracks along an axis, and careful for others.
                    touches(
                        ((x.0.min(y.0), x.1.min(y.1)), (x.0.max(y.0), x.1.max(y.1))),
                        f.corner,
                    )
                }),
                _ => touches(bounds(f), 0),
            };
            if hit {
                errors.add(format!(
                    "{} is under the screw of {name} · a screw can scratch through to it",
                    label(b, f)
                ))
            }
        }
    }
    for (i, p) in b.instances.iter().enumerate() {
        if let Some(wh) = b.d.parts[&p.ty].body {
            boxes.push((
                i,
                add(p.at, rotate(b.d.parts[&p.ty].offset, p.rot)),
                size(wh, p.rot),
                1 + usize::from(p.back()),
            ))
        }
    }
    for (i, f) in b.features.iter().enumerate() {
        let ((x, y), (u, v)) = bounds(f);
        let room = x.min(y).min(b.d.size.0 - u).min(b.d.size.1 - v);
        if room < edge {
            errors.add(if room < 0 {
                format!(
                    "{} reaches {} mm over the board's edge",
                    label(b, f),
                    mm(-room)
                )
            } else {
                format!(
                    "{} is {} mm from the board's edge · edge_clearance is {} mm",
                    label(b, f),
                    mm(room),
                    mm(edge)
                )
            })
        }
        if let Shape::Pad(k) = f.shape {
            // 1 for the front, 2 for the back and 3 for both, as above.
            let on = match f.layer {
                0 => 3,
                1 => 1,
                _ => 2,
            };
            boxes.push((b.pins[b.lands[k].pin].part, f.at, f.size, on))
        }
        if f.drill > 0 {
            for o in b.features[..i].iter().filter(|o| o.drill > 0) {
                let sum =
                    f.drill + o.drill + 2 * b.d.fab.get("min_hole_spacing").copied().unwrap_or(0);
                if 4 * dist(f.at, o.at) < i128::from(sum).pow(2) {
                    errors.add(format!(
                        "the holes of {} and {} are {} mm apart · hole spacing is {} mm",
                        label(b, o),
                        label(b, f),
                        space(f.at, o.at, f.drill + o.drill),
                        mm(apart)
                    ))
                }
            }
            if matches!(f.shape, Shape::Via) && !b.d.fab.contains_key("via_in_pad") {
                for o in b
                    .features
                    .iter()
                    .filter(|o| o.drill == 0 && matches!(o.shape, Shape::Pad(_)))
                {
                    let (a, c) = separation(f.at, (0, 0), o.at, o.size);
                    if dist((a.max(0), c.max(0)), (0, 0)) < i128::from(f.drill).pow(2) {
                        errors.add(format!(
                            "via in SMD pad: the hole of {} reaches into {}. Move it, or write via_in_pad: allowed if the factory fills such holes",
                            label(b, f),
                            label(b, o)
                        ))
                    }
                }
            }
        }
    }
    let gap = b.d.fab.get("min_part_spacing").copied().unwrap_or(0) * 2;
    let mut close = std::collections::BTreeMap::new();
    for (i, &(id, p, wh, on)) in boxes.iter().enumerate() {
        for &(j, q, size, there) in &boxes[..i] {
            if id != j && on & there != 0 {
                let (x, y) = separation(p, wh, q, size);
                let d = dist((x.max(0), y.max(0)), (0, 0));
                if x < 0 && y < 0 || d < i128::from(gap).pow(2) {
                    let pair = (id.min(j), id.max(j));
                    let d = if x < 0 && y < 0 {
                        -1.0
                    } else {
                        (d as f64).sqrt() / 2.0
                    };
                    let old = close.entry(pair).or_insert(d);
                    *old = old.min(d)
                }
            }
        }
    }
    for ((i, j), d) in close {
        let (p, q) = (&b.instances[i].name, &b.instances[j].name);
        errors.add(if d < 0.0 {
            format!("part spacing: {p} and {q} overlap")
        } else {
            format!(
                "part spacing: {p} and {q} are {} mm apart · parts need {} mm",
                mm((d + 1e-3) as i64),
                mm(gap / 2)
            )
        })
    }
    errors.finish()
}

// Scan rectangular bands around conservative keep-outs. Each emitted
// rectangle becomes a separate connected feature, also in the KiCad export.
pub fn fill(b: &mut Board) -> Result<()> {
    for (which, pour) in b.pours.clone().into_iter().enumerate() {
        let Pour {
            net,
            layer,
            solid,
            area,
            site,
        } = pour;
        let (width, gap) = b.limits[net];
        let edge = b.d.edge.unwrap_or(300000);
        let (right, bottom) = (b.d.size.0 - edge, b.d.size.1 - edge);
        ensure!(edge < right && edge < bottom, "pour has no space");
        let up = |n: i64| n + n.rem_euclid(2);
        let down = |n: i64| n - n.rem_euclid(2);
        let (edge, right, bottom) = (up(edge), down(right), down(bottom));
        let mut blocks = if area.is_empty() {
            vec![]
        } else {
            crate::area::outside(&area, ((edge, edge), (right, bottom)))
        };
        for ((x, y), d) in b.holes() {
            let m = d / 2 + b.gap();
            blocks.push((x - m, y - m, x + m, y + m));
        }
        blocks.extend(b.mounts().map(|(_, (a, c))| (a.0, a.1, c.0, c.1)));
        for f in &b.features {
            if !f.faces(b.layers).contains(&layer) {
                continue;
            }
            let ((x, y), (u, v)) = bounds(f);
            let g = gap.max(b.limits[f.net].1);
            // Also from an earlier pour of this net, as two zones that only touch
            // may be parted in the factory.
            if f.net != net || matches!(f.shape, Shape::Fill(_)) {
                if let Shape::Trace(pts) = &f.shape {
                    let m = f.corner + g;
                    for seg in pts.windows(2) {
                        let (a, c) = (seg[0], seg[1]);
                        blocks.push((
                            a.0.min(c.0) - m,
                            a.1.min(c.1) - m,
                            a.0.max(c.0) + m,
                            a.1.max(c.1) + m,
                        ))
                    }
                } else {
                    blocks.push((x - g, y - g, u + g, v + g))
                }
            } else if !solid && matches!(f.shape, Shape::Pad(_)) {
                let (a, c) = f.at;
                // The spokes between these four blocks are of the same net, so
                // here the grid may only make them wider.
                let k = (width + 1) / 2;
                for (l, r) in [(x - g, down(a - k)), (up(a + k), u + g)] {
                    for (t, bt) in [(y - g, down(c - k)), (up(c + k), v + g)] {
                        if l < r && t < bt {
                            blocks.push((l, t, r, bt))
                        }
                    }
                }
            }
        }
        // Snap obstacles outward, never toward copper.
        for (l, t, r, u) in &mut blocks {
            *l = down(*l);
            *t = down(*t);
            *r = up(*r);
            *u = up(*u);
        }
        let mut ys = vec![edge, bottom];
        for &(_, t, _, v) in &blocks {
            ys.extend([t, v].into_iter().filter(|&y| edge < y && y < bottom))
        }
        ys.sort();
        ys.dedup();
        let before = b.features.len();
        for pair in ys.windows(2) {
            let (y, v) = (pair[0], pair[1]);
            let mut ranges: Vec<_> = blocks
                .iter()
                .filter(|r| r.1 < v && r.3 > y)
                .map(|r| (r.0, r.2))
                .collect();
            ranges.sort();
            ranges.push((right, right));
            let mut x = edge;
            for (u, r) in ranges {
                let end = u.min(right);
                if end - x >= width {
                    ensure!(
                        (end - x) % 2 == 0 && (v - y) % 2 == 0,
                        "pour needs an even nanometre grid"
                    );
                    b.features.push(Feature {
                        site,
                        shape: Shape::Fill(which),
                        net,
                        layer,
                        at: ((x + end) / 2, (y + v) / 2),
                        size: (end - x, v - y),
                        corner: 0,
                        drill: 0,
                        block: String::new(),
                    });
                }
                x = x.max(r);
                if x >= right {
                    break;
                }
            }
        }
        retain_attached_fill(b, before, net, layer, width);
        ensure!(
            b.features.len() > before,
            "{}:{}: empty pour · {} has no pad, via or track on {} that this pour can reach",
            site.file,
            site.line,
            b.names[net],
            crate::board::layer_name(layer, b.layers)
        );
    }
    Ok(())
}

pub struct Group {
    pub rows: Vec<Seg>,
    pub links: Vec<(usize, usize)>,
}
impl Group {
    fn push(&mut self, s: Seg, parent: usize) {
        let depth = if self.rows.is_empty() {
            0
        } else {
            self.links[parent].1 + 1
        };
        self.rows.push(s);
        self.links.push((parent, depth))
    }
}
pub fn lower(b: &Board, f: &Feature) -> Result<Group> {
    let mut g = Group {
        rows: vec![],
        links: vec![],
    };
    let (x, y) = f.at;
    if let Shape::Trace(pts) = &f.shape {
        for (i, p) in pts.windows(2).enumerate() {
            g.push(
                Seg {
                    a: p[0],
                    b: p[1],
                    r: f.corner,
                    face: f.layer,
                },
                i.saturating_sub(1),
            )
        }
        return Ok(g);
    }
    if f.drill > 0 || f.size == (2 * f.corner, 2 * f.corner) {
        for face in f.faces(b.layers) {
            g.push(
                Seg {
                    a: f.at,
                    b: f.at,
                    r: f.span() / 2,
                    face,
                },
                g.rows.len().saturating_sub(1),
            )
        }
        if f.size == (2 * f.corner, 2 * f.corner) {
            return Ok(g);
        }
    }
    let r = f.corner;
    let (w, h) = (f.size.0 / 2 - r, f.size.1 / 2 - r);
    let (l, t, u, v) = (x - w, y - h, x + w, y + h);
    let step = if r > 0 { 2 * r } else { 2 * b.gap() - 1 };
    ensure!((v - t) / step < 100000, "feature needs too many strips");
    for face in f.faces(b.layers) {
        let seg = |a, b| Seg { a, b, r, face };
        let root = g.rows.len();
        if matches!(f.shape, Shape::Fill(_)) {
            g.push(seg((l, t), (u, t)), 0);
            g.push(seg((u, t), (u, v)), 0);
            g.push(seg((u, v), (l, v)), 1);
            g.push(seg((l, v), (l, t)), 2);
        } else {
            g.push(seg((l, y), (u, y)), if f.drill > 0 { face - 1 } else { 0 });
            g.push(seg((l, t), (l, v)), root);
            g.push(seg((u, t), (u, v)), root);
        }
        let mut rows: Vec<i64> = (t..v).step_by(step as usize).collect();
        rows.push(v);
        // Between two thin strips there is room for a small via or a track's
        // end. Put a strip through each that joins here.
        if r == 0 {
            for o in &b.features {
                if std::ptr::eq(o, f) || o.net != f.net || !o.faces(b.layers).contains(&face) {
                    continue;
                }
                let ends = match &o.shape {
                    Shape::Fill(_) => continue,
                    Shape::Trace(pts) => vec![pts[0], pts[pts.len() - 1]],
                    _ => vec![o.at],
                };
                rows.extend(
                    ends.iter()
                        .filter(|p| l <= p.0 && p.0 <= u && t < p.1 && p.1 < v)
                        .map(|p| p.1),
                )
            }
            rows.sort();
            rows.dedup();
        }
        for row in rows {
            g.push(seg((l, row), (u, row)), root + 1);
        }
    }
    Ok(g)
}

// A joint needs actual centerline contact. Use closed boundaries here,
// independently of the strict inequality used for clearance violations.
fn reaches(a: Pt, b: Pt, f: &Feature) -> bool {
    let line = Seg {
        a,
        b,
        r: 0,
        face: 0,
    };
    let hits = |a, b| {
        contact(
            line,
            Seg {
                a,
                b,
                r: f.corner,
                face: 0,
            },
            0,
            true,
        )
    };
    if let Shape::Trace(pts) = &f.shape {
        return pts.windows(2).any(|v| hits(v[0], v[1]));
    }
    let ((x, y), (u, v)) = bounds(f);
    let r = f.corner;
    let (l, t, h, k) = (x + r, y + r, u - r, v - r);
    (l <= a.0 && a.0 <= h && t <= a.1 && a.1 <= k)
        || hits((l, t), (h, t))
        || hits((h, t), (h, k))
        || hits((h, k), (l, k))
        || hits((l, k), (l, t))
}
pub fn covers(f: &Feature, p: Pt) -> bool {
    reaches(p, p, f)
}
pub fn strong(a: &Feature, b: &Feature) -> bool {
    match &a.shape {
        Shape::Trace(pts) => pts.windows(2).any(|p| reaches(p[0], p[1], b)),
        Shape::Fill(_) => false,
        _ => covers(b, a.at),
    }
}

// Drop generated islands that have no path to a real terminal, via or track.
// Never discard user copper. The proof pass still checks all required paths.
fn retain_attached_fill(b: &mut Board, start: usize, net: usize, face: usize, width: i64) {
    let mut keep = vec![false; b.features.len() - start];
    let mut stack = vec![];
    for (i, f) in b.features[start..].iter().enumerate() {
        if b.features[..start].iter().any(|other| {
            other.net == net && other.faces(b.layers).contains(&face) && strong(other, f)
        }) {
            keep[i] = true;
            stack.push(i)
        }
    }
    while let Some(i) = stack.pop() {
        let ((x, y), (u, v)) = bounds(&b.features[start + i]);
        for (j, seen) in keep.iter_mut().enumerate() {
            if *seen {
                continue;
            }
            let ((l, t), (r, h)) = bounds(&b.features[start + j]);
            let dx = u.min(r) - x.max(l);
            let dy = v.min(h) - y.max(t);
            if dx.min(dy) >= 0 && dx.max(dy) >= width {
                *seen = true;
                stack.push(j)
            }
        }
    }
    let mut i = 0;
    b.features.retain(|_| {
        let take = i < start || keep[i - start];
        i += 1;
        take
    });
}
