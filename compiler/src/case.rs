// SPDX-License-Identifier: Apache-2.0
//! A box to print around a board: a tray with a post under each screw, and a lid.
//!
//! The openings follow the parts, so moving a plug moves its hole. Afterwards every
//! part is compared with every piece of the finished solids.
use crate::{
    board::{add, rotate, size, Board, Shape},
    diagnostics::Diagnostics,
    explain::mm,
    lang::product::Case,
    solid::{stl, Box3, Mesh, Op, Solid},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Between a part and the inside of the lid.
const ROOM: i64 = 500_000;
/// The rim of the lid that goes inside of the walls: its play, how thick and how deep.
const PLAY: i64 = 200_000;
const RIM: i64 = 1_200_000;
const DEEP: i64 = 3_000_000;
/// What a printer still makes well.
const THIN: i64 = 800_000;
/// Farther from the wall than this, a plug does not reach its part.
const REACH: i64 = 3_000_000;
/// Wires of parts under the board.
const WIRES: i64 = 2_000_000;
const POST: i64 = 8_000_000;

pub struct Made {
    pub files: BTreeMap<String, Vec<u8>>,
    pub facts: Value,
}
pub type Area = [[i64; 2]; 2];

/// The parts of a board as boxes, with how high they are. Also what keeps a board from
/// being fixed flat.
pub fn bodies<'a>(b: &'a Board, errors: &mut Diagnostics) -> Vec<(&'a str, Area, i64)> {
    let h = b.d.size.1;
    let area = |a: (i64, i64), z: (i64, i64)| -> Area { [[a.0, h - z.1], [z.0, h - a.1]] };
    let mut parts: Vec<(&str, Area, i64)> = vec![];
    for p in &b.instances {
        let part = &b.d.parts[&p.ty];
        let Some(tall) = part.height else {
            if part.kind != "mount" {
                errors.add(format!(
                    "{} has no height. Add height to part {}, as in height 1.5 mm;",
                    p.name, p.ty
                ))
            }
            continue;
        };
        let Some(body) = part.body else {
            errors.add(format!("{} has no body. Add one to part {}", p.name, p.ty));
            continue;
        };
        if p.back() {
            errors.add(format!(
                "{} is on the back, where nothing may be if it is screwed to a print",
                p.name
            ))
        }
        let (x, y) = size(body, p.rot);
        let at = add(p.at, rotate(part.offset, p.rot));
        parts.push((
            &p.name,
            area(
                (at.0 - x / 2, at.1 - y / 2),
                (at.0 + (x + 1) / 2, at.1 + (y + 1) / 2),
            ),
            tall,
        ))
    }
    for (l, f) in b.lands.iter().zip(&b.features) {
        if l.pad.back && matches!(f.shape, Shape::Pad(_)) && !b.instances[b.pins[l.pin].part].back()
        {
            errors.add(format!(
                "{} is on the back, where nothing may be if it is screwed to a print",
                b.pin_name(l.pin)
            ))
        }
    }
    parts
}

/// What a screw of the board goes into.
pub struct Post<'a> {
    pub name: &'a str,
    pub at: [i64; 2],
    pub half: i64,
    pub pilot: i64,
}
pub fn posts<'a>(b: &'a Board, errors: &mut Diagnostics) -> Vec<Post<'a>> {
    let h = b.d.size.1;
    let mut out = vec![];
    for p in &b.instances {
        let part = &b.d.parts[&p.ty];
        if part.kind != "mount" {
            continue;
        }
        let (at, d) = part.holes[0];
        let Some(body) = part.body else { continue };
        let off = (at.0 - part.offset.0, at.1 - part.offset.1);
        let half = (body.0 / 2 - off.0.abs())
            .min(body.1 / 2 - off.1.abs())
            .min(POST / 2);
        // The usual hole for a screw that cuts its own thread: 2.5 mm for M3.
        let pilot = (d * 78 / 100 + 10_000) / 20_000 * 20_000;
        if 2 * half < pilot + 2 * 1_200_000 {
            errors.add(format!(
                "the post under {} would be {} mm wide, too thin around a hole of {} mm. Give part {} a larger body",
                p.name,
                mm(2 * half),
                mm(pilot),
                p.ty
            ));
            continue;
        }
        let at = add(p.at, rotate(at, p.rot));
        out.push(Post {
            name: &p.name,
            at: [at.0, h - at.1],
            half,
            pilot,
        })
    }
    out
}

/// `cabled` has the parts of this board with a cable.
pub fn make(c: &Case, b: &Board, cabled: &BTreeSet<String>) -> Result<Made> {
    let mut errors = Diagnostics::default();
    let (w, h) = b.d.size;
    let floor = c.wall;
    let under = floor + c.below;
    let top = under + c.thick;

    let parts = bodies(b, &mut errors);
    let has = |name: &str| b.instances.iter().any(|p| p.name == name);
    for p in &b.instances {
        let name = &p.name;
        let cable = cabled.contains(name);
        let plug = cable || b.d.parts[&p.ty].kind == "connector";
        let closed = c.closed.iter().any(|k| k.0 == *name);
        if c.open.iter().any(|o| o.0 == *name) {
            if closed {
                errors.add(format!("{name} is both open and closed"))
            }
        } else if cable {
            errors.add(format!(
                "{name} has a cable, but the case has no opening for it. Write open {name} on lid; or the side where it leaves"
            ))
        } else if plug && !closed {
            errors.add(format!(
                "nobody can reach {name}. Write open {name} on lid; or another side, or closed {name}: \"reason\";"
            ))
        }
    }
    for name in c
        .open
        .iter()
        .map(|o| &o.0)
        .chain(c.closed.iter().map(|k| &k.0))
    {
        if !has(name) {
            errors.add(format!("board {} has no part {name}", c.board))
        }
    }
    errors.finish()?;
    let mut errors = Diagnostics::default();

    let on_lid = |name: &str| c.open.iter().any(|o| o.0 == name && o.1 == "lid");
    let tallest = parts.iter().filter(|p| !on_lid(p.0)).map(|p| p.2).max();
    // A plug needs its room above the socket too.
    let plugs = c.open.iter().filter(|o| o.1 != "lid").filter_map(|o| {
        let part = parts.iter().find(|p| p.0 == o.0)?;
        Some((part.0, part.2 + o.2))
    });
    let plug = plugs.max_by_key(|p| p.1);
    let need = (tallest.unwrap_or(0) + ROOM).max(plug.map_or(0, |p| p.1));
    let above = c.above.unwrap_or(need.max(4_000_000));
    if let Some((name, room)) = plug.filter(|p| p.1 > above) {
        errors.add(format!(
            "the lid is in the way of what goes into {name}. Write above: {} mm; or leave it out",
            mm(room)
        ))
    }
    let ceiling = top + above;
    let inside: Area = [[-c.gap, -c.gap], [w + c.gap, h + c.gap]];
    let outside: Area = [
        [-c.gap - c.wall, -c.gap - c.wall],
        [w + c.gap + c.wall, h + c.gap + c.wall],
    ];
    let up = |a: Area, z: i64, t: i64| -> Box3 { [[a[0][0], a[0][1], z], [a[1][0], a[1][1], t]] };
    let grown =
        |a: Area, by: i64| -> Area { [[a[0][0] - by, a[0][1] - by], [a[1][0] + by, a[1][1] + by]] };
    // For each side: across it, along it, and whether it is at the high end.
    let sides = [
        ("left", 0, false),
        ("right", 0, true),
        ("top", 1, true),
        ("bottom", 1, false),
    ];
    // A strip along one side, `from` to `to` measured outwards from the inside of the wall.
    let strip = |axis: usize, high: bool, from: i64, to: i64, along: [i64; 2]| -> Area {
        let mut a = [[0; 2]; 2];
        let edge = inside[usize::from(high)][axis];
        let (p, q) = if high {
            (edge + from, edge + to)
        } else {
            (edge - to, edge - from)
        };
        (a[0][axis], a[1][axis]) = (p, q);
        (a[0][1 - axis], a[1][1 - axis]) = (along[0], along[1]);
        a
    };

    let mut tray = vec![Op::Add(up(outside, 0, floor), "the floor".into())];
    let deep = DEEP.min(above / 2);
    let rim = grown(inside, -PLAY);
    let mut lid = vec![
        Op::Add(
            up(rim, ceiling - deep, ceiling),
            "the rim of the lid".into(),
        ),
        Op::Cut(up(grown(rim, -RIM), ceiling - deep, ceiling)),
        Op::Add(up(outside, ceiling, ceiling + c.wall), "the lid".into()),
    ];
    for (name, axis, high) in sides {
        let all = [outside[0][1 - axis], outside[1][1 - axis]];
        tray.push(Op::Add(
            up(strip(axis, high, 0, c.wall, all), floor, ceiling),
            format!("the {name} wall"),
        ))
    }
    // The rim makes way for parts under it.
    let core = grown(rim, -RIM);
    for &(_, a, tall) in &parts {
        let k = grown(a, ROOM);
        let clear = (0..2).all(|i| core[0][i] <= k[0][i] && k[1][i] <= core[1][i]);
        if clear || top + tall + ROOM <= ceiling - deep {
            continue;
        }
        lid.push(Op::Cut(up(
            k,
            ceiling - deep,
            ceiling.min(top + tall + ROOM),
        )))
    }

    let mut holes: Vec<(&str, &str, Area)> = vec![];
    for (name, side, room) in &c.open {
        let Some(&(_, a, _)) = parts.iter().find(|p| p.0 == name) else {
            errors.add(format!(
                "open {name}: it has no height, so it needs no opening"
            ));
            continue;
        };
        let hole;
        if side == "lid" {
            hole = grown(a, *room);
            if (0..2).any(|k| hole[0][k] < inside[0][k] || hole[1][k] > inside[1][k]) {
                errors.add(format!(
                    "the opening for {name} reaches over the edge of the lid. Move {name} inwards, or make gap larger"
                ));
                continue;
            }
            lid.push(Op::Cut(up(hole, ceiling - deep, ceiling + c.wall)))
        } else {
            let &(_, axis, high) = sides.iter().find(|s| s.0 == side).unwrap();
            let away = if high {
                inside[1][axis] - a[1][axis]
            } else {
                a[0][axis] - inside[0][axis]
            };
            if away > REACH {
                errors.add(format!(
                    "{name} is {} mm from the {side} wall, so nothing plugged in there would reach it. Move it to within {} mm",
                    mm(away),
                    mm(REACH)
                ));
                continue;
            }
            let along = [a[0][1 - axis] - room, a[1][1 - axis] + room];
            if along[0] < inside[0][1 - axis] || along[1] > inside[1][1 - axis] {
                errors.add(format!(
                    "the opening for {name} reaches around the corner of the {side} wall. Move {name} along the edge"
                ));
                continue;
            }
            let low = (top - room).max(floor);
            // Up to the lid, so that the board goes in from above with whatever
            // stands out over its edge, and nothing is printed over air.
            tray.push(Op::Cut(up(
                strip(axis, high, 0, c.wall, along),
                low,
                ceiling,
            )));
            lid.push(Op::Cut(up(
                strip(axis, high, -PLAY - RIM, 0, along),
                ceiling - deep,
                ceiling,
            )));
            hole = strip(axis, high, 0, c.wall, along)
        }
        for (other, s, k) in &holes {
            let space = (0..2)
                .map(|i| (hole[0][i] - k[1][i]).max(k[0][i] - hole[1][i]))
                .max()
                .unwrap();
            if s == side && space > 0 && space < THIN {
                errors.add(format!(
                    "only {} mm of the {side} would be left between the openings for {other} and {name}. Leave {} mm, or let them overlap",
                    mm(space),
                    mm(THIN)
                ))
            }
        }
        holes.push((name, side, hole))
    }

    let mut screws: Vec<[i64; 2]> = vec![];
    let mut drill = 0;
    for p in posts(b, &mut errors) {
        let [x, y] = p.at;
        screws.push(p.at);
        let post = grown([[x, y]; 2], p.half);
        tray.push(Op::Add(
            up(post, floor, under),
            format!("the post under {}", p.name),
        ));
        tray.push(Op::Bore(2, p.at, p.pilot, [floor, under]));
        drill = drill.max(p.pilot)
    }
    errors.finish()?;
    let spread = |k: usize| {
        let v = screws.iter().map(|s| s[k]);
        v.clone().max().unwrap_or(0) - v.min().unwrap_or(0)
    };
    ensure!(
        2 * spread(0).max(spread(1)) >= w.max(h),
        "board {} needs two or more screws, at least {} mm apart, or it will rock when somebody pushes a plug in. Add parts of kind mount",
        c.board,
        mm(w.max(h) / 2)
    );
    let mut errors = Diagnostics::default();

    let tray = Solid::new(tray).context("tray")?;
    let lid = Solid::new(lid).context("lid")?;
    for (name, s) in [("tray", &tray), ("lid", &lid)] {
        ensure!(
            s.pieces() == 1,
            "the openings cut the {name} into {} pieces. Leave more between them",
            s.pieces()
        )
    }
    // What was built, against what is on the board.
    ensure!(
        tray.hits(up([[0, 0], [w, h]], under, top)).is_none(),
        "the board does not fit into the tray"
    );
    for &(name, a, tall) in &parts {
        let body = up(a, top, top + tall);
        let mut found = BTreeSet::new();
        for (name, axis, high) in sides {
            // Each wall by itself, so that a corner names both.
            let all = [outside[0][1 - axis], outside[1][1 - axis]];
            let wall = strip(axis, high, 0, c.wall, all);
            let common: Box3 = [
                [0, 1, 2].map(|k| match k {
                    2 => top,
                    _ => body[0][k].max(wall[0][k]),
                }),
                [0, 1, 2].map(|k| match k {
                    2 => (top + tall).min(ceiling),
                    _ => body[1][k].min(wall[1][k]),
                }),
            ];
            if (0..3).all(|k| common[0][k] < common[1][k]) && tray.hits(common).is_some() {
                found.insert(name);
            }
        }
        for side in &found {
            errors.add(format!(
                "{name} runs into the {side} wall. Write open {name} on {side}; or move it inwards"
            ))
        }
        if found.is_empty() {
            if let Some(what) = tray.hits(body) {
                errors.add(format!("{name} runs into {what}"))
            }
        }
        if let Some(what) = lid.hits(body) {
            errors.add(format!(
                "{name} is {} mm high and runs into {what}. Write open {name} on lid; or above: {} mm;",
                mm(tall),
                mm(tall + ROOM)
            ))
        }
    }
    for (l, f) in b.lands.iter().zip(&b.features) {
        if l.pad.drill > 0 {
            let r = l.pad.drill / 2;
            let hole = grown([[f.at.0, h - f.at.1]; 2], r);
            if let Some(what) = tray.hits(up(hole, under - WIRES, under)) {
                errors.add(format!(
                    "the wire of {} runs into {what}",
                    b.pin_name(l.pin)
                ))
            }
        }
    }
    // Two thirds of the rim may go, but something has to hold the lid.
    let whole = |a: Area| i128::from(a[1][0] - a[0][0]) * i128::from(a[1][1] - a[0][1]);
    let full = (whole(rim) - whole(grown(rim, -RIM))) * i128::from(deep);
    if lid.volume("the rim of the lid") * 3 < full {
        errors.add(
            "the openings leave too little of the rim that holds the lid. Make above larger".into(),
        )
    }
    errors.finish()?;

    let (body, cover) = (tray.mesh()?, lid.mesh()?);
    // A printer wants the lid with its flat side down.
    let printed: Mesh = cover
        .iter()
        .map(|t| t.map(|[x, y, z]| [x, h - y, ceiling + c.wall - z]))
        .collect();
    let boxes_of: Vec<_> = parts
        .iter()
        .map(|&(n, a, t)| (n, up(a, top, top + t)))
        .collect();
    let board = up([[0, 0], [w, h]], under, top);
    let outer = [
        outside[1][0] - outside[0][0],
        outside[1][1] - outside[0][1],
        ceiling + c.wall,
    ];
    let facts = json!({"name": c.name, "board": c.board, "outside_nm": outer,
        "board_nm": board, "screw_hole_nm": drill,
        "parts_nm": boxes(&boxes_of)});
    let page = page(&Scene {
        name: &c.name,
        about: format!(
            "around <a href=\"{0}/board.html\">{0}</a>, {1} × {2} × {3} mm",
            c.board,
            mm(outer[0]),
            mm(outer[1]),
            mm(outer[2])
        ),
        print: format!(
            "Print <a href=\"{0}.tray.stl\">the tray</a> and <a href=\"{0}.lid.stl\">the lid</a>. The posts have holes of {1} mm for screws that cut their own thread.",
            c.name,
            mm(drill)
        ),
        tray: &body,
        lid: &cover,
        view: board,
        parts: &[(c.board.as_str(), board)]
            .into_iter()
            .chain(boxes_of.iter().copied())
            .collect::<Vec<_>>(),
        boards: &[&c.board],
        arms: &[],
    });
    Ok(Made {
        files: BTreeMap::from([
            (format!("{}.tray.stl", c.name), stl(&body)),
            (format!("{}.lid.stl", c.name), stl(&printed)),
            (format!("{}.html", c.name), page.into_bytes()),
        ]),
        facts,
    })
}

pub fn boxes(parts: &[(&str, Box3)]) -> Value {
    let all = parts.iter().map(|(n, b)| (n.to_string(), json!(b)));
    Value::Object(all.collect())
}
/// A page to turn a print around, with what is in it.
pub struct Scene<'a> {
    pub name: &'a str,
    pub about: String,
    pub print: String,
    pub tray: &'a Mesh,
    pub lid: &'a Mesh,
    /// What to look at.
    pub view: Box3,
    pub parts: &'a [(&'a str, Box3)],
    pub boards: &'a [&'a str],
    pub arms: &'a [Moving<'a>],
}
/// Something that turns around a line along x, y or z.
pub struct Moving<'a> {
    pub name: &'a str,
    pub mesh: Mesh,
    pub at: [i64; 3],
    pub axis: usize,
    pub range: [i64; 2],
}
pub fn page(s: &Scene) -> String {
    let small = |v: i64| (v / 1000) as f64 / 1e3;
    let flat = |m: &Mesh| -> Vec<f64> { m.iter().flatten().flatten().map(|&v| small(v)).collect() };
    let solid = |b: Box3| b.map(|p| p.map(small));
    let parts: Vec<_> = s
        .parts
        .iter()
        .map(|(n, b)| json!([n, solid(*b), s.boards.contains(n)]))
        .collect();
    let data = json!({"tray": flat(s.tray), "lid": flat(s.lid), "view": solid(s.view), "parts": parts,
 "arms": s.arms.iter().map(|a| json!([a.name, flat(&a.mesh), a.at.map(small), a.axis, a.range])).collect::<Vec<_>>()});
    include_str!("case.html")
        .replace("@name@", s.name)
        .replace("@about@", &s.about)
        .replace("@print@", &s.print)
        .replace("/*DATA*/", &data.to_string())
}
