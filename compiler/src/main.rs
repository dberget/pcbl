// SPDX-License-Identifier: Apache-2.0
mod board;
mod diagnostics;
mod electrical;
mod explain;
mod export;
mod firmware;
mod geometry;
mod gerber;
mod import;
mod intent;
mod lang;
mod order;
mod place;
mod pool;
mod proof;
mod route;
mod selftest;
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

Build verifies normalized copper before publishing the board, preview and proof files.
Part prints a part from KiCad's libraries. A footprint alone gives pins without names.
Replay recompiles the sources, compares all artifacts and reruns the Rattle checker.";

/// KiCad rewrites this file when it opens the board, so replay does not compare it.
const PROJECT: &str = "board.kicad_pro";

fn compile(src: &str, layout: Option<&str>) -> Result<(String, proof::Files, proof::Notes)> {
    let mut d = lang::parse(src, layout)?;
    ensure!(d.size.0 > 0, "a circuit needs --layout");
    let pools = pool::find(&d)?;
    pools.start(&mut d)?;
    place::solve(&mut d)?;
    pools.solve(&mut d)?;
    let mut b = board::elaborate(&d)?;
    if !d.top.routes.is_empty() {
        geometry::physical(&b)?;
    }
    let start = b.features.len();
    route::solve(&mut b)?;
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
    files.insert("board.svg".into(), svg);
    files.insert("board.kicad_pcb".into(), kicad);
    files.insert(PROJECT.into(), export::kicad_project(&b));
    files.insert("board.net.json".into(), firmware::netlist(&b));
    files.extend(firmware::headers(&b));
    files.extend(selftest::programs(&b));
    Ok((
        format!(
            "{} · {} components · {} nets · {} features",
            d.name,
            b.instances.len(),
            d.top.nets.len(),
            b.features.len()
        ) + &pool::told(&d),
        files,
        notes,
    ))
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
    ensure!(
        matches!(mode.as_str(), "build" | "replay" | "expand"),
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
    let (summary, files, notes) =
        compile(&fs::read_to_string(&src)?, layout.as_deref()).context(src)?;
    if mode == "build" {
        build(&dir, &files, &notes)?
    } else {
        for (name, text) in files.iter().filter(|(name, _)| *name != PROJECT) {
            ensure!(
                fs::read(dir.join(name)).with_context(|| format!("missing {name}"))?
                    == text.as_bytes(),
                "stale or altered artifact {name}"
            )
        }
        proof::verify(&dir, &files, &notes)?;
    }
    if files.contains_key("board.tpi") {
        println!("Rattle TPI1 PASS");
    }
    println!(
        "{summary} · Rattle TPP1 TPA1 TPD1 TPC1 TPR2 PASS\n{}",
        dir.join("board.html").display()
    );
    Ok(())
}
