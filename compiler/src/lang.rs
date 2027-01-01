// SPDX-License-Identifier: Apache-2.0
//! Source locations, decimal quantities and the PCBL syntax tree.
pub mod product;
mod program;
mod quantity;
pub mod rules;
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap as Map;

pub type Pt = (i64, i64);
#[derive(Clone, Copy, Debug)]
pub struct Site {
    pub generated: usize,
    pub file: &'static str,
    pub line: usize,
}
pub type Range = (i64, i64); // microvolts
#[derive(Default, Clone)]
pub struct Pin {
    pub num: String,
    pub alias: String,
    pub dir: String,
    pub drives: Option<Limits>,
    pub accepts: Option<Limits>,
    pub levels: Option<Limits>,
    /// The most it can give or take, and what it takes, in nanoamperes.
    pub most: Option<i64>,
    pub draws: Option<i64>,
    /// The input that a regulator takes this output from, and for one that switches,
    /// how much of the power gets through, in thousandths of a percent.
    pub from: Option<(String, Option<i64>)>,
}
pub type Limits = (Bound, Bound);
#[derive(Clone, Default)]
pub struct Bound {
    pub pin: Option<String>,
    pub factor: i64,
    pub offset: i64,
}
#[derive(Clone)]
pub struct Pad {
    pub site: Site,
    pub num: String,
    pub at: Pt,
    pub size: Pt,
    pub shape: usize,
    pub corner: i64,
    pub drill: i64,
    pub back: bool,
}
#[derive(Default, Clone)]
pub struct Part {
    pub kind: String,
    pub pins: Vec<Pin>,
    pub pads: Vec<Pad>,
    pub body: Option<Pt>,
    pub offset: Pt,
    /// How far it stands above the board, for a case.
    pub height: Option<i64>,
    pub holes: Vec<(Pt, i64)>,
    pub rating: Option<i64>,
    /// The most through it in nanoamperes, and the most heat in nanowatts.
    pub current: Option<i64>,
    pub power: Option<i64>,
    /// What an LED or a diode loses while it conducts.
    pub drops: Option<Range>,
    /// Pins that can stand for each other, with what they drive or accept there.
    pub pools: Map<String, Vec<Pin>>,
}
#[derive(Default, Clone)]
pub struct Net {
    pub private: bool,
    pub name: String,
    pub class: String,
    pub pins: Vec<String>,
    pub volts: Option<Range>,
    pub levels: Option<Limits>,
    /// The most that its supply can give, in nanoamperes.
    pub most: Option<i64>,
}
#[derive(Clone)]
pub enum Axis {
    Length(i64),
    Pin(String, usize, i64),
}
#[derive(Clone)]
pub enum Point {
    Pin(String),
    XY(Axis, Axis),
}
#[derive(Clone)]
pub enum Copper {
    Route(String, i64, String, Vec<Point>),
    Via(String, Point, i64, i64),
    /// The net, the layer, whether pads are joined fully, and the corners of its
    /// area. Without corners it is the whole layer.
    Pour(String, String, bool, Vec<Point>),
}
#[derive(Clone, Debug)]
pub enum Goal {
    Edge(String),
    Near(String, i64),
    Between(String, String),
    Center,
    Auto,
}
#[derive(Clone)]
pub struct Placement {
    pub site: Site,
    pub goal: Goal,
    /// Its turn as in `places`, if it was given.
    pub rot: Option<usize>,
    pub back: bool,
}
#[derive(Clone, Default, Debug)]
pub struct RouteSpec {
    pub width: Option<i64>,
    pub prefer: Option<String>,
    pub max_vias: Option<usize>,
    pub avoid: Vec<String>,
}
#[derive(Clone)]
pub enum Rule {
    Check(rules::Expr),
    Inputs,
    Bypass(String, i64),
}
#[derive(Default, Clone)]
pub struct Scope {
    pub params: Vec<String>,
    pub values: Map<String, String>,
    pub args: Map<String, Map<String, String>>,
    pub intents: Map<String, Placement>,
    pub routes: Map<String, (Site, RouteSpec)>,
    pub keepouts: Map<String, (Pt, Pt)>,
    pub uses: Vec<(String, String, String)>,
    /// Where it is, and its quarter turns. 4 to 7 are on the back, see `board::rotate`.
    pub places: Map<String, (Pt, usize)>,
    pub nets: Vec<Net>,
    pub unused: Vec<(String, String)>,
    pub copper: Vec<(Site, Copper)>,
    pub rules: Vec<(String, Rule)>,
}
#[derive(Default, Clone)]
pub struct Design {
    pub expanded: Map<String, String>,
    pub constants: Map<String, quantity::Constant>,
    pub fab: Map<String, i64>,
    pub classes: Map<String, Pt>,
    pub parts: Map<String, Part>,
    pub modules: Map<String, Scope>,
    pub top: Scope,
    pub name: String,
    pub size: Pt,
    pub limit: Option<Pt>,
    pub edge: Option<i64>,
    /// What to buy for a part with a value.
    pub buys: Map<(String, String), Buy>,
    /// Pins that were chosen from pools, such as U1.13.
    pub chosen: Map<String, Pin>,
}
/// The number in the catalogue of JLCPCB, that of the maker, and by how many
/// degrees that catalogue has the part turned.
#[derive(Clone, Debug)]
pub struct Buy {
    pub code: String,
    pub maker: String,
    pub turn: usize,
}
#[derive(Clone, Debug)]
struct Token {
    generated: usize,
    s: String,
    line: usize,
}
struct Parser {
    toks: Vec<Token>,
    i: usize,
    /// The circuit and its layout are in this one file.
    whole: bool,
}
fn lex(mut text: &str) -> Result<Parser> {
    let mut line = 1;
    let mut toks = vec![];
    while !text.is_empty() {
        let s = text.as_bytes();
        if s[0].is_ascii_whitespace() {
            line += usize::from(s[0] == 10);
            text = &text[1..];
            continue;
        }
        if text.starts_with("//") {
            text = text.split_once('\n').map_or("", |(_, r)| r);
            line += 1;
            continue;
        }
        // Both of the characters that look like this are used for micro.
        if let Some(rest) = text.strip_prefix(['µ', 'μ']) {
            let n = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            toks.push(Token {
                generated: 0,
                s: format!("u{}", &rest[..n]),
                line,
            });
            text = &rest[n..];
            continue;
        }
        let mut n = 1;
        if s[0] == b'"' {
            n = text[1..].find('"').context("unterminated string")? + 2;
            ensure!(
                !text[..n].chars().any(char::is_control),
                "control character in string"
            )
        } else if s[0].is_ascii_alphanumeric() || s[0] == b'_' {
            while n < s.len() && (s[n].is_ascii_alphanumeric() || s[n] == b'_') {
                n += 1
            }
            if s[0].is_ascii_digit()
                && s.get(n) == Some(&b'.')
                && s.get(n + 1).is_some_and(u8::is_ascii_digit)
            {
                n += 1;
                while n < s.len() && s[n].is_ascii_digit() {
                    n += 1
                }
            }
        } else if ["->", ">=", "<=", "==", "!=", "||", "+-", "..", "&&", "::"]
            .iter()
            .any(|op| text.starts_with(op))
        {
            n = 2
        } else {
            ensure!(
                s[0].is_ascii() && "{}:;(),.-+%*/<>=$[]!".contains(s[0] as char),
                "invalid token at line {line}"
            )
        }
        toks.push(Token {
            generated: 0,
            s: text[..n].into(),
            line,
        });
        text = &text[n..];
    }
    Ok(Parser {
        toks,
        i: 0,
        whole: false,
    })
}
pub fn scaled(s: &str, scale: i64) -> Result<i64> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    ensure!(
        whole.len() <= 10
            && frac.len() <= 12
            && whole
                .bytes()
                .chain(frac.bytes())
                .all(|b| b.is_ascii_digit()),
        "invalid number {s}"
    );
    let den = 10i128.pow(frac.len() as u32);
    let value = format!("{whole}{frac}").parse::<i128>()? * scale as i128;
    ensure!(
        value % den == 0 && value / den <= i32::MAX as i128,
        "quantity {s} out of range or off grid"
    );
    Ok((value / den) as i64)
}
impl Parser {
    /// The quarter turns, with 4 more on the back, and whether it is there.
    fn rotation(&mut self) -> Result<(Option<usize>, bool)> {
        let mut turn = None;
        if self.eat("rotate") {
            let r = self.take()?.parse::<usize>()?;
            ensure!(matches!(r, 0 | 90 | 180 | 270), "unsupported rotation {r}");
            turn = Some(r / 90)
        }
        let back = self.eat("back");
        Ok((turn.map(|r| r + 4 * usize::from(back)), back))
    }
    fn placement(&mut self, s: &mut Scope, id: String, site: Site, module: bool) -> Result<()> {
        ensure!(
            !s.places.contains_key(&id) && !s.intents.contains_key(&id),
            "duplicate or fixed placement {id}"
        );
        let goal = if self.eat("at") {
            if self.eat("center") {
                Goal::Center
            } else {
                let at = self.pair()?;
                let (rot, back) = self.rotation()?;
                s.places
                    .insert(id, (at, rot.unwrap_or(4 * usize::from(back))));
                return Ok(());
            }
        } else if self.eat("near") {
            let target = self.path()?;
            self.need("within")?;
            Goal::Near(target, self.len()?)
        } else if self.eat("between") {
            let a = self.path()?;
            self.need("and")?;
            Goal::Between(a, self.path()?)
        } else if self.eat("on") {
            self.seq("edge .")?;
            let edge = self.id()?;
            ensure!(
                matches!(edge.as_str(), "left" | "right" | "top" | "bottom"),
                "unknown edge {edge}"
            );
            Goal::Edge(edge)
        } else {
            self.need("auto")?;
            Goal::Auto
        };
        ensure!(!module, "semantic placement requires board coordinates");
        let (rot, back) = self.rotation()?;
        s.intents.insert(
            id,
            Placement {
                site,
                goal,
                rot,
                back,
            },
        );
        Ok(())
    }
    fn route_spec(&mut self) -> Result<RouteSpec> {
        let mut r = RouteSpec::default();
        while !self.eat("}") {
            let key = self.id()?;
            self.need(":")?;
            match key.as_str() {
                "width" if r.width.is_none() => r.width = Some(self.len()?),
                "prefer" if r.prefer.is_none() => r.prefer = Some(self.path()?),
                "max_vias" if r.max_vias.is_none() => r.max_vias = Some(self.take()?.parse()?),
                "avoid" => r.avoid.push(self.id()?),
                _ => bail!("unknown or duplicate route constraint {key}"),
            }
            self.need(";")?;
        }
        Ok(r)
    }
    fn has_unit(&self) -> bool {
        matches!(self.peek(), "mm" | "um" | "nm" | "mil")
    }
    fn size(&mut self) -> Result<Pt> {
        let a = self.take()?;
        let first = if self.has_unit() {
            Some(self.unit()?)
        } else {
            None
        };
        self.need("x")?;
        let b = self.take()?;
        let u = self.unit()?;
        let p = (scaled(&a, first.unwrap_or(u))?, scaled(&b, u)?);
        ensure!(p.0 > 0 && p.1 > 0, "empty rectangle");
        Ok(p)
    }
    fn pair(&mut self) -> Result<Pt> {
        self.need("(")?;
        let a = self.num()?;
        let first = if self.has_unit() {
            Some(self.unit()?)
        } else {
            None
        };
        self.need(",")?;
        let b = self.num()?;
        let (u, v) = if let Some(unit) = first {
            let v = self.unit()?;
            self.need(")")?;
            (unit, v)
        } else {
            self.need(")")?;
            let u = self.unit()?;
            (u, u)
        };
        Ok((Self::signed(&a, u)?, Self::signed(&b, v)?))
    }
    fn peek(&self) -> &str {
        self.toks.get(self.i).map_or("", |t| t.s.as_str())
    }
    fn take(&mut self) -> Result<String> {
        let s = self.peek().to_owned();
        ensure!(!s.is_empty(), "unexpected end of file");
        self.i += 1;
        Ok(s)
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.peek() == s {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn need(&mut self, s: &str) -> Result<()> {
        ensure!(self.eat(s), "expected '{s}', found '{}'", self.peek());
        Ok(())
    }
    fn seq(&mut self, s: &str) -> Result<()> {
        for t in s.split_whitespace() {
            self.need(t)?
        }
        Ok(())
    }
    fn id(&mut self) -> Result<String> {
        let n = self.take()?;
        ensure!(
            n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "expected identifier, got {n}"
        );
        Ok(n)
    }
    fn string(&mut self) -> Result<String> {
        let s = self.take()?;
        ensure!(s.starts_with('"'), "expected quoted string");
        Ok(s[1..s.len() - 1].into())
    }
    fn path(&mut self) -> Result<String> {
        let mut s = self.id()?;
        while self.eat(".") {
            s.push('.');
            s += &self.id()?
        }
        Ok(s)
    }
    fn num(&mut self) -> Result<String> {
        let neg = self.eat("-");
        Ok(if neg {
            format!("-{}", self.take()?)
        } else {
            self.take()?
        })
    }
    fn unit(&mut self) -> Result<i64> {
        match self.take()?.as_str() {
            "mm" => Ok(1000000),
            "um" => Ok(1000),
            "nm" => Ok(1),
            "mil" => Ok(25400),
            u => bail!("unknown length unit {u}"),
        }
    }
    fn len(&mut self) -> Result<i64> {
        let s = self.take()?;
        let v = scaled(&s, self.unit()?)?;
        ensure!(v > 0, "expected positive length");
        Ok(v)
    }
    fn signed(s: &str, u: i64) -> Result<i64> {
        if let Some(v) = s.strip_prefix('-') {
            Ok(-scaled(v, u)?)
        } else {
            scaled(s, u)
        }
    }
    fn axis(&mut self) -> Result<Axis> {
        if self.peek() == "-" || self.peek().starts_with(|c: char| c.is_ascii_digit()) {
            let a = self.num()?;
            return Ok(Axis::Length(Self::signed(&a, self.unit()?)?));
        }
        let s = self.path()?;
        let (p, c) = s.rsplit_once('.').context("expected pin.x or pin.y")?;
        let offset = if self.eat("+") {
            self.len()?
        } else if self.eat("-") {
            -self.len()?
        } else {
            0
        };
        ensure!(matches!(c, "x" | "y"), "unknown coordinate {c}");
        Ok(Axis::Pin(p.into(), usize::from(c == "y"), offset))
    }
    fn point(&mut self) -> Result<Point> {
        if self.peek() != "(" {
            return Ok(Point::Pin(self.path()?));
        }
        let save = self.i;
        if let Ok((x, y)) = self.pair() {
            return Ok(Point::XY(Axis::Length(x), Axis::Length(y)));
        }
        self.i = save;
        self.need("(")?;
        let x = self.axis()?;
        self.need(",")?;
        let y = self.axis()?;
        self.need(")")?;
        Ok(Point::XY(x, y))
    }
    /// The corners of a part of a layer, or none for all of it.
    fn area(&mut self) -> Result<Vec<Point>> {
        // A pin stands for its place only, so it can be of any net.
        let corner = |s: &mut Self| -> Result<(Axis, Axis)> {
            Ok(match s.point()? {
                Point::Pin(p) => (Axis::Pin(p.clone(), 0, 0), Axis::Pin(p, 1, 0)),
                Point::XY(x, y) => (x, y),
            })
        };
        let corners = if self.eat("from") {
            let (l, t) = corner(self)?;
            self.need("to")?;
            let (r, b) = corner(self)?;
            vec![
                (l.clone(), t.clone()),
                (r.clone(), t),
                (r, b.clone()),
                (l, b),
            ]
        } else if self.eat("in") {
            let mut v = vec![corner(self)?];
            while self.eat("->") {
                v.push(corner(self)?)
            }
            ensure!(
                v.len() > 2,
                "the area of a pour needs at least three corners"
            );
            v
        } else {
            vec![]
        };
        Ok(corners.into_iter().map(|(x, y)| Point::XY(x, y)).collect())
    }
    fn volts(&mut self) -> Result<Range> {
        let a = Self::signed(&self.num()?, 1000000)?;
        if self.eat("to") {
            let b = Self::signed(&self.num()?, 1000000)?;
            self.need("V")?;
            ensure!(a <= b, "reversed voltage range");
            return Ok((a, b));
        }
        self.need("V")?;
        let spread = if self.eat("+-") {
            let pct = scaled(&self.take()?, 10000)?;
            self.need("%")?;
            (a.abs() * pct + 999999) / 1000000
        } else {
            0
        };
        Ok((a - spread, a + spread))
    }
    /// Milli, micro and plain, in billionths of the unit.
    fn amount(&mut self, unit: &str) -> Result<i64> {
        let n = self.take()?;
        let u = self.take()?;
        let by = match u.strip_suffix(unit) {
            Some("") => 1_000_000_000,
            Some("m") => 1_000_000,
            Some("u") => 1000,
            _ => bail!("expected {unit}, m{unit} or u{unit}, not {u}"),
        };
        // Lengths have a tighter range, so take whole and broken parts by themselves.
        let (whole, part) = n.split_once('.').unwrap_or((&n, "0"));
        let whole: i64 = whole
            .parse()
            .with_context(|| format!("expected a number, not {n}"))?;
        ensure!(whole <= 1_000_000, "{n} {u} is out of range");
        let v = whole * by + scaled(&format!("0.{part}"), by)?;
        ensure!(v > 0, "expected more than 0 {unit}");
        Ok(v)
    }
    fn amps(&mut self) -> Result<i64> {
        self.amount("A")
    }
    fn most(&mut self) -> Result<Option<i64>> {
        if !self.eat("up") {
            return Ok(None);
        }
        self.need("to")?;
        Ok(Some(self.amps()?))
    }
    fn part(&mut self) -> Result<Part> {
        let mut p = Part::default();
        self.need("{")?;
        while !self.eat("}") {
            match self.take()?.as_str() {
                "kind" if p.kind.is_empty() => {
                    self.need(":")?;
                    p.kind = self.id()?;
                    ensure!(
                        matches!(
                            p.kind.as_str(),
                            "ic" | "inductor"
                                | "capacitor"
                                | "resistor"
                                | "led"
                                | "diode"
                                | "connector"
                                | "mount"
                                | "other"
                        ),
                        "unknown part kind {}. Use ic, resistor, capacitor, inductor, led, diode, connector, mount or other",
                        p.kind
                    )
                }
                "hole" => {
                    self.need("at")?;
                    let at = self.pair()?;
                    self.need("diameter")?;
                    let diameter = self.len()?;
                    ensure!(diameter % 2 == 0, "hole diameter must be even in nm");
                    p.holes.push((at, diameter));
                }
                "body" if p.body.is_none() => {
                    p.body = Some(self.size()?);
                    if self.eat("at") {
                        p.offset = self.pair()?;
                    }
                }
                "height" if p.height.is_none() => p.height = Some(self.len()?),
                "drops" if p.drops.is_none() => {
                    let (a, b) = self.volts()?;
                    ensure!(a >= 0, "a drop is not below 0 V");
                    p.drops = Some((a, b))
                }
                "rated"
                    if self
                        .toks
                        .get(self.i + 1)
                        .is_some_and(|t| t.s.ends_with('A')) =>
                {
                    ensure!(p.current.is_none(), "the rated current is given twice");
                    p.current = Some(self.amps()?)
                }
                "rated"
                    if self
                        .toks
                        .get(self.i + 1)
                        .is_some_and(|t| t.s.ends_with('W')) =>
                {
                    ensure!(p.power.is_none(), "the rated power is given twice");
                    p.power = Some(self.amount("W")?)
                }
                "rated" if p.rating.is_none() => {
                    let (a, b) = self.volts()?;
                    ensure!(
                        a == b && a > 0,
                        "a rating is one voltage above 0, as in rated 16 V"
                    );
                    p.rating = Some(a)
                }
                "pin" => {
                    let num = self.id()?;
                    let alias = if self.peek() == ":" {
                        num.clone()
                    } else {
                        self.id()?
                    };
                    self.need(":")?;
                    let dir = self.id()?;
                    ensure!(
                        matches!(
                            dir.as_str(),
                            "Input" | "Output" | "Power" | "Passive" | "Bidirectional"
                        ),
                        "unknown pin direction {dir}"
                    );
                    ensure!(
                        p.pins
                            .iter()
                            .all(|q| q.num != num && q.alias != num && q.num != alias),
                        "duplicate pin {num}"
                    );
                    let mut pin = Pin {
                        num,
                        alias,
                        dir,
                        ..Default::default()
                    };
                    if self.eat("drives") {
                        pin.drives = Some(self.limits()?)
                    } else if self.eat("accepts") {
                        pin.accepts = Some(self.limits()?)
                    }
                    if pin.drives.is_some() || pin.accepts.is_some() {
                        pin.levels = self.levels()?;
                    }
                    loop {
                        if self.peek() == "from" && pin.from.is_none() {
                            ensure!(
                                pin.dir == "Power" && pin.drives.is_some(),
                                "from is for a Power pin that drives a voltage"
                            );
                            self.need("from")?;
                            let input = self.id()?;
                            let mut share = None;
                            if self.eat("at") {
                                let v = scaled(&self.take()?, 1000)?;
                                self.need("%")?;
                                ensure!(
                                    v > 0 && v <= 100_000,
                                    "the efficiency is above 0 and up to 100%"
                                );
                                share = Some(v)
                            }
                            pin.from = Some((input, share))
                        } else if self.peek() == "draws" && pin.draws.is_none() {
                            ensure!(
                                pin.drives.is_none(),
                                "draws is for a pin that takes current, not for one that drives"
                            );
                            self.need("draws")?;
                            pin.draws = Some(self.amps()?)
                        } else if self.peek() == "up" && pin.most.is_none() {
                            ensure!(
                                pin.dir != "Power" || pin.drives.is_some(),
                                "up to is for a pin that gives current. Write draws for what a supply pin takes"
                            );
                            pin.most = self.most()?
                        } else {
                            break;
                        }
                    }
                    p.pins.push(pin)
                }
                "pool" => {
                    let name = self.id()?;
                    self.need(":")?;
                    let mut pool: Vec<Pin> = vec![];
                    loop {
                        let id = self.id()?;
                        let q = p.pins.iter().find(|q| q.num == id || q.alias == id);
                        let q = q.with_context(|| {
                            format!("pool {name}: unknown pin {id}. Pins come before pools")
                        })?;
                        ensure!(
                            pool.iter().all(|r| r.num != q.num),
                            "pool {name} names {id} twice"
                        );
                        pool.push(q.clone());
                        if !self.eat(",") {
                            break;
                        }
                    }
                    let (mut drives, mut accepts) = (None, None);
                    if self.eat("drives") {
                        drives = Some(self.limits()?)
                    } else if self.eat("accepts") {
                        accepts = Some(self.limits()?)
                    }
                    if drives.is_some() || accepts.is_some() {
                        let levels = self.levels()?;
                        for q in &mut pool {
                            (q.drives, q.accepts) = (drives.clone(), accepts.clone());
                            q.levels = levels.clone()
                        }
                        if let Some(most) = self.most()? {
                            pool.iter_mut().for_each(|q| q.most = Some(most))
                        }
                    }
                    ensure!(
                        p.pins.iter().all(|q| q.num != name && q.alias != name)
                            && p.pools.insert(name.clone(), pool).is_none(),
                        "{name} is the name of a pin or of another pool"
                    )
                }
                "pad" => {
                    let pad_line = self.toks[self.i - 1].line;
                    let generated = self.toks[self.i - 1].generated;
                    let num = self.id()?;
                    self.need("at")?;
                    let at = self.pair()?;
                    let shape = match self.take()?.as_str() {
                        "circle" => 1,
                        "rect" => 2,
                        "oval" => 3,
                        "roundrect" => 4,
                        s => bail!("unknown pad shape {s}"),
                    };
                    let size = if shape == 1 {
                        let d = self.len()?;
                        (d, d)
                    } else {
                        self.size()?
                    };
                    let span = size.0.min(size.1);
                    let corner = match shape {
                        3 => span / 2,
                        4 => {
                            self.need("radius")?;
                            self.len()?
                        }
                        _ => 0,
                    };
                    let drill = if self.eat("drill") { self.len()? } else { 0 };
                    let back = drill == 0 && self.eat("back");
                    ensure!(
                        size.0 % 2 == 0 && size.1 % 2 == 0 && 2 * corner <= span && drill < span,
                        "pad {}: its size has to be even in nm, its radius at most half of its width, and its drill smaller than it",
                        num
                    );
                    p.pads.push(Pad {
                        site: Site {
                            file: "source",
                            line: pad_line,
                            generated,
                        },
                        num,
                        at,
                        size,
                        shape,
                        corner,
                        drill,
                        back,
                    })
                }
                k => bail!("unsupported or duplicate part clause '{k}'"),
            }
            self.need(";")?
        }
        if p.kind == "mount" {
            let around = |&(at, d): &(Pt, i64)| {
                p.body.is_some_and(|(w, h)| {
                    2 * (at.0 - p.offset.0).abs() + d <= w && 2 * (at.1 - p.offset.1).abs() + d <= h
                })
            };
            ensure!(
                p.pins.is_empty() && p.holes.len() == 1 && p.holes.iter().all(around),
                "a mount has no pins, one hole for the screw, and a body around it for the screw's head"
            );
            return Ok(p);
        }
        ensure!(
            !p.pins.is_empty()
                && p.pins.iter().all(|q| p.pads.iter().any(|a| a.num == q.num))
                && p.pads.iter().all(|a| p.pins.iter().any(|q| q.num == a.num)),
            "pin/pad mismatch"
        );
        Ok(p)
    }
    fn legacy_rule(&mut self, block: bool) -> Result<Rule> {
        self.need("{")?;
        self.need("forall")?;
        let v = self.id()?;
        self.need("in")?;
        let owner = if block { "block" } else { "board" };
        self.need(owner)?;
        self.need(".")?;
        let rule = if self.eat("pins") {
            self.seq(&format!(
                "where {v} . dir == Input : connected ( {v} ) || explicitly_terminated ( {v} ) ;"
            ))?;
            Rule::Inputs
        } else {
            self.seq("ics ,")?;
            let q = self.id()?;
            self.seq(&format!("in {v} . power_pins where {q} . net !="))?;
            let ground = self.id()?;
            self.seq(": exists")?;
            let cap = self.id()?;
            ensure!(q != v && cap != v && cap != q, "duplicate rule variable");
            self.seq(&format!("in {owner} . capacitors where {cap} . connects ( {q} . net , {ground} ) : distance ( {q} . pad , {cap} . pad_on ( {q} . net ) ) <="))?;
            let limit = self.len()?;
            self.need(";")?;
            Rule::Bypass(ground, limit)
        };
        self.need("}")?;
        Ok(rule)
    }
    // Resume after the failing statement, respecting nested braces.
    // Leave the enclosing closing brace for the caller.
    fn recover(&mut self, start: usize) {
        self.i = start;
        let mut depth = 0;
        while !self.peek().is_empty() {
            match self.peek() {
                "{" => depth += 1,
                "}" if depth == 0 => break,
                "}" => {
                    depth -= 1;
                    if depth == 0 {
                        self.i += 1;
                        break;
                    }
                }
                ";" if depth == 0 => {
                    self.i += 1;
                    break;
                }
                _ => {}
            }
            self.i += 1
        }
    }
    fn body(&mut self, d: &mut Design, kind: &str, name: &str) -> Result<()> {
        let module = kind == "module" || (kind == "layout" && d.modules.contains_key(name));
        let mut s = if module {
            d.modules.remove(name).unwrap_or_default()
        } else {
            std::mem::take(&mut d.top)
        };
        let physical = kind == "layout" || kind == "board";
        let logical = kind != "layout";
        if module && kind == "module" && self.eat("(") {
            loop {
                let key = self.id()?;
                self.seq(": text")?;
                ensure!(!s.params.contains(&key), "duplicate parameter");
                s.params.push(key);
                if self.eat(")") {
                    break;
                }
                self.need(",")?
            }
        }
        let mut errors = crate::diagnostics::Diagnostics::default();
        self.need("{")?;
        while !self.eat("}") {
            let start = self.i;
            let keyword = self.take()?;
            let site = Site {
                file: if kind == "layout" && !self.whole {
                    "layout"
                } else {
                    "source"
                },
                line: self.toks[self.i - 1].line,
                generated: self.toks[self.i - 1].generated,
            };
            let result = (|| -> Result<()> {
                match keyword.as_str() {
                    "size" if kind == "circuit" && d.limit.is_none() => {
                        self.need("<=")?;
                        d.limit = Some(self.size()?)
                    }
                    "edge_clearance" if kind == "circuit" && d.edge.is_none() => {
                        self.need(">=")?;
                        d.edge = Some(self.len()?)
                    }
                    "use" | "place" if keyword == "place" || logical => {
                        let id = self.id()?;
                        if keyword == "use" || kind == "board" {
                            self.need(":")?;
                            let t = self.id()?;
                            if let Some(m) = d.modules.get(&t) {
                                let mut args = Map::new();
                                if self.eat("(") {
                                    loop {
                                        let k = self.id()?;
                                        self.need(":")?;
                                        ensure!(
                                            m.params.contains(&k)
                                                && args.insert(k, self.string()?).is_none(),
                                            "a parameter of {t} is unknown or given twice"
                                        );
                                        if self.eat(")") {
                                            break;
                                        }
                                        self.need(",")?
                                    }
                                }
                                ensure!(
                                    args.len() == m.params.len(),
                                    "missing module parameter for {id}: {:?}",
                                    m.params
                                );
                                s.args.insert(id.clone(), args);
                            }
                            let val = if s.params.iter().any(|p| p == self.peek()) {
                                s.values.insert(id.clone(), self.take()?);
                                String::new()
                            } else if self.peek().starts_with('"') {
                                self.string()?
                            } else if self.peek().starts_with(|c: char| c.is_ascii_digit()) {
                                let n = self.take()?;
                                let unit = self.take()?;
                                let (ty, _) = quantity::unit(&unit)
                                    .with_context(|| format!("unknown unit {unit} after {n}"))?;
                                let kind = &d
                                    .parts
                                    .get(&t)
                                    .context("typed value requires a declared part")?
                                    .kind;
                                let expected = match kind.as_str() {
                                    "resistor" => "Resistance",
                                    "capacitor" => "Capacitance",
                                    "inductor" => "Inductance",
                                    _ => bail!("typed value not supported for {kind}"),
                                };
                                ensure!(ty == expected, "{id} expects {expected}, got {ty}");
                                ensure!(
                                    quantity::Ratio::decimal(&n)?.num > 0,
                                    "component value must be positive"
                                );
                                format!("{n} {unit}")
                            } else {
                                String::new()
                            };
                            ensure!(
                                s.uses.iter().all(|(r, _, _)| *r != id),
                                "duplicate component {id}"
                            );
                            s.uses.push((id.clone(), t, val))
                        }
                        if keyword == "place" {
                            self.placement(&mut s, id, site, module)?
                        }
                    }
                    "net" | "port" if logical && (keyword == "net" || module) => {
                        let mut n = Net {
                            private: module && keyword == "net",
                            name: self.id()?,
                            ..Default::default()
                        };
                        if self.eat(":") {
                            n.class = self.id()?
                        }
                        if self.eat("at") {
                            n.volts = Some(self.volts()?);
                            n.levels = self.levels()?;
                            ensure!(
                                n.levels
                                    .iter()
                                    .all(|(a, z)| a.pin.is_none() && z.pin.is_none()),
                                "the levels of net {} have to be in volts. Only a part's pin can follow a supply",
                                n.name
                            );
                            n.most = self.most()?;
                        }
                        self.need("{")?;
                        loop {
                            n.pins.push(self.path()?);
                            if self.eat("}") {
                                break;
                            }
                            self.need(",")?;
                            if self.eat("}") {
                                break;
                            }
                        }
                        ensure!(
                            s.nets.iter().all(|q| q.name != n.name),
                            "duplicate net {}",
                            n.name
                        );
                        s.nets.push(n);
                        return Ok(());
                    }
                    "unused" if logical => {
                        let pin = self.path()?;
                        self.need(":")?;
                        let reason = self.string()?;
                        ensure!(!reason.trim().is_empty(), "unused pin needs reason");
                        s.unused.push((pin, reason))
                    }
                    "keepout" if physical && !module => {
                        let id = self.id()?;
                        self.need("from")?;
                        let lo = self.pair()?;
                        self.need("to")?;
                        let hi = self.pair()?;
                        ensure!(
                            lo.0 >= 0
                                && lo.1 >= 0
                                && hi.0 > lo.0
                                && hi.1 > lo.1
                                && hi.0 <= d.size.0
                                && hi.1 <= d.size.1,
                            "invalid keepout {id}"
                        );
                        ensure!(
                            s.keepouts.insert(id.clone(), (lo, hi)).is_none(),
                            "duplicate keepout {id}"
                        )
                    }
                    "route" if physical => {
                        let n = self.id()?;
                        if self.eat("{") {
                            ensure!(!module, "declarative routing requires board coordinates");
                            ensure!(
                                s.routes
                                    .insert(n.clone(), (site, self.route_spec()?))
                                    .is_none(),
                                "duplicate route intent {n}"
                            );
                            self.eat(";");
                            return Ok(());
                        }
                        let w = self.len()?;
                        self.need("on")?;
                        let face = self.path()?;
                        self.need(":")?;
                        let mut pts = vec![self.point()?];
                        while self.eat("->") {
                            pts.push(self.point()?)
                        }
                        ensure!(pts.len() > 1, "route {n} needs at least two points");
                        ensure!(w % 2 == 0, "route {n}: trace width must be even in nm");
                        s.copper.push((site, Copper::Route(n, w, face, pts)))
                    }
                    "via" if physical => {
                        let n = self.id()?;
                        self.need("at")?;
                        let at = self.point()?;
                        self.need("size")?;
                        let w = self.len()?;
                        self.need("drill")?;
                        let hole = self.len()?;
                        ensure!(
                            w % 2 == 0 && w > hole,
                            "via {n}: its size has to be even in nm and larger than its drill"
                        );
                        s.copper.push((site, Copper::Via(n, at, w, hole)))
                    }
                    "pour" if physical && !module => {
                        let n = self.id()?;
                        self.need("on")?;
                        let face = self.path()?;
                        let area = self.area()?;
                        let solid = self.eat("solid");
                        s.copper.push((site, Copper::Pour(n, face, solid, area)))
                    }
                    "rule" if logical => {
                        let r = self.id()?;
                        s.rules.push((r, self.rule(module)?));
                        return Ok(());
                    }
                    _ => bail!("unsupported {kind} clause '{keyword}'"),
                }
                self.need(";")
            })();
            if let Err(e) = result {
                errors.add(format!("{}:{}: {e:#}", site.file, site.line));
                self.recover(start);
            }
        }
        errors.finish()?;
        if module {
            d.modules.insert(name.to_string(), s);
        } else {
            d.top = s
        }
        Ok(())
    }
    fn file(&mut self, d: &mut Design, layout: bool) -> Result<()> {
        let (mut main, mut laid) = (false, false);
        let mut layouts = vec![];
        let mut errors = crate::diagnostics::Diagnostics::default();
        while self.peek() != "" {
            let start = self.i;
            let result = (|| -> Result<()> {
                let k = self.take()?;
                let name = self.id()?;
                ensure!(
                    if k == "layout" {
                        layout || self.whole
                    } else {
                        !layout
                    },
                    "{k} is not permitted in this file"
                );
                match k.as_str() {
                    "fab" if d.fab.is_empty() => {
                        self.need("{")?;
                        while !self.eat("}") {
                            let key = self.id()?;
                            self.need(":")?;
                            let val = match key.as_str() {
                                "copper_layers" => {
                                    let v = self.take()?.parse::<i64>()?;
                                    ensure!(
                                        (2..=32).contains(&v) && v % 2 == 0,
                                        "copper_layers is {v}, but has to be even and from 2 to 32"
                                    );
                                    v
                                }
                                "min_trace_width" | "min_clearance" | "min_via_drill"
                                | "min_annular_ring" | "min_part_spacing" | "min_hole_spacing" => {
                                    self.len()?
                                }
                                "via_in_pad" => {
                                    self.need("allowed")?;
                                    1
                                }
                                _ => bail!("unknown fab rule {key}"),
                            };
                            ensure!(
                                d.fab.insert(key.clone(), val).is_none(),
                                "{key} is set twice"
                            );
                            self.need(";")?
                        }
                    }
                    "netclass" => {
                        let mut w = None;
                        let mut gap = None;
                        self.need("{")?;
                        while !self.eat("}") {
                            if self.eat("trace_width") && w.is_none() {
                                self.need(">=")?;
                                w = Some(self.len()?)
                            } else {
                                ensure!(
                                    self.peek() == "clearance_to",
                                    "unknown netclass clause {}",
                                    self.peek()
                                );
                                ensure!(
                                    gap.is_none(),
                                    "clearance_to is set twice in this net class"
                                );
                                self.seq("clearance_to ( any ) >=")?;
                                gap = Some(self.len()?)
                            }
                            self.need(";")?
                        }
                        ensure!(
                            d.classes
                                .insert(name, (w.unwrap_or(0), gap.unwrap_or(0)))
                                .is_none(),
                            "duplicate netclass"
                        )
                    }
                    "part" => {
                        ensure!(
                            !d.modules.contains_key(&name)
                                && d.parts.insert(name, self.part()?).is_none(),
                            "duplicate part"
                        )
                    }
                    "module" => {
                        ensure!(
                            !d.modules.contains_key(&name) && !d.parts.contains_key(&name),
                            "duplicate module"
                        );
                        self.body(d, &k, &name)?
                    }
                    "rule" => d.top.rules.push((name, self.rule(false)?)),
                    "buy" => {
                        ensure!(d.parts.contains_key(&name), "unknown part {name}");
                        let value = self.string()?;
                        self.need(":")?;
                        let code = self.string()?;
                        ensure!(
                            code.len() > 1
                                && code.starts_with('C')
                                && code[1..].bytes().all(|c| c.is_ascii_digit()),
                            "{code} is not a part number of JLCPCB, such as C21190"
                        );
                        let maker = self.string()?;
                        let mut turn = 0;
                        if self.eat("rotate") {
                            turn = self.take()?.parse()?;
                            ensure!(turn < 360 && turn % 90 == 0, "unsupported rotation")
                        }
                        self.need(";")?;
                        let buy = Buy { code, maker, turn };
                        ensure!(
                            d.buys.insert((name.clone(), value.clone()), buy).is_none(),
                            "{name} {value:?} is bought twice"
                        )
                    }
                    "layout" if d.modules.contains_key(&name) => {
                        ensure!(!layouts.contains(&name), "duplicate block layout");
                        self.body(d, &k, &name)?;
                        layouts.push(name)
                    }
                    "circuit" | "board" | "layout" if if k == "layout" { !laid } else { !main } => {
                        if k == "layout" {
                            laid = true
                        } else {
                            main = true
                        }
                        if k == "layout" {
                            ensure!(
                                d.name == name && d.size == (0, 0),
                                "layout does not match circuit"
                            )
                        } else {
                            d.name = name.clone()
                        }
                        if k != "circuit" {
                            d.size = self.size()?
                        }
                        self.body(d, &k, &name)?
                    }
                    _ => bail!("unsupported or duplicate declaration {k}"),
                }
                Ok(())
            })();
            if let Err(e) = result {
                errors.add(format!("line {}: {e:#}", self.toks[start].line));
                self.recover(start);
                if self.i == start {
                    self.i += 1
                }
            }
        }
        errors.finish()?;
        ensure!(
            if layout { laid } else { main },
            "missing circuit, board or layout"
        );
        Ok(())
    }
}
pub fn parse(src: &str, layout: Option<&str>) -> Result<Design> {
    let mut d = Design::default();
    for (label, text) in [("source", Some(src)), ("layout", layout)] {
        if let Some(t) = text {
            let mut p = program::expand(lex(t)?, label, &mut d)?;
            p.whole = layout.is_none();
            p.file(&mut d, label == "layout").with_context(|| {
                format!(
                    "{label}:{}",
                    p.toks.get(p.i.saturating_sub(1)).map_or(1, |t| t.line)
                )
            })?
        }
    }
    for key in [
        "min_trace_width",
        "min_clearance",
        "min_via_drill",
        "min_annular_ring",
        "copper_layers",
    ] {
        ensure!(d.fab.contains_key(key), "missing fab.{key}")
    }
    if let Some((w, h)) = d.limit {
        ensure!(d.size.0 <= w && d.size.1 <= h, "layout exceeds size limit")
    }
    ensure!(!d.top.nets.is_empty(), "no nets");
    for (id, ty, _) in &d.top.uses {
        if let Some(module) = d.modules.get(ty) {
            for net in &module.nets {
                let key = format!("{id}.{}", net.name);
                let unused = d.top.unused.iter().position(|(k, _)| k == &key);
                if net.private || unused.is_some() {
                    ensure!(
                        !net.private || unused.is_none(),
                        "cannot mark private net unused"
                    );
                    if let Some(i) = unused {
                        d.top.unused.remove(i);
                    }
                    let mut n = net.clone();
                    n.name = key.clone();
                    n.pins = vec![key];
                    d.top.nets.push(n);
                }
            }
        }
    }
    Ok(d)
}

impl Design {
    pub fn evaluations(&self) -> Result<serde_json::Value> {
        let mut table = serde_json::Map::new();
        for (name, v) in &self.constants {
            let display = match v.ty.as_str() {
                "Bool" => (v.value.num != 0).to_string(),
                "Int" | "Scalar" | "VoltageSquared" | "CurrentSquared" => v.value.display(),
                ty => quantity::label(ty, v.value)?,
            };
            table.insert(
                name.clone(),
                serde_json::json!({"type":v.ty,"display":display,
 "si_numerator":v.value.num.to_string(),"si_denominator":v.value.den.to_string()}),
            );
        }
        Ok(table.into())
    }
}

impl Parser {
    fn bound(&mut self, short: bool) -> Result<Bound> {
        let mut b = Bound::default();
        if self.peek() == "-" || self.peek().starts_with(|c: char| c.is_ascii_digit()) {
            let n = Self::signed(&self.num()?, 1000000)?;
            if self.eat("x") {
                ensure!(n >= 0, "negative voltage factor");
                b.factor = n;
                b.pin = Some(self.id()?);
            } else {
                if !(short && self.peek() == "to") {
                    self.need("V")?
                }
                b.offset = n;
                return Ok(b);
            }
        } else {
            b.pin = Some(self.id()?);
            b.factor = 1000000
        }
        if matches!(self.peek(), "+" | "-") {
            self.eat("+");
            b.offset = Self::signed(&self.num()?, 1000000)?;
            self.need("V")?
        }
        Ok(b)
    }
    fn limits(&mut self) -> Result<Limits> {
        let mut a = self.bound(true)?;
        if self.eat("to") {
            return Ok((a, self.bound(false)?));
        }
        let mut b = a.clone();
        if self.eat("+-") {
            ensure!(a.pin.is_none(), "expected numeric tolerance");
            let pct = scaled(&self.take()?, 10000)?;
            self.need("%")?;
            let delta = (a.offset.abs() * pct + 999999) / 1000000;
            a.offset -= delta;
            b.offset += delta;
        }
        Ok((a, b))
    }
    fn levels(&mut self) -> Result<Option<Limits>> {
        if !self.eat("low") {
            return Ok(None);
        }
        let lo = self.bound(false)?;
        self.need("high")?;
        Ok(Some((lo, self.bound(false)?)))
    }
}
