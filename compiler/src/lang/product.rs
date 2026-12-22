// SPDX-License-Identifier: Apache-2.0
//! A product: several boards, and the cables between them.
use super::{lex, scaled, Parser};
use anyhow::{bail, ensure, Context, Result};

#[derive(Debug)]
pub struct Product {
    pub name: String,
    pub boards: Vec<Source>,
    pub cables: Vec<Cable>,
    pub cases: Vec<Case>,
    pub things: Vec<Thing>,
    pub brackets: Vec<Bracket>,
}
/// Something bought, such as a motor. It is fixed with the side that its shaft leaves.
#[derive(Debug)]
pub struct Thing {
    pub name: String,
    /// Across and up on that side, and how far it goes back.
    pub size: [i64; 3],
    /// Diameters, and how far they stand out.
    pub boss: Option<(i64, i64)>,
    pub shaft: Option<(i64, i64)>,
    /// How far apart its four screws are, and their thread.
    pub screws: Option<([i64; 2], i64)>,
    /// In milligrams.
    pub weight: Option<i64>,
    /// In micronewton meters, and up to how many turns a minute.
    pub torque: Option<(i64, Option<i64>)>,
}
/// A floor, a back or both, with what is fixed to them.
#[derive(Debug)]
pub struct Bracket {
    pub line: usize,
    pub name: String,
    pub thick: i64,
    pub material: String,
    /// Between the things on it.
    pub room: i64,
    pub fixed: Vec<Fix>,
    pub arms: Vec<Arm>,
}
/// A printed bar that turns with the shaft of a thing.
#[derive(Clone, Debug)]
pub struct Arm {
    pub name: String,
    pub on: String,
    /// From the middle of the shaft to the tip.
    pub length: i64,
    pub width: i64,
    pub thick: i64,
    /// In degrees. 0 is up, and it counts like a clock seen from the end of the shaft.
    pub range: [i64; 2],
    /// At its tip, in milligrams.
    pub carries: Option<i64>,
    /// How many degrees in how many milliseconds, from rest to rest.
    pub moves: Option<(i64, i64)>,
}
#[derive(Debug)]
pub struct Fix {
    pub name: String,
    /// What it is, unless it is a board.
    pub thing: Option<String>,
    pub back: bool,
    /// How far a board is from the plate.
    pub by: i64,
}
/// A printed box around one board.
#[derive(Debug)]
pub struct Case {
    pub line: usize,
    pub name: String,
    pub board: String,
    pub wall: i64,
    /// Between the board and the walls.
    pub gap: i64,
    /// Under the board, for the wires of parts.
    pub below: i64,
    /// Over the board, if it is not to follow from the parts.
    pub above: Option<i64>,
    /// How thick the board is.
    pub thick: i64,
    /// The part, the side or the lid, and the room around the part.
    pub open: Vec<(String, String, i64)>,
    /// Connectors that stay inside, and why.
    pub closed: Vec<(String, String)>,
}
#[derive(Debug)]
pub struct Source {
    pub name: String,
    pub circuit: String,
    pub layout: Option<String>,
}
/// Which pin goes to which.
#[derive(Debug, PartialEq)]
pub enum Order {
    Straight,
    Flipped,
    Wires(Vec<(String, String)>),
}
#[derive(Debug)]
pub struct Cable {
    pub line: usize,
    pub name: String,
    /// The board and its connector, at both ends.
    pub ends: [(String, String); 2],
    pub length: i64,
    /// The size of its wires in AWG.
    pub gauge: Option<i64>,
    pub order: Order,
    /// Nets that change their name on the way on purpose, such as TX to RX.
    pub crossed: Vec<(String, String)>,
    /// Pins without a wire, such as MAIN.J1.3, and why.
    pub open: Vec<(String, String)>,
    /// Why this cable has no ground.
    pub isolated: Option<String>,
}

/// Whether this is a product and not a board.
pub fn is_product(src: &str) -> bool {
    lex(src).is_ok_and(|p| p.peek() == "product")
}
pub fn parse(src: &str) -> Result<Product> {
    let mut p = lex(src)?;
    let read = p.product();
    read.with_context(|| {
        let i = p.i.saturating_sub(1);
        format!("product:{}", p.toks.get(i).map_or(1, |t| t.line))
    })
}
impl Parser {
    fn end(&mut self) -> Result<(String, String)> {
        let board = self.id()?;
        self.need(".")?;
        Ok((board, self.path()?))
    }
    fn reason(&mut self) -> Result<String> {
        self.need(":")?;
        let s = self.string()?;
        ensure!(!s.trim().is_empty(), "give a reason");
        Ok(s)
    }
    fn product(&mut self) -> Result<Product> {
        self.need("product")?;
        let mut out = Product {
            name: self.id()?,
            boards: vec![],
            cables: vec![],
            cases: vec![],
            things: vec![],
            brackets: vec![],
        };
        self.need("{")?;
        while !self.eat("}") {
            let line = self.toks.get(self.i).map_or(1, |t| t.line);
            match self.take()?.as_str() {
                "board" => {
                    let name = self.id()?;
                    ensure!(
                        !out.boards.iter().any(|b| b.name == name),
                        "there are two boards {name}"
                    );
                    self.need(":")?;
                    let circuit = self.string()?;
                    let layout = if self.eat("layout") {
                        Some(self.string()?)
                    } else {
                        None
                    };
                    self.need(";")?;
                    out.boards.push(Source {
                        name,
                        circuit,
                        layout,
                    })
                }
                "cable" => {
                    let c = self.cable(line)?;
                    ensure!(
                        !out.cables.iter().any(|k| k.name == c.name),
                        "there are two cables {}",
                        c.name
                    );
                    out.cables.push(c)
                }
                "case" => {
                    let c = self.case(line)?;
                    ensure!(
                        !out.cases.iter().any(|k| k.name == c.name)
                            && !out.boards.iter().any(|b| b.name == c.name),
                        "the name {} is taken",
                        c.name
                    );
                    out.cases.push(c)
                }
                "thing" => {
                    let t = self.thing()?;
                    ensure!(
                        !out.things.iter().any(|k| k.name == t.name),
                        "there are two things {}",
                        t.name
                    );
                    out.things.push(t)
                }
                "bracket" => {
                    let c = self.bracket(line)?;
                    ensure!(
                        !out.cases.iter().any(|k| k.name == c.name)
                            && !out.brackets.iter().any(|k| k.name == c.name)
                            && !out.boards.iter().any(|b| b.name == c.name),
                        "the name {} is taken",
                        c.name
                    );
                    out.brackets.push(c)
                }
                k => bail!("expected board, cable, case, thing or bracket, found '{k}'"),
            }
        }
        ensure!(self.peek().is_empty(), "nothing may follow the product");
        ensure!(!out.boards.is_empty(), "a product needs a board");
        Ok(out)
    }
    /// Lengths with one unit, as in 42.3 x 42.3 x 40 mm.
    fn sizes<const N: usize>(&mut self) -> Result<[i64; N]> {
        let mut words = vec![self.take()?];
        while words.len() < N {
            self.need("x")?;
            words.push(self.take()?)
        }
        let unit = self.unit()?;
        let mut out = [0; N];
        for (v, w) in out.iter_mut().zip(words) {
            *v = scaled(&w, unit)?;
            ensure!(
                *v > 0 && *v <= 1_000_000_000,
                "{w} is not from 0 to 1000 mm"
            )
        }
        Ok(out)
    }
    fn thing(&mut self) -> Result<Thing> {
        let mut t = Thing {
            name: self.id()?,
            size: [0; 3],
            boss: None,
            shaft: None,
            screws: None,
            weight: None,
            torque: None,
        };
        self.need("{")?;
        while !self.eat("}") {
            match self.take()?.as_str() {
                "size" if t.size[0] == 0 => t.size = self.sizes()?,
                "boss" if t.boss.is_none() => t.boss = Some(self.sizes::<2>()?.into()),
                "shaft" if t.shaft.is_none() => t.shaft = Some(self.sizes::<2>()?.into()),
                "screws" if t.screws.is_none() => {
                    let apart = self.sizes()?;
                    self.need("diameter")?;
                    t.screws = Some((apart, self.len()?))
                }
                "weight" if t.weight.is_none() => t.weight = Some(self.weight()?),
                "torque" if t.torque.is_none() => {
                    let n = self.take()?;
                    let unit = match self.take()?.as_str() {
                        "Nm" => 1_000_000,
                        "mNm" => 1000,
                        u => bail!("torque is in Nm or mNm, not {u}"),
                    };
                    let torque = scaled(&n, unit)?;
                    ensure!(
                        torque > 0 && torque <= 100_000_000,
                        "torque is above 0 and up to 100 Nm"
                    );
                    let rpm = if self.eat("at") {
                        let n = scaled(&self.take()?, 1)?;
                        self.need("rpm")?;
                        Some(n)
                    } else {
                        None
                    };
                    t.torque = Some((torque, rpm))
                }
                k => {
                    bail!("a thing has one size, boss, shaft, screws, weight and torque, not '{k}'")
                }
            }
            self.need(";")?
        }
        ensure!(t.size[0] > 0, "thing {} needs a size", t.name);
        if let Some(([x, y], d)) = t.screws {
            ensure!(
                x + d <= t.size[0] && y + d <= t.size[1],
                "the screws of thing {} are outside of its size",
                t.name
            )
        }
        Ok(t)
    }
    /// In milligrams.
    fn weight(&mut self) -> Result<i64> {
        let n = self.take()?;
        let unit = match self.take()?.as_str() {
            "g" => 1000,
            "kg" => 1_000_000,
            u => bail!("weight is in g or kg, not {u}"),
        };
        let mg = scaled(&n, unit)?;
        ensure!(
            mg > 0 && mg <= 100_000_000,
            "a weight is above 0 and up to 100 kg"
        );
        Ok(mg)
    }
    fn arm(&mut self) -> Result<Arm> {
        let name = self.id()?;
        self.need("on")?;
        let on = self.id()?;
        let (mut length, mut width, mut thick, mut range) = (None, None, None, None);
        let (mut carries, mut moves) = (None, None);
        self.need("{")?;
        while !self.eat("}") {
            let key = self.take()?;
            if key == "from" && range.is_none() {
                let mut whole = || -> Result<i64> {
                    let n = self.num()?;
                    n.parse()
                        .with_context(|| format!("expected whole degrees, not {n}"))
                };
                let from = whole()?;
                self.need("to")?;
                let to = self.num()?;
                let to: i64 = to
                    .parse()
                    .with_context(|| format!("expected whole degrees, not {to}"))?;
                self.need("deg")?;
                ensure!(
                    from < to && to - from <= 360 && from >= -360 && to <= 360,
                    "an arm turns from a smaller to a larger angle, and once around at most"
                );
                range = Some([from, to])
            } else if key == "carries" && carries.is_none() {
                carries = Some(self.weight()?)
            } else if key == "moves" && moves.is_none() {
                let deg = scaled(&self.take()?, 1)?;
                self.need("deg")?;
                self.need("in")?;
                let n = self.take()?;
                let ms = match self.take()?.as_str() {
                    "s" => scaled(&n, 1000)?,
                    "ms" => scaled(&n, 1)?,
                    u => bail!("time is in s or ms, not {u}"),
                };
                ensure!(
                    (1..=360).contains(&deg) && (10..=3_600_000).contains(&ms),
                    "an arm moves 1 to 360 degrees in 10 ms to an hour"
                );
                moves = Some((deg, ms))
            } else {
                let v = match key.as_str() {
                    "length" => &mut length,
                    "width" => &mut width,
                    "thick" => &mut thick,
                    k => bail!("an arm has length, width, thick, and one from, carries and moves, not '{k}'"),
                };
                ensure!(v.is_none(), "{key} is given twice");
                self.need(":")?;
                let l = self.len()?;
                ensure!(
                    (1_000_000..=500_000_000).contains(&l),
                    "{key} is from 1 to 500 mm"
                );
                *v = Some(l / 2 * 2)
            }
            self.need(";")?
        }
        if let (Some((deg, _)), Some([from, to])) = (moves, range) {
            ensure!(
                deg <= to - from,
                "arm {name} moves {deg} degrees, but turns only {}",
                to - from
            )
        }
        Ok(Arm {
            carries,
            moves,
            length: length.with_context(|| format!("arm {name} needs a length"))?,
            range: range.with_context(|| {
                format!("say how far arm {name} turns, as in from -90 to 90 deg")
            })?,
            width: width.unwrap_or(12_000_000),
            thick: thick.unwrap_or(6_000_000),
            name,
            on,
        })
    }
    fn bracket(&mut self, line: usize) -> Result<Bracket> {
        let mut c = Bracket {
            line,
            name: self.id()?,
            thick: 4_000_000,
            material: "PLA".into(),
            room: 3_000_000,
            fixed: vec![],
            arms: vec![],
        };
        self.need("{")?;
        while !self.eat("}") {
            match self.take()?.as_str() {
                "thick" => {
                    self.need(":")?;
                    c.thick = self.len()?;
                    ensure!(
                        (2_000_000..=20_000_000).contains(&c.thick) && c.thick % 2 == 0,
                        "thick is from 2 to 20 mm"
                    )
                }
                "room" => {
                    self.need(":")?;
                    c.room = self.len()?
                }
                "material" => {
                    self.need(":")?;
                    c.material = self.id()?;
                    let all = crate::strength::MATERIALS.map(|m| m.name);
                    ensure!(
                        all.contains(&c.material.as_str()),
                        "material is {}, not {}",
                        all.join(" or "),
                        c.material
                    )
                }
                "arm" => {
                    c.arms.push(self.arm()?);
                    continue;
                }
                "fix" => {
                    let name = self.id()?;
                    let thing = if self.eat(":") {
                        Some(self.id()?)
                    } else {
                        None
                    };
                    self.need("on")?;
                    let back = match self.take()?.as_str() {
                        "back" => true,
                        "floor" => false,
                        k => bail!("a bracket has a floor and a back, not '{k}'"),
                    };
                    let by = if self.eat("by") {
                        ensure!(
                            thing.is_none(),
                            "{name} lies flat on the bracket, so leave out by"
                        );
                        self.len()?
                    } else {
                        5_000_000
                    };
                    ensure!(
                        (3_000_000..=50_000_000).contains(&by),
                        "a board is 3 to 50 mm away, with room for the wires of its parts"
                    );
                    ensure!(
                        !c.fixed.iter().any(|f| f.name == name),
                        "{name} is fixed twice"
                    );
                    c.fixed.push(Fix {
                        name,
                        thing,
                        back,
                        by,
                    })
                }
                k => bail!("a bracket has thick, material, room, fix and arm, not '{k}'"),
            }
            self.need(";")?
        }
        ensure!(
            !c.fixed.is_empty(),
            "nothing is fixed to bracket {}",
            c.name
        );
        for (i, a) in c.arms.iter().enumerate() {
            ensure!(
                c.fixed.iter().any(|f| f.name == a.on && f.thing.is_some()),
                "arm {} is on {}, and no thing with that name is fixed here",
                a.name,
                a.on
            );
            ensure!(
                !c.fixed.iter().any(|f| f.name == a.name)
                    && !c.arms[..i].iter().any(|k| k.name == a.name || k.on == a.on),
                "the name {} or the shaft of {} is taken",
                a.name,
                a.on
            )
        }
        Ok(c)
    }
    fn case(&mut self, line: usize) -> Result<Case> {
        let name = self.id()?;
        self.need(":")?;
        let board = self.id()?;
        let mut c = Case {
            line,
            name,
            board,
            wall: 2_000_000,
            gap: 500_000,
            below: 4_000_000,
            above: None,
            thick: 1_600_000,
            open: vec![],
            closed: vec![],
        };
        let mut said = vec![];
        self.need("{")?;
        while !self.eat("}") {
            let key = self.take()?;
            if key == "open" {
                let part = self.path()?;
                self.need("on")?;
                let side = self.id()?;
                ensure!(
                    ["left", "right", "top", "bottom", "lid"].contains(&side.as_str()),
                    "an opening is on left, right, top, bottom or lid, not '{side}'"
                );
                let room = if self.eat("by") { self.len()? } else { 500_000 };
                ensure!(
                    !c.open.iter().any(|o| o.0 == part && o.1 == side),
                    "{part} is open on {side} twice"
                );
                c.open.push((part, side, room))
            } else if key == "closed" {
                let part = self.path()?;
                c.closed.push((part, self.reason()?))
            } else {
                self.need(":")?;
                let v = self.len()?;
                let (at, least, most) = match key.as_str() {
                    "wall" => (&mut c.wall, 800_000, 10_000_000),
                    "gap" => (&mut c.gap, 200_000, 20_000_000),
                    "below" => (&mut c.below, 2_000_000, 100_000_000),
                    "above" => (c.above.insert(0), 1_000_000, 300_000_000),
                    "board" => (&mut c.thick, 400_000, 6_000_000),
                    k => bail!(
                        "a case has wall, gap, below, above, board, open and closed, not '{k}'"
                    ),
                };
                ensure!(
                    v >= least && v <= most,
                    "{key} is from {} to {} mm",
                    least as f64 / 1e6,
                    most as f64 / 1e6
                );
                *at = v;
                ensure!(!said.contains(&key), "{key} is given twice");
                said.push(key)
            }
            self.need(";")?
        }
        Ok(c)
    }
    /// A length of up to 100 m. Lengths on a board end at 2 m.
    fn reach(&mut self) -> Result<i64> {
        let s = self.take()?;
        let unit = match self.take()?.as_str() {
            "m" => 1_000_000,
            "mm" => 1000,
            u => bail!("give the length of a cable in mm or m, not {u}"),
        };
        let um = scaled(&s, unit)?;
        ensure!(um <= 100_000_000, "a cable is at most 100 m long");
        Ok(um * 1000)
    }
    fn cable(&mut self, line: usize) -> Result<Cable> {
        let name = self.id()?;
        self.need(":")?;
        let a = self.end()?;
        self.need("to")?;
        let b = self.end()?;
        let mut c = Cable {
            line,
            name,
            ends: [a, b],
            length: 0,
            gauge: None,
            order: Order::Wires(vec![]),
            crossed: vec![],
            open: vec![],
            isolated: None,
        };
        let mut said = false;
        self.need("{")?;
        while !self.eat("}") {
            match self.take()?.as_str() {
                "length" => {
                    self.need(":")?;
                    ensure!(c.length == 0, "the length is given twice");
                    c.length = self.reach()?;
                    ensure!(c.length > 0, "a cable needs a length above zero")
                }
                "gauge" => {
                    self.need(":")?;
                    ensure!(c.gauge.is_none(), "the gauge is given twice");
                    let n = scaled(&self.take()?, 1)?;
                    self.need("AWG")?;
                    ensure!(
                        crate::product::copper(n).is_some(),
                        "wires are of an even gauge from 18 to 30 AWG"
                    );
                    c.gauge = Some(n)
                }
                "pins" => {
                    self.need(":")?;
                    ensure!(!said, "say once which pin goes to which");
                    said = true;
                    c.order = match self.take()?.as_str() {
                        "straight" => Order::Straight,
                        "flipped" => Order::Flipped,
                        k => bail!("pins are straight or flipped, not '{k}'. For any other order write wire 1 to 3;"),
                    }
                }
                "wire" => {
                    let from = self.id()?;
                    self.need("to")?;
                    let to = self.id()?;
                    match &mut c.order {
                        Order::Wires(w) => w.push((from, to)),
                        _ => bail!("say once which pin goes to which"),
                    }
                    said = true
                }
                "cross" => {
                    let from = self.path()?;
                    self.need("to")?;
                    c.crossed.push((from, self.path()?))
                }
                "unused" => {
                    let pin = self.path()?;
                    c.open.push((pin, self.reason()?))
                }
                "isolated" => c.isolated = Some(self.reason()?),
                k => bail!(
                    "a cable has length, gauge, pins, wire, cross, unused and isolated, not '{k}'"
                ),
            }
            self.need(";")?
        }
        ensure!(c.length > 0, "cable {} needs a length", c.name);
        ensure!(
            said,
            "say which pin of cable {} goes to which: pins: straight; or pins: flipped; or wire 1 to 3;",
            c.name
        );
        Ok(c)
    }
}
