// SPDX-License-Identifier: Apache-2.0
//! Write a part from KiCad's libraries. Only what the language can say exactly
//! is taken over. Everything else is refused, with the reason.
use crate::lang;
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

// --- S-expressions ---

#[derive(Debug, Clone)]
pub enum Node {
    Word(String),
    List(Vec<Node>),
}
use Node::*;
impl Node {
    pub fn items(&self) -> &[Node] {
        match self {
            List(v) => v,
            Word(_) => &[],
        }
    }
    pub fn word(&self) -> Option<&str> {
        match self {
            Word(s) => Some(s),
            List(_) => None,
        }
    }
    pub fn tag(&self) -> &str {
        self.items().first().and_then(Node::word).unwrap_or("")
    }
    pub fn all<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.items().iter().skip(1).filter(move |n| n.tag() == tag)
    }
    /// The words after the tag of the only child with that tag.
    pub fn one<'a>(&'a self, tag: &'a str) -> Result<Vec<&'a str>> {
        let mut found = self.all(tag);
        let (Some(n), None) = (found.next(), found.next()) else {
            bail!("{} needs exactly one {tag}", self.tag())
        };
        Ok(n.items()[1..].iter().filter_map(Node::word).collect())
    }
    pub fn at(&self, i: usize) -> &str {
        self.items().get(i).and_then(Node::word).unwrap_or("")
    }
}
/// The expression that begins at a byte, which is an opening bracket.
pub fn expression(text: &str, start: usize) -> Result<Node> {
    let s = text.as_bytes();
    let mut stack: Vec<Vec<Node>> = vec![];
    let mut i = start;
    while let Some(&c) = s.get(i) {
        i += 1;
        match c {
            b'(' => {
                ensure!(stack.len() < 128, "brackets are nested too deep");
                stack.push(vec![])
            }
            b')' => {
                let v = List(stack.pop().context("a closing bracket too many")?);
                match stack.last_mut() {
                    Some(up) => up.push(v),
                    None => return Ok(v),
                }
            }
            c if c.is_ascii_whitespace() => {}
            _ => {
                let mut word = vec![];
                if c == b'"' {
                    loop {
                        let c = *s.get(i).context("text without an end")?;
                        i += 1;
                        match c {
                            b'"' => break,
                            b'\\' => {
                                let e = *s.get(i).context("text without an end")?;
                                i += 1;
                                word.push(match e {
                                    b'n' => b'\n',
                                    b't' => b'\t',
                                    b'r' => b'\r',
                                    e => e,
                                })
                            }
                            c => word.push(c),
                        }
                    }
                } else {
                    word.push(c);
                    while let Some(&c) = s.get(i) {
                        if c.is_ascii_whitespace() || c == b'(' || c == b')' {
                            break;
                        }
                        word.push(c);
                        i += 1
                    }
                }
                let word = String::from_utf8(word).context("text is not UTF-8")?;
                stack
                    .last_mut()
                    .context("no opening bracket")?
                    .push(Word(word))
            }
        }
    }
    bail!("the file ends too early")
}

/// A decimal number as a whole number of parts of a power of ten.
pub fn scaled(s: &str, digits: usize) -> Result<i128> {
    let bad = || anyhow!("{s:?} is not a number");
    let (neg, t) = match s.strip_prefix('-') {
        Some(t) => (true, t),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let (a, b) = t.split_once('.').unwrap_or((t, ""));
    let number = |t: &str| t.bytes().all(|c| c.is_ascii_digit());
    ensure!(
        !a.is_empty() && a.len() < 11 && b.len() < 13 && number(a) && number(b),
        bad()
    );
    let b = b.trim_end_matches('0');
    ensure!(
        b.len() <= digits,
        "{s} mm is not a whole number of nanometres"
    );
    let n: i128 = format!("{a}{b:0<digits$}").parse().map_err(|_| bad())?;
    Ok(if neg { -n } else { n })
}
pub fn length(s: &str) -> Result<i64> {
    let n = scaled(s, 6)?;
    ensure!(n.abs() <= i128::from(i32::MAX), "{s} mm is too far away");
    Ok(n as i64)
}
pub fn mm(n: i64) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let n = n.abs();
    let t = format!("{sign}{}.{:06}", n / 1_000_000, n % 1_000_000);
    t.trim_end_matches('0').trim_end_matches('.').into()
}
/// Pin 2 comes before pin 10.
pub fn natural(s: &str) -> Vec<(bool, u64, String)> {
    let mut out: Vec<(bool, u64, String)> = vec![];
    for c in s.chars() {
        let digit = c.is_ascii_digit();
        match out.last_mut() {
            Some(l) if l.0 != digit => l.2.push(c),
            _ => out.push((!digit, 0, c.into())),
        }
    }
    for l in &mut out {
        if !l.0 {
            l.1 = l.2.parse().unwrap_or(u64::MAX);
            l.2.clear()
        }
    }
    out
}

// --- Libraries ---

fn walk(dir: &Path, end: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, end, out)
        } else if p.extension().is_some_and(|e| e == end) {
            out.push(p)
        }
    }
}
fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into()
}
/// Symbols by name: the library and the file that hold them.
struct Symbols(BTreeMap<String, Vec<(String, PathBuf)>>);
type Pins = Vec<(String, String, String)>;
struct Symbol {
    library: String,
    said: BTreeMap<String, String>,
    pins: Pins,
}
impl Symbols {
    fn open(root: &Path) -> Result<Self> {
        let mut files = vec![];
        walk(root, "kicad_sym", &mut files);
        let mut all: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for f in files {
            let dir = f.parent().unwrap_or(root);
            if dir.extension().is_some_and(|e| e == "kicad_symdir") {
                all.entry(stem(&f)).or_default().push((stem(dir), f));
                continue;
            }
            let text = fs::read_to_string(&f)?;
            for l in text.lines() {
                let l = l.strip_prefix('\t').or(l.strip_prefix("  ")).unwrap_or("");
                if let Some(n) = l.strip_prefix("(symbol \"") {
                    let n = n.split('"').next().unwrap_or("");
                    let n = n.rsplit(':').next().unwrap_or("");
                    all.entry(n.into()).or_default().push((stem(&f), f.clone()))
                }
            }
        }
        ensure!(!all.is_empty(), "no .kicad_sym files in {}", root.display());
        Ok(Self(all))
    }
    fn find(&self, name: &str) -> Result<(String, Node)> {
        let (wanted, short) = name.rsplit_once(':').unwrap_or(("", name));
        let found: Vec<_> = self
            .0
            .get(short)
            .into_iter()
            .flatten()
            .filter(|p| wanted.is_empty() || wanted == p.0)
            .collect();
        if found.is_empty() {
            let bare = |s: &str| -> String {
                let s = s.chars().filter(char::is_ascii_alphanumeric);
                s.collect::<String>().to_lowercase()
            };
            let near: Vec<_> = self
                .0
                .keys()
                .filter(|n| bare(n).contains(&bare(short)))
                .take(6)
                .map(String::as_str)
                .collect();
            let hint = if near.is_empty() {
                String::new()
            } else {
                format!(". Similar: {}", near.join(", "))
            };
            bail!("no symbol {name} in the library{hint}")
        }
        if found.len() > 1 {
            let all: Vec<_> = found.iter().map(|p| format!("{}:{short}", p.0)).collect();
            bail!(
                "{short} is in several libraries. Use one of {}",
                all.join(", ")
            )
        }
        let (library, file) = found[0];
        let text = fs::read_to_string(file)?;
        let key = format!("(symbol \"{short}\"");
        let full = format!("(symbol \"{library}:{short}\"");
        let at = text.find(&key).or_else(|| text.find(&full));
        let at = at.with_context(|| format!("{} has no {short}", file.display()))?;
        Ok((library.clone(), expression(&text, at)?))
    }
    fn read(&self, name: &str, depth: usize) -> Result<Symbol> {
        let (library, node) = self.find(name)?;
        let mut said: BTreeMap<_, _> = node
            .all("property")
            .map(|p| (p.at(1).to_string(), p.at(2).to_string()))
            .collect();
        let mut pins = vec![];
        for unit in std::iter::once(&node).chain(node.all("symbol")) {
            for pin in unit.all("pin") {
                let word = |tag| -> Result<String> {
                    Ok(pin.one(tag)?.first().unwrap_or(&"").to_string())
                };
                let label = word("name")?;
                for n in numbers(&word("number")?) {
                    pins.push((n, label.clone(), pin.at(1).to_string()))
                }
            }
        }
        if let Some(base) = node.all("extends").next() {
            ensure!(depth < 6, "{name} extends itself");
            let old = self.read(&format!("{library}:{}", base.at(1)), depth + 1)?;
            for (k, v) in old.said {
                said.entry(k).or_insert(v);
            }
            pins = old.pins
        }
        // Units can share a pin, such as the supply of a quad gate.
        let mut unique: BTreeMap<String, (String, String)> = BTreeMap::new();
        for (n, label, kind) in pins {
            let same = unique
                .entry(n.clone())
                .or_insert((label.clone(), kind.clone()));
            ensure!(*same == (label, kind), "{name} draws pin {n} in two ways")
        }
        let mut pins: Pins = unique.into_iter().map(|(n, (l, k))| (n, l, k)).collect();
        pins.sort_by_key(|p| natural(&p.0));
        Ok(Symbol {
            library,
            said,
            pins,
        })
    }
}
/// A pin number, or several drawn as one, as in [1,3-5].
fn numbers(text: &str) -> Vec<String> {
    let inner = text.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
    let fits =
        |t: &str| !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || "_,-".contains(c));
    let Some(inner) = inner.filter(|t| fits(t)) else {
        return vec![text.into()];
    };
    let mut out = vec![];
    for piece in inner.split(',') {
        let range = piece
            .split_once('-')
            .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)));
        match range {
            Some((a, b)) => out.extend((a..=b).map(|n| n.to_string())),
            None => out.push(piece.into()),
        }
    }
    out
}
fn footprint(root: &Path, name: &str) -> Result<(String, Node)> {
    let (library, short) = name.rsplit_once(':').unwrap_or(("", name));
    let mut files = vec![];
    if library.is_empty() {
        walk(root, "kicad_mod", &mut files);
        files.retain(|f| stem(f) == short)
    } else {
        let f = root.join(format!("{library}.pretty/{short}.kicad_mod"));
        files.extend(f.is_file().then_some(f))
    }
    match files.as_slice() {
        [f] => {
            let text = fs::read_to_string(f)?;
            let at = text.find("(footprint").or_else(|| text.find("(module"));
            let node = expression(&text, at.context("not a footprint")?)?;
            Ok((
                format!("{}:{short}", stem(f.parent().unwrap_or(root))),
                node,
            ))
        }
        [] => bail!("footprint {name} is not in the library"),
        _ => bail!("footprint {name} is in several libraries. Write Library:{short}"),
    }
}

// --- Translation ---

/// A pin's name as the language can write it, or nothing.
pub fn word(text: &str) -> String {
    let mut t = String::new();
    let mut rest = text;
    // KiCad writes a line above RESET as ~{RESET}.
    while let Some((a, b)) = rest.split_once("~{") {
        t += a;
        match b.split_once('}') {
            Some((name, after)) if !name.contains('{') => {
                t += name;
                t += "_N";
                rest = after
            }
            _ => {
                t += "~{";
                rest = b
            }
        }
    }
    t += rest;
    let mut t = t.trim().to_string();
    for (end, new) in [('-', "_N"), ('−', "_N"), ('+', "_P")] {
        if let Some(a) = t.strip_suffix(end) {
            t = format!("{a}{new}")
        }
    }
    let mut out = String::new();
    for c in t.chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '_' };
        if c != '_' || !out.ends_with('_') {
            out.push(c)
        }
    }
    let out = out.trim_matches('_');
    let reserved = [
        "Input", "Output", "drives", "accepts", "low", "high", "to", "x",
    ];
    if out.bytes().all(|c| c.is_ascii_digit()) || reserved.contains(&out) {
        return String::new();
    }
    out.into()
}
/// Lines for the pads and holes, and the numbers that have copper. On a board, the
/// angle of a pad has that of its part in it, which is `turn`. A part on the back is
/// mirrored there, from top to bottom, and has its layers swapped.
pub fn pads(node: &Node, turn: i128, back: bool) -> Result<(Vec<String>, Vec<String>)> {
    let (mut lines, mut seen) = (vec![], vec![]);
    for g in &node.items()[1..] {
        let copper = g.tag().starts_with("fp_")
            && g.all("layer")
                .next()
                .is_some_and(|l| l.at(1).ends_with(".Cu"));
        ensure!(
            g.tag() != "zone" && !copper,
            "The footprint has a {}, which a part cannot have",
            if copper { "copper drawing" } else { "zone" }
        )
    }
    for pad in node.all("pad") {
        let (number, kind, shape) = (pad.at(1), pad.at(2), pad.at(3));
        let name = if number.is_empty() {
            "a pad without a number".to_string()
        } else {
            format!("pad {number}")
        };
        let layers = pad.one("layers")?;
        let copper: BTreeSet<_> = layers.into_iter().filter(|l| l.ends_with(".Cu")).collect();
        let hole_only = kind == "np_thru_hole";
        if !hole_only && copper.is_empty() {
            // Solder paste or mask only.
            continue;
        }
        let at = pad.one("at")?;
        ensure!(at.len() == 2 || at.len() == 3, "{name} has no place");
        let angle = at.get(2).map_or(Ok(0), |a| scaled(a, 12))? - turn;
        const TURN: i128 = 90_000_000_000_000;
        ensure!(angle % TURN == 0, "{name} is at an odd angle");
        let size = pad.one("size")?;
        ensure!(size.len() == 2, "{name} has no size");
        let (mut w, mut h) = (length(size[0])?, length(size[1])?);
        if angle % (2 * TURN) != 0 {
            std::mem::swap(&mut w, &mut h)
        }
        let mut hole = 0;
        if let Some(d) = pad.all("drill").next() {
            let plain = d.items().len() == 2 && d.at(1) != "oval" && !d.at(1).is_empty();
            ensure!(plain, "{name} has a slot or an offset hole");
            hole = length(d.at(1))?
        }
        let y = length(at[1])?;
        let y = if back { -y } else { y };
        let spot = format!("({}, {}) mm", mm(length(at[0])?), mm(y));
        if hole_only {
            ensure!(shape == "circle" && w == h, "A locating hole is not round");
            lines.push(format!("hole at {spot} diameter {} mm;", mm(hole)));
            continue;
        }
        ensure!(
            !number.is_empty(),
            "The footprint has copper without a pad number"
        );
        let rect = format!("rect {} x {} mm", mm(w), mm(h));
        let mut form = match shape {
            "circle" if w == h => format!("circle {} mm", mm(w)),
            "rect" => rect,
            "oval" => format!("oval {} x {} mm", mm(w), mm(h)),
            "roundrect" if pad.all("chamfer").next().is_none() => {
                let ratio = pad.one("roundrect_rratio")?;
                let ratio = scaled(ratio.first().context("no radius")?, 12)?;
                // KiCad rounds the radius to whole nanometres itself.
                let one = 1_000_000_000_000;
                let r = (i128::from(w.min(h)) * ratio * 2 + one).div_euclid(2 * one) as i64;
                if r == 0 {
                    rect
                } else {
                    format!("roundrect {} x {} mm radius {} mm", mm(w), mm(h), mm(r))
                }
            }
            _ => bail!("{name} has the shape {shape}, which a part cannot have"),
        };
        if kind == "thru_hole" {
            write!(form, " drill {} mm", mm(hole))?
        } else if copper
            .iter()
            .eq([if back { "F.Cu" } else { "B.Cu" }].iter())
        {
            form += " back"
        } else {
            ensure!(
                copper
                    .iter()
                    .eq([if back { "B.Cu" } else { "F.Cu" }].iter()),
                "{name} is on unexpected layers"
            )
        }
        lines.push(format!("pad {number} at {spot} {form};"));
        seen.push(number.to_string())
    }
    Ok((lines, seen))
}
/// The part's outline from the fabrication drawing, as a rectangle.
pub fn body(node: &Node, back: bool) -> Result<String> {
    let fab = if back { "B.Fab" } else { "F.Fab" };
    let (mut xs, mut ys): (Vec<i64>, Vec<i64>) = (vec![], vec![]);
    let pair = |v: Vec<&str>| -> Result<(i64, i64)> {
        ensure!(v.len() == 2, "a drawing has a point without two numbers");
        Ok((length(v[0])?, length(v[1])?))
    };
    for g in &node.items()[1..] {
        if !g.all("layer").next().is_some_and(|l| l.at(1) == fab) {
            continue;
        }
        let mut add = |(x, y): (i64, i64)| {
            xs.push(x);
            ys.push(y)
        };
        match g.tag() {
            "fp_circle" => {
                let (c, e) = (pair(g.one("center")?)?, pair(g.one("end")?)?);
                let r = ((e.0 - c.0) as f64).hypot((e.1 - c.1) as f64) as i64 + 1;
                add((c.0 - r, c.1 - r));
                add((c.0 + r, c.1 + r))
            }
            "fp_poly" => {
                for p in g.all("pts").flat_map(|p| p.all("xy")) {
                    add((length(p.at(1))?, length(p.at(2))?))
                }
            }
            "fp_line" | "fp_rect" | "fp_arc" => {
                for tag in ["start", "mid", "end"] {
                    if g.all(tag).next().is_some() {
                        add(pair(g.one(tag)?)?)
                    }
                }
            }
            _ => {}
        }
    }
    let range = |v: &[i64]| Some((*v.iter().min()?, *v.iter().max()?));
    let (Some((l, r)), Some((t, b))) = (range(&xs), range(&ys)) else {
        return Ok(NO_BODY.into());
    };
    if l == r || t == b {
        return Ok(NO_BODY.into());
    }
    let (t, b) = if back { (-b, -t) } else { (t, b) };
    // An odd sum would put the center on half a nanometre, so grow by one.
    let (r, b) = (r + (l + r).rem_euclid(2), b + (t + b).rem_euclid(2));
    let (x, y) = ((l + r) / 2, (t + b) / 2);
    let place = if (x, y) == (0, 0) {
        String::new()
    } else {
        format!(" at ({}, {}) mm", mm(x), mm(y))
    };
    Ok(format!("body {} x {} mm{place};", mm(r - l), mm(b - t)))
}
const NO_BODY: &str =
    "// The library has no outline of the body, so only the pads keep their distance.";

fn line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Compile the part by itself, so that nothing unreadable is written.
fn check(text: &str) -> Result<()> {
    let blank = "fab F { min_trace_width: 1 mm; min_clearance: 1 mm; min_via_drill: 1 mm; min_annular_ring: 1 mm; copper_layers: 2; }\n";
    let source = format!("{blank}{text}circuit C {{ net N {{ U.P }} }}");
    lang::parse(&source, None)
        .map(|_| ())
        .map_err(|e| anyhow!("the part cannot be written in the language: {e:#}"))
}
/// Lines for pins, from their number, name and kind in KiCad.
pub fn pin_lines(pins: &[(String, String, String)]) -> String {
    let mut o = String::new();
    for (n, l, k) in pins {
        let mut l = word(l);
        // A name that is the number of another pin would mean both.
        if l != *n && pins.iter().any(|p| p.0 == l) {
            l += "_SIGNAL"
        }
        let l = if l.is_empty() || l == *n {
            String::new()
        } else {
            format!(" {l}")
        };
        let way = match k.as_str() {
            "input" => "Input",
            "output" | "open_collector" | "open_emitter" => "Output",
            "bidirectional" | "tri_state" => "Bidirectional",
            "power_in" | "power_out" => "Power",
            _ => "Passive",
        };
        let remark = if k == "no_connect" {
            "   // not connected inside, says the library"
        } else {
            ""
        };
        writeln!(o, "    pin {n}{l}: {way};{remark}").unwrap()
    }
    o
}
pub struct Asked {
    /// A symbol, or nothing for a footprint alone.
    pub name: Option<String>,
    pub alias: Option<String>,
    pub footprint: Option<String>,
    pub symbols: Option<PathBuf>,
    pub footprints: Option<PathBuf>,
}
fn folder(given: &Option<PathBuf>, what: &str) -> Result<PathBuf> {
    if let Some(p) = given {
        return Ok(p.clone());
    }
    let singular = what.trim_end_matches('s').to_uppercase();
    let named = (6..=12)
        .rev()
        .filter_map(|n| std::env::var_os(format!("KICAD{n}_{singular}_DIR")))
        .map(PathBuf::from);
    named
        .chain([
            Path::new("/usr/share/kicad").join(what),
            Path::new("/Applications/KiCad/KiCad.app/Contents/SharedSupport").join(what),
        ])
        .find(|p| p.is_dir())
        .with_context(|| format!("KiCad's {what} are not here. Say where, with --{what} DIR"))
}
pub fn part(a: &Asked) -> Result<String> {
    let symbol = match &a.name {
        Some(n) => Some(Symbols::open(&folder(&a.symbols, "symbols")?)?.read(n, 0)?),
        None => None,
    };
    let full = a.name.as_deref().or(a.footprint.as_deref()).unwrap_or("");
    let short = full.rsplit(':').next().unwrap_or("");
    let said = |k: &str| {
        let s = symbol.as_ref().and_then(|s| s.said.get(k));
        s.map_or("", |s| s.trim())
    };
    let package = a.footprint.clone().unwrap_or(said("Footprint").into());
    if package.is_empty() {
        let filters = line(said("ki_fp_filters")).replace(' ', ", ");
        let hint = if filters.is_empty() {
            String::new()
        } else {
            format!(" The symbol suggests {filters}.")
        };
        bail!("{short} fits several packages. Add --footprint Library:Name.{hint}")
    }
    let (package, node) = footprint(&folder(&a.footprints, "footprints")?, &package)?;
    let made = pads(&node, 0, false).and_then(|p| Ok((p, body(&node, false)?)));
    let ((lines, copper), body) =
        made.with_context(|| format!("{short} cannot be used with footprint {package}"))?;
    let alias = a.alias.clone().unwrap_or_else(|| word(short));
    ensure!(
        !alias.is_empty() && !alias.starts_with(|c: char| c.is_ascii_digit()),
        "{short} needs a name in the source. Add --as Name"
    );
    let mut pins = symbol.as_ref().map_or(vec![], |s| s.pins.clone());
    let copper: BTreeSet<_> = copper.into_iter().collect();
    let missing: Vec<_> = pins.iter().filter(|p| !copper.contains(&p.0)).collect();
    if !missing.is_empty() {
        let few: Vec<_> = missing.iter().take(5).map(|p| p.0.as_str()).collect();
        bail!("{package} has no pad for pin {} of {short}", few.join(", "))
    }
    let mut extra: Vec<_> = copper
        .iter()
        .filter(|c| pins.iter().all(|p| p.0 != **c))
        .cloned()
        .collect();
    extra.sort_by_key(|n| natural(n));
    let mut o = String::new();
    match &symbol {
        Some(s) => writeln!(
            o,
            "// {short} from KiCad's libraries: symbol {}:{short}, footprint {package}",
            s.library
        )?,
        None => writeln!(o, "// Footprint {package} from KiCad's libraries")?,
    }
    let about = ["Description", "ki_description"].map(said);
    if let Some(d) = about.iter().find(|d| !d.is_empty()) {
        writeln!(o, "// {}", line(d))?
    }
    if !matches!(said("Datasheet"), "" | "~") {
        writeln!(o, "// Datasheet: {}", line(said("Datasheet")))?
    }
    if symbol.is_some() && !extra.is_empty() {
        writeln!(
            o,
            "// Note: pad {} is not in the symbol. See the datasheet for where it goes.",
            extra.join(", ")
        )?
    }
    if pins.iter().any(|p| {
        matches!(
            p.2.as_str(),
            "input" | "output" | "power_in" | "power_out" | "bidirectional"
        )
    }) {
        o += "// KiCad has no voltages. Add drives, accepts, low and high from the datasheet.\n"
    }
    let label = if symbol.is_some() { "Pad" } else { "" };
    pins.extend(
        extra
            .into_iter()
            .map(|n| (n, label.into(), "passive".into())),
    );
    let kind = match said("Reference") {
        "D" if short.to_uppercase().contains("LED") => "led",
        "D" => "diode",
        "U" | "IC" => "ic",
        "C" => "capacitor",
        "R" | "RN" => "resistor",
        "J" | "P" => "connector",
        _ => "other",
    };
    writeln!(o, "part {alias} {{\n    kind: {kind};\n    {body}")?;
    o += &pin_lines(&pins);
    for l in lines {
        writeln!(o, "    {l}")?
    }
    o += "}\n";
    check(&o)?;
    Ok(o)
}

#[test]
fn words() {
    for (a, b) in [
        ("~{RESET}/PA0", "RESET_N_PA0"),
        ("D-", "D_N"),
        ("D+", "D_P"),
        ("3V3", "3V3"),
        ("12", ""),
        ("low", ""),
        ("~", ""),
        ("A//B", "A_B"),
    ] {
        assert_eq!(word(a), b, "{a}")
    }
    assert_eq!(numbers("[1,3-5]"), ["1", "3", "4", "5"]);
    assert_eq!(numbers("A1"), ["A1"]);
    let mut v = ["A10", "2", "A2", "10"];
    v.sort_by_key(|s| natural(s));
    assert_eq!(v, ["2", "10", "A2", "A10"]);
    assert_eq!(length("-1.27").unwrap(), -1_270_000);
    assert!(length("0.0000001").is_err());
    assert_eq!(mm(-500_000), "-0.5")
}
