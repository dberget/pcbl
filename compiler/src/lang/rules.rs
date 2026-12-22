// SPDX-License-Identifier: Apache-2.0
//! Quantified predicates over instantiated components and physical pad centers.
use super::*;
use crate::board::{dist, Board};

#[derive(Clone)]
pub enum Expr {
    Quant(bool, String, String, Option<Box<Expr>>, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Call(String, Vec<Expr>),
    Path(String),
    Text(String),
    Length(i64),
}
impl Expr {
    /// The plain wishes in it that two parts stay apart, as in
    /// `distance(U3.pad, U2.pad) >= 12 mm`.
    pub fn apart(&self, all: &mut Vec<(String, String, i64)>) {
        let Expr::Binary(op, a, b) = self else { return };
        match (op.as_str(), &**a, &**b) {
            ("&&", a, b) => {
                a.apart(all);
                b.apart(all)
            }
            (">=" | ">", Expr::Call(f, args), Expr::Length(far)) if f == "distance" => {
                if let [Expr::Path(a), Expr::Path(b)] = &args[..] {
                    if let (Some(a), Some(b)) = (a.strip_suffix(".pad"), b.strip_suffix(".pad")) {
                        all.push((a.into(), b.into(), *far))
                    }
                }
            }
            _ => {}
        }
    }
}
impl Parser {
    pub(super) fn rule(&mut self, block: bool) -> Result<Rule> {
        let start = self.i;
        if let Ok(r) = self.legacy_rule(block) {
            return Ok(r);
        }
        self.i = start;
        self.need("{")?;
        let e = self.predicate(0)?;
        self.seq("; }")?;
        Ok(Rule::Check(e))
    }
    fn predicate(&mut self, depth: usize) -> Result<Expr> {
        ensure!(depth < 32, "rule nesting too deep");
        if matches!(self.peek(), "exists" | "forall") {
            let all = self.take()? == "forall";
            let mut vars = vec![];
            loop {
                let id = self.id()?;
                self.need("in")?;
                let path = self.path()?;
                let cond = if self.eat("where") {
                    Some(Box::new(self.rule_expr(0, depth + 1)?))
                } else {
                    None
                };
                vars.push((id, path, cond));
                ensure!(vars.len() <= 16, "too many variables");
                if !self.eat(",") {
                    break;
                }
            }
            self.need(":")?;
            let mut e = self.predicate(depth + 1)?;
            for (id, path, cond) in vars.into_iter().rev() {
                e = Expr::Quant(all, id, path, cond, Box::new(e))
            }
            Ok(e)
        } else {
            self.rule_expr(0, depth + 1)
        }
    }
    fn rule_expr(&mut self, min: u8, depth: usize) -> Result<Expr> {
        ensure!(depth < 64, "rule too deep");
        let mut e = if self.eat("!") {
            // Binds tighter than a comparison, so compare in brackets.
            Expr::Not(Box::new(self.rule_expr(4, depth + 1)?))
        } else if self.eat("(") {
            let e = self.predicate(depth + 1)?;
            self.need(")")?;
            e
        } else if self.peek().starts_with('"') {
            Expr::Text(self.string()?)
        } else if self.peek().starts_with(|c: char| c.is_ascii_digit()) {
            Expr::Length(self.len()?)
        } else {
            let path = self.path()?;
            if self.eat("(") {
                let mut args = vec![];
                loop {
                    args.push(self.rule_expr(0, depth + 1)?);
                    if self.eat(")") {
                        break;
                    }
                    self.need(",")?
                }
                Expr::Call(path, args)
            } else {
                Expr::Path(path)
            }
        };
        let mut count = 0;
        loop {
            let prec = match self.peek() {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" | "<=" | ">=" | "<" | ">" => 3,
                _ => break,
            };
            if prec < min {
                break;
            }
            count += 1;
            ensure!(count <= 64, "rule too long");
            let op = self.take()?;
            e = Expr::Binary(
                op,
                Box::new(e),
                Box::new(self.rule_expr(prec + 1, depth + 1)?),
            );
        }
        Ok(e)
    }
}

#[derive(Clone, PartialEq)]
enum Value {
    Part(usize),
    Pin(usize),
    Net(usize),
    Text(String),
    Bool(bool),
    Pads(Vec<usize>),
    Squared(i128),
}
use Value::*;
impl Value {
    fn yes(self) -> Result<bool> {
        if let Bool(v) = self {
            Ok(v)
        } else {
            bail!("expected boolean predicate")
        }
    }
}
struct ContextRule<'a> {
    b: &'a Board<'a>,
    prefix: &'a str,
    nets: &'a Map<String, usize>,
    vars: Map<String, Value>,
    fuel: usize,
    /// Which pads gave a distance, and the comparisons that did not hold.
    pads_of: Map<i128, (usize, usize)>,
    missed: Vec<(String, i128, i128)>,
}
impl ContextRule<'_> {
    fn path(&self, path: &str) -> Result<Value> {
        let b = self.b;
        if let Some((obj, key)) = path.rsplit_once('.') {
            if key == "pad" {
                return Ok(Pads(self.pads(&self.path(obj)?, None)?));
            }
            if let Ok(i) = b.lookup(&format!("{}{path}", self.prefix)) {
                return Ok(Pin(i));
            }
            return Ok(match (self.path(obj)?, key) {
                (Pin(i), "net") => Net(b.pins[i].net),
                (Pin(i), "part") => Part(b.pins[i].part),
                (Pin(i), "dir") => Text(b.pins[i].pin.dir.clone()),
                (Pin(i), "name") => Text(b.pins[i].pin.alias.clone()),
                (Part(i), "value") => Text(b.instances[i].value.clone()),
                (Part(i), "ref") => Text(b.instances[i].name.clone()),
                (Net(i), "name") => Text(b.names[i].clone()),
                _ => bail!("unknown property {path}"),
            });
        }
        if let Some(v) = self.vars.get(path) {
            return Ok(v.clone());
        }
        if let Some(n) = self.nets.get(path) {
            return Ok(Net(*n));
        }
        if let Some(i) = b
            .instances
            .iter()
            .position(|p| p.name == format!("{}{path}", self.prefix))
        {
            return Ok(Part(i));
        }
        ensure!(
            matches!(
                path,
                "Input" | "Output" | "Bidirectional" | "Power" | "Passive"
            ),
            "unknown rule name {path}"
        );
        Ok(Text(path.into()))
    }
    fn pads(&self, v: &Value, net: Option<usize>) -> Result<Vec<usize>> {
        let ids: Vec<_> = self
            .b
            .lands
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                let p = &self.b.pins[l.pin];
                (v == &Pin(l.pin) || v == &Part(p.part)) && net.is_none_or(|n| n == p.net)
            })
            .map(|(i, _)| i)
            .collect();
        ensure!(!ids.is_empty(), "no matching pads");
        Ok(ids)
    }
    fn domain(&self, path: &str) -> Result<Vec<Value>> {
        let (obj, key) = path.rsplit_once('.').context("invalid rule collection")?;
        let b = self.b;
        let root = obj
            == if self.prefix.is_empty() {
                "board"
            } else {
                "block"
            };
        if matches!(key, "pins" | "power_pins") {
            let owner = if root { None } else { Some(self.path(obj)?) };
            return Ok(b
                .pins
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    b.instances[p.part].name.starts_with(self.prefix)
                        && (key == "pins" || p.pin.dir == "Power")
                        && owner
                            .as_ref()
                            .is_none_or(|v| *v == Part(p.part) || *v == Net(p.net))
                })
                .map(|(i, _)| Pin(i))
                .collect());
        }
        ensure!(root, "invalid collection {path}");
        if key == "nets" {
            return Ok(self.nets.values().copied().map(Net).collect());
        }
        ensure!(
            matches!(
                key,
                "parts"
                    | "ics"
                    | "connectors"
                    | "capacitors"
                    | "resistors"
                    | "leds"
                    | "diodes"
                    | "inductors"
            ),
            "unknown collection {path}"
        );
        Ok(b.instances
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.name.starts_with(self.prefix)
                    && (key == "parts" || key.strip_suffix('s') == Some(&b.d.parts[&p.ty].kind))
            })
            .map(|(i, _)| Part(i))
            .collect())
    }
    fn eval(&mut self, e: &Expr) -> Result<Value> {
        self.fuel = self.fuel.checked_sub(1).context("rule evaluation limit")?;
        let b = self.b;
        Ok(match e {
            Expr::Path(p) => self.path(p)?,
            Expr::Text(t) => Text(t.clone()),
            Expr::Length(n) => Squared(i128::from(*n).pow(2)),
            Expr::Not(x) => Bool(!self.eval(x)?.yes()?),
            Expr::Quant(all, id, path, cond, body) => {
                ensure!(!self.vars.contains_key(id), "duplicate variable {id}");
                let mut result = *all;
                for v in self.domain(path)? {
                    self.vars.insert(id.clone(), v);
                    let applies = match cond {
                        Some(c) => self.eval(c)?.yes()?,
                        None => true,
                    };
                    let stop = applies && self.eval(body)?.yes()? != *all;
                    self.vars.remove(id);
                    if stop {
                        result = !*all;
                        break;
                    }
                }
                Bool(result)
            }
            Expr::Binary(op, x, y) => {
                let a = self.eval(x)?;
                // As in the rest of the language, what cannot matter is not asked.
                match (op.as_str(), &a) {
                    ("&&", Bool(false)) => return Ok(Bool(false)),
                    ("||", Bool(true)) => return Ok(Bool(true)),
                    _ => (),
                }
                let c = self.eval(y)?;
                ensure!(
                    std::mem::discriminant(&a) == std::mem::discriminant(&c),
                    "incompatible rule operands"
                );
                Bool(match op.as_str() {
                    "==" => a == c,
                    "!=" => a != c,
                    "&&" => a.yes()? && c.yes()?,
                    "||" => a.yes()? || c.yes()?,
                    _ => {
                        let (Squared(x), Squared(y)) = (a, c) else {
                            bail!("expected distance")
                        };
                        let holds = match op.as_str() {
                            "<=" => x <= y,
                            ">=" => x >= y,
                            "<" => x < y,
                            _ => x > y,
                        };
                        if !holds && self.missed.len() < 10000 {
                            self.missed.push((op.clone(), x, y))
                        }
                        holds
                    }
                })
            }
            Expr::Call(name, args) => {
                let vs = args
                    .iter()
                    .map(|v| self.eval(v))
                    .collect::<Result<Vec<_>>>()?;
                let (obj, func) = name.rsplit_once('.').unwrap_or(("", name));
                match (func, vs.as_slice()) {
                    ("connected", [Pin(i)]) => Bool(
                        b.pins
                            .iter()
                            .enumerate()
                            .any(|(j, p)| *i != j && p.net == b.pins[*i].net),
                    ),
                    ("explicitly_terminated", [Pin(i)]) => Bool(b.pins[*i].reason > 0),
                    ("distance", [Pads(a), Pads(c)]) => {
                        let (d, i, j) = a
                            .iter()
                            .flat_map(|&i| {
                                c.iter()
                                    .map(move |&j| (dist(b.features[i].at, b.features[j].at), i, j))
                            })
                            .min()
                            .context("empty pads")?;
                        self.pads_of.insert(d, (i, j));
                        Squared(d)
                    }
                    ("connects", [Net(x), Net(y)]) => {
                        let Part(i) = self.path(obj)? else {
                            bail!("expected component")
                        };
                        Bool(
                            x != y
                                && [x, y]
                                    .iter()
                                    .all(|n| b.pins.iter().any(|p| p.part == i && p.net == **n)),
                        )
                    }
                    ("pad_on", [Net(n)]) => Pads(self.pads(&self.path(obj)?, Some(*n))?),
                    _ => bail!("expected 'distance' or supported predicate, found {name}"),
                }
            }
        })
    }
}
pub fn check(e: &Expr, b: &Board, prefix: &str, nets: &Map<String, usize>) -> Result<()> {
    let mut ctx = ContextRule {
        b,
        prefix,
        nets,
        vars: Map::new(),
        fuel: 2_000_000,
        pads_of: Map::new(),
        missed: vec![],
    };
    ctx.known(e, &mut vec![])?;
    if ctx.eval(e)?.yes()? {
        return Ok(());
    }
    // It fails. Go through it once more to find out for what.
    ctx.fuel = 2_000_000;
    ctx.vars.clear();
    let mut cases = vec![];
    ctx.explain(e, &mut cases)?;
    bail!("{}", crate::explain::told(cases))
}
impl ContextRule<'_> {
    /// Every name in the rule has to exist, also in parts that are never reached.
    fn known<'e>(&self, e: &'e Expr, vars: &mut Vec<&'e str>) -> Result<()> {
        let path = |p: &str, vars: &[&str]| -> Result<()> {
            let mut words = p.split('.');
            if !vars.contains(&words.next().unwrap_or("")) {
                return self.path(p).map(|_| ());
            }
            for w in words {
                ensure!(
                    matches!(w, "net" | "part" | "dir" | "name" | "value" | "ref" | "pad"),
                    "unknown property {p}"
                )
            }
            Ok(())
        };
        match e {
            Expr::Text(_) | Expr::Length(_) => Ok(()),
            Expr::Path(p) => path(p, vars),
            Expr::Not(x) => self.known(x, vars),
            Expr::Binary(_, x, y) => {
                self.known(x, vars)?;
                self.known(y, vars)
            }
            Expr::Quant(_, id, from, cond, body) => {
                let (obj, key) = from.rsplit_once('.').context("invalid rule collection")?;
                if vars.contains(&obj.split('.').next().unwrap_or("")) {
                    path(obj, vars)?;
                    ensure!(
                        matches!(key, "pins" | "power_pins"),
                        "invalid collection {from}"
                    )
                } else {
                    self.domain(from)?;
                }
                vars.push(id);
                if let Some(c) = cond {
                    self.known(c, vars)?
                }
                self.known(body, vars)?;
                vars.pop();
                Ok(())
            }
            Expr::Call(name, args) => {
                let (obj, func) = name.rsplit_once('.').unwrap_or(("", name));
                let takes = match (func, obj.is_empty()) {
                    ("connected" | "explicitly_terminated", true) => 1,
                    ("distance", true) | ("connects", false) => 2,
                    ("pad_on", false) => 1,
                    _ => bail!("expected 'distance' or supported predicate, found {name}"),
                };
                ensure!(args.len() == takes, "{name} takes {takes} arguments");
                if !obj.is_empty() {
                    path(obj, vars)?
                }
                args.iter().try_for_each(|a| self.known(a, vars))
            }
        }
    }
    fn show(&self, v: &Value) -> String {
        let b = self.b;
        match v {
            Part(i) => b.instances[*i].name.clone(),
            Pin(i) => crate::explain::pin(b, *i),
            Net(i) => b.names[*i].clone(),
            Text(t) => t.clone(),
            _ => "?".into(),
        }
    }
    fn explain(&mut self, e: &Expr, cases: &mut Vec<String>) -> Result<()> {
        if let Expr::Quant(true, id, path, cond, body) = e {
            for v in self.domain(path)? {
                self.vars.insert(id.clone(), v);
                let applies = match cond {
                    Some(c) => self.eval(c)?.yes()?,
                    None => true,
                };
                if applies && cases.len() < 100 {
                    self.explain(body, cases)?
                }
                self.vars.remove(id);
            }
            return Ok(());
        }
        self.missed.clear();
        self.pads_of.clear();
        if self.eval(e)?.yes()? {
            return Ok(());
        }
        let who: Vec<String> = self
            .vars
            .iter()
            .map(|(k, v)| format!("{k} = {}", self.show(v)))
            .collect();
        let who = if who.is_empty() {
            String::new()
        } else {
            format!(" for {}", who.join(", "))
        };
        // Of all that was measured, what came closest to holding.
        let best = self
            .missed
            .iter()
            .filter(|m| self.pads_of.contains_key(&m.1))
            .min_by_key(|m| (m.1 - m.2).abs());
        let why = best.map_or(String::new(), |(op, d, limit)| {
            let (i, j) = self.pads_of[d];
            let b = self.b;
            format!(
                " · {} to {} is {:.4} mm, and has to be {op} {:.4} mm",
                crate::explain::label(b, &b.features[i]),
                crate::explain::label(b, &b.features[j]),
                (*d as f64).sqrt() / 1e6,
                (*limit as f64).sqrt() / 1e6
            )
        });
        cases.push(format!("fails{who}{why}"));
        Ok(())
    }
}
