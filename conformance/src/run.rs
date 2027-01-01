// SPDX-License-Identifier: Apache-2.0
//! Run the compiler in a folder of its own, with a time limit.
use crate::Options;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

pub const LIMIT: Duration = Duration::from_secs(20);
static COUNT: AtomicUsize = AtomicUsize::new(0);

pub struct Folder(pub PathBuf);
impl Folder {
    pub fn new() -> Self {
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pcbl-conf-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).expect("temporary folder");
        Self(dir)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Pass,
    Fail,
    /// A panic, a signal, an odd exit code or no end at all.
    Crash(String),
}

pub struct Outcome {
    pub end: End,
    pub text: String,
}

/// Wait for a command, but not forever. Its output goes to files, so that a
/// full pipe cannot stall it.
pub fn wait(mut cmd: Command, folder: &Path, tag: &str) -> (Option<i32>, String) {
    let (out, err) = (
        folder.join(format!("{tag}.out")),
        folder.join(format!("{tag}.err")),
    );
    let open = |p: &Path| Stdio::from(fs::File::create(p).expect("log file"));
    let mut child = match cmd
        .stdin(Stdio::null())
        .stdout(open(&out))
        .stderr(open(&err))
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return (None, format!("cannot start: {e}")),
    };
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if start.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return (None, format!("no end after {} s", LIMIT.as_secs()));
            }
        }
    };
    let read = |p: &Path| String::from_utf8_lossy(&fs::read(p).unwrap_or_default()).into_owned();
    (code, read(&err) + &read(&out))
}

/// source, and a layout if it is separate. mode is build, replay or expand.
pub fn compile(
    o: &Options,
    folder: &Path,
    mode: &str,
    source: &str,
    layout: Option<&str>,
    out: &str,
) -> Outcome {
    let src = folder.join("board.pcbl");
    fs::write(&src, source).expect("source");
    let mut cmd = Command::new(&o.compiler);
    // No PATH, so that nothing but the compiler's own checker can be used.
    cmd.env_clear()
        .env("PATH", "/nonexistent")
        .arg(mode)
        .arg(&src);
    if let Some(text) = layout {
        let p = folder.join("layout.pcbl");
        fs::write(&p, text).expect("layout");
        cmd.arg("--layout").arg(p);
    }
    if mode != "expand" {
        cmd.arg("--out").arg(folder.join(out));
    }
    let (code, text) = wait(cmd, folder, mode);
    let end = match code {
        _ if text.contains("panicked at") => End::Crash("panic".into()),
        Some(0) => End::Pass,
        Some(1) | Some(2) => End::Fail,
        Some(n) => End::Crash(format!("exit code {n}")),
        None => End::Crash(text.lines().next().unwrap_or("killed").to_string()),
    };
    // What fails must not leave a board behind that someone could order.
    if end == End::Fail && mode == "build" && folder.join(out).join("board.kicad_pcb").exists() {
        return Outcome {
            end: End::Crash("it failed but left a KiCad file".into()),
            text,
        };
    }
    Outcome { end, text }
}

/// The value of a limit in a source, in mm, or 0.
fn limit(source: &str, key: &str) -> f64 {
    let after = source.split(key).nth(1).unwrap_or("");
    let after =
        after.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '>' || c == '=');
    let mut words = after.split(|c: char| c.is_whitespace() || c == ';');
    let n: f64 = words.next().and_then(|w| w.parse().ok()).unwrap_or(0.0);
    n * match words.find(|w| !w.is_empty()) {
        Some("um") => 1e-3,
        Some("nm") => 1e-6,
        _ => 1.0,
    }
}

/// Kinds of problem that KiCad finds at the source's own limits, apart from
/// those that say nothing about copper. Stricter net classes are not passed on.
pub fn kicad(cli: &Path, folder: &Path, pcb: &Path, source: &str) -> Result<Vec<String>, String> {
    let l = |k| limit(source, k);
    let gap = l("min_clearance");
    let rules = [
        ("min_clearance", gap),
        ("min_track_width", l("min_trace_width")),
        ("min_through_hole_diameter", l("min_via_drill")),
        ("min_via_annular_width", l("min_annular_ring")),
        ("min_hole_to_hole", l("min_hole_spacing")),
        ("min_copper_edge_clearance", l("edge_clearance")),
        ("min_hole_clearance", 0.0),
        ("min_via_diameter", 0.0),
    ];
    let rules: Vec<String> = rules.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    let project = format!(
        "{{\"board\":{{\"design_settings\":{{\"rules\":{{{}}}}}}},\"net_settings\":{{\"classes\":[{{\"name\":\"Default\",\"priority\":2147483647,\"clearance\":{gap},\"track_width\":0.2,\"via_diameter\":0.6,\"via_drill\":0.3}}],\"meta\":{{\"version\":4}}}},\"meta\":{{\"filename\":\"board.kicad_pro\",\"version\":3}}}}",
        rules.join(",")
    );
    fs::write(pcb.with_extension("kicad_pro"), project).map_err(|e| e.to_string())?;
    drc(cli, folder, pcb)
}

/// The same, with the project file that is beside the board.
pub fn drc(cli: &Path, folder: &Path, pcb: &Path) -> Result<Vec<String>, String> {
    let report = folder.join("kicad.json");
    let _ = fs::remove_file(&report);
    let mut cmd = Command::new(cli);
    cmd.args(["pcb", "drc", "--severity-error", "--format", "json", "-o"])
        .arg(&report)
        .arg(pcb);
    let (_, text) = wait(cmd, folder, "kicad");
    let json =
        fs::read_to_string(&report).map_err(|_| format!("no KiCad report: {}", text.trim()))?;
    let mut found = vec![];
    // The report's own names are fixed, so a scan is enough: "type": "clearance"
    for part in json.split("\"type\"").skip(1) {
        let kind = part.split('"').nth(1).unwrap_or("");
        if ![
            "",
            "silk_overlap",
            "silk_over_copper",
            "silk_edge_clearance",
            "lib_footprint_issues",
            "lib_footprint_mismatch",
            "starved_thermal",
        ]
        .contains(&kind)
        {
            found.push(kind.to_string());
        }
    }
    Ok(found)
}
