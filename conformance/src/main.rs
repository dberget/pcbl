// SPDX-License-Identifier: Apache-2.0
//! Runs board files through a compiler and compares the outcome with what each
//! file expects. It only uses the compiler's command line.
mod board;
mod cases;
mod fuzz;
mod run;

use std::path::PathBuf;

const USAGE: &str =
    "conformance --compiler PATH [--cases DIR] [--kicad CLI] [--only TEXT] [--jobs N]
conformance --compiler PATH fuzz garbage|math|solve|dense [--seconds N | --count N] [--seed N] [--keep DIR] [--kicad CLI]
conformance --compiler PATH fuzz duel --opponent COMMAND [--seconds N] [--seed N]

Exit 0 if everything is as expected, 1 if not. A board that passes and should
not is always the most serious result.";

pub struct Options {
    pub compiler: PathBuf,
    pub cases: PathBuf,
    pub kicad: Option<PathBuf>,
    pub opponent: Option<String>,
    pub only: String,
    pub jobs: usize,
    pub seconds: u64,
    pub seed: u64,
    /// This many seeds, however long they take.
    pub count: Option<u64>,
    /// Where to put the source of every board of `solve`.
    pub keep: Option<PathBuf>,
    pub words: Vec<String>,
}

fn options() -> Result<Options, String> {
    let mut o = Options {
        compiler: PathBuf::new(),
        cases: PathBuf::from("cases"),
        kicad: None,
        opponent: None,
        only: String::new(),
        jobs: std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1)),
        seconds: 30,
        seed: 1,
        count: None,
        keep: None,
        words: vec![],
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if !a.starts_with("--") {
            o.words.push(a);
            continue;
        }
        let v = args.next().ok_or(format!("{a} needs a value"))?;
        let number = || v.parse::<u64>().map_err(|_| format!("{a} needs a number"));
        match a.as_str() {
            "--compiler" => {
                o.compiler = std::fs::canonicalize(&v).map_err(|e| format!("{v}: {e}"))?
            }
            "--cases" => o.cases = v.into(),
            "--kicad" => o.kicad = Some(v.into()),
            "--opponent" => o.opponent = Some(v),
            "--only" => o.only = v,
            "--jobs" => o.jobs = number()?.max(1) as usize,
            "--seconds" => o.seconds = number()?,
            "--seed" => o.seed = number()?,
            "--count" => o.count = Some(number()?),
            "--keep" => o.keep = Some(v.into()),
            _ => return Err(format!("unknown option {a}")),
        }
    }
    if o.compiler.as_os_str().is_empty() {
        return Err("--compiler is missing".into());
    }
    Ok(o)
}

fn main() {
    let o = options().unwrap_or_else(|e| {
        eprintln!("{e}\n\n{USAGE}");
        std::process::exit(2)
    });
    let words: Vec<&str> = o.words.iter().map(String::as_str).collect();
    let good = match words[..] {
        [] => cases::all(&o),
        ["fuzz", kind] => fuzz::all(&o, kind),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2)
        }
    };
    std::process::exit(if good { 0 } else { 1 })
}
