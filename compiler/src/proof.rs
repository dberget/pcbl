// SPDX-License-Identifier: Apache-2.0
//! Construct proof inputs. The native Rattle executable decides acceptance.
use crate::{board::*, diagnostics::Diagnostics, explain, geometry::*};
use anyhow::{bail, ensure, Result};
use std::{fmt::Write, path::Path, process::Command};
pub type Files = std::collections::BTreeMap<String, String>;
pub type Notes = std::collections::BTreeMap<&'static str, String>;
fn line(xs: &[usize]) -> String {
    xs.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(" ")
        + "\n"
}
fn pads(b: &Board, out: &mut Files) -> String {
    let mut s = format!(
        "TPP1 {} {} {}\n",
        b.pins.len(),
        b.d.top.nets.len(),
        b.pins.len()
    );
    let id = |i: usize| {
        if b.pins[i].reason > 0 {
            0
        } else {
            b.pins[i].net + 1
        }
    };
    for (i, p) in b.pins.iter().enumerate() {
        writeln!(s, "{i} {} {}", id(i), p.reason).unwrap()
    }
    out.insert("board.tpp".into(), s.clone());
    s = s.replacen("TPP1", "TPA2", 1);
    let under = 1u64 << (b.layers - 1);
    writeln!(s, "{0} {0} {under}", b.lands.len()).unwrap();
    let mut actual = String::new();
    let mut witness = vec![b.lands.len(); b.pins.len()];
    for (i, l) in b.lands.iter().enumerate() {
        let p = l.pin;
        let inst = &b.instances[b.pins[p].part];
        let a = &l.pad;
        let f = &b.features[i];
        // As the part declares it, and as it is on the board.
        let mask = |back: bool| match a.drill {
            0 if back => under,
            0 => 1,
            _ => (1u64 << b.layers) - 1,
        };
        let attrs = format!("{} {} {}", a.shape, a.corner, a.drill);
        let there = mask(f.layer == b.layers);
        writeln!(
            s,
            "{p} {} {} {} {} {} {} {} {attrs} {}",
            inst.at.0,
            inst.at.1,
            inst.rot,
            2147483648 + a.at.0,
            2147483648 + a.at.1,
            a.size.0,
            a.size.1,
            mask(a.back)
        )
        .unwrap();
        writeln!(
            actual,
            "{p} {} {} {} {} {} {attrs} {there}",
            id(p),
            f.at.0,
            f.at.1,
            f.size.0,
            f.size.1
        )
        .unwrap();
        witness[p] = witness[p].min(i)
    }
    s += &actual;
    s += &line(&witness);
    out.insert("board.tpa".into(), s.clone());
    s.replacen("TPA2", "TPR3", 1)
}
/// The features of a net in groups that are joined.
pub fn pieces(b: &Board, net: usize) -> Result<Vec<Vec<usize>>> {
    let of: Vec<_> = (0..b.features.len())
        .filter(|&i| b.features[i].net == net)
        .collect();
    let groups = of
        .iter()
        .map(|&i| crate::geometry::lower(b, &b.features[i]))
        .collect::<Result<Vec<_>>>()?;
    let rects: Vec<_> = of
        .iter()
        .map(|&i| crate::geometry::bounds(&b.features[i]))
        .collect();
    let mut left: Vec<usize> = (0..of.len()).collect();
    let mut all = vec![];
    while let Some(first) = left.pop() {
        let (mut piece, mut k) = (vec![first], 0);
        while k < piece.len() {
            let i = piece[k];
            let (a, c) = rects[i];
            left.retain(|&j| {
                let (p, q) = rects[j];
                let apart = p.0 > c.0 || q.0 < a.0 || p.1 > c.1 || q.1 < a.1;
                let new = !apart
                    && firm(b, &b.features[of[i]], &b.features[of[j]])
                    && joint(&groups[i], &groups[j]).is_some();
                if new {
                    piece.push(j)
                }
                !new
            });
            k += 1
        }
        all.push(piece.into_iter().map(|i| of[i]).collect())
    }
    Ok(all)
}
/// Whether two features of a net would hold together if they meet: more than rim on
/// rim, and for two pieces of a pour a seam as wide as a track.
fn firm(b: &Board, a: &Feature, c: &Feature) -> bool {
    if matches!(a.shape, Shape::Fill(_)) && matches!(c.shape, Shape::Fill(_)) {
        let ((l, u), (r, v)) = (bounds(a), bounds(c));
        let dx = u.0.min(v.0) - l.0.max(r.0);
        let dy = u.1.min(v.1) - l.1.max(r.1);
        return dx.max(dy) >= b.limits[a.net].0;
    }
    strong(a, c) || strong(c, a)
}
fn joint(a: &Group, b: &Group) -> Option<(usize, usize)> {
    for (i, &s) in a.rows.iter().enumerate() {
        for (j, &t) in b.rows.iter().enumerate() {
            if meets(s, t, 0) {
                return Some((i, j));
            }
        }
    }
    None
}
/// Adds how a part is turned, and whether it is on the back.
pub fn pose(mut part: serde_json::Value, rot: usize) -> serde_json::Value {
    part["rotation"] = (rot % 4 * 90).into();
    if rot > 3 {
        part["back"] = true.into()
    }
    part
}
pub fn prepare(
    b: &Board,
    out: &mut Files,
    source: &str,
    layout: Option<&str>,
    plan: Option<serde_json::Value>,
    start: usize,
) -> Result<()> {
    let mut route = pads(b, out);
    let fs = &b.features;
    let n = fs.len();
    let fab = &b.d.fab;
    let mut dims = format!(
        "TPD1 {} {} {} {n}\n",
        fab["min_trace_width"], fab["min_via_drill"], fab["min_annular_ring"]
    );
    let mut groups = vec![];
    let mut offsets = vec![];
    let mut total = 0;
    for f in fs {
        let kind = usize::from(!matches!(f.shape, Shape::Trace(_)));
        writeln!(dims, "{kind} {} {}", f.span(), f.drill)?;
        let g = lower(b, f)?;
        offsets.push(total);
        total += g.rows.len();
        ensure!(total <= 1000000, "too many copper records");
        groups.push(g)
    }
    out.insert("board.tpd".into(), dims);
    let mut edges = vec![vec![]; n];
    for i in 0..n {
        let a = &fs[i];
        let (l, u) = bounds(a);
        for j in 0..i {
            let c = &fs[j];
            if a.layer != 0 && c.layer != 0 && a.layer != c.layer {
                continue;
            }
            let (r, v) = bounds(c);
            let gap = b.limits[a.net].1.max(b.limits[c.net].1);
            if l.0 > v.0 + gap || l.1 > v.1 + gap || r.0 > u.0 + gap || r.1 > u.1 + gap {
                continue;
            }
            if a.net != c.net {
                if gap > b.gap() {
                    ensure!(
                        !groups[i]
                            .rows
                            .iter()
                            .any(|&s| groups[j].rows.iter().any(|&t| meets(s, t, gap))),
                        explain::told(explain::conflicts(b)?)
                    )
                }
                continue;
            }
            if !firm(b, a, c) {
                continue;
            }
            if let Some((x, y)) = joint(&groups[i], &groups[j]) {
                let (x, y) = (offsets[i] + x, offsets[j] + y);
                edges[i].push((j, x, y));
                edges[j].push((i, y, x));
            }
        }
    }
    let mut order = vec![n; b.names.len()];
    let mut parents = vec![None; n];
    for (i, f) in fs.iter().take(b.lands.len()).enumerate() {
        if order[f.net] == n {
            order[f.net] = i;
            parents[i] = Some((i, offsets[i], offsets[i]))
        }
    }
    ensure!(!order.contains(&n), "net without pad");
    let mut pos = 0;
    while pos < order.len() {
        let i = order[pos];
        pos += 1;
        for &(j, a, c) in &edges[i] {
            if parents[j].is_none() {
                parents[j] = Some((i, c, a));
                order.push(j)
            }
        }
    }
    let mut errors = Diagnostics::default();
    if parents.iter().any(Option::is_none) {
        let joined: Vec<bool> = parents.iter().map(Option::is_some).collect();
        for text in explain::open(b, &joined, &edges) {
            errors.add(text)
        }
    }
    let mut ids = vec![0; n];
    // Connectivity of the complete net alone still permits dangling stubs.
    // Require both endpoint centers of an open trace to meet other copper.
    for (i, f) in fs.iter().enumerate() {
        if let Shape::Trace(pts) = &f.shape {
            let ends = [pts[0], pts[pts.len() - 1]];
            if ends[0] == ends[1] {
                continue;
            }
            for point in ends {
                if !edges[i].iter().any(|&(j, _, _)| covers(&fs[j], point)) {
                    errors.add(format!(
                        "loose end of {} at {} · it has to end on other copper of {}",
                        explain::label(b, f),
                        explain::spot(point),
                        b.names[f.net]
                    ))
                }
            }
        }
    }
    errors.finish()?;
    for (k, &i) in order.iter().enumerate() {
        ids[i] = k
    }
    // A stable, source-addressable view of the exact record and witness order.
    use serde_json::json;
    let lines = [
        source.lines().collect::<Vec<_>>(),
        layout.unwrap_or("").lines().collect(),
    ];
    let generated =
        b.d.expanded
            .iter()
            .map(|(k, v)| (k.as_str(), v.lines().collect::<Vec<_>>()))
            .collect::<std::collections::BTreeMap<_, _>>();
    let mut features = vec![];
    for (i, f) in fs.iter().enumerate() {
        let (parent, here, there) = parents[i].unwrap();
        let site = f.site;
        let (kind, pin, vertices) = match &f.shape {
            Shape::Pad(k) => ("pad", Some(b.pin_name(b.lands[*k].pin)), None),
            Shape::Trace(pts) => ("trace", None, Some(pts)),
            Shape::Via => ("via", None, None),
            Shape::Fill(_) => ("fill", None, None),
        };
        let text = lines[usize::from(site.file == "layout")][site.line - 1].trim();
        let expanded = generated
            .get(site.file)
            .and_then(|lines| lines.get(site.generated.saturating_sub(1)))
            .map(|s| s.trim());
        features.push(json!({"feature":i,"kind":kind,"pin":pin,"net":b.names[f.net],"net_id":f.net,
 "source":{"input":site.file,"line":site.line,"text":text,"expanded":expanded,"expanded_line":site.generated},
 "layers":f.faces(b.layers).map(|j|layer_name(j,b.layers)).collect::<Vec<_>>(),
 "bounds_nm":bounds(f),"path_nm":vertices,"drill_nm":f.drill,"radius_nm":f.corner,
 "proof":{"vertex":ids[i],"parent_feature":parent,"contact_records":if parent==i{None}else{Some([here,there])},
 "first_record":offsets[i],"records":groups[i].rows.len()}}));
    }
    let mut ir = json!({"schema":"pcbl.board.v1","board":b.d.name,"size_nm":b.d.size,"fab":b.d.fab,
 "component_origins":b.instances.iter().map(|p|pose(json!({"reference":p.name,"part":p.ty,"value":p.value,"at_nm":p.at}),p.rot)).collect::<Vec<_>>(),
 "constants":b.d.evaluations()?,"nets":b.names,"features":features});
    if let Some(plan) = plan {
        out.insert(
            "board.plan.json".into(),
            serde_json::to_string_pretty(&plan)? + "\n",
        );
        ir["plan"] = plan;
    }
    out.insert(
        "board.ir.json".into(),
        serde_json::to_string_pretty(&ir)? + "\n",
    );
    writeln!(route, "{} {n} {total}", b.gap())?;
    let mut headers = String::new();
    for &i in &order {
        let f = &fs[i];
        let (parent, a, c) = parents[i].unwrap();
        writeln!(route, "{} {} {a} {c}", f.net, ids[parent])?;
        let kind = match f.shape {
            Shape::Pad(_) => 1,
            Shape::Via => 2,
            Shape::Trace(_) => 0,
            Shape::Fill(_) => 3,
        };
        let root = offsets[i];
        let end = if kind == 3 { root + 4 } else { 0 };
        let (first, x, y, r) = if f.drill > 0 {
            (root, f.at.0, f.at.1, f.span() / 2)
        } else {
            (0, 0, 0, 0)
        };
        writeln!(
            headers,
            "{kind} {first} {root} {end} {x} {y} {} {r}",
            f.drill
        )?;
    }
    let mut copper = format!("TPC1 {} {total}\n", b.gap());
    let mut links = String::new();
    for (i, g) in groups.iter().enumerate() {
        for (s, &(j, depth)) in g.rows.iter().zip(&g.links) {
            let row = format!(
                "{} {} {} {} {} {} {}",
                s.a.0, s.a.1, s.b.0, s.b.1, s.r, s.face, fs[i].net
            );
            writeln!(route, "{row} {}", ids[i])?;
            writeln!(copper, "{row}")?;
            writeln!(links, "{} {depth} 0", offsets[i] + j)?;
        }
    }
    route += &line(&ids[..b.lands.len()]);
    route += &line(
        &order
            .iter()
            .map(|&i| i.min(b.lands.len()))
            .collect::<Vec<_>>(),
    );
    writeln!(route, "{}", b.layers)?;
    route += &headers;
    route += &links;
    out.insert("board.tpc".into(), copper);
    // TPC1 and TPD1 only hold the limits of the fab. What is stricter is in TPI2.
    let stricter = b
        .limits
        .iter()
        .any(|&l| l != (fab["min_trace_width"], b.gap()));
    if stricter
        || b.d.edge.is_some()
        || !b.d.top.intents.is_empty()
        || !b.d.top.routes.is_empty()
        || !b.bypasses.is_empty()
    {
        out.insert(
            "board.tpi".into(),
            crate::intent::evidence(b, &order, start, &route)?,
        );
    }
    out.insert("board.tpr".into(), route);
    Ok(())
}
pub fn verify(dir: &Path, files: &Files, notes: &Notes) -> Result<()> {
    let checker = std::env::current_exe()?.with_file_name("copper_check");
    for (ext, tag) in [
        ("tpp", "TPP1"),
        ("tpa", "TPA2"),
        ("tpd", "TPD1"),
        ("tpc", "TPC1"),
        ("tpr", "TPR3"),
        ("tpi", "TPI2"),
    ] {
        if ext == "tpi" && !files.contains_key("board.tpi") {
            continue;
        }
        let r = Command::new(&checker)
            .arg(dir.join(format!("board.{ext}")))
            .output()
            .map_err(|e| anyhow::anyhow!("{}: {e}", checker.display()))?;
        let note = notes.get(tag).map_or("", String::as_str);
        if !r.status.success() && !note.is_empty() {
            bail!("{note}\nRattle rejected {tag} ({})", r.status)
        }
        ensure!(
            r.status.success() && r.stdout.is_empty() && r.stderr.is_empty(),
            "Rattle rejected {tag} ({}) {}{}",
            r.status,
            String::from_utf8_lossy(&r.stdout),
            String::from_utf8_lossy(&r.stderr)
        );
    }
    Ok(())
}
