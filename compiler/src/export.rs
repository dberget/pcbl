// SPDX-License-Identifier: Apache-2.0
//! Deterministic KiCad and drawing backends for the checked board model.
use crate::{board::*, geometry::bounds, lang::Pt};
use std::fmt::Write;

pub fn mm(n: i64) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let v = n.abs();
    format!("{sign}{}.{:06}", v / 1000000, v % 1000000)
}
fn xy(p: Pt) -> String {
    format!("{} {}", mm(p.0), mm(p.1))
}
fn rect(a: Pt, c: Pt) -> String {
    let mut pts = String::new();
    for p in [a, (c.0, a.1), c, (a.0, c.1)] {
        write!(pts, " (xy {})", xy(p)).unwrap()
    }
    format!("(pts{pts})")
}
/// KiCad's settings for the board. Without them it checks against its own
/// defaults, such as 0.5 mm from copper to the edge.
pub fn kicad_project(b: &Board) -> String {
    use serde_json::{json, Map, Value};
    let mm = |n: i64| n as f64 / 1e6;
    let fab = |k: &str| b.d.fab.get(k).copied().unwrap_or(0);
    let (width, gap) = (fab("min_trace_width"), fab("min_clearance"));
    let (drill, ring) = (fab("min_via_drill"), fab("min_annular_ring"));
    let class = |name: &str, width: i64, gap: i64, priority: i64| {
        json!({"name": name, "clearance": mm(gap), "track_width": mm(width),
            "via_diameter": mm(drill + 2 * ring), "via_drill": mm(drill),
            "priority": priority})
    };
    // KiCad has a class called Default, which holds every other net.
    let title = |name: &str| match name {
        "Default" => "Default (PCBL)".to_string(),
        _ => name.to_string(),
    };
    let mut classes = vec![class("Default", width, gap, i64::from(i32::MAX))];
    let mut nets = Map::new();
    for (i, n) in b.d.top.nets.iter().enumerate() {
        if n.class.is_empty() {
            continue;
        }
        let name = title(&n.class);
        if !classes.iter().any(|c| c["name"] == name.as_str()) {
            let (width, gap) = b.limits[i];
            classes.push(class(&name, width, gap, classes.len() as i64 - 1));
        }
        nets.insert(n.name.clone(), json!([name]));
    }
    let project: Value = json!({
        "board": {"design_settings": {"rules": {
            "min_clearance": mm(gap),
            "min_copper_edge_clearance": mm(b.d.edge.unwrap_or(0)),
            "min_hole_clearance": mm(gap),
            "min_hole_to_hole": mm(fab("min_hole_spacing")),
            "min_through_hole_diameter": mm(drill),
            "min_track_width": mm(width),
            "min_via_annular_width": mm(ring),
            "min_via_diameter": mm(drill + 2 * ring),
        }}},
        "meta": {"filename": "board.kicad_pro", "version": 3},
        "net_settings": {"classes": classes, "meta": {"version": 4},
            "netclass_assignments": nets, "netclass_patterns": []},
    });
    format!("{project:#}\n")
}
/// Height and line width of printed text, and the width of a letter.
pub const TEXT: i64 = 900_000;
pub const LINE: i64 = 150_000;
pub const LETTER: i64 = 830_000;
pub const DOT: i64 = 250_000;

type Box4 = (i64, i64, i64, i64);
fn apart(a: Box4, c: Box4) -> bool {
    a.2 <= c.0 || c.2 <= a.0 || a.3 <= c.1 || c.3 <= a.1
}
fn around(p: Pt, w: i64, h: i64) -> Box4 {
    (p.0 - w / 2, p.1 - h / 2, p.0 + w / 2, p.1 + h / 2)
}
/// Where the name of each part is printed, and a dot at pin 1 of parts with
/// more than two pins and at the cathode of diodes. Both stay off pads, holes,
/// bodies and each other. A name without room goes to the middle of its part.
pub fn print(b: &Board) -> Vec<(Pt, Option<Pt>)> {
    let edge = 300_000;
    let inside = |r: Box4| {
        r.0 >= edge && r.1 >= edge && r.2 <= b.d.size.0 - edge && r.3 <= b.d.size.1 - edge
    };
    // What is in the way, on the front and on the back.
    let mut taken = [1, b.layers].map(|face| -> Vec<Box4> {
        b.features
            .iter()
            .filter(|f| matches!(f.shape, Shape::Pad(_) | Shape::Via))
            .filter(|f| f.faces(b.layers).contains(&face))
            .map(|f| {
                let ((l, t), (r, u)) = bounds(f);
                (l - 100_000, t - 100_000, r + 100_000, u + 100_000)
            })
            .chain(b.holes().map(|(p, d)| around(p, d + 200_000, d + 200_000)))
            .collect()
    });
    let bodies: Vec<Option<Box4>> = b
        .instances
        .iter()
        .map(|p| {
            let part = &b.d.parts[&p.ty];
            let (w, h) = size(part.body?, p.rot);
            Some(around(add(p.at, rotate(part.offset, p.rot)), w, h))
        })
        .collect();
    let free = |r: Box4, back: bool, taken: &[Vec<Box4>; 2]| {
        let mut there = b.instances.iter().zip(&bodies);
        inside(r)
            && taken[usize::from(back)].iter().all(|&o| apart(r, o))
            && there.all(|(p, o)| p.back() != back || o.is_none_or(|o| apart(r, o)))
    };
    // The dots first, since they have to be at their pin.
    let mut dots = vec![];
    for (i, p) in b.instances.iter().enumerate() {
        let part = &b.d.parts[&p.ty];
        let first = match part.kind.as_str() {
            "led" | "diode" => part.pins.iter().find(|q| q.num == "K" || q.alias == "K"),
            // Not the first in the source, which can be any.
            _ if part.pins.len() > 2 => part.pins.iter().find(|q| q.num == "1" || q.num == "A1"),
            _ => None,
        };
        let land = first.and_then(|q| {
            b.lands
                .iter()
                .position(|l| b.pins[l.pin].part == i && b.pins[l.pin].pin.num == q.num)
        });
        let dot = land.and_then(|k| {
            let ((l, t), (r, u)) = bounds(&b.features[k]);
            let (x, y, d) = ((l + r) / 2, (t + u) / 2, 450_000);
            let away = |v: i64, c: i64| if v < c { -1 } else { 1 };
            // Only on the side of the part where the pin is, so that no other pin
            // can be meant.
            let ((pl, pt), (pr, pu)) = crate::place::footprint(part, p.rot, p.at);
            let (h, v) = (away(x, (pl + pr) / 2), away(y, (pt + pu) / 2));
            let side = |s: i64| if s < 0 { (l - d, y) } else { (r + d, y) };
            let end = |s: i64| if s < 0 { (x, t - d) } else { (x, u + d) };
            // Beside the pad, or else beside the whole part.
            let far = |s: i64| if s < 0 { (pl - d, y) } else { (pr + d, y) };
            let top = |s: i64| if s < 0 { (x, pt - d) } else { (x, pu + d) };
            [side(h), end(v), far(h), top(v)]
                .into_iter()
                .find(|&c| free(around(c, 2 * DOT, 2 * DOT), p.back(), &taken))
        });
        if let Some(c) = dot {
            taken[usize::from(p.back())].push(around(c, 2 * DOT + 200_000, 2 * DOT + 200_000))
        }
        dots.push(dot)
    }
    let mut out = vec![];
    for (i, p) in b.instances.iter().enumerate() {
        let ((l, t), (r, u)) = crate::place::footprint(&b.d.parts[&p.ty], p.rot, p.at);
        let (w, h) = (p.name.chars().count() as i64 * LETTER, TEXT + 2 * LINE);
        let (x, y) = ((l + r) / 2, (t + u) / 2);
        let mut spots = vec![];
        for slide in [0, 1, -1, 2, -2, 3, -3] {
            let s = slide * 600_000;
            for gap in [150_000, 700_000] {
                spots.extend([
                    (x + s, t - gap - h / 2),
                    (x + s, u + gap + h / 2),
                    (r + gap + w / 2, y + s),
                    (l - gap - w / 2, y + s),
                ])
            }
        }
        let spot = spots
            .into_iter()
            .find(|&c| free(around(c, w, h), p.back(), &taken));
        if let Some(c) = spot {
            taken[usize::from(p.back())].push(around(c, w, h))
        }
        out.push((spot.unwrap_or(p.at), dots[i]))
    }
    out
}
pub fn kicad(b: &Board) -> String {
    let printed = print(b);
    let mut seq = 0u64;
    let mut uid = || {
        seq += 1;
        format!("(uuid \"74726163-6570-4063-8000-{seq:012x}\")")
    };
    let mut s=String::from("(kicad_pcb (version 20241229) (generator \"pcbl\")\n(general (thickness 1.6)) (paper \"A4\")\n(layers");
    for i in 1..=b.layers {
        let layer = layer_name(i, b.layers);
        let id = if i == 1 {
            0
        } else if i == b.layers {
            2
        } else {
            i * 2
        };
        write!(s, " ({id} \"{layer}\" signal)").unwrap();
    }
    s+=" (1 \"F.Mask\" user) (3 \"B.Mask\" user) (5 \"F.SilkS\" user \"F.Silkscreen\") (7 \"B.SilkS\" user \"B.Silkscreen\") (13 \"F.Paste\" user) (15 \"B.Paste\" user) (25 \"Edge.Cuts\" user)";
    if b.instances.iter().any(|p| p.back()) {
        s += " (33 \"B.Fab\" user)"
    }
    s += " (35 \"F.Fab\" user))\n(setup (pad_to_mask_clearance 0)) (net 0 \"\")\n";
    for (i, n) in b.d.top.nets.iter().enumerate() {
        writeln!(s, "(net {} \"{}\")", i + 1, n.name).unwrap()
    }
    writeln!(s,"(gr_rect (start 0 0) (end {}) (stroke (width 0.05) (type default)) (fill none) (layer \"Edge.Cuts\") {})",xy(b.d.size),uid()).unwrap();
    for (i, inst) in b.instances.iter().enumerate() {
        // KiCad mirrors a part on the back from top to bottom, which is another half turn.
        let back = inst.back();
        let (side, turn) = if back {
            ("B", (inst.rot + 2) % 4)
        } else {
            ("F", inst.rot)
        };
        let rot = turn * 90;
        let flip = |p: Pt| if back { (p.0, -p.1) } else { p };
        writeln!(
            s,
            "(footprint \"PCBL:{}\" (layer \"{side}.Cu\") {} (at {} {rot})",
            inst.ty,
            uid(),
            xy(inst.at)
        )
        .unwrap();
        // Positions inside a footprint turn with it, angles do not.
        let local = |p: Pt| rotate((p.0 - inst.at.0, p.1 - inst.at.1), (4 - turn) % 4);
        let (name, dot) = printed[i];
        for (k, v, l, at) in [
            ("Reference", &inst.name, "SilkS", local(name)),
            ("Value", &inst.value, "Fab", (0, 1)),
        ] {
            writeln!(s," (property \"{k}\" {v:?} (at {} 0) (layer \"{side}.{l}\") {} (effects (font (size {} {}) (thickness {})){}))",xy(at),uid(),mm(TEXT),mm(TEXT),mm(LINE),if back {" (justify mirror)"} else {""}).unwrap()
        }
        if let Some(c) = dot {
            let c = local(c);
            writeln!(s," (fp_circle (center {}) (end {}) (stroke (width 0.1) (type solid)) (fill solid) (layer \"{side}.SilkS\") {})",xy(c),xy((c.0 + DOT - 50_000, c.1)),uid()).unwrap()
        }
        let part = &b.d.parts[&inst.ty];
        if let Some((w, h)) = part.body {
            let (x, y) = flip(part.offset);
            writeln!(s," (fp_rect (start {}) (end {}) (stroke (width 0.1) (type default)) (fill none) (layer \"{side}.Fab\") {})",xy((x - w / 2, y - h / 2)),xy((x + w / 2, y + h / 2)),uid()).unwrap()
        }
        for &(at, d) in &part.holes {
            writeln!(s," (pad \"\" np_thru_hole circle (at {} {rot}) (size {} {}) (drill {}) (layers \"*.Cu\" \"*.Mask\") {})",xy(flip(at)),mm(d),mm(d),mm(d),uid()).unwrap();
        }
        for land in &b.lands {
            let p = &b.pins[land.pin];
            if p.part != i {
                continue;
            }
            let a = &land.pad;
            let shape = ["", "circle", "rect", "oval", "roundrect"][a.shape];
            let kind = if a.drill == 0 { "smd" } else { "thru_hole" };
            let layers = if a.drill > 0 {
                "\"*.Cu\" \"*.Mask\""
            } else if a.back != back {
                "\"B.Cu\" \"B.Mask\" \"B.Paste\""
            } else {
                "\"F.Cu\" \"F.Mask\" \"F.Paste\""
            };
            write!(
                s,
                " (pad \"{}\" {kind} {shape} (at {} {rot}) (size {}) (layers {layers})",
                a.num,
                xy(flip(a.at)),
                xy(a.size)
            )
            .unwrap();
            if a.drill > 0 {
                write!(s, " (drill {})", mm(a.drill)).unwrap()
            }
            if a.shape == 4 {
                write!(
                    s,
                    " (roundrect_rratio {:.12})",
                    a.corner as f64 / a.size.0.min(a.size.1) as f64
                )
                .unwrap()
            }
            if p.reason == 0 {
                write!(s, " (net {} \"{}\")", p.net + 1, b.names[p.net]).unwrap()
            }
            writeln!(s, " {})", uid()).unwrap();
        }
        s += ")\n";
    }
    for f in &b.features {
        let layer = layer_name(f.layer.max(1), b.layers);
        let n = f.net + 1;
        match &f.shape {
            Shape::Pad(_) => {}
            Shape::Trace(pts) => {
                for p in pts.windows(2) {
                    writeln!(
                        s,
                        "(segment (start {}) (end {}) (width {}) (layer \"{layer}\") (net {n}) {})",
                        xy(p[0]),
                        xy(p[1]),
                        mm(f.size.0),
                        uid()
                    )
                    .unwrap()
                }
            }
            Shape::Via => writeln!(
                s,
                "(via (at {}) (size {}) (drill {}) (layers \"F.Cu\" \"B.Cu\") (net {n}) {})",
                xy(f.at),
                mm(f.span()),
                mm(f.drill),
                uid()
            )
            .unwrap(),
            Shape::Fill(_) => {}
        }
    }
    // The scan bands are cached copper of one zone per layer.
    for (i, p) in b.pours.iter().enumerate() {
        let (net, solid) = (p.net, p.solid);
        let layer = layer_name(p.layer, b.layers);
        let (width, gap) = b.limits[net];
        let e = b.d.edge.unwrap_or(300000);
        let outline = if p.area.is_empty() {
            rect((e, e), (b.d.size.0 - e, b.d.size.1 - e))
        } else {
            let v: Vec<_> = p.area.iter().map(|&q| format!("(xy {})", xy(q))).collect();
            format!("(pts {})", v.join(" "))
        };
        // KiCad fills the highest first.
        let later = b.pours[i + 1..].iter().filter(|q| q.layer == p.layer);
        let priority = match later.count() {
            0 => String::new(),
            n => format!(" (priority {n})"),
        };
        writeln!(s,"(zone (net {}) (net_name \"{}\") (layer \"{layer}\") {} (hatch edge 0.5){priority} (connect_pads{} (clearance {})) (min_thickness {}) (filled_areas_thickness no) (fill yes (thermal_gap 0.25) (thermal_bridge_width {})) (polygon {outline})",net+1,b.names[net],uid(),if solid {" yes"} else {""},mm(gap),mm(width),mm(width)).unwrap();
        for path in contours(b, i, width) {
            write!(s, " (filled_polygon (layer \"{layer}\") (pts").unwrap();
            for p in path {
                write!(s, " (xy {})", xy(p)).unwrap()
            }
            s += "))\n";
        }
        s += ")\n";
    }
    s + ")\n"
}

pub fn svg(b: &Board) -> String {
    let (w, h) = b.d.size;
    let mut s = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-1 -1 {} {}" role="img" aria-label="{} copper placement">
<defs><pattern id="grid" width="1" height="1" patternUnits="userSpaceOnUse"><circle cx=".5" cy=".5" r=".025" fill="#657280"/></pattern></defs>
<rect x="-1" y="-1" width="100%" height="100%" fill="#111924"/>
<rect width="{}" height="{}" fill="url(#grid)" stroke="#ebc263" stroke-width=".05"/>
<g font-family="monospace" font-size=".38" text-anchor="middle" fill="#abb9ca">"##,
        mm(w + 2000000),
        mm(h + 2000000),
        b.d.name,
        mm(w),
        mm(h)
    );
    for x in (0..=w / 1000000).step_by(5) {
        write!(s, r#"<text x="{x}" y="-.32">{x}</text>"#).unwrap()
    }
    for y in (5..=h / 1000000).step_by(5) {
        write!(s, r#"<text x="-.55" y="{y}">{y}</text>"#).unwrap()
    }
    s += "</g>";
    for j in (0..=b.layers).rev() {
        let color = if j == 1 {
            "#f05b59"
        } else if j == b.layers {
            "#548fff"
        } else if j == 0 {
            "#d7a5e8"
        } else {
            "#49bf91"
        };
        write!(
            s,
            r#"<g data-layer="{j}" fill="{color}" stroke="{color}" stroke-width="0">"#
        )
        .unwrap();
        for (index, f) in b
            .features
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, f)| f.layer == j)
        {
            let title = match f.shape {
                Shape::Pad(k) => format!("{} · {}", b.pin_name(b.lands[k].pin), b.names[f.net]),
                _ => b.names[f.net].clone(),
            };
            write!(
                s,
                r#"<g data-feature="{index}" data-net="{}"><title>{title}</title>"#,
                f.net
            )
            .unwrap();
            match &f.shape {
                Shape::Trace(points) => {
                    let pts = points.iter().map(|&p| xy(p)).collect::<Vec<_>>().join(" ");
                    write!(s,r#"<polyline points="{pts}" fill="none" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,mm(f.span())).unwrap()
                }
                _ => {
                    let (a, _) = bounds(f);
                    let opacity = if matches!(f.shape, Shape::Fill(_)) {
                        ".32"
                    } else {
                        "1"
                    };
                    write!(s,r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" opacity="{opacity}"/>"#,mm(a.0),mm(a.1),mm(f.size.0),mm(f.size.1),mm(f.corner)).unwrap();
                    if f.drill > 0 {
                        write!(
                            s,
                            r##"<circle cx="{}" cy="{}" r="{}" fill="#0b1019"/>"##,
                            mm(f.at.0),
                            mm(f.at.1),
                            mm(f.drill / 2)
                        )
                        .unwrap()
                    }
                    if let Shape::Pad(k) = f.shape {
                        let p = &b.lands[k].pad;
                        let label = if f.drill > 0 { "#e7e8f2" } else { "#201623" };
                        write!(s,r#"<text x="{}" y="{}" text-anchor="middle" dominant-baseline="central" font-family="monospace" font-size=".3" fill="{label}">{}</text>"#,mm(f.at.0),mm(f.at.1),p.num).unwrap();
                    }
                }
            }
            s += "</g>";
        }
        s += "</g>";
    }
    s += r##"<g fill="#edf2f7" stroke="#101922" stroke-width=".075" paint-order="stroke" font-family="monospace" font-size=".48" text-anchor="middle" dominant-baseline="central">"##;
    for ((x, y), d) in b.holes() {
        writeln!(s,r##"<circle cx="{}" cy="{}" r="{}" fill="#111924" stroke="#aab6c7" stroke-width=".05"/>"##,mm(x),mm(y),mm(d/2)).unwrap();
    }
    for inst in &b.instances {
        let (x, y) = inst.at;
        if let Some(body) = b.d.parts[&inst.ty].body {
            let (a, c) = size(body, inst.rot);
            let (x, y) = add(inst.at, rotate(b.d.parts[&inst.ty].offset, inst.rot));
            write!(s,r##"<rect x="{}" y="{}" width="{}" height="{}" stroke="#e2e7ec" stroke-width=".05" fill="none"{}/>"##,mm(x-a/2),mm(y-c/2),mm(a),mm(c),if inst.back() { " stroke-dasharray=\".3 .2\"" } else { "" }).unwrap()
        }
        let (dx, dy) = if inst.rot % 2 == 0 {
            (0, -970000)
        } else {
            (1050000, 0)
        };
        write!(
            s,
            r#"<text x="{}" y="{}">{}</text>"#,
            mm(x + dx),
            mm(y + dy),
            inst.name
        )
        .unwrap()
    }
    s + "</g></svg>\n"
}
pub fn preview(b: &Board, svg: &str, ir: &str, intent: bool, order: &str) -> String {
    let mut buttons = String::new();
    for i in 1..=b.layers {
        write!(
            buttons,
            "<label><input type=checkbox checked data-face={i}> {}</label>",
            layer_name(i, b.layers)
        )
        .unwrap()
    }
    let mut nets = String::from("<option value=''>All nets</option>");
    for (i, n) in b.names.iter().enumerate() {
        write!(nets, "<option value='{i}'>{n}</option>").unwrap()
    }
    let dims = format!(
        "{} × {} mm  /  {} parts  /  {} nets",
        mm(b.d.size.0),
        mm(b.d.size.1),
        b.instances.len(),
        b.d.top.nets.len()
    );
    include_str!("preview.html")
        .replace("@intent@", if intent { "TPI2 PASS · " } else { "" })
        .replace("@board@", &b.d.name)
        .replace("@layers@", &buttons)
        .replace("@nets@", &nets)
        .replace("@dimensions@", &dims)
        .replace("@svg@", svg)
        .replace("@ir@", &ir.replace('<', "\\u003c"))
        .replacen("@order@", order, 1)
}

// KiCad treats separate filled polygons as separate islands. Join the
// clockwise band boundaries at a spanning tree of full-width seams.
// Other shared edges remain doubled cuts around holes, with zero area.
pub fn contours(b: &Board, pour: usize, width: i64) -> Vec<Vec<Pt>> {
    let bands: Vec<_> = b
        .features
        .iter()
        .filter(|f| matches!(f.shape, Shape::Fill(i) if i == pour))
        .map(bounds)
        .collect();
    let mut links = vec![Vec::new(); bands.len()];
    let mut group: Vec<_> = (0..bands.len()).collect();
    for (i, &((l, y), (r, _))) in bands.iter().enumerate() {
        for (j, &((x, _), (u, v))) in bands[..i].iter().enumerate() {
            let (a, c) = (l.max(x), r.min(u));
            if y != v || c - a < width || group[i] == group[j] {
                continue;
            }
            let (from, to) = (group[i], group[j]);
            for id in &mut group {
                if *id == from {
                    *id = to
                }
            }
            links[i].push((true, a, c, j));
            links[j].push((false, c, a, i));
        }
    }
    let mut paths = vec![];
    // A walk entering a band on one seam follows its perimeter until
    // the next seam, where it continues on the neighboring band.
    for (root, &id) in group.iter().enumerate() {
        if id != root {
            continue;
        }
        let mut path = vec![];
        let (mut i, mut from) = (root, None);
        loop {
            let ((l, t), (r, v)) = bands[i];
            let mut sides = links[i].clone();
            sides.sort_by_key(|&(top, a, _, _)| (!top, if top { a } else { -a }));
            let mut events = vec![((l, t), None)];
            for top in [true, false] {
                let y = if top { t } else { v };
                if !top {
                    events.push(((r, v), None))
                }
                for &(_, a, c, j) in sides.iter().filter(|s| s.0 == top) {
                    events.push(((a, y), Some(j)));
                    events.push(((c, y), None));
                }
                events.push(((if top { r } else { l }, y), None));
            }
            let start = from.map_or(0, |j| {
                events.iter().position(|e| e.1 == Some(j)).unwrap() + 1
            });
            let mut next = None;
            for n in start..start + events.len() {
                let k = n % events.len();
                if k == 0 && i == root && n != 0 {
                    break;
                }
                let (p, dest) = events[k];
                if path.last() != Some(&p) {
                    path.push(p)
                }
                if dest.is_some() {
                    next = dest;
                    break;
                }
            }
            let Some(j) = next else { break };
            from = Some(i);
            i = j;
        }
        if path.first() == path.last() {
            path.pop();
        }
        paths.push(path);
    }
    paths
}
