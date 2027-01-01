// SPDX-License-Identifier: Apache-2.0
mod area;
mod board;
mod bracket;
mod case;
mod diagnostics;
mod electrical;
mod explain;
mod export;
mod firmware;
mod freeze;
mod geometry;
mod gerber;
mod import;
mod intent;
mod kicad;
mod lang;
mod order;
mod place;
mod pool;
mod power;
mod product;
mod proof;
mod route;
mod selftest;
mod solid;
mod strength;
mod sweep;
mod untangle;
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const USAGE: &str = "PCBL — native board compiler
  pcbl expand SOURCE.pcbl [--layout LAYOUT.pcbl]
  pcbl build SOURCE.pcbl [--layout LAYOUT.pcbl] --out NEW_DIR
  pcbl replay SOURCE.pcbl [--layout LAYOUT.pcbl] --out EXISTING_DIR
  pcbl part [SYMBOL] [--footprint LIBRARY:NAME] [--as NAME] [--symbols DIR] [--footprints DIR]
  pcbl freeze SOURCE.pcbl [--layout LAYOUT.pcbl]
  pcbl import BOARD.kicad_pcb [--as NAME]

SOURCE can also be a product: several boards, and the cables between them.
Build verifies normalized copper before publishing the board, preview and proof files.
Part prints a part from KiCad's libraries. A footprint alone gives pins without names.
Freeze prints the file with the layout, with each place and track that the compiler chose.
Import prints a KiCad board as PCBL, or says what on it PCBL cannot say.
Replay recompiles the sources, compares all artifacts and reruns the Rattle checker.";

/// KiCad rewrites this file when it opens the board, so replay does not compare it.
const PROJECT: &str = "board.kicad_pro";

/// Place the parts, choose the pins and draw the tracks, which it returns.
fn settle(
    d: &mut lang::Design,
    pools: &pool::Pools,
    variant: usize,
) -> Result<Vec<board::Feature>> {
    place::solve(d, variant)?;
    pools.solve(d)?;
    let mut b = board::elaborate(d)?;
    if !d.top.routes.is_empty() {
        geometry::physical(&b)?;
    }
    let start = b.features.len();
    route::solve(&mut b)?;
    Ok(b.features.split_off(start))
}

/// A board that is ready to be written and checked.
struct Made {
    summary: String,
    files: proof::Files,
    notes: proof::Notes,
    design: lang::Design,
    copper: Vec<board::Feature>,
}

fn compile(src: &str, layout: Option<&str>) -> Result<Made> {
    let mut d = lang::parse(src, layout)?;
    ensure!(d.size.0 > 0, "a circuit needs --layout");
    let pools = pool::find(&d)?;
    pools.start(&mut d)?;
    let asked = d.clone();
    let tracks = settle(&mut d, &pools, 0).or_else(|e| {
        // Maybe the tracks fit, or the distances are right, if the parts are elsewhere.
        let elsewhere = route::gave_up(&e) || place::misplaced(&e);
        ensure!(!asked.top.intents.is_empty() && elsewhere, e);
        for v in 1..=place::VARIANTS {
            let mut other = asked.clone();
            if let Ok(tracks) = settle(&mut other, &pools, v) {
                d = other;
                return Ok(tracks);
            }
        }
        Err(e)
    })?;
    let mut b = board::elaborate(&d)?;
    let start = b.features.len();
    b.features.extend(tracks);
    let plan = route::plan(&b, start);
    geometry::physical(&b)?;
    geometry::fill(&mut b)?;
    if !b.pours.is_empty() {
        geometry::physical(&b)?;
    }
    // What to say if the checker refuses, in the words of the source.
    let notes = proof::Notes::from([
        ("TPC1", explain::told(explain::conflicts(&b)?)),
        ("TPD1", explain::told(explain::thin(&b))),
    ]);
    let mut files = proof::Files::new();
    proof::prepare(&b, &mut files, src, layout, plan, start)?;
    for (input, text) in &d.expanded {
        files.insert(format!("{input}.expanded.pcbl"), text.clone());
    }
    for (ty, value) in d.buys.keys() {
        ensure!(
            b.instances.iter().any(|p| p.ty == *ty && p.value == *value),
            "buy {ty} {value:?}: the board has no such part"
        )
    }
    let (factory, bom, places) = (gerber::files(&b), gerber::parts(&b), gerber::places(&b));
    let svg = export::svg(&b);
    let kicad = export::kicad(&b);
    let html = export::preview(
        &b,
        &svg,
        &files["board.ir.json"],
        files.contains_key("board.tpi"),
        &order::button(&b, &kicad, &factory, &bom, &places),
    );
    files.extend(factory);
    files.insert("board.bom.csv".into(), bom);
    files.insert("board.places.csv".into(), places);
    files.insert("board.html".into(), html);
    if let (_, Some(report)) = b.check_electrical()? {
        files.insert("board.power.csv".into(), report.table);
    }
    files.insert("board.svg".into(), svg);
    files.insert("board.kicad_pcb".into(), kicad);
    files.insert(PROJECT.into(), export::kicad_project(&b));
    files.insert("board.net.json".into(), firmware::netlist(&b));
    files.extend(firmware::headers(&b));
    files.extend(selftest::programs(&b));
    let summary = format!(
        "{} · {} components · {} nets · {} features",
        d.name,
        b.instances.len(),
        d.top.nets.len(),
        b.features.len()
    ) + &pool::told(&d);
    let copper = b.features;
    Ok(Made {
        summary,
        files,
        notes,
        copper,
        design: d,
    })
}

// Reserve the destination exclusively. Only expose the preview and export
// once the independent verifier has accepted the numeric evidence.
fn build(dir: &Path, files: &proof::Files, notes: &proof::Notes) -> Result<()> {
    fs::create_dir(dir).context("choose a new output directory in an existing folder")?;
    let mut written = vec![];
    let result = (|| {
        for proof_files in [true, false] {
            for (name, text) in files {
                if name.starts_with("board.tp") != proof_files {
                    continue;
                }
                let path = dir.join(name);
                let mut file = fs::File::create_new(&path)?;
                written.push(path);
                file.write_all(text.as_bytes())?;
            }
            if proof_files {
                proof::verify(dir, files, notes)?
            }
        }
        Ok(())
    })();
    if result.is_err() {
        for file in written {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(dir);
    }
    result
}

/// Compare a folder with what its sources give now, and check it again.
fn replay(dir: &Path, files: &proof::Files, notes: &proof::Notes) -> Result<()> {
    for (name, text) in files.iter().filter(|(name, _)| *name != PROJECT) {
        ensure!(
            fs::read(dir.join(name)).with_context(|| format!("missing {name}"))? == text.as_bytes(),
            "stale or altered artifact {name}"
        )
    }
    proof::verify(dir, files, notes)
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// All boards of a product, each in a folder of its own, and what joins them.
fn whole(path: &Path, text: &str, dir: &Path, again: bool) -> Result<()> {
    let p = lang::product::parse(text)?;
    let home = path.parent().unwrap_or(Path::new(""));
    let read = |f: &str| {
        let f = home.join(f);
        fs::read_to_string(&f).with_context(|| f.display().to_string())
    };
    let made = std::thread::scope(|s| {
        let work: Vec<_> = p
            .boards
            .iter()
            .map(|b| {
                s.spawn(|| -> Result<Made> {
                    let layout = b.layout.as_deref().map(&read).transpose()?;
                    compile(&read(&b.circuit)?, layout.as_deref())
                        .with_context(|| format!("board {}", b.name))
                })
            })
            .collect();
        work.into_iter()
            .map(|w| w.join().expect("a board made the compiler panic"))
            .collect::<Result<Vec<_>>>()
    })?;
    let mut boards = vec![];
    let mut rest = vec![];
    for (source, m) in p.boards.iter().zip(made) {
        rest.push((&source.name, m.summary, m.files, m.notes));
        boards.push((source.name.clone(), m.design, m.copper))
    }
    let joined = boards
        .iter_mut()
        .map(|(name, d, copper)| {
            let copper = std::mem::take(copper);
            let mut b = board::elaborate(d)?;
            b.features = copper;
            Ok((name.clone(), b))
        })
        .collect::<Result<_>>()?;
    let files = product::link(&p, joined)?;
    if again {
        for (name, _, files, notes) in &rest {
            replay(&dir.join(name), files, notes).with_context(|| format!("board {name}"))?
        }
        for (name, data) in &files {
            ensure!(
                fs::read(dir.join(name)).with_context(|| format!("missing {name}"))? == *data,
                "stale or altered artifact {name}"
            )
        }
    } else {
        fs::create_dir(dir).context("choose a new output directory in an existing folder")?;
        let result = (|| -> Result<()> {
            for (name, _, files, notes) in &rest {
                build(&dir.join(name), files, notes).with_context(|| format!("board {name}"))?
            }
            for (name, data) in &files {
                fs::write(dir.join(name), data)?
            }
            Ok(())
        })();
        if result.is_err() {
            // This folder is new, so all that is in it was written just now.
            let _ = fs::remove_dir_all(dir);
        }
        result?
    }
    for (name, summary, ..) in &rest {
        println!("{name}: {summary} · Rattle PASS")
    }
    for c in &p.cases {
        println!("{}: a case for {}, to print", c.name, c.board)
    }
    for c in &p.brackets {
        let holds: Vec<_> = c.fixed.iter().map(|f| f.name.as_str()).collect();
        println!(
            "{}: a bracket for {}, to print",
            c.name,
            holds.join(" and ")
        );
        for a in &c.arms {
            println!(
                "{}: an arm on {}, clear from {} to {} degrees, {}",
                a.name,
                a.on,
                a.range[0],
                a.range[1],
                strength::told(c, a, &p.things)
            )
        }
    }
    println!(
        "{} · {} · {} · voltages, levels and grounds agree\n{}",
        p.name,
        count(p.boards.len(), "board"),
        count(p.cables.len(), "cable"),
        dir.join("board.html").display()
    );
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    if matches!(mode.as_str(), "" | "--help" | "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    if mode == "part" {
        let mut a = import::Asked {
            name: None,
            alias: None,
            footprint: None,
            symbols: None,
            footprints: None,
        };
        while let Some(k) = args.next() {
            let mut value = || args.next().with_context(|| format!("{k} needs a value"));
            match k.as_str() {
                "--as" => a.alias = Some(value()?),
                "--footprint" => a.footprint = Some(value()?),
                "--symbols" => a.symbols = Some(value()?.into()),
                "--footprints" => a.footprints = Some(value()?.into()),
                _ if !k.starts_with('-') && a.name.is_none() => a.name = Some(k),
                _ => anyhow::bail!("{USAGE}"),
            }
        }
        ensure!(a.name.is_some() || a.footprint.is_some(), "{USAGE}");
        print!("{}", import::part(&a)?);
        return Ok(());
    }
    if mode == "import" {
        let file = args.next().context(USAGE)?;
        let name = match (args.next().as_deref(), args.next(), args.next()) {
            (None, None, None) => None,
            (Some("--as"), Some(n), None) => Some(n),
            _ => anyhow::bail!("{USAGE}"),
        };
        let (text, notes) = kicad::import(Path::new(&file), name).with_context(|| file.clone())?;
        print!("{text}");
        for n in notes {
            eprintln!("{n}")
        }
        return Ok(());
    }
    ensure!(
        matches!(mode.as_str(), "build" | "replay" | "expand" | "freeze"),
        "{USAGE}"
    );
    let src = args.next().context(USAGE)?;
    let mut layout = None;
    let mut out = None;
    while let Some(k) = args.next() {
        match k.as_str() {
            "--layout" if layout.is_none() => {
                layout = Some(fs::read_to_string(args.next().context(USAGE)?)?)
            }
            "--out" if out.is_none() => out = Some(PathBuf::from(args.next().context(USAGE)?)),
            _ => anyhow::bail!("{USAGE}"),
        }
    }
    if mode == "freeze" {
        ensure!(out.is_none(), "freeze writes to stdout");
        let text = fs::read_to_string(&src)?;
        print!("{}", freeze::freeze(&text, layout.as_deref()).context(src)?);
        return Ok(());
    }
    if mode == "expand" {
        ensure!(out.is_none(), "expand writes to stdout");
        let text = fs::read_to_string(&src)?;
        let d = lang::parse(&text, layout.as_deref())?;
        let (key, original) = match layout.as_deref() {
            Some(t) => ("layout", t),
            None => ("source", text.as_str()),
        };
        print!("{}", d.expanded.get(key).map_or(original, String::as_str));
        return Ok(());
    }
    let dir = out.context(USAGE)?;
    let text = fs::read_to_string(&src)?;
    if lang::product::is_product(&text) {
        ensure!(
            layout.is_none(),
            "a product names the layout of each board itself"
        );
        return whole(Path::new(&src), &text, &dir, mode == "replay").context(src);
    }
    let Made {
        summary,
        files,
        notes,
        ..
    } = compile(&text, layout.as_deref()).context(src)?;
    if mode == "build" {
        build(&dir, &files, &notes)?
    } else {
        replay(&dir, &files, &notes)?
    }
    if files.contains_key("board.tpi") {
        println!("Rattle TPI2 PASS");
    }
    println!(
        "{summary} · Rattle TPP1 TPA2 TPD1 TPC1 TPR3 PASS\n{}",
        dir.join("board.html").display()
    );
    Ok(())
}
