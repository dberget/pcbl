// SPDX-License-Identifier: Apache-2.0
//! Read the KiCad file that a compiler wrote, and measure it.
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub enum Node {
    Word(String),
    List(Vec<Node>),
}
impl Node {
    fn items(&self) -> &[Node] {
        match self {
            Node::List(v) => v,
            _ => &[],
        }
    }
    fn word(&self) -> &str {
        match self {
            Node::Word(s) => s,
            _ => "",
        }
    }
    fn tag(&self) -> &str {
        self.items().first().map_or("", Node::word)
    }
    fn all<'a, 't>(&'a self, tag: &'t str) -> impl Iterator<Item = &'a Node> + 't
    where
        'a: 't,
    {
        self.items().iter().filter(move |n| n.tag() == tag)
    }
    fn get<'a>(&'a self, tag: &str) -> Vec<&'a str> {
        self.all(tag)
            .next()
            .map_or(vec![], |n| n.items()[1..].iter().map(Node::word).collect())
    }
    fn nm(&self, tag: &str) -> Vec<i64> {
        self.get(tag).iter().filter_map(|s| nm(s)).collect()
    }
}

/// Millimetres as text to whole nm, without floating point.
pub fn nm(s: &str) -> Option<i64> {
    let (sign, s) = s.strip_prefix('-').map_or((1, s), |r| (-1, r));
    let (a, b) = s.split_once('.').unwrap_or((s, ""));
    if a.is_empty() || !a.chars().chain(b.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let b = b.trim_end_matches('0');
    if b.len() > 6 {
        return None;
    }
    Some(sign * (a.parse::<i64>().ok()? * 1_000_000 + format!("{b:0<6}").parse::<i64>().ok()?))
}

pub fn parse(text: &str) -> Result<Node, String> {
    let mut stack: Vec<Vec<Node>> = vec![vec![]];
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '(' => stack.push(vec![]),
            ')' => {
                let v = stack.pop().ok_or("unbalanced")?;
                stack.last_mut().ok_or("unbalanced")?.push(Node::List(v));
            }
            '"' => {
                let mut s = String::new();
                loop {
                    match it.next().ok_or("open string")? {
                        '"' => break,
                        '\\' => s.push(it.next().ok_or("open string")?),
                        c => s.push(c),
                    }
                }
                stack.last_mut().unwrap().push(Node::Word(s));
            }
            c if c.is_whitespace() => {}
            c => {
                let mut s = String::from(c);
                while let Some(&c) = it.peek() {
                    if c.is_whitespace() || c == '(' || c == ')' {
                        break;
                    }
                    s.push(c);
                    it.next();
                }
                stack.last_mut().unwrap().push(Node::Word(s));
            }
        }
    }
    if stack.len() != 1 || stack[0].len() != 1 {
        return Err("not one expression".into());
    }
    Ok(stack.pop().unwrap().pop().unwrap())
}

type Pt = (i64, i64);
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pad {
    pub net: String,
    pub at: Pt,
    pub size: Pt,
    pub shape: String,
    pub drill: String,
    pub layers: String,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Track {
    pub net: String,
    pub a: Pt,
    pub b: Pt,
    pub width: i64,
    pub layer: String,
}
#[derive(Debug, Default)]
pub struct Board {
    pub size: Pt,
    pub places: BTreeMap<String, (Pt, i64)>,
    pub values: BTreeMap<String, String>,
    pub pads: BTreeMap<String, Pad>, // by R1.2, and R1.2#1 if there are more
    pub tracks: Vec<Track>,
    pub vias: Vec<(String, Pt, i64, i64)>, // net, place, size, drill
    pub zones: Vec<(String, String)>,      // net, layer
    pub fills: Vec<(String, String, Vec<Pt>)>,
}

fn point(v: &[i64]) -> Result<Pt, String> {
    match v {
        [x, y, ..] => Ok((*x, *y)),
        _ => Err("malformed point".into()),
    }
}

/// KiCad turns counterclockwise as seen, with y pointing down.
fn turned((x, y): Pt, turn: i64) -> Pt {
    match turn.rem_euclid(360) {
        90 => (y, -x),
        180 => (-x, -y),
        270 => (-y, x),
        _ => (x, y),
    }
}

pub fn read(text: &str) -> Result<Board, String> {
    let root = parse(text)?;
    let mut b = Board::default();
    let mut nets = BTreeMap::new();
    for n in root.all("net") {
        let v: Vec<&str> = n.items()[1..].iter().map(Node::word).collect();
        if let [code, name] = v[..] {
            nets.insert(code.to_string(), name.to_string());
        }
    }
    let net_of = |n: &Node| {
        let v = n.get("net");
        v.first().map_or(String::new(), |c| {
            nets.get(*c).cloned().unwrap_or(c.to_string())
        })
    };
    for r in root.all("gr_rect") {
        if r.get("layer") == ["Edge.Cuts"] {
            let (p, q) = (point(&r.nm("start"))?, point(&r.nm("end"))?);
            b.size = (q.0 - p.0, q.1 - p.1);
        }
    }
    for f in root.all("footprint") {
        let at = f.get("at");
        let place = point(&at.iter().take(2).filter_map(|s| nm(s)).collect::<Vec<_>>())?;
        let turn: i64 = at.get(2).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) as i64;
        let said = |key: &str| {
            f.all("property")
                .find(|p| p.items().get(1).map_or("", Node::word) == key)
                .map_or(String::new(), |p| p.items()[2].word().to_string())
        };
        let name = said("Reference");
        if b.places
            .insert(name.clone(), (place, turn.rem_euclid(360)))
            .is_some()
        {
            return Err(format!("two parts are called {name}"));
        }
        b.values.insert(name.clone(), said("Value"));
        for p in f.all("pad") {
            let head: Vec<&str> = p.items()[1..4].iter().map(Node::word).collect();
            let (off, mut size) = (point(&p.nm("at"))?, point(&p.nm("size"))?);
            // A pad's angle is its own and already includes the part's.
            let own: i64 = p
                .get("at")
                .get(2)
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0) as i64;
            if own.rem_euclid(180) == 90 {
                size = (size.1, size.0);
            }
            let d = turned(off, turn);
            let mut layers = p.get("layers");
            layers.retain(|l| l.ends_with(".Cu"));
            let pad = Pad {
                net: net_of(p),
                at: (place.0 + d.0, place.1 + d.1),
                size,
                shape: head[2].to_string() + &p.get("roundrect_rratio").concat(),
                drill: p.get("drill").join(" "),
                layers: layers.join(" "),
            };
            let key = format!("{name}.{}", head[0]);
            let n = (0..)
                .map(|k| {
                    if k == 0 {
                        key.clone()
                    } else {
                        format!("{key}#{k}")
                    }
                })
                .find(|k| !b.pads.contains_key(k))
                .unwrap();
            b.pads.insert(n, pad);
        }
    }
    for s in root.all("segment") {
        let (p, q) = (point(&s.nm("start"))?, point(&s.nm("end"))?);
        b.tracks.push(Track {
            net: net_of(s),
            a: p.min(q),
            b: p.max(q),
            width: *s.nm("width").first().ok_or("width")?,
            layer: s.get("layer").concat(),
        });
    }
    for v in root.all("via") {
        b.vias.push((
            net_of(v),
            point(&v.nm("at"))?,
            *v.nm("size").first().ok_or("size")?,
            *v.nm("drill").first().ok_or("drill")?,
        ));
    }
    for z in root.all("zone") {
        b.zones.push((net_of(z), z.get("layer").concat()));
        for f in z.all("filled_polygon") {
            let pts = f.all("pts").next().ok_or("fill without points")?;
            let line = pts
                .all("xy")
                .map(|p| {
                    point(
                        &p.items()[1..]
                            .iter()
                            .filter_map(|n| nm(n.word()))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Result<_, _>>()?;
            b.fills.push((net_of(z), f.get("layer").concat(), line));
        }
    }
    Ok(b)
}

impl Board {
    /// All copper but the pours, whatever its order and the names of parts and nets.
    pub fn copper(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .pads
            .values()
            .map(|p| {
                format!(
                    "pad {:?} {:?} {} {} {}",
                    p.at, p.size, p.shape, p.drill, p.layers
                )
            })
            .collect();
        out.extend(
            self.tracks
                .iter()
                .map(|t| format!("track {:?} {:?} {} {}", t.a, t.b, t.width, t.layer)),
        );
        out.extend(
            self.vias
                .iter()
                .map(|v| format!("via {:?} {} {}", v.1, v.2, v.3)),
        );
        out.sort();
        out.dedup();
        out
    }

    fn place(&self, key: &str) -> Result<Pt, String> {
        let found = self
            .pads
            .get(key)
            .map(|p| p.at)
            .or(self.places.get(key).map(|p| p.0));
        found.ok_or(format!("the board has no {key}"))
    }

    /// One claim from a case file, such as: distance R1 J1.1 <= 4
    pub fn check(&self, claim: &str) -> Result<(), String> {
        let w: Vec<&str> = claim.split_whitespace().collect();
        let mm = |s: &str| nm(s).ok_or(format!("bad number {s} in a check"));
        let is = |ok: bool, what: String| if ok { Ok(()) } else { Err(what) };
        match w[..] {
            ["parts", n] => is(
                self.places.len().to_string() == n,
                format!("{} parts, not {n}", self.places.len()),
            ),
            ["size", x, y] => is(
                self.size == (mm(x)?, mm(y)?),
                format!("the board is {:?} nm", self.size),
            ),
            ["value", r, v] => is(
                self.values.get(r).is_some_and(|x| x.replace(' ', "_") == v),
                format!("the value of {r} is {:?}", self.values.get(r)),
            ),
            ["vias", net, "<=", n] => {
                let k = self
                    .vias
                    .iter()
                    .filter(|v| v.0 == net || net == "*")
                    .count();
                is(
                    k <= n.parse().map_err(|_| "bad number")?,
                    format!("{net} has {k} vias, over {n}"),
                )
            }
            ["at", key, x, y] => is(
                self.place(key)? == (mm(x)?, mm(y)?),
                format!("{key} is at {:?} nm", self.place(key)?),
            ),
            ["turn", key, t] => is(
                self.places.get(key).is_some_and(|p| p.1.to_string() == t),
                format!("{key} is turned {:?}", self.places.get(key).map(|p| p.1)),
            ),
            ["net", key, net] => is(
                self.pads.get(key).is_some_and(|p| p.net == net),
                format!("{key} is on {:?}", self.pads.get(key).map(|p| &p.net)),
            ),
            ["distance", a, b, op, d] => {
                let (p, q, d) = (self.place(a)?, self.place(b)?, mm(d)? as i128);
                let (x, y) = ((p.0 - q.0) as i128, (p.1 - q.1) as i128);
                let sq = x * x + y * y;
                is(
                    if op == "<=" { sq <= d * d } else { sq >= d * d },
                    format!(
                        "{a} and {b} are {:.4} mm apart, not {op} {}",
                        (sq as f64).sqrt() / 1e6,
                        d as f64 / 1e6
                    ),
                )
            }
            ["layer", net, face] => {
                let bad = self.tracks.iter().find(|t| t.net == net && t.layer != face);
                is(
                    bad.is_none(),
                    format!("{net} also runs on {}", bad.map_or("", |t| &t.layer)),
                )
            }
            ["width", net, ">=", d] => {
                let d = mm(d)?;
                let bad = self.tracks.iter().find(|t| t.net == net && t.width < d);
                is(
                    bad.is_none(),
                    format!("{net} has a track of {} nm", bad.map_or(0, |t| t.width)),
                )
            }
            // The tracks of a net stay out of a rectangle. Exact for level and
            // upright tracks. Others are judged by the box around them.
            ["clear", net, x, y, u, v] => {
                let (x, y, u, v) = (mm(x)?, mm(y)?, mm(u)?, mm(v)?);
                let bad = self.tracks.iter().filter(|t| t.net == net).find(|t| {
                    let r = t.width / 2;
                    t.a.0.min(t.b.0) - r < u
                        && t.a.0.max(t.b.0) + r > x
                        && t.a.1.min(t.b.1) - r < v
                        && t.a.1.max(t.b.1) + r > y
                });
                is(
                    bad.is_none(),
                    format!("{net} enters the area it should avoid: {bad:?}"),
                )
            }
            ["on-line", key, a, b] => {
                let (p, a, b) = (self.place(key)?, self.place(a)?, self.place(b)?);
                let cross = (b.0 - a.0) as i128 * (p.1 - a.1) as i128
                    - (b.1 - a.1) as i128 * (p.0 - a.0) as i128;
                let inside = p.0 >= a.0.min(b.0)
                    && p.0 <= a.0.max(b.0)
                    && p.1 >= a.1.min(b.1)
                    && p.1 <= a.1.max(b.1);
                is(cross == 0 && inside, format!("{key} is not between them"))
            }
            ["zones", net, face, n] => {
                let k = self
                    .zones
                    .iter()
                    .filter(|z| z.0 == net && z.1 == face)
                    .count();
                is(
                    k.to_string() == n,
                    format!("{net} has {k} zones on {face}, not {n}"),
                )
            }
            // Whether a pour covers a place, by the even-odd rule.
            [word @ ("covered" | "bare"), net, face, x, y] => {
                let p = (mm(x)?, mm(y)?);
                let inside = |pts: &[Pt]| {
                    let mut odd = false;
                    for (i, &a) in pts.iter().enumerate() {
                        let b = pts[(i + 1) % pts.len()];
                        if (a.1 <= p.1) != (b.1 <= p.1) {
                            let side = (b.0 - a.0) as i128 * (p.1 - a.1) as i128
                                - (b.1 - a.1) as i128 * (p.0 - a.0) as i128;
                            odd ^= (side > 0) == (b.1 > a.1);
                        }
                    }
                    odd
                };
                let hit = self
                    .fills
                    .iter()
                    .any(|f| f.0 == net && f.1 == face && inside(&f.2));
                is(
                    hit == (word == "covered"),
                    format!(
                        "the pour of {net} on {face} {} ({x}, {y})",
                        if hit { "covers" } else { "does not cover" }
                    ),
                )
            }
            // Pads of different parts keep this gap, judged by their boxes.
            ["pad-gap", ">=", d] => {
                let d = mm(d)?;
                let v: Vec<_> = self.pads.iter().collect();
                for (i, (ka, a)) in v.iter().enumerate() {
                    for (kb, b) in &v[..i] {
                        if ka.rsplit_once('.').map(|x| x.0) == kb.rsplit_once('.').map(|x| x.0) {
                            continue;
                        }
                        let g = |p: i64, q: i64, s: i64, t: i64| (p - q).abs() * 2 - s - t;
                        let (gx, gy) = (
                            g(a.at.0, b.at.0, a.size.0, b.size.0),
                            g(a.at.1, b.at.1, a.size.1, b.size.1),
                        );
                        if gx < 2 * d && gy < 2 * d {
                            return Err(format!(
                                "{ka} and {kb} are closer than {} mm",
                                d as f64 / 1e6
                            ));
                        }
                    }
                }
                Ok(())
            }
            _ => Err(format!("unknown check: {claim}")),
        }
    }
}
