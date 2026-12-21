// SPDX-License-Identifier: Apache-2.0
//! Board files with the expected outcome in their first comments.
//!
//!     // expect: pass                      or: // expect: fail some text | other text
//!     // also: more text                    a second mistake that has to be told at once
//!     // check: parts 8                    what the finished board has to be like
//!     // same as: other.pcbl                 the same copper as another case
//!     // --- layout ---                    what follows is the separate layout
//!
//! In a folder called later, a case that is refused is not a failure yet.
use crate::{
    board,
    run::{compile, drc, kicad, End, Folder},
    Options,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub struct Case {
    pub name: String,
    pub path: PathBuf,
    pub later: bool,
    pub fail: Option<Vec<String>>,
    pub checks: Vec<String>,
    pub also: Vec<String>,
    pub same: Option<String>,
    pub source: String,
    pub layout: Option<String>,
}

const SPLIT: &str = "// --- layout ---\n";

pub fn read(path: &Path, root: &Path) -> Result<Case, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let (mut fail, mut expected, mut checks, mut same, mut also) =
        (None, false, vec![], None, vec![]);
    for line in text.lines().take_while(|l| l.starts_with("//")) {
        let line = line[2..].trim();
        if let Some(v) = line.strip_prefix("expect:") {
            expected = true;
            let v = v.trim();
            if v != "pass" {
                let v = v.strip_prefix("fail").ok_or("expect: pass or fail")?;
                fail = Some(
                    v.split('|')
                        .map(|s| s.trim().to_lowercase())
                        .filter(|s| !s.is_empty())
                        .collect(),
                );
            }
        } else if let Some(v) = line.strip_prefix("check:") {
            checks.push(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("also:") {
            also.push(v.trim().to_lowercase());
        } else if let Some(v) = line.strip_prefix("same as:") {
            same = Some(v.trim().to_string());
        }
    }
    if !expected {
        return Err("no // expect: line".into());
    }
    let (source, layout) = match text.split_once(SPLIT) {
        Some((a, b)) => (a.to_string(), Some(b.to_string())),
        None => (text, None),
    };
    let name = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned();
    let later = name.split('/').any(|p| p == "later");
    Ok(Case {
        name,
        path: path.into(),
        later,
        fail,
        checks,
        also,
        same,
        source,
        layout,
    })
}

pub fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out)
        } else if p.extension().is_some_and(|e| e == "pcbl") {
            out.push(p)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Verdict {
    WrongPass,
    Crash,
    WrongFail,
    BadBoard,
    OtherReason,
    NotYet,
    Ready,
    Fine,
}
use Verdict::*;

fn first(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(230).collect()
}

/// Build a changed source and compare its copper with the case's own.
fn alike(
    o: &Options,
    c: &Case,
    what: &str,
    source: &str,
    layout: Option<&str>,
    copper: &[String],
) -> Result<(), String> {
    let f = Folder::new();
    let r = compile(o, &f.0, "build", source, layout, "out");
    if r.end != End::Pass {
        return Err(format!("{what}: {}", first(&r.text)));
    }
    let b = board::read(
        &fs::read_to_string(f.0.join("out/board.kicad_pcb")).map_err(|e| e.to_string())?,
    )?;
    let other = b.copper();
    if other != copper {
        let odd = copper
            .iter()
            .find(|x| !other.contains(x))
            .or(other.iter().find(|x| !copper.contains(x)));
        return Err(format!(
            "{} differs from {what}, such as {}",
            c.name,
            odd.map_or("", |s| s)
        ));
    }
    Ok(())
}

/// The same text with other spacing and a comment on every line.
fn noisy(text: &str) -> String {
    text.lines()
        .map(|l| {
            if l.contains('"') || l.contains("//") {
                format!("{l}\n")
            } else {
                format!("  {}   // same }} ; {{\n\n", l.replace(", ", ",   "))
            }
        })
        .collect()
}

fn judge(o: &Options, c: &Case) -> (Verdict, String) {
    let f = Folder::new();
    let r = compile(o, &f.0, "build", &c.source, c.layout.as_deref(), "out");
    match (&r.end, &c.fail) {
        (End::Crash(why), _) => return (Crash, format!("{why}: {}", first(&r.text))),
        (End::Pass, Some(_)) => return (WrongPass, "it passes, and should not".into()),
        (End::Fail, None) => return (if c.later { NotYet } else { WrongFail }, first(&r.text)),
        (End::Fail, Some(texts)) => {
            let said = r.text.to_lowercase();
            if let Some(lost) = c.also.iter().find(|t| !said.contains(t.as_str())) {
                return (
                    BadBoard,
                    format!(
                        "a second mistake is not told: {lost}. It says: {}",
                        first(&r.text)
                    ),
                );
            }
            if texts.is_empty() || texts.iter().any(|t| said.contains(t.as_str())) {
                return (if c.later { Ready } else { Fine }, String::new());
            }
            return (if c.later { NotYet } else { OtherReason }, first(&r.text));
        }
        (End::Pass, None) => {}
    }
    let done = || -> Result<(), String> {
        let pcb = f.0.join("out/board.kicad_pcb");
        let b = board::read(&fs::read_to_string(&pcb).map_err(|_| "no board.kicad_pcb")?)?;
        for claim in &c.checks {
            b.check(claim)?;
        }
        let copper = b.copper();
        if let Some(other) = &c.same {
            let p = c.path.with_file_name(other);
            let d = read(&p, Path::new(""))?;
            alike(o, c, other, &d.source, d.layout.as_deref(), &copper)?;
        }
        alike(
            o,
            c,
            "itself with other spacing and comments",
            &noisy(&c.source),
            c.layout.as_deref().map(noisy).as_deref(),
            &copper,
        )?;
        let again = compile(o, &f.0, "replay", &c.source, c.layout.as_deref(), "out");
        if again.end != End::Pass {
            return Err(format!("replay: {}", first(&again.text)));
        }
        // What the compiler prints as the expanded design has to be that design.
        let e = Folder::new();
        let x = compile(o, &e.0, "expand", &c.source, c.layout.as_deref(), "");
        if x.end != End::Pass {
            return Err(format!("expand: {}", first(&x.text)));
        }
        match &c.layout {
            None => alike(o, c, "its expanded form", &x.text, None, &copper)?,
            Some(_) => alike(o, c, "its expanded form", &c.source, Some(&x.text), &copper)?,
        }
        if let Some(cli) = &o.kicad {
            if !pcb.with_extension("kicad_pro").exists() {
                return Err("no board.kicad_pro".into());
            }
            // First with the compiler's settings, then with the test's own.
            for (whose, found) in [
                ("the board's settings", drc(cli, &f.0, &pcb)?),
                ("the test's settings", kicad(cli, &f.0, &pcb, &c.source)?),
            ] {
                if !found.is_empty() {
                    let mut n = BTreeMap::new();
                    found.iter().for_each(|k| *n.entry(k).or_insert(0) += 1);
                    return Err(format!("KiCad finds {n:?} with {whose}"));
                }
            }
        }
        Ok(())
    };
    match done() {
        Ok(()) => (if c.later { Ready } else { Fine }, String::new()),
        Err(e) => (BadBoard, e),
    }
}

pub fn all(o: &Options) -> bool {
    let mut paths = vec![];
    collect(&o.cases, &mut paths);
    let mut cases = vec![];
    for p in paths {
        match read(&p, &o.cases) {
            Ok(c) if c.name.contains(&o.only) => cases.push(c),
            Ok(_) => {}
            Err(e) => {
                eprintln!("{}: {e}", p.display());
                return false;
            }
        }
    }
    if cases.is_empty() {
        eprintln!("no cases in {}", o.cases.display());
        return false;
    }
    let next = Mutex::new(cases.iter());
    let results = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..o.jobs {
            s.spawn(|| loop {
                let Some(c) = next.lock().unwrap().next() else {
                    break;
                };
                let (v, why) = judge(o, c);
                results.lock().unwrap().push((v, c.name.clone(), why));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort();
    let mut good = true;
    for (v, title, bad) in [
        (WrongPass, "PASSES AND SHOULD NOT", true),
        (Crash, "CRASHES", true),
        (WrongFail, "Is refused and should pass", true),
        (
            BadBoard,
            "The outcome is right, but the board or the message is not",
            true,
        ),
        (OtherReason, "Is refused, but for another reason", false),
        (Ready, "Works now, so move it out of later/", false),
        (NotYet, "Not yet", false),
    ] {
        let found: Vec<_> = results.iter().filter(|r| r.0 == v).collect();
        if found.is_empty() {
            continue;
        }
        good &= !bad;
        println!("\n{title}: {}", found.len());
        for (_, name, why) in found {
            println!(
                "  {name}{}{why}",
                if why.is_empty() { "" } else { "\n      " }
            );
        }
    }
    let fine = results.iter().filter(|r| r.0 == Fine).count();
    println!("\n{fine} of {} cases are as expected", results.len());
    good
}
