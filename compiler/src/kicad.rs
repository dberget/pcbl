//! Read a finished KiCad board and write it as a circuit and a layout. What the
//! language cannot say is refused, all of it at once. The result is turned back
//! into a KiCad board, and its copper compared with the one that was read.
use crate::{
    board, export,
    import::{body, expression, length, mm, natural, pads, pin_lines, scaled, word, Node},
    lang::{self, Pt},
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::Path,
};

/// Billionths of a millionth of a degree, as `scaled` gives them.
const DEGREE: i128 = 1_000_000_000_000;

/// Reasons why the board cannot be written, with the places where each was found.
#[derive(Default)]
struct Refused(BTreeMap<String, Vec<String>>);
impl Refused {
    fn add(&mut self, what: impl Into<String>, place: String) {
        self.0.entry(what.into()).or_default().push(place)
    }
    fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let mut o = String::from("PCBL cannot say everything that is on this board");
        for (what, places) in self.0 {
            write!(o, "\n{what} · {}", places[..places.len().min(3)].join(", "))?;
            if places.len() > 3 {
                write!(o, " and {} more", places.len() - 3)?
            }
        }
        bail!(o)
    }
}

fn point(n: &Node, tag: &str) -> Result<Pt> {
    let v = n.one(tag)?;
    ensure!(v.len() >= 2, "{} has no {tag}", n.tag());
    Ok((length(v[0])?, length(v[1])?))
}
fn spot(p: Pt) -> String {
    format!("({}, {})", mm(p.0), mm(p.1))
}
/// The words of a child, or none if it is not there.
fn words<'a>(n: &'a Node, tag: &'a str) -> Vec<&'a str> {
    let first = n.all(tag).next();
    first.map_or(vec![], |c| {
        c.items()[1..].iter().filter_map(Node::word).collect()
    })
}
fn layers(n: &Node) -> Vec<&str> {
    let mut v = words(n, "layer");
    v.extend(words(n, "layers"));
    v
}
/// A setting that is on if it says yes, or nothing at all.
fn on(n: &Node, tag: &str) -> bool {
    n.all(tag).next().is_some() && !matches!(words(n, tag).first(), Some(&"no"))
}
fn is_footprint(n: &Node) -> bool {
    matches!(n.tag(), "footprint" | "module")
}

/// Everything that has to be the same again, in the coordinates of the page.
#[derive(Default)]
struct Copper {
    pads: Vec<Pad>,
    holes: Vec<(Pt, i64)>,
    tracks: Vec<Track>,
    vias: Vec<Via>,
    /// Net, layer and corners.
    pours: Vec<(String, String, Vec<Pt>)>,
}
struct Pad {
    part: usize,
    number: String,
    net: String,
    at: Pt,
    size: Pt,
    /// KiCad's word for it, and the radius in nanometres.
    shape: String,
    corner: i64,
    drill: i64,
    layers: Vec<String>,
}
#[derive(Clone)]
struct Track {
    net: String,
    layer: String,
    width: i64,
    a: Pt,
    b: Pt,
}
struct Via {
    net: String,
    at: Pt,
    size: i64,
    drill: i64,
}
/// Names of nets by their number. Newer files have only names.
struct Nets(BTreeMap<String, String>);
impl Nets {
    fn read(root: &Node) -> Self {
        Self(
            root.all("net")
                .map(|n| (n.at(1).to_string(), n.at(2).to_string()))
                .collect(),
        )
    }
    fn of(&self, n: &Node) -> String {
        let Some(n) = n.all("net").next() else {
            return String::new();
        };
        if n.items().len() > 2 {
            return n.at(2).into();
        }
        let known = self.0.get(n.at(1)).map(String::as_str);
        known.unwrap_or(n.at(1)).into()
    }
}
fn turned(p: Pt, angle: i128) -> Pt {
    board::rotate(p, (angle / (90 * DEGREE)).rem_euclid(4) as usize)
}
fn angle(n: &Node) -> Result<i128> {
    words(n, "at").get(2).map_or(Ok(0), |a| scaled(a, 12))
}
impl Copper {
    /// Reads what is there, and leaves it to others to say what cannot be used.
    fn read(root: &Node, nets: &Nets) -> Result<Self> {
        let mut c = Self::default();
        for (part, f) in root.items().iter().filter(|n| is_footprint(n)).enumerate() {
            let (origin, turn) = (point(f, "at")?, angle(f)?);
            for p in f.all("pad") {
                let at = board::add(origin, turned(point(p, "at")?, turn));
                let hole = words(p, "drill");
                let drill = hole.first().map_or(Ok(0), |d| length(d))?;
                if p.at(2) == "np_thru_hole" {
                    c.holes.push((at, drill));
                    continue;
                }
                let layers: Vec<_> = layers(p)
                    .into_iter()
                    .filter(|l| l.ends_with(".Cu"))
                    .map(String::from)
                    .collect();
                if layers.is_empty() {
                    continue;
                }
                let (w, h) = point(p, "size")?;
                let ratio = words(p, "roundrect_rratio");
                let ratio = ratio.first().map_or(Ok(0), |r| scaled(r, 12))?;
                let radius = i128::from(w.min(h)) * ratio;
                let corner = (2 * radius + DEGREE).div_euclid(2 * DEGREE) as i64;
                let shape = match p.at(3) {
                    "roundrect" if corner == 0 => "rect",
                    s => s,
                };
                c.pads.push(Pad {
                    part,
                    number: p.at(1).into(),
                    net: nets.of(p),
                    at,
                    size: if angle(p)? % (180 * DEGREE) == 0 {
                        (w, h)
                    } else {
                        (h, w)
                    },
                    shape: shape.into(),
                    corner: if shape == "roundrect" { corner } else { 0 },
                    drill,
                    layers,
                })
            }
        }
        for s in root.all("segment") {
            c.tracks.push(Track {
                net: nets.of(s),
                layer: words(s, "layer").concat(),
                width: length(s.one("width")?.first().context("a track without a width")?)?,
                a: point(s, "start")?,
                b: point(s, "end")?,
            })
        }
        for v in root.all("via") {
            let size = v.one("size")?;
            let drill = v.one("drill").context("a via without its drill")?;
            c.vias.push(Via {
                net: nets.of(v),
                at: point(v, "at")?,
                size: length(size.first().context("a via without a size")?)?,
                drill: length(drill.first().context("a via without a drill")?)?,
            })
        }
        for z in root
            .all("zone")
            .filter(|z| z.all("keepout").next().is_none())
        {
            for l in spread(z, &faces(root)) {
                let area = z.all("polygon").next().context("a zone has no outline")?;
                c.pours.push((nets.of(z), l.into(), corners(area)?))
            }
        }
        Ok(c)
    }
    /// One line for each thing, in an order that says nothing.
    fn lines(&self, edge: (Pt, Pt), inset: i64, name: impl Fn(&str) -> String) -> Vec<String> {
        let origin = edge.0;
        let spot = |p: Pt| spot((p.0 - origin.0, p.1 - origin.1));
        let mut v = vec![];
        for p in &self.pads {
            v.push(format!(
                "pad {} at {}, {} {} x {} mm, radius {}, drill {}, on {}, net {}",
                p.number,
                spot(p.at),
                p.shape,
                mm(p.size.0),
                mm(p.size.1),
                mm(p.corner),
                mm(p.drill),
                if p.drill > 0 {
                    "all layers".into()
                } else {
                    p.layers.join(" ")
                },
                name(&p.net)
            ))
        }
        for &(p, d) in &self.holes {
            v.push(format!("hole at {} of {} mm", spot(p), mm(d)))
        }
        for t in self.tracks.iter().filter(|t| t.a != t.b) {
            v.push(format!(
                "track on {} from {} to {}, {} mm wide, net {}",
                t.layer,
                spot(t.a.min(t.b)),
                spot(t.a.max(t.b)),
                mm(t.width),
                name(&t.net)
            ))
        }
        for w in &self.vias {
            v.push(format!(
                "via at {}, {} mm with drill {}, net {}",
                spot(w.at),
                mm(w.size),
                mm(w.drill),
                name(&w.net)
            ))
        }
        for (net, l, area) in &self.pours {
            let area = if whole(area, edge, inset) {
                String::new()
            } else {
                let v: Vec<_> = area.iter().map(|&p| spot(p)).collect();
                format!(" in {}", v.join(" -> "))
            };
            v.push(format!("pour of {} on {l}{area}", name(net)))
        }
        v.sort();
        v
    }
}

/// The corners of the board, which has to be one plain rectangle.
fn outline(root: &Node) -> Result<(Pt, Pt)> {
    let mut lines = vec![];
    for g in &root.items()[1..] {
        if is_footprint(g) {
            let cuts = |n: &Node| layers(n).contains(&"Edge.Cuts");
            ensure!(
                !g.items()[1..].iter().any(cuts),
                "a footprint has a part of the board's edge"
            );
            continue;
        }
        if !layers(g).contains(&"Edge.Cuts") {
            continue;
        }
        match g.tag() {
            "gr_line" => lines.push((point(g, "start")?, point(g, "end")?)),
            "gr_rect" => {
                let round = words(g, "radius");
                ensure!(
                    round.first().map_or(Ok(0), |r| length(r))? == 0,
                    "the board has round corners"
                );
                let (a, c) = (point(g, "start")?, point(g, "end")?);
                let p = [a, (c.0, a.1), c, (a.0, c.1)];
                lines.extend((0..4).map(|i| (p[i], p[(i + 1) % 4])))
            }
            "gr_poly" => {
                let p = corners(g)?;
                lines.extend((0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])))
            }
            "gr_arc" | "gr_circle" | "gr_curve" => {
                bail!("the board's edge has a curve in it, and PCBL has only rectangles")
            }
            _ => {}
        }
    }
    let ends = || lines.iter().flat_map(|l| [l.0, l.1]);
    let low = |f: fn(Pt) -> i64| ends().map(f).min();
    let high = |f: fn(Pt) -> i64| ends().map(f).max();
    let (Some(l), Some(t), Some(r), Some(b)) =
        (low(|p| p.0), low(|p| p.1), high(|p| p.0), high(|p| p.1))
    else {
        bail!("the board has no edge. Draw one on Edge.Cuts")
    };
    // Every line is on a side, and together they go around once.
    let mut sides: [Vec<(i64, i64)>; 4] = Default::default();
    for &(a, c) in &lines {
        let side = [
            a.0 == l && c.0 == l,
            a.0 == r && c.0 == r,
            a.1 == t && c.1 == t,
            a.1 == b && c.1 == b,
        ];
        let Some(i) = side.iter().position(|&s| s) else {
            bail!("the board is not a plain rectangle")
        };
        let v = if i < 2 { (a.1, c.1) } else { (a.0, c.0) };
        sides[i].push((v.0.min(v.1), v.0.max(v.1)))
    }
    for (i, side) in sides.iter_mut().enumerate() {
        side.sort();
        let (mut at, end) = if i < 2 { (t, b) } else { (l, r) };
        for &(from, to) in side.iter() {
            ensure!(from <= at, "the board's edge has a gap");
            at = at.max(to)
        }
        ensure!(at == end, "the board's edge has a gap")
    }
    Ok(((l, t), (r, b)))
}
fn corners(n: &Node) -> Result<Vec<Pt>> {
    let mut v: Vec<Pt> = vec![];
    for p in &n
        .all("pts")
        .next()
        .context("a polygon has no points")?
        .items()[1..]
    {
        ensure!(p.tag() == "xy", "a polygon has a curve in it");
        v.push((length(p.at(1))?, length(p.at(2))?))
    }
    v.dedup();
    if v.len() > 1 && v[0] == v[v.len() - 1] {
        v.pop();
    }
    Ok(v)
}

/// The copper layers of the board, from the front to the back.
fn faces(root: &Node) -> Vec<&str> {
    root.all("layers").next().map_or(vec![], |l| {
        let names = l.items()[1..].iter().map(|n| n.at(1));
        names.filter(|n| n.ends_with(".Cu")).collect()
    })
}
/// The copper layers that a zone is on.
fn spread<'a>(zone: &'a Node, all: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec![];
    for l in layers(zone) {
        match l {
            "*.Cu" => v.extend(all),
            "F&B.Cu" => v.extend(["F.Cu", "B.Cu"]),
            l if l.ends_with(".Cu") => v.push(l),
            _ => {}
        }
    }
    v
}
/// Whether an outline is a rectangle around all of the board, or up to `inset` less.
fn whole(v: &[Pt], (lo, hi): (Pt, Pt), inset: i64) -> bool {
    let xs: BTreeSet<_> = v.iter().map(|p| p.0).collect();
    let ys: BTreeSet<_> = v.iter().map(|p| p.1).collect();
    v.len() == 4
        && xs.len() == 2
        && ys.len() == 2
        && (0..4).all(|i| {
            let (a, b) = (v[i], v[(i + 1) % 4]);
            (a.0 == b.0) != (a.1 == b.1)
        })
        && *xs.first().unwrap() <= lo.0 + inset
        && *ys.first().unwrap() <= lo.1 + inset
        && *xs.last().unwrap() >= hi.0 - inset
        && *ys.last().unwrap() >= hi.1 - inset
}
/// How far a pour may stay from the edge and still be one of the whole board.
const INSET: i64 = 1_000_000;

struct Pour {
    net: String,
    layer: String,
    solid: bool,
    /// None if it is the whole layer.
    area: Vec<Pt>,
}
/// The pours in the order in which KiCad fills them, and what is wrong with the rest.
fn pours(root: &Node, edge: (Pt, Pt), nets: &Nets, no: &mut Refused) -> Result<Vec<Pour>> {
    let all = faces(root);
    let mut found = vec![];
    let mut areas = vec![];
    for z in root.all("zone") {
        let on = spread(z, &all);
        let net = nets.of(z);
        let what = format!("{net} on {}", on.join(" "));
        if let Some(k) = z.all("keepout").next() {
            if words(k, "copperpour").concat() == "not_allowed" {
                areas.push(on.join(" "))
            }
            continue;
        }
        if on.is_empty() {
            continue;
        }
        if net.is_empty() {
            no.add("a zone has no net", what);
            continue;
        }
        let fill = z.all("fill").next();
        if !fill.is_some_and(|f| f.at(1) == "yes") {
            no.add(
                "a zone is not filled. Fill all zones in KiCad and save",
                what,
            );
            continue;
        }
        if fill.is_some_and(|f| words(f, "mode").concat() == "hatch") {
            no.add("a zone is filled with a grid", what);
            continue;
        }
        let join = z.all("connect_pads").next().map_or("", |c| c.at(1));
        if !matches!(join, "" | "yes") {
            no.add("a zone joins only some kinds of pads", what);
            continue;
        }
        let polygons: Vec<_> = z.all("polygon").collect();
        let [p] = polygons[..] else {
            no.add("a zone has holes in its outline", what);
            continue;
        };
        let Ok(mut area) = corners(p) else {
            no.add("a zone has a curved outline", what);
            continue;
        };
        if let Err(e) = crate::area::check(&area) {
            no.add(format!("{e:#}"), what);
            continue;
        }
        if whole(&area, edge, INSET) {
            area.clear()
        }
        let first = words(z, "priority");
        let first: u32 = first.first().map_or(Ok(0), |p| p.parse())?;
        for l in on {
            let pour = Pour {
                net: net.clone(),
                layer: l.into(),
                solid: join == "yes",
                area: area.clone(),
            };
            found.push((std::cmp::Reverse(first), area.is_empty(), pour))
        }
    }
    found.sort_by_key(|p| (p.0, p.1));
    let found: Vec<_> = found.into_iter().map(|p| p.2).collect();
    for (i, p) in found.iter().enumerate() {
        let full = |q: &Pour| q.layer == p.layer && q.area.is_empty();
        if found[..i].iter().any(full) {
            no.add(
                "a zone lies under one of the whole board",
                format!("{} on {}", p.net, p.layer),
            )
        }
    }
    if !found.is_empty() {
        for a in areas {
            no.add("an area keeps zones out", a)
        }
    }
    Ok(found)
}

/// The clearance of each net, from the project next to the board.
struct Classes {
    gaps: BTreeMap<String, i64>,
    of: Vec<(String, String)>,
    edge: i64,
    found: bool,
}
impl Classes {
    fn read(path: &Path) -> Result<Self> {
        let mut c = Self {
            gaps: BTreeMap::from([("Default".into(), 200_000)]),
            of: vec![],
            edge: 0,
            found: false,
        };
        let path = path.with_extension("kicad_pro");
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(c);
        };
        let v: serde_json::Value =
            serde_json::from_str(&text).with_context(|| path.display().to_string())?;
        c.found = true;
        let nm = |v: &serde_json::Value| (v.as_f64().unwrap_or(0.0) * 1e6).round() as i64;
        let nets = &v["net_settings"];
        for class in nets["classes"].as_array().into_iter().flatten() {
            if let (Some(name), gap @ 1..) = (class["name"].as_str(), nm(&class["clearance"])) {
                c.gaps.insert(name.into(), gap);
            }
        }
        for p in nets["netclass_patterns"].as_array().into_iter().flatten() {
            if let (Some(p), Some(k)) = (p["pattern"].as_str(), p["netclass"].as_str()) {
                c.of.push((p.into(), k.into()))
            }
        }
        for (net, k) in nets["netclass_assignments"]
            .as_object()
            .into_iter()
            .flatten()
        {
            let first = k.as_array().and_then(|k| k.first()).unwrap_or(k);
            if let Some(k) = first.as_str() {
                c.of.push((net.clone(), k.into()))
            }
        }
        c.edge = nm(&v["board"]["design_settings"]["rules"]["min_copper_edge_clearance"]);
        Ok(c)
    }
    /// The class of a net with the most clearance, if it has several.
    fn of(&self, net: &str) -> (&str, i64) {
        let mine = self.of.iter().filter(|(p, _)| matches(p, net));
        mine.filter_map(|(_, k)| self.gaps.get_key_value(k))
            .max_by_key(|k| k.1)
            .or_else(|| self.gaps.get_key_value("Default"))
            .map_or(("Default", 200_000), |(k, &g)| (k, g))
    }
}
/// Whether a name fits a pattern with * and ? in it.
fn matches(pattern: &str, name: &str) -> bool {
    let mut row = vec![true];
    let name: Vec<char> = name.chars().collect();
    row.resize(name.len() + 1, false);
    for p in pattern.chars() {
        let mut next = vec![p == '*' && row[0]];
        for (i, &c) in name.iter().enumerate() {
            next.push(if p == '*' {
                row[i + 1] || next[i]
            } else {
                row[i] && (p == '?' || p == c)
            })
        }
        row = next
    }
    row[name.len()]
}

/// Names that the language can write, each used once.
#[derive(Default)]
struct Names(BTreeSet<String>);
impl Names {
    fn take(&mut self, wish: String) -> String {
        let mut name = wish.clone();
        let mut n = 2;
        while !self.0.insert(name.clone()) {
            name = format!("{wish}_{n}");
            n += 1
        }
        name
    }
}
fn net_name(net: &str) -> String {
    let short = net.trim_start_matches('/');
    let name = match short.strip_prefix('-') {
        // -12V and +12V are not the same.
        Some(s) => format!("NEG_{}", word(s)),
        None => word(short),
    };
    match name.as_str() {
        "" => format!(
            "NET_{}",
            short.replace(|c: char| !c.is_ascii_alphanumeric(), "")
        ),
        "all" | "for" | "if" | "let" | "const" | "emit" | "assert" | "fn" | "return" | "true"
        | "false" | "else" | "sum" => format!("{name}_net"),
        _ => name,
    }
}
/// Text that can stand in quotes.
fn plain(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    s.replace('"', "'")
}

/// Tracks that follow each other become one route. Points where more than two
/// ends meet stay ends.
fn chains(tracks: &[Track]) -> Vec<(&Track, Vec<Pt>)> {
    let key = |t: &Track, p: Pt| (t.net.clone(), t.layer.clone(), t.width, p);
    let mut ends: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (i, t) in tracks.iter().enumerate() {
        for p in [t.a, t.b] {
            ends.entry(key(t, p)).or_default().push(i)
        }
    }
    let mut used = vec![false; tracks.len()];
    let mut out = vec![];
    for (i, t) in tracks.iter().enumerate() {
        if used[i] || t.a == t.b {
            continue;
        }
        used[i] = true;
        let mut path = std::collections::VecDeque::from([t.a, t.b]);
        for front in [false, true] {
            loop {
                let end = if front { path[0] } else { path[path.len() - 1] };
                let [a, b] = ends[&key(t, end)][..] else {
                    break;
                };
                let next = if used[a] { b } else { a };
                if used[next] {
                    break;
                }
                used[next] = true;
                let n = &tracks[next];
                let far = if n.a == end { n.b } else { n.a };
                if front {
                    path.push_front(far)
                } else {
                    path.push_back(far)
                }
            }
        }
        out.push((t, path.into()))
    }
    out
}

struct Part {
    name: String,
    ty: String,
    kind: &'static str,
    value: String,
    at: Pt,
    turn: i128,
    back: bool,
}
fn kind(reference: &str, about: &str, pins: bool) -> &'static str {
    if !pins {
        return "mount";
    }
    let letters = reference.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
    match letters {
        "U" | "IC" => "ic",
        "R" | "RN" => "resistor",
        "C" => "capacitor",
        "L" => "inductor",
        "D" | "LED" if about.to_uppercase().contains("LED") => "led",
        "LED" => "led",
        "D" => "diode",
        "J" | "P" | "CN" => "connector",
        _ => "other",
    }
}
/// The reference or the value, where any version of KiCad writes it.
fn said(f: &Node, new: &str, old: &str) -> String {
    let new = f.all("property").find(|p| p.at(1) == new);
    let old = || f.all("fp_text").find(|p| p.at(1) == old);
    new.or_else(old).map_or(String::new(), |p| p.at(2).into())
}

/// The source, and what to tell about it.
pub fn import(path: &Path, name: Option<String>) -> Result<(String, Vec<String>)> {
    let text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let start = text
        .find("(kicad_pcb")
        .context("this is not a KiCad board")?;
    let root = expression(&text, start)?;
    let name =
        name.unwrap_or_else(|| word(&path.file_stem().unwrap_or_default().to_string_lossy()));
    ensure!(
        !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
        "the board needs a name in the source. Add --as Name"
    );
    let nets = Nets::read(&root);
    let mut no = Refused::default();
    let mut notes = vec![];
    let edge = outline(&root).unwrap_or_else(|e| {
        no.add(format!("{e:#}"), "Edge.Cuts".into());
        ((0, 0), (0, 0))
    });
    let (lo, hi) = edge;

    let count = faces(&root).len();
    if !(2..=32).contains(&count) || count % 2 != 0 {
        no.add(
            format!("the board has {count} copper layers"),
            "PCBL has an even number, 2 to 32".into(),
        )
    }

    // What no part of the language can say.
    let mut drawings = 0;
    for g in &root.items()[1..] {
        let place = || {
            let at = ["start", "at", "center"]
                .iter()
                .find_map(|t| point(g, t).ok());
            at.map_or(g.tag().to_string(), spot)
        };
        let copper = layers(g).iter().any(|l| l.ends_with(".Cu"));
        match g.tag() {
            "arc" => no.add("a track is curved", place()),
            "segment" | "via" if nets.of(g).is_empty() => {
                no.add(format!("a {} has no net", g.tag()), place())
            }
            "via" => {
                if matches!(g.at(1), "blind" | "buried" | "micro")
                    || !layers(g).iter().eq(["F.Cu", "B.Cu"].iter())
                {
                    no.add("a via does not go through the whole board", place())
                }
                if count > 2 && on(g, "remove_unused_layers") {
                    no.add("a via has no ring on some layers", place())
                }
            }
            t if t.starts_with("gr_") && copper => {
                no.add("a drawing or text is on a copper layer", place())
            }
            t if t.starts_with("gr_") && !layers(g).contains(&"Edge.Cuts") => drawings += 1,
            _ => {}
        }
    }
    let pours = pours(&root, edge, &nets, &mut no)?;

    // Parts, and one definition for all that are alike.
    let mut parts: Vec<Part> = vec![];
    let mut kinds: BTreeMap<String, String> = BTreeMap::new();
    let mut order: Vec<(String, String)> = vec![];
    let (mut refs, mut types) = (Names::default(), Names::default());
    let mut left = vec![];
    // The part that a footprint became, if it did.
    let mut index = vec![];
    for f in root.items().iter().filter(|n| is_footprint(n)) {
        let reference = said(f, "Reference", "reference");
        let value = plain(&said(f, "Value", "value"));
        let at = point(f, "at")?;
        let shown = if reference.is_empty() {
            format!("the part at {}", spot(at))
        } else {
            reference.clone()
        };
        let turn = angle(f)?;
        index.push(None);
        if f.all("pad").next().is_none() {
            let copper = f.items()[1..]
                .iter()
                .any(|g| layers(g).iter().any(|l| l.ends_with(".Cu")) && g.tag() != "layer");
            if copper {
                no.add("a drawing or text is on a copper layer", shown)
            } else {
                left.push(shown)
            }
            continue;
        }
        let back = layers(f) == ["B.Cu"];
        if turn % (90 * DEGREE) != 0 {
            no.add("a part is at an odd angle", shown);
            continue;
        }
        let mut wrong = None;
        for p in f.all("pad") {
            let number = p.at(1);
            if p.at(2) == "np_thru_hole" {
                let (size, drill) = (words(p, "size"), words(p, "drill"));
                let round = drill.len() == 1 && p.all("drill").all(|d| d.items().len() == 2);
                if !round {
                    wrong = Some("a hole without plating is a slot, or off its middle")
                } else if length(size.first().unwrap_or(&"0"))? > length(drill[0])? {
                    wrong = Some("a hole without plating has copper around it")
                }
                continue;
            }
            let copper: Vec<_> = layers(p)
                .into_iter()
                .filter(|l| l.ends_with(".Cu"))
                .collect();
            if copper.is_empty() {
                continue;
            }
            if p.at(2) == "thru_hole"
                && !(copper.contains(&"*.Cu")
                    || count == 2 && (copper == ["F.Cu", "B.Cu"] || copper == ["F&B.Cu"]))
            {
                wrong = Some("a pad with a hole is not on all layers")
            }
            let (w, h) = point(p, "size")?;
            let hole = words(p, "drill");
            let hole = hole.first().and_then(|d| length(d).ok()).unwrap_or(0);
            if w <= 0 || h <= 0 {
                wrong = Some("a pad has no size")
            } else if w % 2 != 0 || h % 2 != 0 {
                wrong = Some("a pad has an odd size in nanometres")
            }
            if hole > 0 && hole >= w.min(h) {
                wrong = Some("a pad is not larger than its hole")
            }
            if count > 2 && on(p, "remove_unused_layers") {
                wrong = Some("a pad has no ring on some layers")
            }
            if !number.is_empty()
                && !number
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                wrong = Some("a pad's number has other characters than letters and digits")
            }
        }
        if let Some(w) = wrong {
            no.add(w, shown);
            continue;
        }
        let (lines, copper) = match pads(f, turn, back) {
            Ok(v) => v,
            Err(e) => {
                no.add(format!("{e:#}"), shown);
                continue;
            }
        };
        let package = f.at(1).rsplit(':').next().unwrap_or("");
        let kind = kind(
            &reference,
            &format!("{package} {value}"),
            !copper.is_empty(),
        );
        let mut t = format!("    kind: {kind};\n");
        if kind == "mount" {
            let holes: Vec<_> = f.all("pad").filter(|p| p.at(2) == "np_thru_hole").collect();
            let [h] = holes[..] else {
                no.add("a part has several holes and no pads", shown);
                continue;
            };
            let (p, d) = (
                point(h, "at")?,
                length(words(h, "drill").first().unwrap_or(&"0"))?,
            );
            writeln!(
                t,
                "    body {0} x {0} mm at {1} mm;   // only the hole, not the head of the screw",
                mm(d),
                spot(if back { (p.0, -p.1) } else { p })
            )?
        } else {
            let b = body(f, back)?;
            if !b.starts_with("//") {
                writeln!(t, "    {b}")?
            }
            let mut pins: BTreeMap<_, _> = BTreeMap::new();
            for p in f.all("pad").filter(|p| copper.iter().any(|c| c == p.at(1))) {
                let way = words(p, "pintype").concat();
                let way = way.split('+').next().unwrap_or("");
                pins.entry(natural(p.at(1))).or_insert((
                    p.at(1).to_string(),
                    words(p, "pinfunction").concat(),
                    way.to_string(),
                ));
            }
            t += &pin_lines(&pins.into_values().collect::<Vec<_>>())
        }
        for l in lines {
            writeln!(t, "    {l}")?
        }
        let ty = kinds.entry(t.clone()).or_insert_with(|| {
            let wish = word(package);
            let ty = types.take(if wish.is_empty() { "Part".into() } else { wish });
            order.push((ty.clone(), t));
            ty
        });
        let mut wish = word(&reference);
        if !wish.starts_with(|c: char| c.is_ascii_alphabetic()) {
            wish = format!("P{wish}")
        }
        *index.last_mut().unwrap() = Some(parts.len());
        parts.push(Part {
            name: refs.take(wish),
            ty: ty.clone(),
            kind,
            value,
            at: (at.0 - lo.0, at.1 - lo.1),
            // KiCad mirrors from top to bottom and PCBL from left to right.
            turn: (turn / (90 * DEGREE) + if back { 2 } else { 0 }).rem_euclid(4) * 90,
            back,
        })
    }
    no.finish()?;

    // Now the copper can be trusted to be of the kinds that the language has.
    let copper = Copper::read(&root, &nets)?;
    let mut pins: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    let mut owner: BTreeMap<(usize, String), String> = BTreeMap::new();
    for p in &copper.pads {
        let part = index[p.part].context("a pad has no part")?;
        let key = (part, p.number.clone());
        match owner.get(&key) {
            Some(n) => ensure!(
                *n == p.net,
                "{}.{} has pads on two nets, {:?} and {n:?}",
                parts[part].name,
                p.number,
                p.net
            ),
            None => {
                owner.insert(key.clone(), p.net.clone());
                pins.entry(p.net.clone()).or_default().push(key)
            }
        }
    }
    let used: BTreeSet<&str> = copper
        .tracks
        .iter()
        .map(|t| t.net.as_str())
        .chain(copper.vias.iter().map(|v| v.net.as_str()))
        .chain(copper.pours.iter().map(|p| p.0.as_str()))
        .collect();
    if let Some(n) = used.iter().find(|n| !pins.contains_key(**n)) {
        bail!("net {n} has copper, but no pad is on it")
    }
    for t in copper.tracks.iter().filter(|t| t.a == t.b) {
        // A dot, which other copper of its net has to cover.
        let track = |o: &Track| {
            o.a != o.b
                && (&o.net, &o.layer) == (&t.net, &t.layer)
                && o.width >= t.width
                && (o.a == t.a || o.b == t.a)
        };
        let via = |v: &Via| v.net == t.net && v.at == t.a && v.size >= t.width;
        ensure!(
            copper.tracks.iter().any(track) || copper.vias.iter().any(via),
            "a track at {} has no length",
            spot(t.a)
        )
    }
    let mut names = Names::default();
    let mut called: BTreeMap<String, String> = BTreeMap::new();
    let mut unused = vec![];
    for (net, on) in &pins {
        let alone = on.len() == 1 && !used.contains(net.as_str());
        let plug = on.iter().all(|p| parts[p.0].kind == "connector");
        if net.is_empty() || alone && (!plug || net.starts_with("unconnected-")) {
            let why = if net.is_empty() || net.starts_with("unconnected-") {
                "Not connected in KiCad".into()
            } else {
                format!("Alone on net {} in KiCad", plain(net))
            };
            unused.extend(on.iter().map(|p| (p, why.clone())))
        } else {
            called.insert(net.clone(), names.take(net_name(net)));
        }
    }
    ensure!(!called.is_empty(), "the board has no nets");

    let classes = Classes::read(path)?;
    let least = called.keys().map(|n| classes.of(n).1).min().unwrap();
    let mut wider: BTreeMap<&str, (String, i64)> = BTreeMap::new();
    let mut taken = Names::default();
    for n in called.keys() {
        let (k, gap) = classes.of(n);
        if gap > least && !wider.contains_key(k) {
            let wish = word(k);
            let wish = if wish.is_empty() {
                "Class".into()
            } else {
                wish
            };
            wider.insert(k, (taken.take(wish), gap));
        }
    }
    let drills = || {
        let pads = copper.pads.iter().filter(|p| p.drill > 0);
        pads.map(|p| (p.size.0.min(p.size.1), p.drill))
            .chain(copper.vias.iter().map(|v| (v.size, v.drill)))
    };
    // The same question as in geometry.rs, for whether to allow it.
    let filled = copper.vias.iter().any(|v| {
        copper.pads.iter().filter(|p| p.drill == 0).any(|p| {
            let far = |a: i64, b: i64, w: i64| (2 * (a - b).abs() - w).max(0);
            let gap = (far(v.at.0, p.at.0, p.size.0), far(v.at.1, p.at.1, p.size.1));
            board::dist(gap, (0, 0)) < i128::from(v.drill).pow(2)
        })
    });

    let file = path.file_name().unwrap_or_default().to_string_lossy();
    let mut o = format!(
        "// Written by pcbl import from {}.\n// KiCad has no voltages. Add drives, accepts, low and high from the datasheets, and rules.\n\n",
        plain(&file)
    );
    o += "// The least that is on this board. Your factory's limits belong here.\n";
    writeln!(o, "fab Imported {{")?;
    let width = copper.tracks.iter().map(|t| t.width).min();
    let drill = drills().map(|d| d.1).min();
    let ring = drills().map(|d| (d.0 - d.1) / 2).min();
    for (k, v) in [
        ("min_trace_width", width.unwrap_or(200_000)),
        ("min_clearance", least),
        ("min_via_drill", drill.unwrap_or(300_000)),
        ("min_annular_ring", ring.unwrap_or(150_000)),
    ] {
        ensure!(v > 0, "{k} would be {} mm", mm(v));
        writeln!(o, "    {k}: {} mm;", mm(v))?
    }
    writeln!(o, "    copper_layers: {count};")?;
    if filled {
        writeln!(o, "    via_in_pad: allowed;")?
    }
    o += "}\n\n";
    for (k, gap) in wider.values() {
        writeln!(
            o,
            "netclass {k} {{ clearance_to(any) >= {} mm; }}\n",
            mm(*gap)
        )?
    }
    for (ty, text) in &order {
        writeln!(o, "part {ty} {{\n{text}}}\n")?
    }
    let size = format!("{} x {} mm", mm(hi.0 - lo.0), mm(hi.1 - lo.1));
    writeln!(o, "circuit {name} {{\n    size <= {size};")?;
    if classes.edge > 0 {
        writeln!(o, "    edge_clearance >= {} mm;", mm(classes.edge))?
    }
    o += "\n";
    for p in &parts {
        writeln!(o, "    use {}: {} \"{}\";", p.name, p.ty, p.value)?
    }
    o += "\n";
    let pin = |p: &(usize, String)| format!("{}.{}", parts[p.0].name, p.1);
    for (net, id) in &called {
        let class = wider.get(classes.of(net).0);
        let class = class.map_or(String::new(), |(k, _)| format!(": {k}"));
        let mut on: Vec<_> = pins[net].iter().map(pin).collect();
        on.sort_by_key(|p| natural(p));
        let was = if net == id {
            String::new()
        } else {
            format!("   // {}", plain(net))
        };
        writeln!(o, "    net {id}{class} {{ {} }}{was}", on.join(", "))?
    }
    for (p, why) in &unused {
        writeln!(o, "    unused {}: \"{why}\";", pin(p))?
    }
    writeln!(o, "}}\n\nlayout {name} {size} {{")?;
    for p in &parts {
        writeln!(
            o,
            "    place {} at {} mm rotate {}{};",
            p.name,
            spot(p.at),
            p.turn,
            if p.back { " back" } else { "" }
        )?
    }
    let here = |p: Pt| format!("{} mm", spot((p.0 - lo.0, p.1 - lo.1)));
    for (t, path) in chains(&copper.tracks) {
        let path: Vec<_> = path.into_iter().map(here).collect();
        writeln!(
            o,
            "    route {} {} mm on {}: {};",
            called[&t.net],
            mm(t.width),
            t.layer,
            path.join(" -> ")
        )?
    }
    for v in &copper.vias {
        writeln!(
            o,
            "    via {} at {} size {} mm drill {} mm;",
            called[&v.net],
            here(v.at),
            mm(v.size),
            mm(v.drill)
        )?
    }
    for p in &pours {
        let area: Vec<_> = p.area.iter().map(|&q| here(q)).collect();
        writeln!(
            o,
            "    pour {} on {}{}{}{};",
            called[&p.net],
            p.layer,
            if area.is_empty() { "" } else { " in " },
            area.join(" -> "),
            if p.solid { " solid" } else { "" }
        )?
    }
    o += "}\n";

    // Back to KiCad, and compare.
    let d = lang::parse(&o, None).context("the board cannot be written in PCBL")?;
    let b = board::elaborate(&d).context("PCBL does not accept this board")?;
    // PCBL draws a pour of the whole layer up to the clearance of the edge.
    let (size, inset) = (d.size, INSET.max(classes.edge));
    let again = export::kicad(&b);
    let again = expression(&again, 0)?;
    let new =
        Copper::read(&again, &Nets::read(&again))?.lines(((0, 0), size), inset, str::to_string);
    let old = copper.lines(edge, inset, |n| called.get(n).cloned().unwrap_or_default());
    if old != new {
        let differ = |a: &[String], b: &[String]| {
            let v: Vec<_> = a
                .iter()
                .filter(|l| !b.contains(l))
                .take(3)
                .cloned()
                .collect();
            v.join("\n")
        };
        bail!(
            "the board did not come out the same. This is a fault in pcbl import.\nIn KiCad:\n{}\nFrom PCBL:\n{}",
            differ(&old, &new),
            differ(&new, &old)
        )
    }
    ensure!(
        outline(&again)? == ((0, 0), (hi.0 - lo.0, hi.1 - lo.1)),
        "the board's edge did not come out the same"
    );
    notes.push(format!(
        "{} parts, {} nets, {} pads, {} tracks, {} vias: the same after going through PCBL",
        parts.len(),
        called.len(),
        copper.pads.len(),
        copper.tracks.iter().filter(|t| t.a != t.b).count(),
        copper.vias.len()
    ));
    if !pours.is_empty() {
        notes
            .push("PCBL fills zones in its own way, so their shape will differ from KiCad's".into())
    }
    if !classes.found {
        notes.push(format!(
            "There is no {}, so the clearance is taken to be 0.2 mm",
            path.with_extension("kicad_pro").display()
        ))
    }
    if drawings > 0 {
        notes.push(format!(
            "Left out: {drawings} drawings and texts that are not copper"
        ))
    }
    if !left.is_empty() {
        notes.push(format!(
            "Left out, as they have no pads: {}",
            left.join(", ")
        ))
    }
    notes.push("Not compared: solder mask, paste, silkscreen and 3D models".into());
    Ok((o, notes))
}

#[test]
fn patterns() {
    for (p, n, yes) in [
        ("*", "", true),
        ("/V*", "/VCC", true),
        ("V?", "V", false),
        ("*A*B", "xAyB", true),
        ("A", "AB", false),
    ] {
        assert_eq!(matches(p, n), yes, "{p} {n}")
    }
    assert_eq!(net_name("-12V"), "NEG_12V");
    assert_eq!(net_name("/bus/SDA"), "bus_SDA")
}
