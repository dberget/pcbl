// SPDX-License-Identifier: Apache-2.0
//! What firmware and the simulator need: the netlist, and a C header with the
//! pins of each AVR chip by the name of their net.
use crate::{
    board::{Board, Instance},
    lang::{Bound, Limits},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fmt::Write};

fn bound(b: &Bound) -> Value {
    json!({"pin": b.pin, "factor_ppm": b.factor, "offset_uv": b.offset})
}
fn limits(l: &Option<Limits>) -> Value {
    l.as_ref()
        .map_or(Value::Null, |(a, z)| json!([bound(a), bound(z)]))
}

/// Nets are in the order of the `net_id` in board.ir.json and the drawing.
pub fn netlist(b: &Board) -> String {
    let nets: Vec<_> = b
        .names
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"name": n, "volts_uv": b.d.top.nets.get(i).and_then(|n| n.volts)}))
        .collect();
    let parts: Vec<_> = b
        .instances
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let pins: Vec<_> = b
                .pins
                .iter()
                .filter(|q| q.part == i)
                .map(|q| {
                    json!({"number": q.pin.num, "name": q.pin.alias, "kind": q.pin.dir,
                        "net": if q.reason == 0 { Some(q.net) } else { None },
                        "drives": limits(&q.pin.drives), "accepts": limits(&q.pin.accepts),
                        "levels": limits(&q.pin.levels)})
                })
                .collect();
            let part = json!({"reference": p.name, "part": p.ty, "kind": b.d.parts[&p.ty].kind,
                "value": p.value, "at_nm": p.at,
                "body_nm": b.d.parts[&p.ty].body, "body_at_nm": b.d.parts[&p.ty].offset,
                "pins": pins});
            crate::proof::pose(part, p.rot)
        })
        .collect();
    let v = json!({"schema": "pcbl.net.v1", "board": b.d.name, "nets": nets, "parts": parts});
    format!("{v:#}\n")
}

/// The port and bit in a pin name such as PA3 or RESET_N_PA0.
pub fn port(name: &str) -> Option<(char, u32)> {
    let mut c = name.rsplit('_').next()?.chars();
    if c.next()? != 'P' {
        return None;
    }
    let letter = c.next().filter(char::is_ascii_uppercase)?;
    let n = c.as_str();
    (n.len() == 1).then(|| n.parse().ok())?.map(|n| (letter, n))
}

fn word(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// The AVR chips, and their index among the parts.
pub fn chips<'a>(b: &'a Board) -> impl Iterator<Item = (usize, &'a Instance)> + 'a {
    let avr = |v: &str| v.starts_with("AT") || v.starts_with("AVR");
    b.instances
        .iter()
        .enumerate()
        .filter(move |(_, p)| avr(&p.value))
}

/// A header per AVR chip: the part's value has to begin with AT or AVR.
pub fn headers(b: &Board) -> Vec<(String, String)> {
    let mut out = vec![];
    for (i, p) in chips(b) {
        let pins: Vec<_> = b
            .pins
            .iter()
            .filter(|q| q.part == i)
            .filter_map(|q| Some((q, port(&q.pin.alias)?)))
            .collect();
        if pins.is_empty() {
            continue;
        }
        let guard = format!("PCBL_{}_{}_H", word(&b.d.name), word(&p.name)).to_uppercase();
        let mut s = format!(
            "/* {} on board {}, {}. Written by pcbl from the board, do not edit. */\n#ifndef {guard}\n#define {guard}\n#include <avr/io.h>\n",
            p.name, b.d.name, p.value
        );
        let mut seen = BTreeMap::<String, u32>::new();
        let mut spare = String::new();
        for (q, (letter, bit)) in &pins {
            if q.reason != 0 {
                write!(spare, " \\\n    X(PORT{letter}, {bit})").unwrap();
                continue;
            }
            let mut name = word(&b.names[q.net]);
            let n = seen.entry(name.clone()).or_default();
            *n += 1;
            if *n > 1 {
                write!(name, "_{n}").unwrap()
            }
            write!(
                s,
                "\n/* net {}: pin {} */\n#define {name}_PORT PORT{letter}\n#define {name}_bp {bit}\n#define {name}_bm (1 << {bit})\n#define {name}_PINCTRL PORT{letter}.PIN{bit}CTRL\n",
                b.names[q.net], q.pin.num
            )
            .unwrap()
        }
        write!(
            s,
            "\n/* Pins that the board leaves open: X(port, bit) for each. */\n#define UNUSED_PINS(X){spare}\n\n#endif\n"
        )
        .unwrap();
        out.push((format!("board.{}.h", word(&p.name)), s))
    }
    out
}

#[test]
fn port_names() {
    assert_eq!(port("PA3"), Some(('A', 3)));
    assert_eq!(port("RESET_N_PA0"), Some(('A', 0)));
    for n in ["VCC", "PIN_1", "P1", "PAD", "PA10", "Pa1", "", "SPARE"] {
        assert_eq!(port(n), None, "{n}")
    }
}
