// SPDX-License-Identifier: Apache-2.0
//! Things and boards screwed to one printed bracket.
//!
//! The source says what goes on the floor and what on the back. The compiler tries a
//! few arrangements, keeps the smallest in which nothing is in the way of anything
//! else, and draws the bracket around it. Every hole follows what it is for.
use crate::{
    board::Board,
    case::{bodies, boxes, page, posts, Made, Scene},
    diagnostics::Diagnostics,
    explain::mm,
    lang::product::{Bracket, Thing},
    solid::{stl, Box3, Op, Solid},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::collections::BTreeMap;

/// From what is fixed to the edge of the plate.
const EDGE: i64 = 3_000_000;
/// So that screws, collars and shafts go through.
const PLAY: i64 = 400_000;
const THICK: i64 = 1_600_000;

/// Something to be fixed, seen from its plate: across, up, and away from it.
struct Item<'a> {
    name: &'a str,
    back: bool,
    size: [i64; 2],
    boxes: Vec<(String, Box3)>,
    /// What only has to stay free, such as the way of a screwdriver.
    ways: Vec<(String, Box3)>,
    /// Holes through the plate: what for, the middle, and the least width.
    holes: Vec<(String, [i64; 2], i64)>,
    /// A post, half its width, its hole and its height.
    posts: Vec<(String, [i64; 2], i64, i64, i64)>,
}

fn thing<'a>(name: &'a str, t: &Thing, back: bool) -> Item<'a> {
    let [w, h, l] = t.size;
    let mid = [w / 2, h / 2];
    let round = |d: i64, z: [i64; 2]| -> Box3 {
        let r = (d + 1) / 2;
        [
            [mid[0] - r, mid[1] - r, z[0]],
            [mid[0] + r, mid[1] + r, z[1]],
        ]
    };
    let mut item = Item {
        name,
        back,
        size: [w, h],
        boxes: vec![(name.to_string(), [[0; 3], [w, h, l]])],
        ways: vec![],
        holes: vec![],
        posts: vec![],
    };
    let mut middle = 0;
    for (what, part) in [("collar", t.boss), ("shaft", t.shaft)] {
        if let Some((d, out)) = part {
            item.boxes
                .push((format!("the {what} of {name}"), round(d, [-out, 0])));
            middle = middle.max(d + PLAY)
        }
    }
    if middle > 0 {
        item.holes
            .push((format!("the middle of {name}"), mid, middle))
    }
    if let Some(([x, y], d)) = t.screws {
        for (i, (sx, sy)) in [(-1, -1), (1, -1), (1, 1), (-1, 1)].into_iter().enumerate() {
            let at = [mid[0] + sx * x / 2, mid[1] + sy * y / 2];
            item.holes
                .push((format!("screw {} of {name}", i + 1), at, d + PLAY))
        }
    }
    item
}

fn board<'a>(name: &'a str, b: &Board, by: i64, back: bool, errors: &mut Diagnostics) -> Item<'a> {
    let (w, h) = b.d.size;
    let top = by + THICK;
    let mut item = Item {
        name,
        back,
        size: [w, h],
        boxes: vec![(name.to_string(), [[0, 0, by], [w, h, top]])],
        ways: vec![],
        holes: vec![],
        posts: vec![],
    };
    for (part, a, tall) in bodies(b, errors) {
        let at = [[a[0][0], a[0][1], top], [a[1][0], a[1][1], top + tall]];
        item.boxes.push((format!("{name}.{part}"), at))
    }
    let all = posts(b, errors);
    for p in &all {
        let [x, y] = p.at;
        // Room for a screwdriver, as wide as the head, straight to the screw.
        let way = [
            [x - p.half, y - p.half, top],
            [x + p.half, y + p.half, top + 60_000_000],
        ];
        item.ways
            .push((format!("the screwdriver for {name}.{}", p.name), way));
        item.posts.push((
            format!("the post under {name}.{}", p.name),
            p.at,
            p.half,
            p.pilot,
            by,
        ))
    }
    if all.len() < 2 {
        errors.add(format!(
            "board {name} has {} screw{}, and needs two or more to be fixed. Add parts of kind mount",
            all.len(),
            if all.len() == 1 { "" } else { "s" }
        ))
    }
    item
}

/// Where the corner of an item is on its plate. The floor lies at z from 0 to `thick`
/// and the back at y from -`thick` to 0, so both plates meet at x.
struct Place {
    x: i64,
    up: i64,
}
fn world(i: &Item, p: &Place, thick: i64, b: Box3) -> Box3 {
    let [lo, hi] = b;
    if i.back {
        // Seen from the front of the back plate, across goes to the left.
        let x = |u: i64| p.x + i.size[0] - u;
        [
            [x(hi[0]), lo[2], p.up + lo[1]],
            [x(lo[0]), hi[2], p.up + hi[1]],
        ]
    } else {
        [
            [p.x + lo[0], p.up + lo[1], thick + lo[2]],
            [p.x + hi[0], p.up + hi[1], thick + hi[2]],
        ]
    }
}
fn meet(a: &Box3, b: &Box3, room: i64) -> bool {
    (0..3).all(|k| a[0][k] < b[1][k] + room && b[0][k] < a[1][k] + room)
}
/// Around all of an item, with what stands out over its edges.
fn around(boxes: &[Box3]) -> Box3 {
    let mut all = boxes[0];
    for b in boxes {
        for k in 0..3 {
            all[0][k] = all[0][k].min(b[0][k]);
            all[1][k] = all[1][k].max(b[1][k])
        }
    }
    all
}

/// Puts items next to each other, `room` apart.
fn row(items: &[&Item], room: i64) -> Vec<i64> {
    let mut x = 0;
    items
        .iter()
        .map(|i| {
            let boxes: Vec<_> = i.boxes.iter().map(|b| b.1).collect();
            let a = around(&boxes);
            let (left, right) = if i.back {
                (a[1][0] - i.size[0], i.size[0] - a[0][0])
            } else {
                (-a[0][0], a[1][0])
            };
            let at = x + left.max(0);
            x = at + right.max(i.size[0]) + room;
            at
        })
        .collect()
}

pub fn make(c: &Bracket, things: &[Thing], boards: &[(String, Board)]) -> Result<Made> {
    let mut errors = Diagnostics::default();
    let mut items = vec![];
    for f in &c.fixed {
        items.push(match &f.thing {
            Some(kind) => {
                let t = things
                    .iter()
                    .find(|t| t.name == *kind)
                    .with_context(|| format!("there is no thing {kind}. Write what it is first"))?;
                ensure!(
                    t.screws.is_some(),
                    "{} cannot be fixed, because thing {kind} has no screws",
                    f.name
                );
                thing(&f.name, t, f.back)
            }
            None => {
                let b = boards.iter().find(|b| b.0 == f.name).with_context(|| {
                    format!(
                        "there is no board {0}. For something bought write fix {0}: its thing",
                        f.name
                    )
                })?;
                board(&f.name, &b.1, f.by, f.back, &mut errors)
            }
        })
    }
    errors.finish()?;
    let (floor, back) = (items.iter().any(|i| !i.back), items.iter().any(|i| i.back));
    let t = c.thick;
    let bodies_of = |i: &Item, p: &Place| -> Vec<Box3> {
        i.boxes.iter().map(|b| world(i, p, t, b.1)).collect()
    };
    let trouble = |at: &[Place]| -> Option<String> {
        for (k, (i, p)) in items.iter().zip(at).enumerate() {
            for (j, q) in items.iter().zip(at).take(k) {
                for (a, x) in &i.boxes {
                    for (b, y) in &j.boxes {
                        if meet(&world(i, p, t, *x), &world(j, q, t, *y), c.room) {
                            return Some(format!("{a} and {b} are in the same place"));
                        }
                    }
                }
                for ((i, p), (j, q)) in [((i, p), (j, q)), ((j, q), (i, p))] {
                    for (a, x) in &i.ways {
                        for (b, y) in &j.boxes {
                            if meet(&world(i, p, t, *x), &world(j, q, t, *y), 0) {
                                return Some(format!("{b} is in the way of {a}"));
                            }
                        }
                    }
                }
            }
        }
        None
    };
    // Everything in one row, or the two rows in front of or above each other.
    let first = if floor { t + EDGE } else { EDGE };
    let start = |i: &Item| {
        let boxes: Vec<_> = i.boxes.iter().map(|b| b.1).collect();
        (-around(&boxes)[0][1]).max(0)
    };
    let one = row(&items.iter().collect::<Vec<_>>(), c.room);
    let mut two = vec![0; items.len()];
    for side in [false, true] {
        let which: Vec<_> = (0..items.len())
            .filter(|&k| items[k].back == side)
            .collect();
        let xs = row(
            &which.iter().map(|&k| &items[k]).collect::<Vec<_>>(),
            c.room,
        );
        let last = which
            .last()
            .map_or(0, |&k| xs[xs.len() - 1] + items[k].size[0]);
        // Both rows around the same middle.
        which
            .iter()
            .zip(xs)
            .for_each(|(&k, x)| two[k] = x - last / 2)
    }
    let lay = |xs: &[i64], out: i64, up: i64| -> Vec<Place> {
        items
            .iter()
            .zip(xs)
            .map(|(i, &x)| Place {
                x,
                up: start(i) + if i.back { first + up } else { EDGE + out },
            })
            .collect()
    };
    let reach = |side: bool| {
        let of = items.iter().filter(|i| i.back == side);
        of.flat_map(|i| i.boxes.iter().map(|b| b.1[1][2]))
            .max()
            .unwrap_or(0)
    };
    let size = |at: &[Place]| -> Box3 {
        let all: Vec<_> = items
            .iter()
            .zip(at)
            .flat_map(|(i, p)| bodies_of(i, p))
            .collect();
        around(&all)
    };
    let mut best: Option<(i128, Vec<Place>)> = None;
    let mut why = String::new();
    for at in [
        lay(&one, 0, 0),
        lay(&two, reach(true) + c.room, 0),
        lay(&two, 0, reach(false) + c.room),
        lay(&two, 0, 0),
    ] {
        if let Some(w) = trouble(&at) {
            why = w;
            continue;
        }
        let a = size(&at);
        let v = (0..3)
            .map(|k| i128::from(a[1][k] - a[0][k]) / 1000)
            .product();
        if best.as_ref().is_none_or(|b| v < b.0) {
            best = Some((v, at))
        }
    }
    let Some((_, at)) = best else {
        bail!("found no arrangement: {why}")
    };

    // The plates, as large as what is on them.
    let foot = |k: usize| -> Box3 {
        let i = &items[k];
        let mut all: Vec<Box3> = vec![[[0; 3], [i.size[0], i.size[1], 1]]];
        all.extend(i.boxes.iter().filter(|b| b.1[1][2] > 0).map(|b| b.1));
        world(i, &at[k], t, around(&all))
    };
    let all: Vec<_> = (0..items.len()).map(foot).collect();
    let x = [
        all.iter().map(|a| a[0][0]).min().unwrap() - EDGE,
        all.iter().map(|a| a[1][0]).max().unwrap() + EDGE,
    ];
    let end = |side: bool, k: usize| {
        let of = all.iter().zip(&items).filter(|(_, i)| i.back == side);
        of.map(|(a, _)| a[1][k]).max().unwrap_or(0) + EDGE
    };
    let mut ops = vec![];
    if floor {
        let from = if back { -t } else { 0 };
        ops.push(Op::Add(
            [[x[0], from, 0], [x[1], end(false, 1), t]],
            "the floor".into(),
        ))
    }
    if back {
        ops.push(Op::Add(
            [[x[0], -t, 0], [x[1], 0, end(true, 2)]],
            "the back".into(),
        ))
    }
    // The axis of a hole, and its middle in the order that a hole wants it.
    let axis = |k: usize, m: [i64; 2]| {
        let b = world(&items[k], &at[k], t, [[m[0], m[1], 0], [m[0], m[1], 0]])[0];
        if items[k].back {
            (1, [b[2], b[0]])
        } else {
            (2, [b[0], b[1]])
        }
    };
    let mut through = vec![];
    for (k, i) in items.iter().enumerate() {
        let plate = if i.back { [-t, 0] } else { [0, t] };
        for (name, m, d) in &i.holes {
            let (axis, m) = axis(k, *m);
            let d = d + d % 2;
            ops.push(Op::Bore(axis, m, d, plate));
            through.push((name.clone(), axis, m, d, plate))
        }
        for (name, m, half, pilot, by) in &i.posts {
            let post = [
                [m[0] - half, m[1] - half, 0],
                [m[0] + half, m[1] + half, *by],
            ];
            ops.push(Op::Add(world(i, &at[k], t, post), name.clone()));
            let (axis, m) = axis(k, *m);
            // Into the plate too, but not out of its other side.
            let deep = if i.back {
                [-t / 2, *by]
            } else {
                [t / 2, t + by]
            };
            ops.push(Op::Bore(axis, m, *pilot, deep));
            through.push((name.clone(), axis, m, *pilot, deep))
        }
    }
    let solid = Solid::new(ops)?;
    ensure!(
        solid.pieces() == 1,
        "the bracket falls into {} pieces",
        solid.pieces()
    );
    // What was built, against what is to be fixed.
    let mut errors = Diagnostics::default();
    for (name, axis, m, d, z) in &through {
        if !solid.open(*axis, *m, *d, *z) {
            errors.add(format!("there is no hole for {name}"))
        }
    }
    for (i, p) in items.iter().zip(&at) {
        for (name, b) in &i.boxes {
            // A collar or a shaft goes through its own hole.
            if b[0][2] < 0 {
                continue;
            }
            if let Some(what) = solid.hits(world(i, p, t, *b)) {
                errors.add(format!("{name} runs into {what}"))
            }
        }
    }
    errors.finish()?;
    let mesh = solid.mesh()?;
    let parts: Vec<_> = items
        .iter()
        .zip(&at)
        .flat_map(|(i, p)| {
            i.boxes
                .iter()
                .map(move |(n, b)| (n.as_str(), world(i, p, t, *b)))
        })
        .collect();
    let outer = around(&mesh.iter().flatten().map(|p| [*p, *p]).collect::<Vec<_>>());
    let size = [0, 1, 2].map(|k| outer[1][k] - outer[0][k]);
    let holds: Vec<_> = items.iter().map(|i| i.name).collect();
    let html = page(&Scene {
        name: &c.name,
        about: format!(
            "holds {}, {} × {} × {} mm",
            holds.join(" and "),
            mm(size[0]),
            mm(size[1]),
            mm(size[2])
        ),
        print: format!("Print <a href=\"{}.stl\">the bracket</a>.", c.name),
        tray: &mesh,
        lid: &vec![],
        view: around(&parts.iter().map(|p| p.1).chain([outer]).collect::<Vec<_>>()),
        parts: &parts,
        boards: &boards.iter().map(|b| b.0.as_str()).collect::<Vec<_>>(),
    });
    let along = ["x", "y", "z"];
    let facts = json!({"name": c.name, "size_nm": size, "parts_nm": boxes(&parts),
        "holes": through.iter().map(|(n, k, m, d, z)| json!({"for": n, "along": along[*k],
            "at_nm": m, "diameter_nm": d, "from_to_nm": z})).collect::<Vec<_>>()});
    Ok(Made {
        files: BTreeMap::from([
            (format!("{}.stl", c.name), stl(&mesh)),
            (format!("{}.html", c.name), html.into_bytes()),
        ]),
        facts,
    })
}
