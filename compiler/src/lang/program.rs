// SPDX-License-Identifier: Apache-2.0
//! Compile-time language. Expressions and generators are parsed once, checked
//! against lexical scopes and then evaluated to typed values or PCB tokens.
use super::{
    quantity::{self, Constant, Ratio},
    Design, Parser, Token,
};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap as Map, BTreeSet as Set};

type Env = Map<String, Constant>;
struct Call {
    name: String,
    types: Vec<String>,
    args: Vec<Expr>,
}
enum Expr {
    Sum(String, Box<Expr>, Box<Expr>, Box<Expr>),
    Lit(Constant),
    Var(String),
    Call(Call),
    Unary(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    Choose(Box<Expr>, Box<Expr>, Box<Expr>),
}
struct Statement {
    line: usize,
    kind: Op,
}
enum Op {
    Token(String),
    Scope(Vec<Statement>),
    Index(String, Expr),
    Insert(Expr),
    Bind(String, Option<String>, Expr),
    Assert(Expr, String),
    For(String, Expr, Expr, Vec<Statement>),
    When(Expr, Vec<Statement>, Vec<Statement>),
    Emit(Call),
}
struct Function {
    line: usize,
    params: Vec<(String, String)>,
    generics: Vec<String>,
    result: Option<String>,
    body: Vec<Statement>,
    ret: Option<Expr>,
}

fn constant(ty: &str, value: Ratio) -> Constant {
    Constant {
        ty: ty.into(),
        value,
    }
}
fn precedence(s: &str) -> u8 {
    match s {
        "||" => 1,
        "&&" => 2,
        "==" | "!=" => 3,
        "<" | ">" | "<=" | ">=" => 4,
        "+" | "-" => 5,
        "*" | "/" | "%" => 6,
        _ => 0,
    }
}

impl Parser {
    fn line(&self) -> usize {
        self.toks
            .get(self.i)
            .or_else(|| self.toks.last())
            .map_or(1, |t| t.line)
    }
    fn ident(&mut self) -> Result<String> {
        let id = self.id()?;
        ensure!(
            !id.starts_with(|c: char| c.is_ascii_digit())
                && !matches!(id.as_str(), "true" | "false" | "if" | "else" | "return"),
            "invalid binding '{id}'"
        );
        Ok(id)
    }
    fn type_args(&mut self) -> Result<Vec<String>> {
        self.need("<")?;
        let mut ts = vec![];
        loop {
            ts.push(self.ident()?);
            if self.eat(">") {
                break;
            }
            self.need(",")?
        }
        Ok(ts)
    }
    fn call(&mut self, name: String, depth: usize) -> Result<Call> {
        let types = if self.eat("::") {
            self.type_args()?
        } else {
            vec![]
        };
        self.need("(")?;
        let mut args = vec![];
        if !self.eat(")") {
            loop {
                args.push(self.expr(1, depth + 1)?);
                if self.eat(")") {
                    break;
                }
                self.need(",")?
            }
        }
        Ok(Call { name, types, args })
    }
    fn expr(&mut self, min: u8, depth: usize) -> Result<Expr> {
        ensure!(depth < 48, "expression too deeply nested");
        let s = self.take()?;
        let mut lhs = match s.as_str() {
            "sum" if self.toks.get(self.i + 1).is_some_and(|t| t.s == "in") => {
                let n = self.ident()?;
                self.need("in")?;
                let a = self.expr(1, depth + 1)?;
                self.need("..")?;
                let b = self.expr(1, depth + 1)?;
                self.need("{")?;
                let item = self.expr(1, depth + 1)?;
                self.need("}")?;
                Expr::Sum(n, Box::new(a), Box::new(b), Box::new(item))
            }
            "(" => {
                let a = self.expr(1, depth + 1)?;
                self.need(")")?;
                a
            }
            "!" | "-" => Expr::Unary(s, Box::new(self.expr(7, depth + 1)?)),
            "true" | "false" => Expr::Lit(constant("Bool", Ratio::int((s == "true") as i128))),
            "if" => {
                let test = self.expr(1, depth + 1)?;
                self.need("{")?;
                let yes = self.expr(1, depth + 1)?;
                self.seq("} else {")?;
                let no = self.expr(1, depth + 1)?;
                self.need("}")?;
                Expr::Choose(Box::new(test), Box::new(yes), Box::new(no))
            }
            _ if s.starts_with(|c: char| c.is_ascii_digit()) => {
                let n = Ratio::decimal(&s)?;
                let v = if let Some((ty, scale)) = quantity::unit(self.peek()) {
                    self.i += 1;
                    constant(ty, n.apply("*", scale)?)
                } else {
                    constant(if s.contains('.') { "Scalar" } else { "Int" }, n)
                };
                Expr::Lit(v)
            }
            _ if s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                if matches!(self.peek(), "(" | "::") {
                    Expr::Call(self.call(s, depth)?)
                } else {
                    Expr::Var(s)
                }
            }
            _ => bail!("expected expression, got '{s}'"),
        };
        let mut count = 0;
        while precedence(self.peek()) >= min {
            count += 1;
            ensure!(count <= 48, "expression too long");
            let op = self.take()?;
            let rhs = self.expr(precedence(&op) + 1, depth + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs))
        }
        Ok(lhs)
    }
    fn expression(&mut self) -> Result<Expr> {
        self.expr(1, 0)
    }
    fn binding(&mut self) -> Result<Op> {
        let name = self.ident()?;
        let ty = if self.eat(":") {
            Some(self.ident()?)
        } else {
            None
        };
        self.need("=")?;
        let e = self.expression()?;
        self.need(";")?;
        Ok(Op::Bind(name, ty, e))
    }
    fn function(&mut self, line: usize) -> Result<(String, Function)> {
        let name = self.ident()?;
        let generics = if self.peek() == "<" {
            self.type_args()?
        } else {
            vec![]
        };
        let mut used = Set::new();
        for t in &generics {
            ensure!(
                !quantity::known(t) && used.insert(t),
                "invalid or duplicate type parameter {t}"
            )
        }
        self.need("(")?;
        let mut params = vec![];
        if !self.eat(")") {
            loop {
                let p = self.ident()?;
                self.need(":")?;
                let t = self.ident()?;
                ensure!(
                    quantity::known(&t) || generics.contains(&t),
                    "unknown parameter type {t}"
                );
                ensure!(
                    !params.iter().any(|(n, _)| n == &p),
                    "duplicate parameter {p}"
                );
                params.push((p, t));
                if self.eat(")") {
                    break;
                }
                self.need(",")?
            }
        }
        for t in &generics {
            ensure!(params.iter().any(|(_, v)| t == v), "unbound generic {t}")
        }
        let result = if self.eat("->") {
            let t = self.ident()?;
            ensure!(
                quantity::known(&t) || generics.contains(&t),
                "unknown return type {t}"
            );
            Some(t)
        } else {
            None
        };
        self.need("{")?;
        let (body, ret) = if result.is_some() {
            let mut body = vec![];
            while self.peek() == "let" || self.peek() == "assert" {
                let line = self.line();
                let kind = if self.eat("let") {
                    self.binding()?
                } else {
                    self.need("assert")?;
                    self.assertion()?
                };
                body.push(Statement { line, kind })
            }
            self.need("return")?;
            let r = self.expression()?;
            self.seq("; }")?;
            (body, Some(r))
        } else {
            (self.block(1)?, None)
        };
        Ok((
            name,
            Function {
                line,
                params,
                generics,
                result,
                body,
                ret,
            },
        ))
    }
    fn assertion(&mut self) -> Result<Op> {
        self.need("(")?;
        let test = self.expression()?;
        let msg = if self.eat(",") {
            self.string()?
        } else {
            "assertion failed".into()
        };
        self.seq(") ;")?;
        Ok(Op::Assert(test, msg))
    }
    fn block(&mut self, depth: usize) -> Result<Vec<Statement>> {
        ensure!(depth < 48, "block nesting limit");
        let mut stmts = vec![];
        let mut start = true;
        let mut item = true;
        while !self.eat("}") {
            let line = self.line();
            let s = self.take()?;
            let kind = match s.as_str() {
                "{" => Op::Scope(self.block(depth + 1)?),
                "let" | "const" if start => self.binding()?,
                "assert" if start => self.assertion()?,
                "emit" if start => {
                    let name = self.ident()?;
                    let f = self.call(name, 0)?;
                    self.need(";")?;
                    Op::Emit(f)
                }
                "for" if item => {
                    let var = self.ident()?;
                    self.need("in")?;
                    let a = self.expression()?;
                    self.need("..")?;
                    let b = self.expression()?;
                    self.need("{")?;
                    Op::For(var, a, b, self.block(depth + 1)?)
                }
                "if" if item => {
                    let test = self.expression()?;
                    self.need("{")?;
                    let yes = self.block(depth + 1)?;
                    let no = if self.eat("else") {
                        self.need("{")?;
                        self.block(depth + 1)?
                    } else {
                        vec![]
                    };
                    Op::When(test, yes, no)
                }
                "$" => {
                    self.need("(")?;
                    let e = self.expression()?;
                    self.need(")")?;
                    Op::Insert(e)
                }
                _ if self.peek() == "["
                    && s.bytes().all(|x| x.is_ascii_alphanumeric() || x == b'_') =>
                {
                    self.need("[")?;
                    let e = self.expression()?;
                    self.need("]")?;
                    Op::Index(s, e)
                }
                _ => Op::Token(s),
            };
            start = match &kind {
                Op::Token(s) => s == ";",
                Op::Index(..) | Op::Insert(_) => false,
                _ => true,
            };
            // A list can hold loops and conditions too.
            item = start || matches!(&kind, Op::Token(s) if s == ",");
            stmts.push(Statement { line, kind });
        }
        Ok(stmts)
    }
}

struct Machine<'a> {
    funcs: &'a Map<String, Function>,
    globals: Env,
    out: Vec<Token>,
    fuel: usize,
    bytes: usize,
}
fn resolve<'a>(types: &'a Map<String, String>, s: &'a str) -> &'a str {
    types.get(s).map_or(s, String::as_str)
}
fn expect(v: &Constant, ty: &str) -> Result<()> {
    ensure!(v.ty == ty, "expected {ty}, got {}", v.ty);
    Ok(())
}
fn boolean(v: &Constant) -> Result<bool> {
    expect(v, "Bool")?;
    Ok(v.value.num != 0)
}
// Types are checked on both arms. Only the chosen arm computes numbers or
// emits board nodes. Function calls check signatures without recursing in dry mode.
struct Frame {
    env: Env,
    types: Map<String, String>,
    dry: bool,
    depth: usize,
}
impl Frame {
    fn child(&self, dry: bool) -> Self {
        Self {
            env: self.env.clone(),
            types: self.types.clone(),
            dry: self.dry || dry,
            depth: self.depth + 1,
        }
    }
}
impl Machine<'_> {
    fn range(&mut self, a: &Expr, b: &Expr, f: &Frame) -> Result<(i128, usize)> {
        let a = self.eval(a, f)?;
        let b = self.eval(b, f)?;
        expect(&a, "Int")?;
        expect(&b, "Int")?;
        if f.dry {
            return Ok((0, 0));
        }
        let (start, end) = (a.value.integer()?, b.value.integer()?);
        ensure!(
            end >= start && end.abs_diff(start) <= 10000,
            "loop range must have 0..10000 iterations"
        );
        Ok((start, (end - start) as usize))
    }
    fn step(&mut self) -> Result<()> {
        self.fuel = self
            .fuel
            .checked_sub(1)
            .context("compile-time evaluation budget exhausted")?;
        Ok(())
    }
    fn token(&mut self, line: usize, s: &str) -> Result<()> {
        self.bytes = self
            .bytes
            .checked_sub(s.len() + 1)
            .context("expanded program exceeds 8 MiB")?;
        ensure!(self.out.len() < 250000, "expanded token limit");
        self.out.push(Token {
            s: s.into(),
            line,
            generated: 0,
        });
        Ok(())
    }
    fn eval(&mut self, e: &Expr, f: &Frame) -> Result<Constant> {
        self.step()?;
        match e {
            Expr::Sum(n, a, b, body) => {
                let (start, count) = self.range(a, b, f)?;
                let mut total = None;
                let mut local = f.child(count == 0);
                for offset in 0..count.max(1) {
                    let i = start + offset as i128;
                    local.env.insert(n.clone(), constant("Int", Ratio::int(i)));
                    let item = self
                        .eval(body, &local)
                        .with_context(|| format!("sum {n} = {i}"))?;
                    ensure!(item.ty != "Bool", "sum requires a numeric quantity");
                    let accum = total.get_or_insert_with(|| constant(&item.ty, Ratio::int(0)));
                    expect(&item, &accum.ty)?;
                    if !local.dry {
                        accum.value = accum.value.apply("+", item.value)?
                    }
                }
                total.context("missing sum type")
            }
            Expr::Lit(v) => Ok(v.clone()),
            Expr::Var(n) => f
                .env
                .get(n)
                .cloned()
                .with_context(|| format!("unknown value {n}")),
            Expr::Call(c) => self.invoke(c, f, false)?.context("missing function result"),
            Expr::Unary(op, x) => {
                let a = self.eval(x, f)?;
                if op == "!" {
                    Ok(constant("Bool", Ratio::int((!boolean(&a)?) as i128)))
                } else {
                    ensure!(a.ty != "Bool", "cannot negate Bool");
                    Ok(constant(&a.ty, a.value.scale(-1)?))
                }
            }
            Expr::Choose(test, yes, no) => {
                let choose = boolean(&self.eval(test, f)?)?;
                let (active, other) = if choose { (yes, no) } else { (no, yes) };
                let a = self.eval(active, f)?;
                let b = self.eval(other, &f.child(true))?;
                expect(&b, &a.ty)?;
                Ok(a)
            }
            Expr::Binary(op, x, y) => {
                let a = self.eval(x, f)?;
                let skip = (op == "&&" && a.value.num == 0) || (op == "||" && a.value.num != 0);
                let b = if skip {
                    self.eval(y, &f.child(true))?
                } else {
                    self.eval(y, f)?
                };
                let ty = quantity::result(&a.ty, op, &b.ty)?;
                let value = if f.dry || skip {
                    a.value
                } else {
                    a.value.apply(op, b.value)?
                };
                Ok(Constant { ty, value })
            }
        }
    }
    fn invoke(&mut self, c: &Call, caller: &Frame, emit: bool) -> Result<Option<Constant>> {
        let name = &c.name;
        let fun = self
            .funcs
            .get(name)
            .with_context(|| format!("unknown function {name}"))?;
        ensure!(
            emit == fun.result.is_none(),
            "wrong call form for {name}: use emit only for generators"
        );
        ensure!(
            c.args.len() == fun.params.len(),
            "{name} expects {} arguments",
            fun.params.len()
        );
        ensure!(
            c.types.is_empty() || c.types.len() == fun.generics.len(),
            "{name}: incorrect number of generic arguments"
        );
        let mut types = Map::new();
        for (k, v) in fun.generics.iter().zip(&c.types) {
            ensure!(
                quantity::known(v) || caller.types.contains_key(v),
                "unknown type {v}"
            );
            types.insert(k.clone(), resolve(&caller.types, v).into());
        }
        let mut env = self.globals.clone();
        for ((n, ty), e) in fun.params.iter().zip(&c.args) {
            let val = self.eval(e, caller)?;
            if fun.generics.contains(ty) {
                ensure!(
                    val.ty != "Bool",
                    "{name}: generic parameters require numeric types"
                );
                types.entry(ty.clone()).or_insert_with(|| val.ty.clone());
            }
            expect(&val, resolve(&types, ty)).with_context(|| format!("{name} argument {n}"))?;
            env.insert(n.clone(), val);
        }
        let result = fun.result.as_ref().map(|t| resolve(&types, t).to_string());
        if caller.dry {
            return Ok(result.map(|ty| constant(&ty, Ratio::int(0))));
        }
        let mut frame = Frame {
            types,
            env,
            dry: false,
            depth: caller.depth + 1,
        };
        self.run(&fun.body, &mut frame, false)
            .with_context(|| format!("in {name} (line {})", fun.line))?;
        if let Some(ret) = &fun.ret {
            let v = self
                .eval(ret, &frame)
                .with_context(|| format!("in {name}"))?;
            expect(&v, result.as_deref().unwrap()).with_context(|| format!("{name} return"))?;
            Ok(Some(v))
        } else {
            Ok(None)
        }
    }
    fn insert(&mut self, line: usize, v: Constant) -> Result<()> {
        let value = v.value;
        let text = match v.ty.as_str() {
            "Int" => value.integer()?.to_string(),
            "Length" => {
                value.scale(1000000000)?.integer()?;
                format!("{} mm", value.scale(1000)?.display())
            }
            "Voltage" => {
                value.scale(1000000)?.integer()?;
                format!("{} V", value.display())
            }
            "Bool" | "Scalar" => bail!(
                "{} cannot be inserted directly into a PCB declaration",
                v.ty
            ),
            ty => quantity::label(ty, value)?,
        };
        ensure!(
            !text.contains('/'),
            "non-terminating decimal at PCB boundary"
        );
        if text.starts_with('-') {
            self.token(line, "-")?
        }
        for t in text.trim_start_matches('-').split_whitespace() {
            self.token(line, t)?
        }
        Ok(())
    }
    fn run(&mut self, stmts: &[Statement], f: &mut Frame, top: bool) -> Result<()> {
        ensure!(f.depth < 32, "compile-time recursion or nesting limit");
        let mut declared = Set::new();
        for st in stmts {
            self.step()?;
            let line = st.line;
            (|| -> Result<()> {
                match &st.kind {
                    Op::Token(s) => {
                        if !f.dry {
                            self.token(line, s)?
                        }
                    }
                    Op::Scope(body) => {
                        if !f.dry {
                            self.token(line, "{")?
                        }
                        self.run(body, &mut f.child(false), false)?;
                        if !f.dry {
                            self.token(line, "}")?
                        }
                    }
                    Op::Bind(n, annotation, e) => {
                        ensure!(
                            declared.insert(n) && (!top || !f.env.contains_key(n)),
                            "duplicate binding {n}"
                        );
                        let v = self.eval(e, f)?;
                        if let Some(t) = annotation {
                            expect(&v, resolve(&f.types, t))
                                .with_context(|| format!("binding {n}"))?
                        }
                        ensure!(f.env.len() < 1024, "too many compile-time bindings");
                        f.env.insert(n.clone(), v.clone());
                        if top {
                            self.globals.insert(n.clone(), v);
                        }
                    }
                    Op::Insert(e) => {
                        let v = self.eval(e, f)?;
                        if !f.dry {
                            self.insert(line, v)?
                        }
                    }
                    Op::Index(prefix, e) => {
                        let index = self.eval(e, f)?;
                        expect(&index, "Int")?;
                        if !f.dry {
                            let n = index.value.integer()?;
                            ensure!(n >= 0, "negative identifier index");
                            self.token(line, &format!("{prefix}{n}"))?
                        }
                    }
                    Op::Assert(e, msg) => {
                        let passed = boolean(&self.eval(e, f)?)?;
                        ensure!(f.dry || passed, "compile-time assertion: {msg}")
                    }
                    Op::When(test, yes, no) => {
                        let choose = boolean(&self.eval(test, f)?)?;
                        self.run(yes, &mut f.child(!choose), false)?;
                        self.run(no, &mut f.child(choose), false)?
                    }
                    Op::For(n, a, b, body) => {
                        let (start, count) = self.range(a, b, f)?;
                        for offset in 0..count.max(1) {
                            self.step()?;
                            let mut local = f.child(count == 0);
                            let i = start + offset as i128;
                            local.env.insert(n.clone(), constant("Int", Ratio::int(i)));
                            self.run(body, &mut local, false)
                                .with_context(|| format!("for {n} = {i}"))?;
                        }
                    }
                    Op::Emit(c) => {
                        self.invoke(c, f, true)?;
                    }
                }
                Ok(())
            })()
            .with_context(|| format!("line {line}"))?
        }
        Ok(())
    }
}

fn listing(tokens: &mut [Token]) -> String {
    let mut s = String::new();
    let mut depth = 0usize;
    let mut generated = 1;
    let mut start = true;
    for tok in tokens {
        let t = tok.s.as_str();
        if t == "}" {
            depth = depth.saturating_sub(1);
            if !start {
                s.push('\n');
                generated += 1;
                start = true
            }
        }
        if start {
            s.push_str(&"    ".repeat(depth))
        } else if !matches!(t, ";" | "." | "," | ")" | ":") && !s.ends_with(['.', '(']) {
            s.push(' ')
        }
        tok.generated = generated;
        s.push_str(t);
        if t == "{" {
            depth += 1
        }
        start = matches!(t, ";" | "{" | "}");
        if start {
            s.push('\n');
            generated += 1
        }
    }
    s
}

pub(super) fn expand(mut p: Parser, label: &str, d: &mut Design) -> Result<Parser> {
    if !p.toks.iter().any(|t| {
        matches!(
            t.s.as_str(),
            "fn" | "let" | "const" | "emit" | "for" | "if" | "assert" | "$" | "["
        )
    }) {
        return Ok(p);
    }
    let mut funcs = Map::new();
    let mut rest = vec![];
    let mut depth = 0usize;
    while !p.peek().is_empty() {
        let line = p.line();
        if depth == 0 && p.eat("fn") {
            let (name, fun) = p
                .function(line)
                .with_context(|| format!("{label}:{line} in function"))?;
            ensure!(
                funcs.insert(name.clone(), fun).is_none(),
                "duplicate function {name}"
            );
        } else {
            match p.peek() {
                "{" => depth += 1,
                "}" => depth = depth.checked_sub(1).context("unmatched }")?,
                _ => {}
            }
            rest.push(p.toks[p.i].clone());
            p.i += 1
        }
    }
    ensure!(depth == 0, "unclosed block in {label}");
    rest.push(Token {
        s: "}".into(),
        line: p.line(),
        generated: 0,
    });
    let mut parser = Parser {
        toks: rest,
        i: 0,
        whole: false,
    };
    let body = parser
        .block(0)
        .with_context(|| format!("{label}:{}", parser.line()))?;
    let mut m = Machine {
        funcs: &funcs,
        globals: d.constants.clone(),
        out: vec![],
        fuel: 500000,
        bytes: 8 * 1024 * 1024,
    };
    let mut root = Frame {
        env: d.constants.clone(),
        types: Map::new(),
        dry: false,
        depth: 0,
    };
    m.run(&body, &mut root, true)
        .context(format!("evaluating {label}"))?;
    // Validate unused functions as well. Type variables are symbolic, so
    // returning a specific voltage from a function promising T is rejected.
    for (name, fun) in &funcs {
        let mut f = Frame {
            env: m.globals.clone(),
            types: fun
                .generics
                .iter()
                .map(|s| (s.clone(), s.clone()))
                .collect(),
            dry: true,
            depth: 0,
        };
        for (n, t) in &fun.params {
            f.env.insert(n.clone(), constant(t, Ratio::int(0)));
        }
        (|| -> Result<()> {
            m.run(&fun.body, &mut f, false)?;
            if let Some(ret) = &fun.ret {
                let v = m.eval(ret, &f)?;
                expect(&v, fun.result.as_ref().unwrap())?
            }
            Ok(())
        })()
        .with_context(|| format!("{label}:{} checking function {name}", fun.line))?;
    }
    d.expanded.insert(label.to_string(), listing(&mut m.out));
    d.constants = m.globals;
    Ok(Parser {
        toks: m.out,
        i: 0,
        whole: false,
    })
}
