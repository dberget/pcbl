// SPDX-License-Identifier: Apache-2.0
//! Integration checks run the installed compiler/checker pair with no PATH.
use std::{fs, path::PathBuf, process::Command};
struct Case(PathBuf);
impl Case {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("pcbl-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn run(&self, mode: &str, src: &str, layout: Option<&str>, expected: &str) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pcbl"));
        cmd.env_clear()
            .env("PATH", "/nonexistent")
            .arg(mode)
            .arg(src);
        if let Some(p) = layout {
            cmd.arg("--layout").arg(p);
        }
        let result = cmd.arg("--out").arg(self.0.join("out")).output().unwrap();
        let errors = String::from_utf8_lossy(&result.stderr);
        if expected.is_empty() {
            assert!(result.status.success(), "{errors}");
            assert!(String::from_utf8_lossy(&result.stdout).contains("TPR2 PASS"))
        } else {
            assert!(
                !result.status.success() && errors.contains(expected),
                "{errors}"
            );
            assert!(!errors.contains("panicked"))
        }
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const BOARD: &str = "examples/blinker.pcbl";
#[test]
fn examples() {
    for (name, src, layout) in [
        ("one", BOARD, None),
        (
            "split",
            "examples/blinker.contract.pcbl",
            Some("examples/blinker.layout.pcbl"),
        ),
        (
            "pour",
            "examples/blinker.contract.pcbl",
            Some("examples/blinker.pour.pcbl"),
        ),
        (
            "blocks",
            "examples/supplies.contract.pcbl",
            Some("examples/supplies.layout.pcbl"),
        ),
    ] {
        let c = Case::new(name);
        c.run("build", src, layout, "");
        c.run("replay", src, layout, "");
        let dir = c.0.join("out");
        let ir: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("board.ir.json")).unwrap()).unwrap();
        let fs = ir["features"].as_array().unwrap();
        assert!(fs.iter().any(|f| f["kind"] == "trace"));
        for f in fs {
            let i = f["proof"]["parent_feature"].as_u64().unwrap() as usize;
            assert_eq!(fs[i]["net"], f["net"]);
            assert!(f["source"]["line"].as_u64().unwrap() > 0);
        }
        c.run("build", src, layout, "new output directory");
        for artifact in [
            "board.tpr",
            "board.kicad_pcb",
            "board.ir.json",
            "board.html",
        ] {
            let p = dir.join(artifact);
            let orig = fs::read(&p).unwrap();
            fs::write(&p, b"altered").unwrap();
            c.run("replay", src, layout, "stale or altered");
            fs::write(p, orig).unwrap();
        }
    }
}
#[test]
fn rejects_bad_designs() {
    let c = Case::new("invalid");
    let text = fs::read_to_string(BOARD).unwrap();
    for (from, to, error) in [
        ("0.127 mm", "0.1270001 mm", "off grid"),
        ("U1.VCC, U1.RESET", "U1.VCC, U1.VCC", "duplicate terminal"),
        ("U1.CTRL:", "U1.TRIG:", "multiple assignments"),
        ("C2.1 -> (R1.1.x", "C2.2 -> (R1.1.x", "another net"),
        ("distance(vcc", "mystery(vcc", "expected 'distance'"),
        ("3.000 mm", "0.001 mm", "no nearby bypass"),
        (
            "min_annular_ring: 0.130",
            "min_annular_ring: 0.250",
            "Rattle rejected TPD1",
        ),
        (
            "via VCC at (U1.RESET.x, 14 mm)  size 0.8 mm drill 0.4 mm;",
            "",
            "open or unwitnessed",
        ),
        ("-> D1.A;", "-> D1.A -> (6 mm, 12.5 mm);", "loose end"),
        ("rotate 270", "rotate 45", "unsupported rotation"),
        (
            "rule no_floating_inputs",
            "arbitrary no_floating_inputs",
            "unsupported",
        ),
    ] {
        assert!(text.contains(from), "{from}");
        let p = c.0.join("bad.pcbl");
        fs::write(&p, text.replacen(from, to, 1)).unwrap();
        c.run("build", p.to_str().unwrap(), None, error);
        assert!(!c.0.join("out").exists());
    }
}
#[test]
fn layout_cannot_change_contract() {
    let c = Case::new("override");
    let p = c.0.join("evil.pcbl");
    fs::write(&p, "layout Blinker 26 x 20 mm { net A { J1.1 } }").unwrap();
    c.run(
        "build",
        "examples/blinker.contract.pcbl",
        Some(p.to_str().unwrap()),
        "unsupported layout clause",
    )
}
#[test]
fn kicad_gets_the_limits() {
    let c = Case::new("project");
    let src = "examples/blinker.contract.pcbl";
    let layout = Some("examples/blinker.layout.pcbl");
    c.run("build", src, layout, "");
    let p = c.0.join("out/board.kicad_pro");
    let v: serde_json::Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    let rules = &v["board"]["design_settings"]["rules"];
    assert_eq!(rules["min_clearance"], 0.127);
    assert_eq!(rules["min_hole_clearance"], 0.127);
    assert_eq!(rules["min_copper_edge_clearance"], 0.3);
    let nets = &v["net_settings"];
    assert_eq!(nets["classes"][1]["name"], "Power");
    assert_eq!(nets["classes"][1]["clearance"], 0.2);
    assert_eq!(nets["netclass_assignments"]["VCC"][0], "Power");
    // KiCad saves its own settings here.
    fs::write(&p, "{}").unwrap();
    c.run("replay", src, layout, "");
}
