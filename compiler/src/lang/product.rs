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
                k => bail!("expected board, cable or case, found '{k}'"),
            }
        }
        ensure!(self.peek().is_empty(), "nothing may follow the product");
        ensure!(!out.boards.is_empty(), "a product needs a board");
        Ok(out)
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
