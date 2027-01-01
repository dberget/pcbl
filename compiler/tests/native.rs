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
            assert!(String::from_utf8_lossy(&result.stdout).contains("TPR3 PASS"))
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
/// Printed marks, turned with their part: circles of 0.2 mm in the KiCad file.
#[test]
fn marks_pin_one() {
    for (rot, x, y) in [(0, 6.575, 8.095), (90, 7.345, 12.7), (180, 13.425, 11.905)] {
        let c = Case::new(&format!("mark{rot}"));
        // Pin 1 is not the first in the source, on purpose.
        let text = format!(
            "fab F {{ min_trace_width: 0.2 mm; min_clearance: 0.2 mm; min_via_drill: 0.3 mm; min_annular_ring: 0.15 mm; copper_layers: 2; }}
part Chip {{
    kind: ic;
    body 4 x 5 mm;
    pin 2: Passive; pad 2 at (-2.7, 1.905) mm rect 0.55 x 0.6 mm;
    pin 3: Passive; pad 3 at (2.7, 1.905) mm rect 0.55 x 0.6 mm;
    pin 1: Passive; pad 1 at (-2.7, -1.905) mm rect 0.55 x 0.6 mm;
}}
board Mark 20 x 20 mm {{
    place U1: Chip at (10, 10) mm rotate {rot};
    net N {{ U1.2, U1.3 }}
    unused U1.1: \"a\";
    route N 0.2 mm on F.Cu: U1.2 -> U1.3;
}}"
        );
        let src = c.0.join("mark.pcbl");
        fs::write(&src, text).unwrap();
        c.run("build", src.to_str().unwrap(), None, "");
        let kicad = fs::read_to_string(c.0.join("out/board.kicad_pcb")).unwrap();
        let line = kicad.lines().find(|l| l.contains("fp_circle")).unwrap();
        let n: Vec<f64> = line
            .split(['(', ')', ' '])
            .filter_map(|w| w.parse().ok())
            .collect();
        let (s, k) = f64::from(rot).to_radians().sin_cos();
        let at = (10.0 + n[0] * k + n[1] * s, 10.0 - n[0] * s + n[1] * k);
        assert!(
            (at.0 - x).abs() < 1e-3 && (at.1 - y).abs() < 1e-3,
            "{rot}: {at:?}"
        );
    }
}
/// In every example, the mark of a part is nearer to its pin 1, or to its
/// cathode, than to any other pin.
#[test]
fn marks_are_at_the_right_pin() {
    let mut count = 0;
    for name in ["logger", "matrix", "simon", "weather"] {
        let c = Case::new(&format!("marks-{name}"));
        let file = |k: &str| format!("../sim/examples/{name}/{name}.{k}.pcbl");
        c.run("build", &file("contract"), Some(&file("layout")), "");
        let kicad = fs::read_to_string(c.0.join("out/board.kicad_pcb")).unwrap();
        for part in kicad.split("\n(footprint ").skip(1) {
            let at = |l: &str, key: &str| -> (f64, f64) {
                let mut w = l.split(key).nth(1).unwrap().split([' ', ')']);
                let mut n = || w.next().unwrap().parse().unwrap();
                (n(), n())
            };
            let Some(dot) = part.lines().find(|l| l.contains("fp_circle")) else {
                continue;
            };
            let dot = at(dot, "(center ");
            let mut pads: Vec<(f64, &str)> = part
                .lines()
                .filter(|l| l.contains("(pad \"") && !l.contains("(pad \"\""))
                .map(|l| {
                    let p = at(l, "(at ");
                    let number = l.split('"').nth(1).unwrap();
                    ((p.0 - dot.0).hypot(p.1 - dot.1), number)
                })
                .collect();
            pads.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!(pads[0].1, "1", "{name}: {part}");
            count += 1
        }
    }
    assert!(count > 70, "{count}")
}
/// The order button is only there if the limits are those of the shop.
#[test]
fn order_button() {
    let c = Case::new("order");
    let text = fs::read_to_string("../sim/examples/logger/logger.contract.pcbl").unwrap();
    let layout = Some("../sim/examples/logger/logger.layout.pcbl");
    let src = c.0.join("a.pcbl");
    let page = |text: &str| {
        fs::write(&src, text).unwrap();
        c.run("build", src.to_str().unwrap(), layout, "");
        let html = fs::read_to_string(c.0.join("out/board.html")).unwrap();
        fs::remove_dir_all(c.0.join("out")).unwrap();
        html
    };
    let html = page(&text);
    assert!(html.contains("https://oshpark.com/import") && html.contains("Logger.kicad_pcb"));
    assert!(!html.contains("@order@") && !html.contains("@file@"));
    let html = page(&text.replace("edge_clearance >= 0.400 mm", "edge_clearance >= 0.380 mm"));
    assert!(!html.contains("https://oshpark.com/import"));
    assert!(html.contains("edge_clearance is 0.38 mm, and has to be 0.381 mm"));
}
/// Factory files: every pad, hole and part of Simon is in them once.
#[test]
fn factory_files() {
    let c = Case::new("factory");
    let src = "../sim/examples/simon/simon.contract.pcbl";
    let layout = Some("../sim/examples/simon/simon.layout.pcbl");
    c.run("build", src, layout, "");
    let read = |n: &str| fs::read_to_string(c.0.join("out").join(n)).unwrap();
    let kicad = read("board.kicad_pcb");
    let count = |t: &str, w: &str| t.matches(w).count();
    let (pads, smd) = (count(&kicad, "(pad \""), count(&kicad, " smd "));
    assert_eq!(count(&read("board-F_Mask.gts"), "D03*"), pads);
    assert_eq!(count(&read("board-B_Mask.gbs"), "D03*"), pads - smd);
    assert_eq!(count(&read("board-F_Paste.gtp"), "D03*"), smd);
    let holes = read("board-PTH.drl");
    let holes = holes.lines().filter(|l| l.starts_with('X')).count();
    assert_eq!(holes, count(&kicad, "(drill "));
    for n in [
        "board-F_Cu.gtl",
        "board-B_Cu.gbl",
        "board-F_Silkscreen.gto",
        "board-Edge_Cuts.gm1",
    ] {
        assert!(read(n).ends_with("M02*\n"), "{n}")
    }
    let (bom, places) = (read("board.bom.csv"), read("board.places.csv"));
    assert_eq!(places.lines().count() - 1, count(&kicad, "(footprint "));
    assert!(bom.contains("\"SW1,SW2,SW3,SW4\",\"Button\",\"C2837515\""));
    assert!(places.contains("\"U1\",22.000000mm,-26.000000mm,Top,270"));
    // The header is given by its middle, not by its first pin.
    assert!(places.contains("\"J1\",9.080000mm,-46.000000mm,Top,90"));
    assert!(read("board.html").contains("cart.jlcpcb.com"));
}
#[test]
fn refuses_bad_buys() {
    let c = Case::new("buys");
    let text = fs::read_to_string("../sim/examples/simon/simon.contract.pcbl").unwrap();
    let layout = Some("../sim/examples/simon/simon.layout.pcbl");
    let line = "buy Button \"button\": \"C2837515\" \"KH-6X6X5H-TJ\";";
    assert!(text.contains(line));
    for (new, error) in [
        (line.replace("C2837515", "2837515"), "not a part number"),
        (line.replace("\"button\"", "\"buton\""), "has no such part"),
        (line.replace("buy Button", "buy Buton"), "unknown part"),
        (format!("{line}\n{line}"), "bought twice"),
        (line.replace(';', " rotate 45;"), "unsupported rotation"),
    ] {
        let src = c.0.join("a.pcbl");
        fs::write(&src, text.replace(line, &new)).unwrap();
        c.run("build", src.to_str().unwrap(), layout, error);
        assert!(!c.0.join("out").exists());
    }
}
/// A part from a small library with the traps of the real one.
#[test]
fn part_from_kicad() {
    let c = Case::new("library");
    let dir = c.0.join("lib/Chips.pretty");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        c.0.join("lib/Logic.kicad_sym"),
        r#"(kicad_symbol_lib (version 20241209)
	(symbol "BASE-1" (property "Reference" "U") (property "Footprint" "Chips:Two")
		(symbol "BASE-1_1_1"
			(pin input line (name "~{RESET}") (number "1"))
			(pin power_in line (name "V+") (number "10"))
			(pin output line (name "10") (number "2"))))
	(symbol "CHILD" (extends "BASE-1") (property "Description" "Two  words"))
	(symbol "BARE" (property "Reference" "U") (property "ki_fp_filters" "SOIC* DIP*")))
"#,
    )
    .unwrap();
    fs::write(dir.join("Two.kicad_mod"), r#"(footprint "Two"
	(fp_rect (start -1 -2) (end 1 2) (layer "F.Fab"))
	(pad "1" smd roundrect (at -1.5 0 90) (size 0.6 1) (layers "F.Cu" "F.Mask") (roundrect_rratio 0.25))
	(pad "10" thru_hole circle (at 1.5 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask"))
	(pad "2" smd rect (at 0 1) (size 0.5 0.5) (layers "B.Cu"))
	(pad "" np_thru_hole circle (at 0 -1) (size 0.6 0.6) (drill 0.6) (layers "*.Cu"))
	(pad "EP" smd rect (at 0 0) (size 1 0.4) (layers "F.Cu")))
"#).unwrap();
    fs::write(
        dir.join("Slot.kicad_mod"),
        r#"(footprint "Slot"
	(pad "1" thru_hole oval (at 0 0) (size 1 2) (drill oval 0.6 1.6) (layers "*.Cu")))
"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let lib = c.0.join("lib");
        let r = Command::new(env!("CARGO_BIN_EXE_pcbl"))
            .arg("part")
            .args(args)
            .arg("--symbols")
            .arg(&lib)
            .arg("--footprints")
            .arg(&lib)
            .output()
            .unwrap();
        (
            r.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&r.stdout),
                String::from_utf8_lossy(&r.stderr)
            ),
        )
    };
    let (ok, text) = run(&["CHILD"]);
    assert!(ok, "{text}");
    for line in [
        "// Two words",
        "body 2 x 4 mm;",
        "pin 1 RESET_N: Input;",
        "pin 2: Output;",
        "pin 10 V_P: Power;",
        "pin EP Pad: Passive;",
        "pad 1 at (-1.5, 0) mm roundrect 1 x 0.6 mm radius 0.15 mm;",
        "pad 2 at (0, 1) mm rect 0.5 x 0.5 mm back;",
        "pad 10 at (1.5, 0) mm circle 1.6 mm drill 0.8 mm;",
        "hole at (0, -1) mm diameter 0.6 mm;",
    ] {
        assert!(text.contains(line), "{line}\n{text}")
    }
    assert!(text.find("pin 2:") < text.find("pin 10 "));
    for (args, says) in [
        (&["BARE"][..], "suggests SOIC*, DIP*"),
        (&["BASE"], "Similar: BASE-1"),
        (&["--footprint", "Chips:Slot", "--as", "S"], "slot"),
        (&["CHILD", "--footprint", "Chips:Slot"], "slot"),
        (&["--footprint", "Chips:None"], "not in the library"),
    ] {
        let (ok, text) = run(args);
        assert!(!ok && text.contains(says), "{says}: {text}")
    }
}

/// Runs a command that prints a file, and gives what it printed and what it said.
fn prints(args: &[&str]) -> (bool, String, String) {
    let r = Command::new(env!("CARGO_BIN_EXE_pcbl"))
        .args(args)
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).to_string();
    assert!(!text(&r.stderr).contains("panicked"), "{}", text(&r.stderr));
    (r.status.success(), text(&r.stdout), text(&r.stderr))
}
/// Pads, tracks, vias and holes of a KiCad file, without ids and names of nets.
fn copper(kicad: &str) -> Vec<String> {
    let mut v: Vec<_> = kicad
        .lines()
        .map(str::trim)
        .filter(|l| {
            ["(segment", "(via", "(pad"]
                .iter()
                .any(|t| l.starts_with(t))
        })
        .map(|l| {
            l.split(" (net ")
                .next()
                .unwrap()
                .split(" (uuid ")
                .next()
                .unwrap()
        })
        .map(String::from)
        .collect();
    v.sort();
    v
}
/// A frozen layout has no wishes left in it, and gives the same board.
#[test]
fn freeze() {
    for name in ["simon", "logger", "hello"] {
        let c = Case::new(&format!("freeze-{name}"));
        let file = |k: &str| format!("../sim/examples/{name}/{name}.{k}.pcbl");
        let (src, layout) = if name == "hello" {
            ("examples/hello.pcbl".to_string(), None)
        } else {
            (file("contract"), Some(file("layout")))
        };
        let read = || fs::read_to_string(c.0.join("out/board.kicad_pcb")).unwrap();
        c.run("build", &src, layout.as_deref(), "");
        let first = read();
        fs::remove_dir_all(c.0.join("out")).unwrap();
        let mut args = vec!["freeze", &src];
        if let Some(l) = &layout {
            args.extend(["--layout", l])
        }
        let (ok, text, said) = prints(&args);
        assert!(ok, "{said}");
        for wish in [" near ", "route all", "max_vias"] {
            assert!(!text.contains(wish), "{name}: {wish}")
        }
        let frozen = c.0.join("frozen.pcbl");
        fs::write(&frozen, text).unwrap();
        let frozen = frozen.to_str().unwrap();
        match layout {
            Some(_) => c.run("build", &src, Some(frozen), ""),
            None => c.run("build", frozen, None, ""),
        }
        assert_eq!(copper(&first), copper(&read()), "{name}");
    }
    let (ok, _, said) = prints(&["freeze", BOARD]);
    assert!(!ok && said.contains("as a circuit and a layout"), "{said}");
}
/// Boards go to KiCad's format and back, and come out the same.
#[test]
fn import() {
    for name in ["simon", "logger", "weather"] {
        let c = Case::new(&format!("import-{name}"));
        let file = |k: &str| format!("../sim/examples/{name}/{name}.{k}.pcbl");
        c.run("build", &file("contract"), Some(&file("layout")), "");
        let first = c.0.join("first");
        fs::rename(c.0.join("out"), &first).unwrap();
        let pcb = first.join("board.kicad_pcb");
        let (ok, text, said) = prints(&["import", pcb.to_str().unwrap(), "--as", "Again"]);
        assert!(
            ok && said.contains("the same after going through PCBL"),
            "{said}"
        );
        let src = c.0.join("again.pcbl");
        fs::write(&src, text).unwrap();
        c.run("build", src.to_str().unwrap(), None, "");
        let read = |p: PathBuf| copper(&fs::read_to_string(p).unwrap());
        assert_eq!(read(pcb), read(c.0.join("out/board.kicad_pcb")), "{name}");
    }
}
/// A board as KiCad 9 writes it: away from the corner of the page, with a turned part
/// whose pads have its angle, and nets with names that PCBL cannot have.
#[test]
fn import_from_kicad() {
    const EDGE: &str = "(gr_rect (start 100 50) (end 120 62) (layer \"Edge.Cuts\"))";
    let part = |r: &str, at: &str, turn: &str, a: &str, b: &str| {
        format!(
            r#"(footprint "Resistor_SMD:R_0805" (layer "F.Cu") (at {at} {turn})
	(property "Reference" "{r}" (at 0 0) (layer "F.SilkS"))
	(property "Value" "10k" (at 0 0) (layer "F.Fab"))
	(pad "1" smd roundrect (at -1 0 {turn}) (size 1 1.4) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25) {a})
	(pad "2" smd roundrect (at 1 0 {turn}) (size 1 1.4) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25) {b}))
"#
        )
    };
    let good = format!(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
(net 0 "") (net 1 "/SDA") (net 2 "Net-(R1-Pad2)") (net 3 "unconnected-(R2-Pad2)")
{}{}{EDGE}
(gr_text "Version 1" (at 105 60) (layer "F.SilkS"))
(segment (start 106 55) (end 106 57) (width 0.25) (layer "F.Cu") (net 1))
(segment (start 106 57) (end 113 57) (width 0.25) (layer "F.Cu") (net 1))
)"#,
        part("R1", "107 55", "0", "(net 1 \"/SDA\")", ""),
        part(
            "R2",
            "113 56",
            "-90",
            "(net 3 \"unconnected-(R2-Pad2)\")",
            "(net 1 \"/SDA\")"
        ),
    );
    let c = Case::new("kicad");
    let pcb = c.0.join("My-board.kicad_pcb");
    let run = |text: &str| {
        fs::write(&pcb, text).unwrap();
        prints(&["import", pcb.to_str().unwrap()])
    };
    let (ok, text, said) = run(&good);
    assert!(ok, "{said}");
    for line in [
        "circuit My_board {",
        "net SDA { R1.1, R2.2 }   // /SDA",
        "unused R1.2: \"Not connected in KiCad\";",
        "unused R2.1: \"Not connected in KiCad\";",
        "place R1 at (7, 5) mm rotate 0;",
        "place R2 at (13, 6) mm rotate 270;",
        "pad 1 at (-1, 0) mm roundrect 1 x 1.4 mm radius 0.25 mm;",
        "route SDA 0.25 mm on F.Cu: (6, 5) mm -> (6, 7) mm -> (13, 7) mm;",
    ] {
        assert!(text.contains(line), "{line}\n{text}")
    }
    assert_eq!(text.matches("part R_0805").count(), 1);
    assert!(said.contains("Left out: 1 drawings"), "{said}");
    let src = c.0.join("a.pcbl");
    fs::write(&src, &text).unwrap();
    c.run("build", src.to_str().unwrap(), None, "");

    // The same part on the back, as KiCad turns it over: mirrored from top to bottom.
    let r1 = part("R1", "107 55", "0", "(net 1 \"/SDA\")", "");
    let behind = r1.replace("\"F.", "\"B.").replace("107 55 0", "107 55 180");
    let behind = behind
        .replace("(at -1 0 0)", "(at -1 0 180)")
        .replace("(at 1 0 0)", "(at 1 0 180)");
    let (ok, text, said) = run(&good.replace(&r1, &behind));
    assert!(
        ok && text.contains("place R1 at (7, 5) mm rotate 0 back;"),
        "{said}{text}"
    );
    assert_eq!(
        text.matches("part R_0805").count(),
        1,
        "one part for both sides"
    );

    let zone = |x: &str| {
        format!(
            r#"(zone (net 1) (net_name "/SDA") (layer "B.Cu") (connect_pads (clearance 0.2)) (fill yes)
(polygon (pts (xy 100 50) (xy {x} 50) (xy {x} 62) (xy 100 62))))
{EDGE}"#
        )
    };
    let (ok, text, said) = run(&good.replace(EDGE, &zone("120")));
    assert!(ok && text.contains("pour SDA on B.Cu;"), "{said}");
    // A part of the layer, and one over it that KiCad fills first.
    let small = zone("110").replace("(fill yes)", "(priority 3) (fill yes)");
    let (ok, text, said) = run(&good.replace(EDGE, &(zone("120").replace(EDGE, "") + &small)));
    let both = "pour SDA on B.Cu in (0, 0) mm -> (10, 0) mm -> (10, 12) mm -> (0, 12) mm;\n    pour SDA on B.Cu;";
    assert!(ok && text.contains(both), "{said}{text}");
    for (from, to, says) in [
        (EDGE, zone("110").replace("(xy 110 62)", "(xy 90 55)"), "touches itself"),
        (EDGE, zone("110").replace("(xy 110 62)", "(arc (start 110 50) (mid 112 56) (end 110 62))"), "a zone has a curved outline"),
        (EDGE, zone("120").replace("fill yes", "fill"), "Fill all zones"),
        (EDGE, String::new(), "no edge"),
        (EDGE, EDGE.replace("gr_rect", "gr_circle"), "only rectangles"),
        (EDGE, EDGE.replace("gr_rect", "gr_line"), "not a plain rectangle"),
        (EDGE, "(gr_line (start 100 50) (end 120 50) (layer \"Edge.Cuts\")) (gr_line (start 120 50) (end 120 62) (layer \"Edge.Cuts\"))".into(), "gap"),
        ("(segment (start 106 55)", "(arc (start 106 55)".into(), "a track is curved · (106, 55)"),
        ("113 56 -90", "113 56 -45".into(), "odd angle · R2"),
        ("(gr_text \"Version 1\" (at 105 60) (layer \"F.SilkS\"))", "(gr_text \"1\" (at 105 60) (layer \"F.Cu\"))".into(), "copper layer · (105, 60)"),
        (EDGE, format!("(via blind (at 106 57) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net 1)){EDGE}"), "through the whole board"),
        ("smd roundrect (at -1 0 0)", "smd trapezoid (at -1 0 0)".into(), "trapezoid"),
        ("(size 1 1.4)", "(size 1.000001 1.4)".into(), "odd size"),
    ] {
        assert!(good.contains(from), "{from}");
        let (ok, text, said) = run(&good.replacen(from, &to, 1));
        assert!(!ok && text.is_empty() && said.contains(says), "{says}: {said}")
    }
    // All reasons are given at once.
    let bad = good.replace("113 56 -90", "113 56 -45").replace(EDGE, "");
    let (_, _, said) = run(&bad);
    assert!(
        said.contains("odd angle") && said.contains("no edge"),
        "{said}"
    );
}

/// Two boards and a cable: right, and wrong in the ways that cables are.
#[test]
fn product() {
    const FROM: &str = "../sim/examples/station";
    let c = Case::new("product");
    for f in [
        "base.contract",
        "base.layout",
        "head.contract",
        "head.layout",
    ] {
        let f = format!("{f}.pcbl");
        fs::copy(format!("{FROM}/{f}"), c.0.join(&f)).unwrap();
    }
    let good = fs::read_to_string(format!("{FROM}/station.product.pcbl")).unwrap();
    let path = c.0.join("station.pcbl");
    let run = |mode: &str, text: &str| {
        fs::write(&path, text).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pcbl"));
        cmd.env_clear().arg(mode).arg(&path);
        let r = cmd.arg("--out").arg(c.0.join("out")).output().unwrap();
        let said = String::from_utf8_lossy(&r.stdout) + String::from_utf8_lossy(&r.stderr);
        assert!(!said.contains("panicked"), "{said}");
        (r.status.success(), said.to_string())
    };
    let pins = "pins: straight;";
    assert!(good.contains(pins));
    let wires = |s: &str| good.replace(pins, s);
    let four = "wire 1 to 1; wire 2 to 2; wire 3 to 3; wire 4 to 4;";
    let base = fs::read_to_string(c.0.join("base.contract.pcbl")).unwrap();
    for (text, says) in [
        (wires("pins: flipped;"), "joins BASE.V3V3 to HEAD.SCL"),
        (
            wires("wire 1 to 1; wire 2 to 2; wire 3 to 4; wire 4 to 3;"),
            "joins BASE.SCL to HEAD.SDA. If that is right, write cross SCL to SDA;",
        ),
        (
            wires("wire 1 to 2; wire 2 to 1; wire 3 to 3; wire 4 to 4; cross GND to V3V3; cross V3V3 to GND;"),
            "the boards do not agree on this voltage",
        ),
        (
            wires("pins: straight; unused BASE.J2.1: \"x\"; unused HEAD.J1.1: \"x\";"),
            "has no ground",
        ),
        (
            wires("wire 1 to 1; wire 2 to 2; wire 3 to 3;"),
            "BASE.J2.4, net SDA, has no wire",
        ),
        (
            wires("wire 1 to 1; wire 2 to 2; wire 3 to 3; wire 4 to 3;"),
            "HEAD.J1.3 has 2 wires",
        ),
        (
            wires(&format!("{four} unused BASE.J2.4: \"x\";")),
            "BASE.J2.4 is unused, but has a wire",
        ),
        (wires(&format!("{four} cross TX to RX;")), "no wire from TX to RX"),
        (wires(""), "say which pin of cable W1 goes to which"),
        (good.replace("HEAD.J1", "HEAD.U3"), "is not a connector"),
        (good.replace("HEAD.J1", "HEAD.J9"), "has no part J9"),
        (good.replace("BASE.J2", "BASE.J1"), "BASE.J1 has 5 pins, but HEAD.J1 has 4"),
        (good.replace("BASE.J2", "BASE.P.J1"), "not numbered from 1"),
        (good.replace("300 mm", "101 m"), "at most 100 m"),
        (
            good.replace("    cable W1", "    board THIRD: \"head.contract.pcbl\" layout \"head.layout.pcbl\";\n    cable W1"),
            "no cable goes from BASE to THIRD",
        ),
    ] {
        let (passed, said) = run("build", &text);
        assert!(!passed && said.contains(says), "expected {says:?} in {said}");
        assert!(!c.0.join("out").exists(), "{says}")
    }
    // The base sends 5 V down the cable, and the head takes 3.0 to 3.6 V.
    let five = base
        .replace("J1.1, J2.2 }", "J1.1 }")
        .replace("U1.VIN, U1.EN }", "U1.VIN, U1.EN, J2.2 }");
    assert_ne!(base, five);
    fs::write(c.0.join("base.contract.pcbl"), &five).unwrap();
    let (passed, said) = run("build", &good);
    assert!(
        !passed && said.contains("BASE.V5 is 4.4 to 5.5 V, but HEAD.V3V3 is 3 to 3.6 V"),
        "{said}"
    );
    fs::write(c.0.join("base.contract.pcbl"), &base).unwrap();

    let (passed, said) = run("build", &good);
    assert!(
        passed && said.contains("voltages, levels and grounds agree"),
        "{said}"
    );
    let table = fs::read_to_string(c.0.join("out/wires.csv")).unwrap();
    assert!(table.contains("W1,300,BASE.J2.3,SCL,HEAD.J1.3,SCL"));
    assert!(c.0.join("out/HEAD/board.kicad_pcb").exists());
    assert!(run("replay", &good).0);
    let (passed, said) = run("replay", &good.replace("300 mm", "2.5 m"));
    assert!(!passed && said.contains("stale"), "{said}");
    fs::write(c.0.join("out/HEAD/board.kicad_pcb"), "x").unwrap();
    assert!(!run("replay", &good).0)
}

/// A printed case follows the parts, and is refused if a part would not fit.
#[test]
fn case() {
    const FROM: &str = "../sim/examples/station";
    let c = Case::new("case");
    let read = |f: &str| fs::read_to_string(format!("{FROM}/{f}.pcbl")).unwrap();
    let (circuit, layout) = (read("base.contract"), read("base.layout"));
    let good = {
        let t = read("station.product");
        let case = &t[t.find("    case BOX").unwrap()..];
        format!("product Alone {{\n    board BASE: \"c.pcbl\" layout \"l.pcbl\";\n{case}")
    };
    let run = |circuit: &str, layout: &str, product: &str| {
        for (f, t) in [("c", circuit), ("l", layout), ("p", product)] {
            fs::write(c.0.join(format!("{f}.pcbl")), t).unwrap()
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pcbl"));
        cmd.env_clear().arg("build").arg(c.0.join("p.pcbl"));
        let r = cmd.arg("--out").arg(c.0.join("out")).output().unwrap();
        let said = String::from_utf8_lossy(&r.stdout) + String::from_utf8_lossy(&r.stderr);
        assert!(!said.contains("panicked"), "{said}");
        (r.status.success(), said.to_string())
    };
    let change = |t: &str, a: &str, b: &str| {
        assert!(t.contains(a), "{a}");
        t.replacen(a, b, 1)
    };
    let product = |a: &str, b: &str| (circuit.clone(), layout.clone(), change(&good, a, b));
    let part = |a: &str, b: &str| (change(&circuit, a, b), layout.clone(), good.clone());
    let place = |a: &str, b: &str| (circuit.clone(), change(&layout, a, b), good.clone());
    for ((circuit, layout, product), says) in [
        (
            product("open P.J1 on left by 2 mm;", ""),
            "nobody can reach P.J1",
        ),
        (
            product(
                "open P.J1 on left by 2 mm;",
                "closed P.J1: \"x\"; gap: 0.3 mm;",
            ),
            "P.J1 runs into the left wall. Write open P.J1 on left;",
        ),
        (
            product("open J1 on lid;", "open J1 on lid; closed J1: \"x\";"),
            "both open and closed",
        ),
        (
            product("open P.J1 on left", "open P.J1 on right"),
            "mm from the right wall",
        ),
        (
            product("open P.J1 on left by 2 mm", "open P.J1 on left by 5 mm"),
            "around the corner of the left wall",
        ),
        (
            product("open J1 on lid;", "closed J1: \"x\"; above: 7 mm;"),
            "J1 is 8.6 mm high and runs into the lid",
        ),
        (
            product("open J1 on lid;", "open J1 on lid; open J7 on lid;"),
            "has no part J7",
        ),
        (
            product("open J2 on lid;", "open J2 on lid; open M1 on lid;"),
            "it has no height",
        ),
        (
            product("open D1 on lid by 1 mm;", "open D1 on lid by 20 mm;"),
            "over the edge of the lid",
        ),
        (
            product("open SW1 on lid;", "open SW1 on lid by 6 mm;"),
            "between the openings",
        ),
        (
            product("open SW1 on lid;", "wall: 0.2 mm;"),
            "wall is from 0.8 to 10 mm",
        ),
        (product(": BASE {", ": SIDE {"), "there is no board SIDE"),
        (part("height 5 mm;", ""), "SW1 has no height"),
        (
            part("body 6 x 6 mm;\n    hole", "body 4.4 x 4.4 mm;\n    hole"),
            "too thin around a hole",
        ),
        (part("kind: mount;", "kind: other;"), "pin/pad mismatch"),
        (
            place(
                "route all {",
                "via GND at (5.8, 38) mm size 0.6 mm drill 0.3 mm;\n    route all {",
            ),
            "under the screw of M3",
        ),
    ] {
        let (passed, said) = run(&circuit, &layout, &product);
        assert!(
            !passed && said.contains(says),
            "expected {says:?} in {said}"
        );
        assert!(!c.0.join("out").exists(), "{says}")
    }
    // Each corner of the opening for the plug, before and after the plug moves.
    let corners = |y: f32| {
        let stl = fs::read(c.0.join("out/BOX.tray.stl")).unwrap();
        let n = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
        assert_eq!(stl.len(), 84 + 50 * n);
        let number = |i: usize| f32::from_le_bytes(stl[i..i + 4].try_into().unwrap());
        (0..n)
            .flat_map(|t| (0..3).map(move |v| 84 + 50 * t + 12 + 12 * v))
            .any(|i| number(i) == -2.5 && (number(i + 4) - y).abs() < 1e-4)
    };
    let (passed, said) = run(&circuit, &layout, &good);
    assert!(passed, "{said}");
    // The socket is 8.94 mm wide and 8 mm from the top edge of a 44 mm board.
    assert!(corners(44.0 - 8.0 + 4.47 + 2.0) && !corners(43.0 - 8.0 + 4.47 + 2.0));
    fs::remove_dir_all(c.0.join("out")).unwrap();
    let lower = change(&layout, "layout Base 56 x 44 mm", "layout Base 56 x 45 mm");
    let (passed, said) = run(&circuit, &lower, &good);
    assert!(passed, "{said}");
    assert!(corners(45.0 - 8.0 + 4.47 + 2.0))
}

/// What the head needs has to get through the cable, the regulator and the USB plug.
#[test]
fn power() {
    const FROM: &str = "../sim/examples/station";
    let c = Case::new("power");
    let run = |file: &str, a: &str, b: &str| {
        for f in fs::read_dir(FROM).unwrap() {
            let f = f.unwrap();
            let name = f.file_name().into_string().unwrap();
            if name.ends_with(".pcbl") {
                let mut text = fs::read_to_string(f.path()).unwrap();
                if name.starts_with(file) && !name.contains("layout") {
                    assert!(text.contains(a), "{a}");
                    text = text.replacen(a, b, 1)
                }
                fs::write(c.0.join(name), text).unwrap()
            }
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pcbl"));
        cmd.env_clear()
            .arg("build")
            .arg(c.0.join("station.product.pcbl"));
        let r = cmd.arg("--out").arg(c.0.join("out")).output().unwrap();
        let said = String::from_utf8_lossy(&r.stderr).to_string();
        assert!(!said.contains("panicked"), "{said}");
        (r.status.success(), said)
    };
    for (file, a, b, says) in [
        (
            "head",
            "draws 30 mA",
            "draws 200 mA",
            "U1 takes at most 450 mW",
        ),
        (
            "head",
            "draws 30 mA",
            "",
            "how much HEAD.DS1.2 (VCC) takes is not known",
        ),
        (
            "station",
            "length: 300 mm",
            "length: 30 m",
            "too much voltage lost",
        ),
        (
            "station",
            "gauge: 28 AWG",
            "gauge: 27 AWG",
            "even gauge from 18 to 30 AWG",
        ),
        (
            "base",
            "R3: R0603 \"1k\"",
            "R3: R0603 \"47\"",
            "D1 takes at most 20 mA",
        ),
        (
            "base",
            " from VIN",
            "",
            "does not say which input it comes from",
        ),
        (
            "base",
            " from VIN",
            " from EN at 0%",
            "the efficiency is above 0",
        ),
        (
            "base",
            "up to 500 mA",
            "up to 40 mA",
            "net V5 gives at most 40 mA",
        ),
        (
            "base",
            "unused U2.PA1: \"Free\";",
            "net LONE: Signal { U2.PA1 }",
            "net LONE goes nowhere: only U2.11",
        ),
        (
            "base",
            "ALIVE: Signal { U2.PA3, R3.1 }\n    net LIGHT: Signal { R3.2, ",
            "ALIVE: Signal { U2.PA3, R3.1, R3.2, ",
            "R3 does nothing: both of its pins are on net ALIVE",
        ),
    ] {
        let (passed, said) = run(file, a, b);
        assert!(
            !passed && said.contains(says),
            "expected {says:?} in {said}"
        );
        assert!(!c.0.join("out").exists(), "{says}")
    }
    let (passed, said) = run("station", "", "");
    assert!(passed, "{said}");
    let table = fs::read_to_string(c.0.join("out/board.power.csv")).unwrap();
    assert!(table.contains("heat in BASE.U1,"), "{table}")
}

/// A regulator that switches takes more as its voltage falls. Here 1.8333 W go through
/// 2.39 ohms from 4.5 V, so 3.07 V are left, and not the 3.53 V of the first round.
#[test]
fn cable_and_regulator() {
    let c = Case::new("switch");
    let fab = "fab P { min_trace_width: 0.15 mm; min_clearance: 0.2 mm; min_via_drill: 0.3 mm; min_annular_ring: 0.15 mm; copper_layers: 2; min_hole_spacing: 0.25 mm; min_part_spacing: 0.3 mm; }\n";
    let pad = |n: i32| format!("pad {n} at ({}, 0) mm rect 1 x 1 mm;", 2 * n);
    let plug = format!(
        "part Plug {{ kind: connector; pin 1: Passive; pin 2: Passive; {} {} }}\n",
        pad(1),
        pad(2)
    );
    let base = format!("{fab}{plug}circuit Base {{ size <= 20 x 20 mm; use J1: Plug; net V at 4.5 to 5 V up to 700 mA {{ J1.1 }} net GND at 0 V {{ J1.2 }} }}\nlayout Base 20 x 20 mm {{ place J1 at (8, 10) mm; }}\n");
    let run = |least: &str, share: &str, length: &str| {
        let reg = format!("part Reg {{ kind: ic; pin 1 VIN: Power accepts {least} to 6 V draws 0.001 mA; pin 2 GND: Power; pin 3 VOUT: Power drives 3.3 V from VIN{share} up to 500 mA; pin 4 LOAD: Power accepts 3 to 4 V draws 500 mA; {} {} {} {} }}\n", pad(1), pad(2), pad(3), pad(4));
        let far = format!("{fab}{plug}{reg}circuit Far {{ size <= 30 x 30 mm; use J1: Plug; use U1: Reg; net V at 2 to 5 V {{ J1.1, U1.VIN }} net GND at 0 V {{ J1.2, U1.GND }} net OUT {{ U1.VOUT, U1.LOAD }} }}\nlayout Far 30 x 30 mm {{ place J1 auto; place U1 auto; route all {{}} }}\n");
        let far = far.replace("net V at 2 to 5 V", &format!("net V at {least} to 5 V"));
        let whole = format!("product P {{ board A: \"a.pcbl\"; board B: \"b.pcbl\"; cable W: A.J1 to B.J1 {{ length: {length}; gauge: 28 AWG; pins: straight; }} }}\n");
        for (f, t) in [("a", &base), ("b", &far), ("p", &whole)] {
            fs::write(c.0.join(format!("{f}.pcbl")), t).unwrap()
        }
        let _ = fs::remove_dir_all(c.0.join("out"));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pcbl"));
        cmd.env_clear().arg("build").arg(c.0.join("p.pcbl"));
        let r = cmd.arg("--out").arg(c.0.join("out")).output().unwrap();
        String::from_utf8_lossy(&r.stderr).to_string()
    };
    assert_eq!(
        run("3.05", " at 90%", "5 m").replace("Rattle TPI2 PASS\n", ""),
        ""
    );
    let said = run("3.1", " at 90%", "5 m");
    assert!(said.contains("only 3.0"), "{said}");
    // A linear one takes the same current at any voltage.
    let said = run("3.4", "", "5 m");
    assert!(said.contains("only 3.30"), "{said}");
}

/// Nobody says where things go on a bracket, only on which plate.
#[test]
fn bracket() {
    let c = Case::new("bracket");
    let read = |f: &str| fs::read_to_string(format!("../sim/examples/station/{f}")).unwrap();
    for f in ["base.contract.pcbl", "base.layout.pcbl"] {
        fs::write(c.0.join(f), read(f)).unwrap()
    }
    let good = read("arm.product.pcbl");
    let run = |a: &str, b: &str| {
        assert!(good.contains(a), "{a}");
        fs::write(c.0.join("p.pcbl"), good.replacen(a, b, 1)).unwrap();
        let _ = fs::remove_dir_all(c.0.join("out"));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pcbl"));
        cmd.env_clear().arg("build").arg(c.0.join("p.pcbl"));
        let r = cmd.arg("--out").arg(c.0.join("out")).output().unwrap();
        (
            r.status.success(),
            String::from_utf8_lossy(&r.stderr).to_string(),
        )
    };
    for (a, b, says) in [
        (
            "        screws 31 x 31 mm diameter 3 mm;\n",
            "",
            "has no screws",
        ),
        ("screws 31 x 31", "screws 41 x 41", "outside of its size"),
        (
            "screws 31 x 31",
            "screws 18 x 18",
            "too close to each other",
        ),
        ("fix BASE on", "fix HEAD on", "there is no board HEAD"),
        ("by 6 mm", "by 1 mm", "3 to 50 mm"),
        ("HAND on MOTOR", "HAND on BASE", "no thing with that name"),
        (
            "shaft 5 x 24",
            "shaft 5 x 9",
            "Make the plate or the arm thinner",
        ),
        ("-150 to 150", "-200 to 200", "once around at most"),
        ("carries 50 g", "carries 250 g", "take a stronger motor"),
        ("in 0.5 s", "in 0.05 s", "take a stronger motor"),
        ("at 300 rpm", "", "at how many rpm"),
        ("at 300 rpm", "at 30 rpm", "gets to 60 rpm"),
        ("        torque 160 mNm at 300 rpm;\n", "", "needs a torque"),
        ("160 mNm at 300 rpm", "9 Nm at 300 rpm", "With width: "),
        ("weight 280 g", "weight 9 kg", "Make thick larger"),
        (
            "bracket ARM {",
            "bracket ARM { material: WOOD;",
            "PLA or PETG",
        ),
    ] {
        let (passed, said) = run(a, b);
        assert!(
            !passed && said.contains(says),
            "expected {says:?} in {said}"
        )
    }
    // On any plate, and next to each other too.
    for (a, b) in [
        ("", ""),
        ("Nema17 on back", "Nema17 on floor"),
        ("BASE on floor", "BASE on back"),
        ("fix BASE", "fix M2: Nema17 on back;\n        fix BASE"),
    ] {
        let (passed, said) = run(a, b);
        assert!(passed, "{b}: {said}")
    }
    // An arm that points down lifts its motor off the table.
    let high = |range: &str| {
        assert!(run("-150 to 150", range).0);
        let s = fs::read_to_string(c.0.join("out/product.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        v["brackets"][0]["size_nm"][2].as_i64().unwrap()
    };
    assert!(high("-180 to 180") > high("-90 to 90") + 10_000_000)
}
