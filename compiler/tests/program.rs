// SPDX-License-Identifier: Apache-2.0
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
const EXAMPLE: &str = include_str!("../examples/filter-bank.pcbl");
struct Case {
    dir: PathBuf,
}
impl Case {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tpl-{}-{tag}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self { dir }
    }
    fn run(&self, mode: &str, text: &str, out: &str) -> Output {
        let src = self.dir.join("test.pcbl");
        fs::write(&src, text).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pcbl"));
        cmd.env_clear()
            .env("PATH", "/nonexistent")
            .arg(mode)
            .arg(src);
        if mode != "expand" {
            cmd.arg("--out").arg(self.dir.join(out));
        }
        cmd.output().unwrap()
    }
    fn ok(&self, mode: &str, text: &str, out: &str) -> String {
        let r = self.run(mode, text, out);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        String::from_utf8(r.stdout).unwrap()
    }
    fn fails(&self, text: &str, needle: &str) {
        let r = self.run("build", text, "bad");
        let msg = String::from_utf8_lossy(&r.stderr);
        assert_eq!(r.status.code(), Some(1), "{msg}");
        assert!(msg.contains(needle), "{needle} absent in {msg}");
        assert!(!self.dir.join("bad").exists())
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn expanding_preserves_all_evidence() {
    let c = Case::new("flat");
    c.ok("build", EXAMPLE, "bank");
    c.ok("replay", EXAMPLE, "bank");
    let text = c.ok("expand", EXAMPLE, "");
    assert_eq!(
        text,
        fs::read_to_string(c.dir.join("bank/source.expanded.pcbl")).unwrap()
    );
    assert!(text.contains("place R5: Resistor 1 kOhm"));
    c.ok("build", &text, "flat");
    for ext in ["tpp", "tpa", "tpd", "tpc", "tpr", "kicad_pcb", "svg"] {
        let file = |name: &str| fs::read(c.dir.join(format!("{name}/board.{ext}"))).unwrap();
        assert_eq!(file("flat"), file("bank"), "{ext}");
    }
    let ir: serde_json::Value =
        serde_json::from_slice(&fs::read(c.dir.join("bank/board.ir.json")).unwrap()).unwrap();
    assert_eq!(ir["constants"]["peak"]["display"], "3.3 mA");
    assert_eq!(ir["constants"]["power"]["display"], "10.89 mW");
    assert_eq!(ir["component_origins"].as_array().unwrap().len(), 25);
    for f in ir["features"].as_array().unwrap() {
        let n = f["source"]["expanded_line"].as_u64().unwrap() as usize;
        assert_eq!(
            f["source"]["expanded"],
            text.lines().nth(n - 1).unwrap().trim()
        );
    }
    fs::write(c.dir.join("bank/source.expanded.pcbl"), "modified").unwrap();
    assert!(!c.run("replay", EXAMPLE, "bank").status.success())
}

#[test]
fn generics_units_recursion_and_scope() {
    let c = Case::new("types");
    let prefix = r#"
 fn lesser<T>(x:T, y:T) -> T {return if x < y { x } else { y };}
 fn sum(n:Int) -> Int { return if n == 0 {0} else {n + sum(n - 1)}; }
 fn first<T,U>(a:T, b:U) -> T {return a;}
 const supply: Voltage = lesser::<Voltage>(5 V, 3300 mV);
 const resistance: Resistance = first(330 Ohm, 1 mm);
 assert(supply / resistance == 10 mA);
 assert(10 mA * resistance == supply);
 assert(supply * 10 mA == 33 mW);
 assert(1 / (1 kOhm * 100 nF) == 10 kHz);
 assert(1 mH / 1 kOhm == 1 us);
 assert(1 V * 1 uF == 1 uC);
 assert(5 W * 2 s == 10 J);
 assert(1 mil == 25.4 um);
 assert(1 / 3 * 3 == 1);
 assert(sum(6) == 21);
 assert(sum i in 1..5 { i * 1 mA } == 10 mA);
 assert(sum i in 1..1 { 1 V / 0 A } == 0 Ohm);
 assert(true || 1 / 0 == 0);
 for i in 0..2 { for j in 1..4 { let local = i + j; assert(local > 0); } }
 "#;
    c.ok("build", &format!("{prefix}\n{EXAMPLE}"), "ok");
}
#[test]
fn changing_a_single_parameter_regenerates_geometry() {
    let c = Case::new("sweep");
    for n in [1, 3, 12] {
        let text=EXAMPLE.replace("channels: Int = 6",&format!("channels: Int = {n}"))
 .replace("emit channel(i, load, filter);","if i % 2 == 0 { emit channel(i, load, filter); } else { emit channel(i, 2 kOhm, 50 nF); }");
        let dir = n.to_string();
        let status = c.ok("build", &text, &dir);
        assert!(status.contains(&format!("{} components", 4 * n + 1)));
        let flat = fs::read_to_string(c.dir.join(&dir).join("source.expanded.pcbl")).unwrap();
        assert_eq!(flat.matches("Resistor 2 kOhm").count(), n / 2);
    }
}
#[test]
fn rejects_invalid_programs_before_output() {
    let c = Case::new("bad");
    for (prefix, msg) in [
        ("const bad = 1 A + 1 V;", "type mismatch"),
        ("const bad: Voltage = 3 mm;", "expected Voltage"),
        ("const bad = maximum(1 mA, 1 mm);", "expected Current"),
        (
            "const bad = maximum::<Voltage>(1 A,1 A);",
            "expected Voltage",
        ),
        ("const bad = maximum(1 A);", "expects 2 arguments"),
        ("fn bad<T>(x:T)->T{return 3 V;}", "expected T"),
        ("fn bad(x:Power)->Current{return x;}", "expected Current"),
        (
            "fn bad(x:Int)->Int{return if true { x } else { 1 mm };}",
            "expected Int",
        ),
        ("const bad = 3 V / 0 A;", "division by zero"),
        ("assert(1 A);", "expected Bool"),
        ("const bad = sum i in 0..3 { true };", "sum requires"),
        ("assert(false,\"rating breached\");", "rating breached"),
        ("for i in 0..10001 {}", "loop range"),
        ("for i in 1..0 {}", "loop range"),
        ("for i in 0..3 mm {}", "expected Int"),
        ("for i in 0..2 {} const bad = i;", "unknown value"),
        (
            "const bad = 100000000000000000000 * 100000000000000000000;",
            "overflow",
        ),
        (
            "fn recur(n:Int)->Int {return recur(n);} const bad = recur(0);",
            "recursion",
        ),
        ("fn recur(){ emit recur(); } emit recur();", "recursion"),
        ("const bad = unknown(42);", "unknown function"),
        ("const bad = 1 V;const bad = 2 V;", "duplicate binding"),
        ("if false { assert(1 A == 1 V); }", "type mismatch"),
    ] {
        c.fails(&format!("{prefix}\n{EXAMPLE}"), msg)
    }
    c.fails(
        &EXAMPLE.replace("Resistor $(r)", "Resistor $(c)"),
        "expects Resistance",
    );
    c.fails(
        &EXAMPLE.replace("pitch: Length = 6 mm", "pitch: Length = 6 mm + 1 nm / 2"),
        "off grid",
    );
    c.fails(
        &EXAMPLE.replace("rail: Voltage = 3.3 V", "rail: Voltage = 12 V"),
        "power budget",
    );
}

#[test]
fn contract_constants_are_visible_but_protected_in_layout() {
    let c = Case::new("layout");
    let src = c.dir.join("c.pcbl");
    let layout = c.dir.join("l.pcbl");
    fs::write(
        &src,
        format!(
            "const feed: Length = 500 um;\n{}",
            include_str!("../examples/blinker.contract.pcbl")
        ),
    )
    .unwrap();
    let text = include_str!("../examples/blinker.layout.pcbl")
        .replace("0.5 mm on F.Cu", "$(feed) on F.Cu");
    let run = |input: &str, dir: &str| {
        fs::write(&layout, input).unwrap();
        Command::new(env!("CARGO_BIN_EXE_pcbl"))
            .env_clear()
            .env("PATH", "/nonexistent")
            .arg("build")
            .arg(&src)
            .arg("--layout")
            .arg(&layout)
            .arg("--out")
            .arg(c.dir.join(dir))
            .output()
            .unwrap()
    };
    let ok = run(&text, "pass");
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert!(fs::read_to_string(c.dir.join("pass/layout.expanded.pcbl"))
        .unwrap()
        .contains("route VCC 0.5 mm"));
    let bad = run(&format!("const feed = 1 mm;\n{text}"), "fail");
    assert!(String::from_utf8_lossy(&bad.stderr).contains("duplicate binding feed"));
    let escape = run(
        "fn inject() { net X { J1.1 } } layout Blinker 26 x 20 mm { emit inject(); }",
        "escape",
    );
    assert!(String::from_utf8_lossy(&escape.stderr).contains("unsupported layout clause"));
}

#[test]
fn generic_generators_and_bounded_expansion() {
    let c = Case::new("generic");
    let text = EXAMPLE
        .replace(
            "fn channel(i: Int, r: Resistance, c: Capacitance)",
            "fn channel<R,C>(i: Int, r: R, c: C)",
        )
        .replace(
            "emit channel(i,",
            "emit channel::<Resistance,Capacitance>(i,",
        );
    c.ok("build", &text, "generic");
    c.fails(
        &format!("for i in 0..1000 {{ for j in 0..1000 {{}} }}\n{EXAMPLE}"),
        "budget exhausted",
    );
}

#[path = "program/intent.rs"]
mod intent;
