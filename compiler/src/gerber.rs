// SPDX-License-Identifier: Apache-2.0
//! Files for factories: Gerber X2 layers, Excellon drills, and the lists of
//! parts and of their places. Y grows upwards here, and downwards in PCBL.
use crate::{board::*, export, lang::Pt};
use std::{collections::BTreeMap, fmt::Write};

fn xy(p: Pt) -> String {
    format!("X{}Y{}", p.0, -p.1)
}
fn mm(n: i64) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let n = n.abs();
    format!("{sign}{}.{:06}", n / 1_000_000, n % 1_000_000)
}

#[derive(Default)]
struct Layer {
    macros: String,
    tools: String,
    known: BTreeMap<String, usize>,
    body: String,
    now: usize,
}
impl Layer {
    fn pick(&mut self, shape: String) {
        let next = 10 + self.known.len();
        let id = *self.known.entry(shape.clone()).or_insert(next);
        if id == next {
            writeln!(self.tools, "%ADD{id}{shape}*%").unwrap()
        }
        if self.now != id {
            writeln!(self.body, "D{id}*").unwrap();
            self.now = id
        }
    }
    fn line(&mut self, pts: &[Pt], width: i64) {
        self.pick(format!("C,{}", mm(width)));
        for (i, p) in pts.iter().enumerate() {
            writeln!(self.body, "{}D0{}*", xy(*p), if i == 0 { 2 } else { 1 }).unwrap()
        }
    }
    fn area(&mut self, pts: &[Pt]) {
        self.body += "G36*\n";
        for (i, p) in pts.iter().chain(pts.first()).enumerate() {
            writeln!(self.body, "{}D0{}*", xy(*p), if i == 0 { 2 } else { 1 }).unwrap()
        }
        self.body += "G37*\n"
    }
    fn flash(&mut self, at: Pt, (w, h): Pt, r: i64) {
        let shape = if r == 0 {
            format!("R,{}X{}", mm(w), mm(h))
        } else if w == h && w == 2 * r {
            format!("C,{}", mm(w))
        } else if w.min(h) == 2 * r {
            format!("O,{}X{}", mm(w), mm(h))
        } else {
            let name = format!("RR{w}X{h}X{r}");
            if !self.known.contains_key(&name) {
                let (a, b) = (w / 2 - r, h / 2 - r);
                write!(
                    self.macros,
                    "%AM{name}*21,1,{},{},0,0,0*21,1,{},{},0,0,0",
                    mm(w),
                    mm(h - 2 * r),
                    mm(w - 2 * r),
                    mm(h)
                )
                .unwrap();
                for (x, y) in [(a, b), (a, -b), (-a, b), (-a, -b)] {
                    write!(self.macros, "*1,1,{},{},{}", mm(2 * r), mm(x), mm(y)).unwrap()
                }
                self.macros += "*%\n"
            }
            name
        };
        self.pick(shape);
        writeln!(self.body, "{}D03*", xy(at)).unwrap()
    }
    fn text(self, function: &str) -> String {
        format!(
            "%TF.GenerationSoftware,PCBL,pcbl,1*%\n%TF.FileFunction,{function}*%\n%TF.FilePolarity,Positive*%\n%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\nG01*\n{}{}{}M02*\n",
            self.macros, self.tools, self.body
        )
    }
}

/// Letters as lines between points of a grid of 5 x 7, column and row.
fn strokes(c: char) -> &'static str {
    match c.to_ascii_uppercase() {
        'A' => "06 02 20 42 46|04 44",
        'B' => "03 33 44 45 36 06 00 30 41 42 33",
        'C' => "41 30 10 01 05 16 36 45",
        'D' => "00 06 26 44 42 20 00",
        'E' => "40 00 06 46|03 33",
        'F' => "40 00 06|03 33",
        'G' => "41 30 10 01 05 16 36 45 43 23",
        'H' => "00 06|40 46|03 43",
        'I' => "10 30|20 26|16 36",
        'J' => "40 45 36 16 05",
        'K' => "00 06|40 03 46",
        'L' => "00 06 46",
        'M' => "06 00 23 40 46",
        'N' => "06 00 46 40",
        'O' => "10 30 41 45 36 16 05 01 10",
        'P' => "06 00 30 41 42 33 03",
        'Q' => "10 30 41 45 36 16 05 01 10|24 46",
        'R' => "06 00 30 41 42 33 03|23 46",
        'S' => "41 30 10 01 02 13 33 44 45 36 16 05",
        'T' => "00 40|20 26",
        'U' => "00 05 16 36 45 40",
        'V' => "00 26 40",
        'W' => "00 16 23 36 40",
        'X' => "00 46|40 06",
        'Y' => "00 23 40|23 26",
        'Z' => "00 40 06 46",
        '0' => "10 30 41 45 36 16 05 01 10|05 41",
        '1' => "11 20 26|16 36",
        '2' => "01 10 30 41 42 06 46",
        '3' => "01 10 30 41 42 33 44 45 36 16 05|13 33",
        '4' => "36 30 04 44",
        '5' => "40 00 03 33 44 45 36 16 05",
        '6' => "41 30 10 01 05 16 36 45 44 33 03",
        '7' => "00 40 16",
        '8' => "13 02 01 10 30 41 42 33 13 04 05 16 36 45 44 33",
        '9' => "43 13 02 01 10 30 41 45 36 16 05",
        '.' => "26 26",
        '-' => "03 43",
        '_' => "06 46",
        _ => "00 40 46 06 00",
    }
}
/// On the back it is mirrored, so that it can be read from there.
fn write_name(layer: &mut Layer, name: &str, at: Pt, back: bool) {
    let unit = export::TEXT / 6;
    let n = name.chars().count() as i64;
    let left = at.0 - ((n - 1) * export::LETTER + 4 * unit) / 2;
    for (i, c) in name.chars().enumerate() {
        for path in strokes(c).split('|') {
            let pts: Vec<Pt> = path
                .split(' ')
                .map(|p| {
                    let b = p.as_bytes();
                    let x = left + i as i64 * export::LETTER + i64::from(b[0] - b'0') * unit;
                    (
                        if back { 2 * at.0 - x } else { x },
                        at.1 - export::TEXT / 2 + i64::from(b[1] - b'0') * unit,
                    )
                })
                .collect();
            layer.line(&pts, export::LINE)
        }
    }
}

pub fn files(b: &Board) -> Vec<(String, String)> {
    let mut out = vec![];
    for i in 1..=b.layers {
        let mut l = Layer::default();
        for (k, p) in b.pours.iter().enumerate().filter(|(_, p)| p.layer == i) {
            for path in export::contours(b, k, b.limits[p.net].0) {
                l.area(&path)
            }
        }
        for f in b.features.iter().filter(|f| f.faces(b.layers).contains(&i)) {
            match &f.shape {
                Shape::Trace(pts) => l.line(pts, f.size.0),
                Shape::Via => l.flash(f.at, (f.span(), f.span()), f.span() / 2),
                Shape::Pad(_) => l.flash(f.at, f.size, f.corner),
                Shape::Fill(_) => {}
            }
        }
        let (name, side) = match i {
            1 => ("board-F_Cu.gtl".to_string(), "Top"),
            _ if i == b.layers => ("board-B_Cu.gbl".to_string(), "Bot"),
            _ => (format!("board-In{}_Cu.g{i}", i - 1), "Inr"),
        };
        out.push((name, l.text(&format!("Copper,L{i},{side}"))))
    }
    for (i, side, mask, paste) in [
        (1, "Top", "board-F_Mask.gts", "board-F_Paste.gtp"),
        (b.layers, "Bot", "board-B_Mask.gbs", "board-B_Paste.gbp"),
    ] {
        let (mut m, mut p) = (Layer::default(), Layer::default());
        for f in &b.features {
            if matches!(f.shape, Shape::Pad(_)) && f.faces(b.layers).contains(&i) {
                m.flash(f.at, f.size, f.corner);
                if f.drill == 0 {
                    p.flash(f.at, f.size, f.corner)
                }
            }
        }
        for (at, d) in b.holes() {
            m.flash(at, (d, d), d / 2)
        }
        out.push((mask.into(), m.text(&format!("Soldermask,{side}"))));
        out.push((paste.into(), p.text(&format!("Paste,{side}"))));
    }
    let (mut front, mut behind) = (Layer::default(), Layer::default());
    for (p, (at, dot)) in b.instances.iter().zip(export::print(b)) {
        let silk = if p.back() { &mut behind } else { &mut front };
        write_name(silk, &p.name, at, p.back());
        if let Some(c) = dot {
            silk.flash(c, (2 * export::DOT, 2 * export::DOT), export::DOT)
        }
    }
    out.push(("board-F_Silkscreen.gto".into(), front.text("Legend,Top")));
    if b.instances.iter().any(|p| p.back()) {
        out.push(("board-B_Silkscreen.gbo".into(), behind.text("Legend,Bot")))
    }
    let (w, h) = b.d.size;
    let mut edge = Layer::default();
    edge.line(&[(0, 0), (w, 0), (w, h), (0, h), (0, 0)], 50_000);
    out.push(("board-Edge_Cuts.gm1".into(), edge.text("Profile,NP")));
    let plated = b
        .features
        .iter()
        .filter(|f| f.drill > 0)
        .map(|f| (f.at, f.drill));
    out.push(("board-PTH.drl".into(), drill(plated, "Plated")));
    if b.holes().next().is_some() {
        out.push(("board-NPTH.drl".into(), drill(b.holes(), "NonPlated")))
    }
    out
}
fn drill(holes: impl Iterator<Item = (Pt, i64)>, kind: &str) -> String {
    let mut by: BTreeMap<i64, Vec<Pt>> = BTreeMap::new();
    holes.for_each(|(p, d)| by.entry(d).or_default().push(p));
    let mut s = format!(
        "M48\n; PCBL, {kind}\n; FORMAT={{-:-/ absolute / metric / decimal}}\nFMAT,2\nMETRIC\n"
    );
    for (i, d) in by.keys().enumerate() {
        writeln!(s, "T{}C{}", i + 1, mm(*d)).unwrap()
    }
    s += "%\nG90\nG05\n";
    for (i, pts) in by.values().enumerate() {
        writeln!(s, "T{}", i + 1).unwrap();
        for p in pts {
            writeln!(s, "X{}Y{}", mm(p.0), mm(-p.1)).unwrap()
        }
    }
    s + "T0\nM30\n"
}

fn cell(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
/// The parts that a `buy` line names, one row for each.
pub fn parts(b: &Board) -> String {
    let mut s = String::from("Comment,Designator,Footprint,JLCPCB Part #,Manufacturer Part\n");
    for ((ty, value), buy) in &b.d.buys {
        let names: Vec<_> = b
            .instances
            .iter()
            .filter(|p| p.ty == *ty && p.value == *value)
            .map(|p| p.name.as_str())
            .collect();
        writeln!(
            s,
            "{},{},{},{},{}",
            cell(value),
            cell(&names.join(",")),
            cell(ty),
            cell(&buy.code),
            cell(&buy.maker)
        )
        .unwrap()
    }
    s
}
/// Where a machine or a person puts them. Parts with holes are given by the
/// middle of their pads, others by their origin.
pub fn places(b: &Board) -> String {
    let mut s = String::from("Designator,Mid X,Mid Y,Layer,Rotation\n");
    for (i, p) in b.instances.iter().enumerate() {
        let Some(buy) = b.d.buys.get(&(p.ty.clone(), p.value.clone())) else {
            continue;
        };
        let pads: Vec<_> = b
            .features
            .iter()
            .filter(|f| matches!(f.shape, Shape::Pad(k) if b.pins[b.lands[k].pin].part == i))
            .collect();
        let mut at = p.at;
        if !pads.is_empty() && pads.iter().all(|f| f.drill > 0) {
            let x = pads.iter().map(|f| f.at.0);
            let y = pads.iter().map(|f| f.at.1);
            at = (
                (x.clone().min().unwrap() + x.max().unwrap()) / 2,
                (y.clone().min().unwrap() + y.max().unwrap()) / 2,
            )
        }
        writeln!(
            s,
            "{},{}mm,{}mm,{},{}",
            cell(&p.name),
            mm(at.0),
            mm(-at.1),
            if p.back() { "Bottom" } else { "Top" },
            // As seen from the side that it is on. From behind it turns the other way.
            if p.back() {
                (360 - p.rot % 4 * 90 + buy.turn) % 360
            } else {
                (p.rot * 90 + buy.turn) % 360
            }
        )
        .unwrap()
    }
    s
}
