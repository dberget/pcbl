// SPDX-License-Identifier: Apache-2.0
//! Say what is wrong in the words of the source: names, places and distances.
//! Nothing here accepts a board. It only describes what a check refused.
use crate::{board::*, geometry::*, lang::Pt};
use anyhow::Result;
use std::collections::BTreeMap as Map;

/// As many as one message lists.
const MOST: usize = 20;

pub fn decimal(n: i128, scale: u32) -> String {
    let (a, one) = (n.unsigned_abs(), 10u128.pow(scale));
    let tail = format!("{:0w$}", a % one, w = scale as usize);
    let s = format!("{}{}.{tail}", if n < 0 { "-" } else { "" }, a / one);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
pub fn mm(n: i64) -> String {
    decimal(n.into(), 6)
}
pub fn volts((lo, hi): (i64, i64)) -> String {
    let (a, b) = (decimal(lo.into(), 6), decimal(hi.into(), 6));
    if lo == hi {
        format!("{a} V")
    } else {
        format!("{a} to {b} V")
    }
}
pub fn spot(p: Pt) -> String {
    format!("({}, {}) mm", mm(p.0), mm(p.1))
}
pub fn pin(b: &Board, i: usize) -> String {
    let p = &b.pins[i].pin;
    let name = b.pin_name(i);
    if p.alias.is_empty() || p.alias == p.num {
        name
    } else {
        format!("{name} ({})", p.alias)
    }
}
pub fn label(b: &Board, f: &Feature) -> String {
    let what = match f.shape {
        Shape::Pad(k) => return pin(b, b.lands[k].pin),
        Shape::Trace(_) => "route",
        Shape::Via => "via",
        Shape::Fill(_) => "pour",
    };
    let block = if f.block.is_empty() {
        String::new()
    } else {
        format!(" in {}", f.block)
    };
    format!(
        "{what} {} ({}:{}{block})",
        b.names[f.net], f.site.file, f.site.line
    )
}
/// A few of many.
pub fn some(mut v: Vec<String>, most: usize) -> String {
    v.dedup();
    let n = v.len();
    v.truncate(most);
    let more = if n > most {
        format!(" and {} more", n - most)
    } else {
        String::new()
    };
    v.join(", ") + &more
}
/// All of them as one message, or nothing.
pub fn told(v: Vec<String>) -> String {
    let n = v.len();
    let mut s = v.into_iter().take(MOST).collect::<Vec<_>>().join("\n");
    if n > MOST {
        s += &format!("\nand {} more", n - MOST)
    }
    s
}

type P = (f64, f64);
fn float(p: Pt) -> P {
    (p.0 as f64, p.1 as f64)
}
fn nearest(p: P, a: P, b: P) -> P {
    let d = (b.0 - a.0, b.1 - a.1);
    let n = d.0 * d.0 + d.1 * d.1;
    let t = if n > 0.0 {
        (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / n).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a.0 + t * d.0, a.1 + t * d.1)
}
/// Distance between two segments and the middle of the narrowest place.
fn between((a, b): (P, P), (c, d): (P, P)) -> (f64, P) {
    let turn = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (s, t) = (turn(c, d, a), turn(c, d, b));
    if s * t < 0.0 && turn(a, b, c) * turn(a, b, d) < 0.0 {
        let k = s / (s - t);
        return (0.0, (a.0 + k * (b.0 - a.0), a.1 + k * (b.1 - a.1)));
    }
    [
        (a, nearest(a, c, d)),
        (b, nearest(b, c, d)),
        (nearest(c, a, b), c),
        (nearest(d, a, b), d),
    ]
    .map(|(p, q)| {
        (
            (p.0 - q.0).hypot(p.1 - q.1),
            ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0),
        )
    })
    .into_iter()
    .min_by(|x, y| x.0.total_cmp(&y.0))
    .unwrap()
}
/// The middle lines of a shape, and the rectangle that they enclose if it is solid.
fn core(f: &Feature) -> (Vec<(P, P)>, Option<(P, P)>) {
    if let Shape::Trace(pts) = &f.shape {
        return (
            pts.windows(2).map(|v| (float(v[0]), float(v[1]))).collect(),
            None,
        );
    }
    let ((x, y), (u, v)) = bounds(f);
    let r = f.corner;
    let (l, t, h, k) = (
        (x + r) as f64,
        (y + r) as f64,
        (u - r) as f64,
        (v - r) as f64,
    );
    let c = [(l, t), (h, t), (h, k), (l, k)];
    (
        (0..4).map(|i| (c[i], c[(i + 1) % 4])).collect(),
        Some((c[0], c[2])),
    )
}
/// The gap between two pieces of copper in nm, below 0 if they overlap, and where.
pub fn gap(f: &Feature, g: &Feature) -> (f64, P) {
    let ((s, a), (t, b)) = (core(f), core(g));
    let radii = (f.corner + g.corner) as f64;
    for (lines, solid) in [(&s, b), (&t, a)] {
        if let Some((lo, hi)) = solid {
            for p in lines.iter().flat_map(|l| [l.0, l.1]) {
                if lo.0 <= p.0 && p.0 <= hi.0 && lo.1 <= p.1 && p.1 <= hi.1 {
                    return (-radii.max(1.0), p);
                }
            }
        }
    }
    let mut best = (f64::MAX, (0.0, 0.0));
    for &x in &s {
        for &y in &t {
            let d = between(x, y);
            if d.0 < best.0 {
                best = d
            }
        }
    }
    (best.0 - radii, best.1)
}
fn place(p: P) -> String {
    // Halves of a nm say nothing here.
    let whole = |v: f64| (v / 1000.0).round() as i64 * 1000;
    spot((whole(p.0), whole(p.1)))
}
/// Rounded down, so that a gap that is too small never looks like enough.
fn apart(d: f64) -> String {
    mm((d + 1e-3).floor() as i64)
}

/// Copper of two nets that is too close, the closest place of each pair.
pub fn conflicts(b: &Board) -> Result<Vec<String>> {
    let fs = &b.features;
    let groups = fs.iter().map(|f| lower(b, f)).collect::<Result<Vec<_>>>()?;
    let mut found: Map<(String, String), (f64, String)> = Map::new();
    let mut order = vec![];
    for (i, f) in fs.iter().enumerate() {
        let (l, u) = bounds(f);
        for (j, g) in fs[..i].iter().enumerate() {
            if f.net == g.net || f.layer != 0 && g.layer != 0 && f.layer != g.layer {
                continue;
            }
            let need = b.limits[f.net].1.max(b.limits[g.net].1);
            let (r, v) = bounds(g);
            if l.0 > v.0 + need || l.1 > v.1 + need || r.0 > u.0 + need || r.1 > u.1 + need {
                continue;
            }
            // The same exact test on the same records as the checker's.
            if !groups[i]
                .rows
                .iter()
                .any(|&s| groups[j].rows.iter().any(|&t| meets(s, t, need)))
            {
                continue;
            }
            let (d, at) = gap(f, g);
            let face = f.layer.max(g.layer).max(1);
            let class = [f.net, g.net]
                .into_iter()
                .find(|&n| b.limits[n].1 == need && need > b.gap());
            let who = class
                .and_then(|n| b.d.top.nets.get(n))
                .map_or(String::new(), |n| {
                    format!(", as net class {} asks", n.class)
                });
            let how = if d <= 0.0 {
                "touch".to_string()
            } else {
                format!("are {} mm apart", apart(d))
            };
            let key = (label(b, g), label(b, f));
            let text = format!(
                "{} and {} {how} at {} on {} · clearance is {} mm{who}",
                key.0,
                key.1,
                place(at),
                layer_name(face, b.layers),
                mm(need)
            );
            match found.get_mut(&key) {
                Some(old) if d < old.0 => *old = (d, text),
                Some(_) => {}
                None => {
                    order.push(key.clone());
                    found.insert(key, (d, text));
                }
            }
        }
    }
    Ok(order
        .into_iter()
        .map(|k| found.remove(&k).unwrap().1)
        .collect())
}

/// Tracks, drills and rings below the factory's limits.
pub fn thin(b: &Board) -> Vec<String> {
    let fab = |k: &str| b.d.fab[k];
    let mut out = vec![];
    for f in &b.features {
        let name = label(b, f);
        if matches!(f.shape, Shape::Trace(_)) && f.span() < fab("min_trace_width") {
            out.push(format!(
                "{name} is {} mm wide · tracks need {} mm",
                mm(f.span()),
                mm(fab("min_trace_width"))
            ))
        }
        if f.drill > 0 && f.drill < fab("min_via_drill") {
            out.push(format!(
                "the drill of {name} is {} mm · drills need {} mm",
                mm(f.drill),
                mm(fab("min_via_drill"))
            ))
        }
        if f.drill > 0 && f.span() - f.drill < 2 * fab("min_annular_ring") {
            let ring = f.span() - f.drill; // twice the ring
            out.push(format!(
                "the ring of {name} is {} mm · rings need {} mm",
                decimal(i128::from(ring) * 5, 7),
                mm(fab("min_annular_ring"))
            ))
        }
    }
    out
}

/// Pieces of a net that are not soundly joined to its first pad.
pub fn open(b: &Board, joined: &[bool], edges: &[Vec<(usize, usize, usize)>]) -> Vec<String> {
    let fs = &b.features;
    let mut seen = joined.to_vec();
    let mut out = vec![];
    for i in 0..fs.len() {
        if seen[i] {
            continue;
        }
        let (mut piece, mut k) = (vec![i], 0);
        seen[i] = true;
        while k < piece.len() {
            for &(j, _, _) in &edges[piece[k]] {
                if !seen[j] {
                    seen[j] = true;
                    piece.push(j)
                }
            }
            k += 1
        }
        let net = fs[i].net;
        let rest = || (0..fs.len()).filter(|&j| joined[j] && fs[j].net == net);
        let mut near: Option<(f64, usize, usize, P)> = None;
        for &p in &piece {
            for q in rest() {
                let (f, g) = (&fs[p], &fs[q]);
                if f.layer != 0 && g.layer != 0 && f.layer != g.layer {
                    continue;
                }
                let (d, at) = gap(f, g);
                if near.is_none_or(|n| d < n.0) {
                    near = Some((d, p, q, at))
                }
            }
        }
        let names = some(piece.iter().map(|&p| label(b, &fs[p])).collect(), 4);
        let main = some(
            rest()
                .filter(|&j| matches!(fs[j].shape, Shape::Pad(_)))
                .map(|j| label(b, &fs[j]))
                .collect(),
            3,
        );
        // The same place on two layers is where a via belongs.
        let over = piece.iter().find_map(|&p| {
            rest().find_map(|q| {
                let (f, g) = (&fs[p], &fs[q]);
                let apart = f.layer != 0 && g.layer != 0 && f.layer != g.layer;
                let (d, at) = if apart { gap(f, g) } else { return None };
                (d <= 0.0).then_some((p, q, at))
            })
        });
        let why = match near {
            Some((d, ..)) if d > 0.0 && over.is_some() => {
                let (p, q, at) = over.unwrap();
                format!(
                    "{} is on {} and {} is on {}. They meet at {}, so a via is missing there",
                    label(b, &fs[p]),
                    layer_name(fs[p].layer, b.layers),
                    label(b, &fs[q]),
                    layer_name(fs[q].layer, b.layers),
                    place(at)
                )
            }
            Some((d, p, q, at)) if d <= 0.0 => format!(
                "{} only touches {} at its rim, at {}. The middle line of a track, or the center of a via or pad, has to reach the other copper",
                label(b, &fs[p]),
                label(b, &fs[q]),
                place(at)
            ),
            Some((d, p, q, at)) => format!("{} and {} are the closest, {} mm apart at {}", label(b, &fs[p]), label(b, &fs[q]), apart(d), place(at)),
            None => "they share no layer, so a via is missing".into(),
        };
        out.push(format!(
            "open or unwitnessed joint on {}: {names} is not joined to {main} · {why}",
            b.names[net]
        ))
    }
    out
}
