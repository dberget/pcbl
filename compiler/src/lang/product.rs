// SPDX-License-Identifier: Apache-2.0
//! A product: several boards, and the cables between them.
use super::{lex, scaled, Parser};
use anyhow::{bail, ensure, Context, Result};

#[derive(Debug)]
pub struct Product {
    pub name: String,
    pub boards: Vec<Source>,
    pub cables: Vec<Cable>,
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
                k => bail!("expected board or cable, found '{k}'"),
            }
        }
        ensure!(self.peek().is_empty(), "nothing may follow the product");
        ensure!(!out.boards.is_empty(), "a product needs a board");
        Ok(out)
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
                k => bail!("a cable has length, pins, wire, cross, unused and isolated, not '{k}'"),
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
