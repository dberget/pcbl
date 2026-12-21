// SPDX-License-Identifier: Apache-2.0
//! Runs compiled firmware on a board that pcbl has built.
use pcbl_sim::{json, live, load, page, script, sim};
use std::{fs, path::PathBuf, process::exit};

fn usage() -> String {
    format!(
        "pcbl-sim BOARD_DIR --firmware FILE [--script FILE] [--ms N] [--page FILE.html]
pcbl-sim BOARD_DIR --firmware FILE --live FILE.html --wasm PCBL_SIM.wasm

BOARD_DIR is what pcbl build wrote. FILE is .elf or .hex for an ATtiny1614.
Without a script it runs for N ms, 1000 if not given. Lines of a script:
{}

Exit code 0 if all went as expected, 1 if not, 2 if it could not run.",
        script::HELP
    )
}
fn main() {
    match run() {
        Ok(true) => {}
        Ok(false) => exit(1),
        Err(e) => {
            eprintln!("{e}");
            exit(2)
        }
    }
}
fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut firmware, mut script, mut ms, mut page) = (None, None, None, 1000u64, None);
    let (mut play, mut wasm) = (None, None);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--help" | "-h" => {
                println!("{}", usage());
                return Ok(true);
            }
            "--firmware" => firmware = Some(PathBuf::from(value()?)),
            "--script" => script = Some(PathBuf::from(value()?)),
            "--page" => page = Some(PathBuf::from(value()?)),
            "--live" => play = Some(PathBuf::from(value()?)),
            "--wasm" => wasm = Some(PathBuf::from(value()?)),
            "--ms" => {
                ms = value()?
                    .parse()
                    .ok()
                    .filter(|n| *n <= 3_600_000)
                    .ok_or("--ms needs a number up to an hour")?
            }
            _ if dir.is_none() && !a.starts_with('-') => dir = Some(PathBuf::from(a)),
            _ => return Err(format!("{a} is unknown\n\n{}", usage())),
        }
    }
    let (Some(dir), Some(firmware)) = (dir, firmware) else {
        return Err(usage());
    };
    let read = |p: &PathBuf| fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let text = |p: &PathBuf| {
        String::from_utf8(read(p)?).map_err(|_| format!("{} is not text", p.display()))
    };
    let net = json::parse(&text(&dir.join("board.net.json"))?)?;
    let html = text(&dir.join("board.html")).unwrap_or_default();
    let order = html
        .split_once("<!--order-->")
        .and_then(|(_, r)| r.split_once("<!--/order-->"))
        .map_or("", |x| x.0);
    if let Some(p) = play {
        let wasm =
            wasm.ok_or("--live needs --wasm with the simulator for browsers, see README.md")?;
        let svg = text(&dir.join("board.svg"))?;
        let net = text(&dir.join("board.net.json"))?;
        let page = live::page(&net, &read(&firmware)?, &svg, &read(&wasm)?, order)?;
        fs::write(&p, page).map_err(|e| format!("{}: {e}", p.display()))?;
        println!("{}", p.display());
        return Ok(true);
    }
    let image =
        load::read(&read(&firmware)?).map_err(|e| format!("{}: {e}", firmware.display()))?;
    let mut sim = sim::Sim::new(&net, image)?;
    let failed = match &script {
        Some(p) => script::run(&mut sim, &text(p)?).map_err(|e| format!("{}: {e}", p.display()))?,
        None => {
            sim.run(ms * 1_000_000);
            0
        }
    };
    sim.finish();
    let names = sim.led_names();
    if names.len() > 12 {
        let used = names.iter().filter(|n| sim.led(n).unwrap().1 > 0).count();
        println!("{used} of {} LEDs were lit", names.len())
    } else {
        for name in names {
            let (lit, n, amps) = sim.led(name).unwrap();
            let now = if lit {
                format!("on with {:.2} mA", amps * 1e3)
            } else {
                "off".into()
            };
            println!("{name}: lit {n} times, now {now}")
        }
    }
    if let Some(p) = page {
        let svg = text(&dir.join("board.svg"))?;
        fs::write(&p, page::write(&sim, &svg, order))
            .map_err(|e| format!("{}: {e}", p.display()))?;
        println!("{}", p.display())
    }
    println!(
        "{:.3} s of board time, {} cycles, {} measurements · {}",
        sim.now as f64 / 1e9,
        sim.cycles,
        sim.measured(),
        match (failed, sim.problems.len()) {
            (0, 0) => "all as expected".to_string(),
            (f, p) => format!("{f} expectations failed, {p} problems"),
        }
    );
    for p in sim.problems.keys() {
        println!("  {p}")
    }
    Ok(failed == 0 && sim.problems.is_empty())
}
