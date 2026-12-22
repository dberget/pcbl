// SPDX-License-Identifier: Apache-2.0
use super::*;
use serde_json::{json, Value};
const CROSS: &str = include_str!("../../examples/crossing.pcbl");
const BANK: &str = include_str!("../../examples/intent.pcbl");
fn ir(c: &Case) -> Value {
    serde_json::from_slice(&fs::read(c.dir.join("board/board.ir.json")).unwrap()).unwrap()
}
#[test]
fn crossover_keeps_full_width_out_and_spends_two_vias() {
    let c = Case::new("cross");
    assert!(c.ok("build", CROSS, "board").contains("TPR2 PASS"));
    let data = ir(&c);
    let routes = &data["plan"]["routes"];
    assert_eq!(routes[1]["vias_nm"].as_array().unwrap().len(), 2);
    assert_eq!(routes[1]["layers"], json!(["B.Cu", "F.Cu"]));
    assert_eq!(routes[0]["vias_nm"], json!([]));
    assert_eq!(routes[0]["avoid"], json!(["sense"]));
    for id in routes[0]["features"].as_array().unwrap() {
        let f = &data["features"][id.as_u64().unwrap() as usize];
        assert_eq!(f["radius_nm"], 250000);
        for pair in f["path_nm"].as_array().unwrap().windows(2) {
            let [a, b] = [&pair[0], &pair[1]];
            let [x, y, u, v] = [&a[0], &a[1], &b[0], &b[1]].map(|n| n.as_i64().unwrap());
            assert!(
                x.max(u) <= 5750000
                    || x.min(u) >= 8250000
                    || y.max(v) <= 2750000
                    || y.min(v) >= 10250000
            );
        }
    }
    c.ok("replay", CROSS, "board");
    fs::write(c.dir.join("board/board.plan.json"), "{}").unwrap();
    assert!(!c.run("replay", CROSS, "board").status.success());
}
#[test]
fn placement_and_routing_are_reproducible() {
    let c = Case::new("intent");
    c.ok("build", BANK, "board");
    c.ok("build", BANK, "again");
    for file in ["board.plan.json", "board.kicad_pcb", "board.ir.json"] {
        assert_eq!(
            fs::read(c.dir.join("board").join(file)).unwrap(),
            fs::read(c.dir.join("again").join(file)).unwrap()
        );
    }
    let data = ir(&c);
    let plan = &data["plan"];
    let poses = plan["placements"].as_array().unwrap();
    assert_eq!(poses.len(), 7);
    for p in poses.iter().filter(|p| p["goal"]["kind"] == "between") {
        assert_eq!(p["at_nm"][0], 14000000);
    }
    let routes = plan["routes"].as_array().unwrap();
    assert_eq!(routes.len(), 10);
    assert_eq!(routes[0]["width_nm"], 500000);
    assert_eq!(routes[2]["width_nm"], 250000);
    assert_eq!(routes[1]["length_nm"], 27440000);
}
#[test]
fn impossible_or_invalid_intents_fail_before_publication() {
    let c = Case::new("reject-intent");
    for (from, to, msg) in [
        ("max_vias: 2", "max_vias: 1", "cannot route B"),
        ("0.5 mm", "0.1 mm", "width must"),
        ("avoid: sense", "avoid: xyz", "unknown keepout"),
        ("B.Cu", "X.Cu", "unknown layer"),
        ("route B", "route X", "unknown route net"),
        ("on edge.left", "near J2 within 1 mm", "no fit"),
        ("on edge.left", "near J1.1 within 1 mm", "cyclic"),
        (
            "on edge.left",
            "near J2.2 within 1 mm",
            "unknown placement pin",
        ),
    ] {
        c.fails(&CROSS.replace(from, to), msg);
    }
}
#[test]
fn solve_existing_contract_with_semantic_layout() {
    let c = Case::new("semantic-layout");
    let out = Command::new(env!("CARGO_BIN_EXE_pcbl"))
        .env_clear()
        .env("PATH", "/nonexistent")
        .args([
            "build",
            "examples/blinker.contract.pcbl",
            "--layout",
            "examples/blinker.intent.pcbl",
            "--out",
        ])
        .arg(c.dir.join("board"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let data = ir(&c);
    assert_eq!(data["plan"]["routes"].as_array().unwrap().len(), 6);
    assert_eq!(data["plan"]["placements"].as_array().unwrap().len(), 7);
    reject_changes(&c, &[(12, 2, 1), (0, 0, 26000002)]);
}

#[test]
fn manual_copper_is_preserved_by_wildcard() {
    let c = Case::new("mix");
    let manual = "route A 0.5 mm on F.Cu: J1.1 -> J2.1;";
    let src = CROSS
        .replace(
            "route A { width: 0.5 mm; prefer: F.Cu; max_vias: 0; avoid: sense; }",
            manual,
        )
        .replace("route B {", "route all {")
        .replace("on edge.left", "at (1, 7) mm");
    c.ok("build", &src, "board");
    let data = ir(&c);
    assert_eq!(data["plan"]["routes"].as_array().unwrap().len(), 1);
    assert_eq!(data["plan"]["routes"][0]["net"], "B");
    c.fails(
        &src.replace(manual, &format!("{manual} route A {{}}")),
        "mixes manual",
    );
}
#[test]
fn auto_placement_and_forward_dependencies() {
    let c = Case::new("autopose");
    let src = CROSS.split("    place J1").next().unwrap().to_owned()
        + "place J2: Contact near J1.1 within 4 mm;
place J1: Contact auto;
net A { J1.1, J2.1 }
route all {}
}";
    c.ok("build", &src, "board");
    let data = ir(&c);
    let poses = &data["plan"]["placements"];
    assert_eq!(poses[0]["at_nm"], json!([10000000, 7000000]));
    let dx = poses[1]["at_nm"][0].as_i64().unwrap() - 10000000;
    let dy = poses[1]["at_nm"][1].as_i64().unwrap() - 7000000;
    assert!((1600000_i64.pow(2)..=4000000_i64.pow(2)).contains(&(dx * dx + dy * dy)));
}

// Exercise the checker directly. No optimizer, Rust validation or replay
// comparison can account for the rejection of these numeric witnesses.
fn reject_changes(c: &Case, edits: &[(usize, usize, u32)]) {
    let checker = PathBuf::from(env!("CARGO_BIN_EXE_pcbl")).with_file_name("copper_check");
    let route = fs::read_to_string(c.dir.join("board/board.tpr"))
        .unwrap()
        .replacen("TPR2", "TPI1", 1);
    let evidence = fs::read_to_string(c.dir.join("board/board.tpi")).unwrap();
    let rows: Vec<Vec<u32>> = evidence
        .strip_prefix(&route)
        .unwrap()
        .lines()
        .map(|row| row.split_whitespace().map(|v| v.parse().unwrap()).collect())
        .collect();
    let path = c.dir.join("mutant.tpi");
    let run = |text: &str| {
        fs::write(&path, text).unwrap();
        Command::new(&checker).arg(&path).status().unwrap().code()
    };
    assert_eq!(run(&evidence), Some(0));
    assert_eq!(run(&route), Some(2));
    assert_eq!(run(&(evidence.clone() + " 1")), Some(2));
    for &(row, col, value) in edits {
        let mut changed = rows.clone();
        assert_ne!(changed[row][col], value);
        changed[row][col] = value;
        let suffix = changed
            .iter()
            .flatten()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            run(&(route.clone() + &suffix)),
            Some(1),
            "accepted row {row} field {col}"
        );
    }
}

#[test]
fn independent_routing_and_placement_checker() {
    let c = Case::new("intent-witness");
    assert!(c.ok("build", CROSS, "board").contains("TPI1 PASS"));
    reject_changes(
        &c,
        &[
            (1, 3, 1),         // forced rotation
            (1, 8, 4),         // wrong edge
            (5, 0, 1),         // pad assigned to the wrong pose
            (6, 7, 0),         // two via vertices claiming slot zero
            (8, 1, 500002),    // exact width
            (8, 7, 10000001),  // move keepout 1 nm past tangency
            (9, 2, 1),         // two vias, budget one
            (9, 3, 3),         // unavailable layer
            (10, 0, 200001),   // copper edge margin
            (11, 0, 500001),   // class width
            (11, 1, 20000000), // class gap
        ],
    );
    let bank = Case::new("intent-anchors");
    bank.ok("build", BANK, "board");
    reject_changes(
        &bank,
        &[
            (0, 3, 10000000), // envelope separation
            (3, 10, 3999999), // 4 mm proximity, one nm too small
            (4, 10, 16),      // second anchor no longer collinear
            (4, 9, 99),       // invalid anchor
        ],
    );
}

#[test]
fn via_annulus_respects_keepout_even_when_trace_clears() {
    let c = Case::new("annulus");
    let src = CROSS.replace(
        "route B {",
        "keepout ring from (10.3, 1.9) mm to (11, 2.1) mm; route B { avoid: ring;",
    );
    c.ok("build", &src, "board");
    assert_eq!(
        ir(&c)["plan"]["routes"][1]["vias_nm"][0],
        json!([10000000, 2000000])
    );
    // 0.15 mm trace still clears. Only the 0.30 mm via radius intrudes.
    reject_changes(&c, &[(9, 4, 10299999)]);
}
/// Each ground pad gets a way to the pour on the back, and tracks that cut the pour do
/// not leave a part of it alone. The checker would refuse a pad that is not joined.
#[test]
fn pads_are_joined_to_a_pour() {
    let c = Case::new("plane");
    let text = fs::read_to_string("examples/blinker.intent.pcbl").unwrap();
    let layout = c.dir.join("plane.pcbl");
    let build = |to: &str, out: &str| {
        let text = text.replace("route all {}", to);
        fs::write(&layout, text).unwrap();
        let r = Command::new(env!("CARGO_BIN_EXE_pcbl"))
            .env_clear()
            .args(["build", "examples/blinker.contract.pcbl", "--layout"])
            .arg(&layout)
            .arg("--out")
            .arg(c.dir.join(out))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&r.stderr).to_string();
        (r.status.success(), said)
    };
    let (passed, said) = build("pour GND on B.Cu; route all {}", "alone");
    assert!(!passed && said.contains("is not joined"), "{said}");
    let (passed, said) = build("pour GND on B.Cu; route GND {} route all {}", "board");
    assert!(passed, "{said}");
    assert_eq!(ir(&c)["plan"]["routes"].as_array().unwrap().len(), 5);
}
