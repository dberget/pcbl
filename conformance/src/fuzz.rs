// SPDX-License-Identifier: Apache-2.0
//! Random tests. Each prints its seed, so that a failure can be made again.
use crate::{
    board,
    cases::{collect, read, Case},
    run::{compile, kicad, wait, End, Folder},
    Options,
};
use std::{
    collections::BTreeMap,
    fs,
    process::Command,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

/// xorshift64*
pub struct Dice(u64, u64);
impl Dice {
    fn new(seed: u64) -> Self {
        let mut d = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1, seed);
        (0..8).for_each(|_| {
            d.next();
        });
        d
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 8
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

struct Found {
    kind: String,
    detail: String,
    source: String,
    layout: Option<String>,
}
type Trial<'a> = dyn Fn(&mut Dice) -> Result<&'static str, Found> + Sync + 'a;

fn many(o: &Options, name: &str, trial: &Trial) -> bool {
    let seeds = AtomicU64::new(o.seed);
    let tally = Mutex::new(BTreeMap::<String, usize>::new());
    let shown = Mutex::new(BTreeMap::<String, usize>::new());
    let end = Instant::now() + Duration::from_secs(o.seconds);
    std::thread::scope(|s| {
        for _ in 0..o.jobs {
            s.spawn(|| loop {
                let seed = seeds.fetch_add(1, Ordering::Relaxed);
                if o.count
                    .map_or(Instant::now() >= end, |n| seed >= o.seed + n)
                {
                    break;
                }
                let key = match trial(&mut Dice::new(seed)) {
                    Ok(k) => k.to_string(),
                    Err(f) => {
                        let mut shown = shown.lock().unwrap();
                        let n = shown.entry(f.kind.clone()).or_insert(0);
                        *n += 1;
                        if *n <= 3 {
                            let base = format!("found-{name}-{seed}");
                            let mut text = f.source.clone();
                            if let Some(l) = &f.layout {
                                text = format!("{text}\n// --- layout ---\n{l}");
                            }
                            let _ = fs::write(format!("{base}.pcbl"), text);
                            println!(
                                "{}: {}\n    seed {seed}, saved as {base}.pcbl",
                                f.kind, f.detail
                            );
                        }
                        f.kind
                    }
                };
                *tally.lock().unwrap().entry(key).or_insert(0) += 1;
            });
        }
    });
    println!("{name}: {:?}", tally.into_inner().unwrap());
    shown.into_inner().unwrap().is_empty()
}

fn passing(o: &Options) -> Vec<Case> {
    let mut paths = vec![];
    collect(&o.cases, &mut paths);
    let all = paths.iter().filter_map(|p| read(p, &o.cases).ok());
    all.filter(|c| c.fail.is_none() && !c.later && c.name.contains(&o.only))
        .collect()
}

fn found(kind: &str, detail: impl Into<String>, source: &str, layout: Option<&str>) -> Found {
    Found {
        kind: kind.into(),
        detail: detail.into(),
        source: source.into(),
        layout: layout.map(String::from),
    }
}

pub fn all(o: &Options, kind: &str) -> bool {
    match kind {
        "garbage" => many(o, kind, &garbage(o)),
        "math" => many(o, kind, &math(o)),
        "solve" => many(o, kind, &solve(o)),
        "dense" => many(o, kind, &dense(o)),
        "duel" => match &o.opponent {
            Some(cmd) => many(o, kind, &duel(o, cmd.clone())),
            None => {
                eprintln!("duel needs --opponent COMMAND");
                false
            }
        },
        _ => {
            eprintln!("unknown fuzz test {kind}");
            false
        }
    }
}

/// Break good files in small ways. Any verdict is allowed, but no crash or hang.
fn garbage(o: &Options) -> Box<Trial<'_>> {
    let cases = passing(o);
    Box::new(move |d| {
        let c = d.pick(&cases);
        let in_layout = c.layout.is_some() && d.below(2) == 0;
        let mut t: Vec<char> = if in_layout {
            c.layout.clone().unwrap()
        } else {
            c.source.clone()
        }
        .chars()
        .collect();
        for _ in 0..1 + d.below(3) {
            let i = d.below(t.len());
            let j = (i + 1 + d.below(12)).min(t.len());
            match d.below(6) {
                0 => drop(t.drain(i..j)),
                1 => {
                    let part = t[i..j].to_vec();
                    let k = d.below(t.len());
                    t.splice(k..k, part);
                }
                2 => {
                    let s = *d.pick(&[
                        "{",
                        "}",
                        "(",
                        ")",
                        ";",
                        "\"",
                        "$(",
                        "[",
                        "]",
                        "for i in 0..9 {",
                        "-",
                        "::<",
                        "//",
                        "é",
                        "\0",
                        "99999999999999999999999",
                        "0.0000000001 mm",
                        "/ 0",
                        "emit x();",
                        "if true {",
                    ]);
                    t.splice(i..i, s.chars());
                }
                3 => t.truncate(i),
                4 => t[i] = char::from(d.below(127) as u8),
                _ => t[i..j].reverse(),
            }
            if t.is_empty() {
                break;
            }
        }
        let t: String = t.into_iter().collect();
        let (src, lay) = if in_layout {
            (c.source.clone(), Some(t))
        } else {
            (t, c.layout.clone())
        };
        let f = Folder::new();
        let r = compile(o, &f.0, "build", &src, lay.as_deref(), "out");
        match r.end {
            End::Crash(why) => Err(found(
                "crash",
                format!("{why}: {}", r.text.lines().next().unwrap_or("")),
                &src,
                lay.as_deref(),
            )),
            End::Pass => Ok("still passes"),
            End::Fail => Ok("refused"),
        }
    })
}

type Frac = (i128, i128);
fn reduced(n: i128, d: i128) -> Option<Frac> {
    let (mut a, mut b) = (n.unsigned_abs(), d.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b)
    }
    let g = i128::try_from(a).ok()?.max(1);
    (d != 0 && n.abs() < 1 << 60 && d.abs() < 1 << 60).then(|| (n / g * d.signum(), (d / g).abs()))
}

/// A random expression over whole numbers and fractions, and its exact value.
fn expression(d: &mut Dice, depth: usize) -> Option<(String, Frac)> {
    if depth == 0 || d.below(5) == 0 {
        let n = d.below(40) as i128;
        // The value of a decimal is exact too.
        return Some(if d.below(4) == 0 {
            (format!("{}.{}", n / 10, n % 10), reduced(n, 10)?)
        } else {
            (n.to_string(), (n, 1))
        });
    }
    let (a, (p, q)) = expression(d, depth - 1)?;
    let (b, (r, s)) = expression(d, depth - 1)?;
    let (op, v) = match d.below(5) {
        0 => ("+", reduced(p * s + r * q, q * s)?),
        1 => ("-", reduced(p * s - r * q, q * s)?),
        2 | 3 => ("*", reduced(p * r, q * s)?),
        _ if r != 0 => ("/", reduced(p * s, q * r)?),
        _ => return None,
    };
    if d.below(6) == 0 {
        // Both branches have the same type if both are divided by one.
        let less = p * s < r * q;
        return Some((
            format!("(if ({a}) / 1 < ({b}) / 1 {{ ({a}) / 1 }} else {{ ({b}) / 1 }})"),
            if less { (p, q) } else { (r, s) },
        ));
    }
    Some((format!("({a} {op} {b})"), v))
}

const SMALL: &str = "fab P { min_trace_width: 0.1 mm; min_clearance: 0.1 mm; min_via_drill: 0.3 mm; min_annular_ring: 0.1 mm; copper_layers: 2; }\npart H { kind: connector; pin 1: Passive; pad 1 at (0, 0) mm circle 1.6 mm drill 0.9 mm; }\nboard B 12 x 6 mm { place A: H at (3, 3) mm; place Z: H at (9, 3) mm; net N { A.1, Z.1 } route N 0.3 mm on F.Cu: A.1 -> Z.1; }\n";

/// Arithmetic at compile time against arithmetic here, both ways.
fn math(o: &Options) -> Box<Trial<'_>> {
    Box::new(move |d| {
        let units = [
            ("mm", 1_000_000i128),
            ("um", 1000),
            ("nm", 1),
            ("mil", 25400),
        ];
        let electrical = [
            ("V", "A", "W"),
            ("A", "Ohm", "V"),
            ("A", "s", "C"),
            ("W", "s", "J"),
            ("Ohm", "F", "s"),
        ];
        let (mut good, mut bad) = (String::new(), vec![]);
        while good.lines().count() < 40 {
            let depth = 1 + d.below(4);
            let Some((e, (n, m))) = expression(d, depth) else {
                continue;
            };
            let sign = if n < 0 { "0 - " } else { "" };
            let line = match d.below(4) {
                0 => {
                    let (u, v) = (d.pick(&units), d.pick(&units));
                    // e of one unit, as a fraction of another.
                    let Some((p, q)) = reduced(n * u.1, m * v.1) else {
                        continue;
                    };
                    format!(
                        "assert({e} * 1 {} == ({sign}{} / {q}) * 1 {});",
                        u.0,
                        p.abs(),
                        v.0
                    )
                }
                1 => {
                    let (a, b, c) = d.pick(&electrical);
                    format!(
                        "assert(({e} * 1 {a}) * 1 {b} == ({sign}{} / {m}) * 1 {c});",
                        n.abs()
                    )
                }
                _ => format!("assert({e} / 1 == ({sign}{} / {m}));", n.abs()),
            };
            // The same claim turned round has to fail.
            bad.push(line.replace("==", "!="));
            good += &(line + "\n");
        }
        let src = good + SMALL;
        let f = Folder::new();
        let r = compile(o, &f.0, "build", &src, None, "out");
        match r.end {
            End::Crash(why) => return Err(found("crash", why, &src, None)),
            End::Fail if r.text.contains("overflow") || r.text.contains("too deeply") => {
                return Ok("too large")
            }
            End::Fail => {
                return Err(found(
                    "a true claim is refused",
                    r.text.lines().take(5).collect::<Vec<_>>().join(" "),
                    &src,
                    None,
                ))
            }
            End::Pass => {}
        }
        let src = format!("{}\n{SMALL}", d.pick(&bad));
        let r = compile(o, &f.0, "build", &src, None, "bad");
        match r.end {
            End::Fail => Ok("right both ways"),
            End::Pass => Err(found("WRONG PASS", "a false claim passes", &src, None)),
            End::Crash(why) => Err(found("crash", why, &src, None)),
        }
    })
}

/// Random boards for the placer and router. What they accept has to keep every promise.
fn solve(o: &Options) -> Box<Trial<'_>> {
    Box::new(move |d| {
        let (w, h) = (16 + d.below(30), 12 + d.below(24));
        let layers = *d.pick(&[2, 2, 4]);
        let mut src = format!("fab P {{ min_trace_width: 0.15 mm; min_clearance: 0.2 mm; min_via_drill: 0.3 mm; min_annular_ring: 0.15 mm; copper_layers: {layers}; min_hole_spacing: 0.25 mm; min_part_spacing: 0.4 mm; }}\npart R {{ kind: resistor; body 2 x 1.2 mm; pin 1: Passive; pad 1 at (-1, 0) mm rect 1 x 1.3 mm; pin 2: Passive; pad 2 at (1, 0) mm rect 1 x 1.3 mm; }}\npart H {{ kind: connector; pin 1: Passive; pad 1 at (0, 0) mm rect 1.6 x 1.6 mm drill 0.9 mm; pin 2: Passive; pad 2 at (0, 2.54) mm circle 1.6 mm drill 0.9 mm; }}\nboard B {w} x {h} mm {{\n");
        let n = 3 + d.below(7);
        let mut checks = vec![format!("parts {n}"), "pad-gap >= 0.4".into()];
        let mut pins = vec![];
        for i in 0..n {
            let kind = if i == 0 || d.below(4) == 0 { "H" } else { "R" };
            let goal = match d.below(6) {
                0 | 1 if i > 0 => {
                    let (j, mm) = (d.below(i), 3 + d.below(9));
                    let pin = 1 + d.below(2);
                    checks.push(format!("distance U{i} U{j}.{pin} <= {mm}"));
                    format!("near U{j}.{pin} within {mm} mm")
                }
                2 if i > 1 => {
                    let (a, b) = (format!("U{}.1", d.below(i)), format!("U{}.2", d.below(i)));
                    checks.push(format!("on-line U{i} {a} {b}"));
                    format!("between {a} and {b}")
                }
                3 => format!("on edge.{}", d.pick(&["left", "right", "top", "bottom"])),
                _ => "auto".into(),
            };
            let turn = if d.below(3) == 0 {
                let t = d.below(4) * 90;
                checks.push(format!("turn U{i} {t}"));
                format!(" rotate {t}")
            } else {
                String::new()
            };
            src += &format!("    place U{i}: {kind} {goal}{turn};\n");
            pins.extend([format!("U{i}.1"), format!("U{i}.2")]);
        }
        for i in (1..pins.len()).rev() {
            let j = d.below(i + 1);
            pins.swap(i, j);
        }
        let (mut k, mut routes) = (0, String::new());
        while pins.len() >= 2 {
            let take = (2 + d.below(3)).min(pins.len());
            let mine: Vec<String> = pins.drain(..take).collect();
            src += &format!("    net N{k} {{ {} }}\n", mine.join(", "));
            mine.iter()
                .for_each(|p| checks.push(format!("net {p} N{k}")));
            if d.below(2) == 0 {
                let (vias, width) = (d.below(5), d.pick(&["0.2", "0.3", "0.5"]));
                routes += &format!(
                    "    route N{k} {{ width: {width} mm; max_vias: {vias}; prefer: {}; }}\n",
                    d.pick(&["F.Cu", "B.Cu"])
                );
                checks.push(format!("vias N{k} <= {vias}"));
                checks.push(format!("width N{k} >= {width}"));
            }
            k += 1;
        }
        for p in pins {
            src += &format!("    unused {p}: \"left over\";\n");
        }
        src += &(routes + "    route all {}\n}\n");
        judge(o, d.1, &src, &checks)
    })
}

/// Build the board, and measure whatever the compiler accepts.
fn judge(o: &Options, seed: u64, src: &str, checks: &[String]) -> Result<&'static str, Found> {
    let head = String::from("// expect: pass\n")
        + &checks
            .iter()
            .map(|c| format!("// check: {c}\n"))
            .collect::<String>();
    if let Some(dir) = &o.keep {
        let _ = fs::create_dir_all(dir);
        let _ = fs::write(dir.join(format!("{}.pcbl", seed)), format!("{head}{src}"));
    }
    let f = Folder::new();
    let start = Instant::now();
    let r = compile(o, &f.0, "build", src, None, "out");
    match r.end {
        End::Crash(why) => return Err(found("crash", why, src, None)),
        End::Fail => {
            return Ok(if start.elapsed() > Duration::from_secs(5) {
                "gave up slowly"
            } else if r.text.contains("cannot route") {
                "no way for a track"
            } else if r.text.contains("no fit for") || r.text.contains("no point on") {
                "no room for a part"
            } else {
                "refused"
            })
        }
        End::Pass => {}
    }
    let pcb = f.0.join("out/board.kicad_pcb");
    let text = fs::read_to_string(&pcb).unwrap_or_default();
    let judged = board::read(&text).and_then(|b| checks.iter().try_for_each(|c| b.check(c)));
    if let Err(e) = judged {
        return Err(found("BROKEN PROMISE", e, &(head + src), None));
    }
    if let Some(cli) = &o.kicad {
        match kicad(cli, &f.0, &pcb, src) {
            Ok(v) if v.is_empty() => {}
            Ok(v) => return Err(found("KiCad objects", v.join(" "), &(head + src), None)),
            Err(e) => return Err(found("KiCad did not run", e, &(head + src), None)),
        }
    }
    Ok("solved")
}

/// Chips and small parts at fixed places with little room between them, for the router.
fn dense(o: &Options) -> Box<Trial<'_>> {
    Box::new(move |d| {
        let (cols, rows) = (2 + d.below(4), 1 + d.below(3));
        let layers = *d.pick(&[2, 2, 2, 4]);
        let mut src = format!("fab P {{ min_trace_width: 0.16 mm; min_clearance: 0.16 mm; min_via_drill: 0.3 mm; min_annular_ring: 0.15 mm; copper_layers: {layers}; min_hole_spacing: 0.3 mm; min_part_spacing: 0.25 mm; }}\npart R {{ kind: resistor; body 1.6 x 0.8 mm; pin 1: Passive; pad 1 at (-0.8, 0) mm rect 0.8 x 0.95 mm; pin 2: Passive; pad 2 at (0.8, 0) mm rect 0.8 x 0.95 mm; }}\npart U {{ kind: ic; body 3.9 x 8.65 mm;");
        for i in 0..14 {
            let (x, y) = if i < 7 {
                ("-2.475", 381 - 127 * i as i64)
            } else {
                ("2.475", 127 * (i as i64 - 7) - 381)
            };
            src += &format!(
                " pin {0}: Passive; pad {0} at ({x}, {1}) mm rect 1.95 x 0.6 mm;",
                i + 1,
                board_mm(-y)
            );
        }
        let (w, h) = (cols * 8 + 1, rows * 11 + 1);
        src += &format!(" }}\nboard B {w} x {h} mm {{\n");
        let (mut pins, mut parts) = (vec![], 0);
        for c in 0..cols {
            for r in 0..rows {
                let (x, y) = (450 + 800 * c as i64, 600 + 1100 * r as i64);
                let mut put = |kind: &str, x: i64, y: i64, turn: usize, n: usize| {
                    src += &format!(
                        "    place P{parts}: {kind} at ({}, {}) mm rotate {turn};\n",
                        board_mm(x),
                        board_mm(y)
                    );
                    pins.extend((1..=n).map(|k| (format!("P{parts}.{k}"), x, y)));
                    parts += 1;
                };
                if (c + r) % 2 == 0 {
                    put("U", x, y, 180 * d.below(2), 14);
                } else {
                    for k in 0..8 {
                        let (dx, dy) = (k % 2 * 400 - 200, k / 2 * 270 - 405);
                        if d.below(5) > 0 {
                            put("R", x + dx, y + dy, 90 * d.below(4), 2);
                        }
                    }
                }
            }
        }
        let mut checks = vec![format!("parts {parts}")];
        for i in (1..pins.len()).rev() {
            let j = d.below(i + 1);
            pins.swap(i, j);
        }
        let mut k = 0;
        while pins.len() >= 2 {
            // Two supplies all over the board. The rest mostly joins neighbours.
            let (take, look) = if k < 2 {
                (pins.len() / (8 - k), 1)
            } else {
                (1 + d.below(5) / 3, 6)
            };
            let (first, x, y) = pins.pop().unwrap();
            let mut mine = vec![first];
            for _ in 0..take.max(1) {
                let n = pins.len();
                let near = (n.saturating_sub(look)..n)
                    .min_by_key(|&i| (pins[i].1 - x).abs() + (pins[i].2 - y).abs());
                let Some(i) = near else { break };
                mine.push(pins.remove(i).0);
            }
            src += &format!("    net N{k} {{ {} }}\n", mine.join(", "));
            mine.iter()
                .for_each(|p| checks.push(format!("net {p} N{k}")));
            k += 1;
        }
        for (p, ..) in pins {
            src += &format!("    unused {p}: \"left over\";\n");
        }
        src += "    route all { width: 0.2 mm; max_vias: 12; }\n}\n";
        judge(o, d.1, &src, &checks)
    })
}

/// Hundredths of a millimetre, as text.
fn board_mm(v: i64) -> String {
    let sign = if v < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", v.abs() / 100, v.abs() % 100)
}

/// The text with one number a little larger or smaller, and its line.
fn nudged(d: &mut Dice, t: &str) -> Option<(String, String)> {
    let b = t.as_bytes();
    let (mut spots, mut i, mut comment) = (vec![], 0, false);
    while i < b.len() {
        comment = b[i] != b'\n' && (comment || b[i..].starts_with(b"//"));
        let before = if i == 0 { b' ' } else { b[i - 1] };
        // Not in a comment, and not part of a name.
        if !comment
            && b[i].is_ascii_digit()
            && !before.is_ascii_alphanumeric()
            && before != b'_'
            && before != b'.'
        {
            let s = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1
            }
            if i == b.len() || !b[i].is_ascii_alphabetic() {
                spots.push((s, i))
            }
        } else {
            i += 1
        }
    }
    if spots.is_empty() {
        return None;
    }
    let &(s, e) = d.pick(&spots);
    let v = board::nm(&t[s..e])?;
    let step = *d.pick(&[
        1i64, 1000, 50_000, 100_000, 200_000, 500_000, 1_000_000, 3_000_000,
    ]);
    let v = if d.below(2) == 0 { v + step } else { v - step };
    if v < 0 {
        return None;
    }
    let new = format!("{}.{:06}", v / 1_000_000, v % 1_000_000);
    let new = new.trim_end_matches('0').trim_end_matches('.');
    let changed = format!("{}{new}{}", &t[..s], &t[e..]);
    let start = changed[..s].rfind('\n').map_or(0, |k| k + 1);
    let line = changed[start..]
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    Some((changed, line))
}

/// The text with a line gone, twice or elsewhere, or one word in place of another.
fn reworded(d: &mut Dice, t: &str) -> Option<(String, String)> {
    let mut lines: Vec<String> = t.lines().map(String::from).collect();
    let real: Vec<usize> = (0..lines.len())
        .filter(|&i| !lines[i].trim().is_empty() && !lines[i].trim().starts_with("//"))
        .collect();
    if real.is_empty() {
        return None;
    }
    let (i, j) = (*d.pick(&real), *d.pick(&real));
    let said = match d.below(5) {
        0 => format!("without: {}", lines.remove(i).trim()),
        1 => {
            lines.insert(i, lines[i].clone());
            format!("twice: {}", lines[i].trim())
        }
        2 => {
            lines.swap(i, j);
            format!("swapped: {} <> {}", lines[i].trim(), lines[j].trim())
        }
        _ => {
            // Take the word from a like place, so that it often still means something.
            let words = |l: &str| -> Vec<(usize, usize)> {
                let l = l.split("//").next().unwrap_or("");
                let mut out = vec![];
                let mut start = None;
                for (k, c) in l.char_indices().chain([(l.len(), ' ')]) {
                    let part = c.is_alphanumeric()
                        || c == '_'
                        || c == '.'
                        || c == '<'
                        || c == '>'
                        || c == '='
                        || c == '!'
                        || c == '&'
                        || c == '|';
                    match (part, start) {
                        (true, None) => start = Some(k),
                        (false, Some(s)) => {
                            out.push((s, k));
                            start = None
                        }
                        _ => {}
                    }
                }
                out
            };
            let (a, b) = (words(&lines[i]), words(&lines[j]));
            if a.is_empty() || b.is_empty() {
                return None;
            }
            let (&(s, e), &(p, q)) = (d.pick(&a), d.pick(&b));
            let new = lines[j][p..q].to_string();
            if lines[i][s..e] == new {
                return None;
            }
            lines[i].replace_range(s..e, &new);
            lines[i].trim().to_string()
        }
    };
    Some((lines.join("\n") + "\n", said))
}

/// Change something small and ask two compilers. The opponent gets SOURCE [--layout LAYOUT] --out DIR.
fn duel(o: &Options, opponent: String) -> Box<Trial<'_>> {
    let cases: Vec<Case> = passing(o)
        .into_iter()
        .filter(|c| {
            !c.source.contains("$(") && !c.name.contains("program") && !c.name.contains("solver")
        })
        .collect();
    Box::new(move |d| {
        let c = d.pick(&cases);
        let in_layout = c.layout.is_some() && d.below(2) == 0;
        let t = if in_layout {
            c.layout.as_ref().unwrap()
        } else {
            &c.source
        };
        let Some((changed, line)) = (if d.below(2) == 0 {
            nudged(d, t)
        } else {
            reworded(d, t)
        }) else {
            return Ok("nothing to change");
        };
        let (src, lay) = if in_layout {
            (c.source.clone(), Some(changed))
        } else {
            (changed, c.layout.clone())
        };
        let f = Folder::new();
        let mine = compile(o, &f.0, "build", &src, lay.as_deref(), "out");
        let mut words = opponent.split_whitespace();
        let mut cmd = Command::new(words.next().unwrap_or("false"));
        cmd.args(words).arg(f.0.join("board.pcbl"));
        if lay.is_some() {
            cmd.arg("--layout").arg(f.0.join("layout.pcbl"));
        }
        cmd.arg("--out").arg(f.0.join("theirs"));
        let (code, said) = wait(cmd, &f.0, "theirs");
        let text = |t: &str| {
            t.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(170)
                .collect::<String>()
        };
        match (mine.end, code) {
            (End::Crash(why), _) => Err(found("crash", why, &src, lay.as_deref())),
            (_, None) => Ok("the opponent did not finish"),
            (End::Pass, Some(0)) => Ok("both pass"),
            (End::Fail, Some(1..)) => Ok("both refuse"),
            (End::Pass, _) => {
                let why = text(
                    said.lines()
                        .find(|l| l.contains(".pcbl:") || l.contains("rror"))
                        .unwrap_or(&said),
                );
                // An order that only one of them asks for is no mistake.
                if [
                    "not placed yet",
                    "is placed above",
                    "is defined above",
                    "unknown part",
                    "unknown net class",
                ]
                .iter()
                .any(|w| why.contains(w))
                {
                    return Ok("passes in any order");
                }
                // Three of each reason are shown, so tell reasons apart by their plain words.
                let plain: Vec<&str> = why
                    .split_whitespace()
                    .filter(|w| w.len() > 2 && w.chars().all(|c| c.is_ascii_lowercase()))
                    .take(7)
                    .collect();
                Err(found(
                    &format!("PASSES ALONE, {}", plain.join(" ")),
                    format!("{} · {line} · opponent: {why}", c.name),
                    &src,
                    lay.as_deref(),
                ))
            }
            (End::Fail, _) => Err(found(
                "refuses alone",
                format!("{} · {line} · {}", c.name, text(&mine.text)),
                &src,
                lay.as_deref(),
            )),
        }
    })
}
