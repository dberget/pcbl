// SPDX-License-Identifier: Apache-2.0
//! The logger with its firmware, whole and with one thing broken at a time.
use std::{fs, path::PathBuf, process::Command, sync::atomic::*};

const F: &str = "tests/fixtures/";
const SCRIPT: &str = "examples/logger/logger.sim";
static NEXT: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn sim(net: &str, firmware: &str, script: &str, page: bool) -> (i32, String, String) {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let d = Dir(std::env::temp_dir().join(format!("pcbl-sim-{}-{n}", std::process::id())));
    fs::create_dir(&d.0).unwrap();
    fs::write(d.0.join("board.net.json"), net).unwrap();
    fs::copy(format!("{F}logger/board.svg"), d.0.join("board.svg")).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_pcbl-sim"));
    c.arg(&d.0)
        .args(["--firmware", firmware, "--script", script]);
    if page {
        c.arg("--page").arg(d.0.join("p.html"));
    }
    let r = c.output().unwrap();
    let text = String::from_utf8_lossy(&r.stdout) + String::from_utf8_lossy(&r.stderr);
    let html = fs::read_to_string(d.0.join("p.html")).unwrap_or_default();
    (r.status.code().unwrap_or(-1), text.into(), html)
}
fn net() -> String {
    fs::read_to_string(format!("{F}logger/board.net.json")).unwrap()
}
fn hex(name: &str) -> String {
    format!("{F}{name}.hex")
}
/// The text of one part in the netlist.
fn part(net: &str, reference: &str) -> String {
    let all: Vec<&str> = net.split("\n    {\n").collect();
    let key = format!("\"reference\": \"{reference}\"");
    all.iter().find(|p| p.contains(&key)).unwrap().to_string()
}
/// Exchange the nets of two pins, or put both on the net of the second.
fn rewire(net: &str, reference: &str, a: &str, b: &str, swap: bool) -> String {
    let old = part(net, reference);
    let line = |number: &str| {
        let pin = old
            .split("\"accepts\"")
            .find(|p| p.contains(&format!("\"number\": \"{number}\"")))
            .unwrap();
        pin.lines()
            .find(|l| l.contains("\"net\""))
            .unwrap()
            .trim()
            .to_string()
    };
    let (x, y) = (line(a), line(b));
    let new: Vec<String> = old
        .split("\"accepts\"")
        .map(|p| {
            if p.contains(&format!("\"number\": \"{a}\"")) {
                p.replacen(&x, &y, 1)
            } else if swap && p.contains(&format!("\"number\": \"{b}\"")) {
                p.replacen(&y, &x, 1)
            } else {
                p.to_string()
            }
        })
        .collect();
    let new = new.join("\"accepts\"");
    assert_ne!(old, new);
    net.replacen(&old, &new, 1)
}
fn fails(net: &str, firmware: &str, says: &str) {
    let (code, text, _) = sim(net, &hex(firmware), SCRIPT, false);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains(says), "expected {says:?} in\n{text}")
}

#[test]
fn runs() {
    let (code, text, html) = sim(&net(), &hex("logger"), SCRIPT, true);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("T 23.50 C, RH 41.00 %"));
    assert!(html.contains("<svg") && html.contains("names:[\"VBUS\""));
    assert!(!html.contains("/*DATA*/"))
}
fn example(name: &str, change: impl Fn(String) -> String) -> (i32, String) {
    let net = change(fs::read_to_string(format!("{F}{name}/board.net.json")).unwrap());
    let script = format!("examples/{name}/{name}.sim");
    let (code, text, _) = sim(&net, &format!("{F}{name}/{name}.hex"), &script, true);
    (code, text)
}
/// What the example shows, without the times.
fn pictures(text: &str) -> String {
    let line = |l: &&str| l.contains(['#', '█', '▀', '▄']) || l.starts_with(". ");
    text.lines()
        .filter(line)
        .map(|l| format!("{}\n", l.trim_end()))
        .collect()
}
fn shows(name: &str) {
    let (code, text) = example(name, |n| n);
    assert_eq!(code, 0, "{text}");
    let want = fs::read_to_string(format!("{F}{name}/shown.txt")).unwrap();
    assert!(pictures(&text) == want, "{text}")
}
#[test]
fn matrix() {
    shows("matrix")
}
#[test]
fn weather() {
    shows("weather")
}
#[test]
fn simon() {
    let (code, text) = example("simon", |n| n);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("game over in round 6"))
}
/// Two boards joined by a cable, with the firmware of the single one.
#[test]
fn station() {
    let (code, text) = example("station", |n| n);
    assert_eq!(code, 0, "{text}");
    let want = fs::read_to_string(format!("{F}weather/shown.txt")).unwrap();
    assert!(pictures(&text) == want, "{text}");
    // The same bus on a cable of 3 m.
    let (code, text) = example("station", |n| {
        let long = n.replace("\"cable_nm\": 300000000", "\"cable_nm\": 3000000000");
        assert_ne!(n, long);
        long
    });
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("net SCL is pulled up through 2.2 kOhm"),
        "{text}"
    )
}
/// The test that pcbl writes for a soldered board: it passes a good one, and
/// names each solder bridge.
#[test]
fn selftest() {
    let net = fs::read_to_string(format!("{F}simon/board.net.json")).unwrap();
    let firmware = format!("{F}simon/test.hex");
    let dir = std::env::temp_dir();
    let run = |net: &str, name: &str, script: &str| {
        let p = dir.join(format!("selftest-{}-{name}.sim", std::process::id()));
        fs::write(&p, format!("serial TX RX 115200\n{script}")).unwrap();
        let r = sim(net, &firmware, p.to_str().unwrap(), false);
        fs::remove_file(p).unwrap();
        r
    };
    let mut good = String::new();
    for d in ["D1", "D2", "D3", "D4"] {
        good += &format!("expect {d} blinks 1 within 3 s\n")
    }
    for s in ["SW1", "SW3", "SW4", "SW2"] {
        good += &format!("expect serial \"press {s}\" within 3 s\npress {s} for 100 ms\n")
    }
    let (code, text, _) = run(
        &net,
        "good",
        &(good + "expect serial \"ALL OK\" within 1 s\n"),
    );
    assert_eq!(code, 0, "{text}");
    // Nobody presses SW1.
    let (_, text, _) = run(&net, "button", "wait 14 s\n");
    assert!(text.contains("FAULT SW1 was not seen"), "{text}");
    let index = |n: &str| {
        let nets = net.split("\"parts\"").next().unwrap();
        let names = nets.split("\"name\": \"").skip(1);
        names
            .map(|x| x.split('"').next().unwrap())
            .position(|x| x == n)
            .unwrap()
    };
    for (a, b, says) in [
        ("KEY1", "KEY3", "FAULT KEY1 is joined to KEY3"),
        ("LED2", "LED3", "FAULT LED3 is joined to LED2"),
        ("LED1", "KEY2", "FAULT LED1 is joined to KEY2"),
        ("LED4", "GND", "FAULT LED4 is shorted"),
        ("TONE", "GND", "FAULT TONE is stuck low"),
    ] {
        let pin = |k: &str, n: &str| {
            format!(
                "{{\"number\": \"{k}\", \"name\": \"{k}\", \"net\": {}}}",
                index(n)
            )
        };
        let solder = format!("\"parts\": [{{\"reference\": \"X\", \"kind\": \"resistor\", \"value\": \"0R5\", \"pins\": [{}, {}]}},", pin("1", a), pin("2", b));
        let bad = net.replacen("\"parts\": [", &solder, 1);
        assert_ne!(bad, net);
        let (_, text, _) = run(&bad, a, "wait 200 ms\n");
        assert!(text.contains(says), "{says}\n{text}")
    }
}
#[test]
fn piano() {
    let (code, text) = example("piano", |n| n);
    assert_eq!(code, 0, "{text}")
}
#[test]
fn broken_examples() {
    for (name, part, a, b, says) in [
        ("weather", "DS1", "3", "4", "expect DS1 on"),
        ("simon", "U1", "3", "4", "round 2"),
        ("piano", "U1", "2", "3", "expect BZ1 659"),
        ("matrix", "U2", "11", "12", "expect leds"),
        ("matrix", "U3", "3", "4", "expect leds"),
    ] {
        let (code, text) = example(name, |n| rewire(&n, part, a, b, true));
        assert_eq!(code, 1, "{text}");
        assert!(text.contains("FAILED") && text.contains(says), "{text}")
    }
}
#[test]
fn computes_like_another_processor() {
    let script = std::env::temp_dir().join(format!("arith-{}.sim", std::process::id()));
    fs::write(
        &script,
        "serial TX RX 115200\nexpect serial \".\\n\" within 60 s\n",
    )
    .unwrap();
    let (code, text, _) = sim(&net(), &hex("arith"), script.to_str().unwrap(), false);
    fs::remove_file(script).unwrap();
    assert_eq!(code, 0, "{text}");
    let got: String = text
        .lines()
        .filter_map(|l| l.split_once("serial  "))
        .map(|l| format!("{}\n", l.1))
        .collect();
    assert_eq!(got, fs::read_to_string(format!("{F}arith.txt")).unwrap());
    assert!(got.lines().count() > 10)
}
#[test]
fn broken_boards() {
    let n = net();
    fails(&rewire(&n, "U2", "13", "12", true), "logger", "D1 on");
    fails(&rewire(&n, "D1", "1", "2", true), "logger", "D1 on");
    fails(
        &rewire(&n, "U3", "2", "3", true),
        "logger",
        "sensor error 1",
    );
    fails(
        &rewire(&n, "R4", "1", "2", false),
        "logger",
        "SDA is low while it sends a one",
    );
    fails(
        &rewire(&n, "R3", "1", "2", false),
        "logger",
        "SCL does not rise",
    );
    fails(&n.replace("\"4k7\"", "\"10M\""), "logger", "I2C allows");
    fails(
        &n.replacen("4400000", "3000000", 1)
            .replacen("5500000", "3000000", 1),
        "logger",
        "it is at 0.000 V",
    );
    let names = n
        .replace("\"PA3\"", "\"PAX\"")
        .replace("\"PA2\"", "\"PA3\"")
        .replace("\"PAX\"", "\"PA2\"");
    fails(
        &names,
        "logger",
        "pin 13 of U2 is PA3 on an ATtiny1614, but the board calls it PA2",
    )
}
#[test]
fn broken_firmware() {
    let n = net();
    for (name, says) in [
        ("no-idle", "bus state is not idle"),
        ("cut-off", "went to sleep while USART0 was still sending"),
        ("tx-input", "nothing came"),
        (
            "too-fast",
            "20.0 MHz, but at 3.30 V it can only do 13.3 MHz",
        ),
        ("locked-clock", "without unlocking it"),
        ("no-interrupts", "never wakes up"),
        ("too-early", "sensor error 3"),
        ("adc", "uses ADC, which is not simulated"),
    ] {
        fails(&n, name, says)
    }
}
#[test]
fn says_what_is_wrong_with_its_input() {
    let bad = |net: &str, fw: &str, script: &str, says: &str| {
        let s = std::env::temp_dir().join(format!(
            "s-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&s, script).unwrap();
        let (code, text, _) = sim(net, fw, s.to_str().unwrap(), false);
        fs::remove_file(s).unwrap();
        assert_eq!(code, 2, "{text}");
        assert!(text.contains(says), "{text}")
    };
    let (n, f) = (net(), hex("logger"));
    bad("{}", &f, "", "not a board.net.json");
    bad(&n, "Cargo.toml", "", "not Intel HEX");
    bad(&n, &f, "wait 1 parsec", "not a time");
    bad(&n, &f, "expect D9 on", "neither a net nor an LED");
    bad(&n, &f, "expect serial \"x\"", "nothing listens");
    bad(&n, &f, "wait 1 ms now", "too much");
    bad(&n.replace("ATtiny1614", "ATmega4809"), &f, "", "0 chips")
}
/// The simulator as a page uses it: small steps, and buttons in between.
#[test]
fn live() {
    let firmware = fs::read(hex("simon/simon")).unwrap();
    let net = fs::read_to_string(format!("{F}simon/board.net.json")).unwrap();
    let mut b = pcbl_sim::live::Live::new(&net, &firmware).unwrap();
    let mut text = String::new();
    let mut frame = |b: &mut pcbl_sim::live::Live| {
        let j = pcbl_sim::json::parse(&b.frame(16_667)).unwrap();
        text += j.get("text").text().unwrap();
        assert!(j.get("problems").list().is_empty());
        let on = |l: &pcbl_sim::json::Json| l.num().unwrap() > 0.5;
        (
            j.get("leds").list().iter().position(on),
            j.get("hz").num().unwrap(),
        )
    };
    // Lights go round until a button starts the game.
    let lit: std::collections::BTreeSet<_> = (0..40).filter_map(|_| frame(&mut b).0).collect();
    assert_eq!(lit.len(), 4);
    b.press(0, true);
    (0..6).for_each(|_| {
        frame(&mut b);
    });
    b.press(0, false);
    (0..12).for_each(|_| {
        frame(&mut b);
    });
    for round in 1..=3 {
        let (mut row, mut was, mut dark, mut heard) = (vec![], None, 0, 0);
        while dark < 12 || row.len() < round {
            let (now, hz) = frame(&mut b);
            if let (Some(i), None) = (now, was) {
                row.push(i)
            }
            if let Some(i) = now {
                let right = (hz - [415.0, 310.0, 252.0, 209.0][i]).abs() < 3.0;
                // The tone begins after two periods, and ends before the frame.
                assert!(right || hz == 0.0, "light {i} with {hz} Hz");
                heard += i32::from(right)
            }
            dark = if now.is_none() { dark + 1 } else { 0 };
            was = now
        }
        assert_eq!(row.len(), round);
        assert!(heard >= 10 * round as i32, "{heard}");
        for i in row {
            b.press(i, true);
            (0..8).for_each(|_| {
                frame(&mut b);
            });
            b.press(i, false);
            (0..6).for_each(|_| {
                frame(&mut b);
            });
        }
    }
    // A button that does not exist is ignored.
    b.press(9, true);
    (0..40).for_each(|_| {
        frame(&mut b);
    });
    assert!(
        text.contains("round 4") && !text.contains("game over"),
        "{text}"
    )
}
#[test]
fn live_page() {
    let read = |n: &str| fs::read_to_string(format!("{F}weather/{n}")).unwrap();
    let fw = fs::read(hex("weather/weather")).unwrap();
    let net = read("board.net.json");
    let p = pcbl_sim::live::page(&net, &fw, &read("board.svg"), b"\0asm", "").unwrap();
    assert!(p.contains("\"wasm\":\"AGFzbQ==\"") && p.contains("\"board\":\"Weather\""));
    assert!(!p.contains("/*DATA*/") && !p.contains("<!--BOARD-->"));
    assert!(pcbl_sim::live::page(&net, b"nonsense", "", b"", "").is_err())
}
