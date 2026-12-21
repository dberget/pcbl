// SPDX-License-Identifier: Apache-2.0
//! Firmware that tests a board after it was soldered, written from its wiring:
//! shorts between pins, pins that are stuck, and each light, buzzer and button.
use crate::{
    board::Board,
    firmware::{chips, port},
};
use std::fmt::Write;

enum Job {
    /// Part, and the level at which it shines.
    Light(String, bool),
    Button(String),
    Buzzer(String),
    Send,
    /// Another part drives this net, or it is the programming pin.
    Leave,
    Other,
}
fn job(b: &Board, chip: usize, net: usize, pin: &str) -> Job {
    let volts = |n: usize| b.d.top.nets.get(n).and_then(|n| n.volts);
    let zero = |n: usize| volts(n) == Some((0, 0));
    let supply = |n: usize| volts(n).is_some_and(|v| v.0 > 0) || driven(b, n);
    let kind = |i: usize| b.d.parts[&b.instances[i].ty].kind.as_str();
    let value = |i: usize| b.instances[i].value.as_str();
    // The net on the other side of a part with two nets.
    let across = |part: usize, n: usize| {
        let mut o = b.pins.iter().filter(|p| p.part == part && p.net != n);
        o.next().filter(|p| p.reason == 0).map(|p| p.net)
    };
    let others = |n: usize| b.pins.iter().filter(move |p| p.net == n && p.part != chip);
    // The programming pin, and the line on which an adapter talks.
    if pin == "PA0" || pin == "PB3" && b.names[net] == "RX" {
        return Job::Leave;
    }
    if pin == "PB2" && b.names[net] == "TX" {
        return Job::Send;
    }
    let light = |n: usize| -> Option<Job> {
        for p in others(n).filter(|p| kind(p.part) == "led") {
            let far = across(p.part, n)?;
            let name = b.instances[p.part].name.clone();
            let anode = p.pin.num == "A" || p.pin.alias == "A";
            if anode && zero(far) {
                return Some(Job::Light(name, true));
            }
            if !anode && supply(far) {
                return Some(Job::Light(name, false));
            }
        }
        None
    };
    if let Some(l) = light(net) {
        return l;
    }
    for p in others(net) {
        let far = across(p.part, net);
        let name = || b.instances[p.part].name.clone();
        if kind(p.part) == "resistor" {
            // The resistor in front of an LED, from either side.
            if let Some(l) = far.filter(|&n| !zero(n) && !supply(n)).and_then(light) {
                return l;
            }
        }
        if value(p.part).starts_with("button") && far.is_some_and(zero) {
            return Job::Button(name());
        }
        if value(p.part).starts_with("buzzer") {
            return Job::Buzzer(name());
        }
        if p.pin.drives.is_some() || p.pin.dir == "Output" {
            return Job::Leave;
        }
    }
    Job::Other
}
fn driven(b: &Board, net: usize) -> bool {
    b.pins
        .iter()
        .any(|p| p.net == net && p.pin.dir == "Power" && p.pin.drives.is_some())
}

/// A C file for each ATtiny1614. It needs nothing but avr-gcc.
pub fn programs(b: &Board) -> Vec<(String, String)> {
    let mut out = vec![];
    for (i, p) in chips(b) {
        if !p.value.starts_with("ATtiny1614") {
            continue;
        }
        let mut rows = String::new();
        let (mut send, mut count) = (false, 0);
        for q in b.pins.iter().filter(|q| q.part == i && q.reason == 0) {
            let Some((letter, bit)) = port(&q.pin.alias) else {
                continue;
            };
            let (kind, name) = match job(b, i, q.net, &format!("P{letter}{bit}")) {
                Job::Light(n, true) => ("LIGHT", n),
                Job::Light(n, false) => ("LIGHT_LOW", n),
                Job::Button(n) => ("BUTTON", n),
                Job::Buzzer(n) => ("BUZZER", n),
                Job::Other => ("OTHER", String::new()),
                Job::Leave => continue,
                Job::Send => {
                    send = true;
                    continue;
                }
            };
            count += 1;
            writeln!(
                rows,
                "    {{&PORT{letter}, {bit}, {kind}, \"{}\", \"{name}\"}},",
                b.names[q.net]
            )
            .unwrap()
        }
        if count == 0 {
            continue;
        }
        let text = include_str!("selftest.c")
            .replace("@board@", &b.d.name)
            .replace("@chip@", &p.name)
            .replace("@rows@", &rows)
            .replace("@send@", if send { "1" } else { "0" });
        out.push((format!("board.{}.test.c", p.name.replace('.', "_")), text))
    }
    out
}
