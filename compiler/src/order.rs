// SPDX-License-Identifier: Apache-2.0
//! The order button of board.html. It hands the board to a shop, where the
//! person sees a preview and the price, and decides.
use crate::{board::Board, explain::mm};
use std::{collections::BTreeMap, fmt::Write};

/// What OSH Park needs for two layers, in nm, from docs.oshpark.com in December 2026.
const LIMITS: [(&str, i64); 4] = [
    ("min_trace_width", 152_400),
    ("min_clearance", 152_400),
    ("min_via_drill", 254_000),
    ("min_annular_ring", 127_000),
];
const EDGE: i64 = 381_000;
const LEAST: i64 = 6_350_000;
const MOST: (i64, i64) = (406_400_000, 558_800_000);
/// US dollars per square inch, for three boards.
const PRICE: f64 = 5.0;

/// Why the shop cannot be sure to make this board. The limits of the source
/// are what was proved, so it is enough to compare those.
fn problems(b: &Board) -> Vec<String> {
    let mut out = vec![];
    for (key, need) in LIMITS {
        let has = b.d.fab[key];
        if has < need {
            out.push(format!(
                "{key} is {} mm, and has to be {} mm",
                mm(has),
                mm(need)
            ))
        }
    }
    let edge = b.d.edge.unwrap_or(0);
    if edge < EDGE {
        out.push(format!(
            "edge_clearance is {} mm, and has to be {} mm",
            mm(edge),
            mm(EDGE)
        ))
    }
    if b.layers != 2 {
        out.push("this button is for boards with two layers".into())
    }
    let (short, long) = (b.d.size.0.min(b.d.size.1), b.d.size.0.max(b.d.size.1));
    if short < LEAST || short > MOST.0 || long > MOST.1 {
        out.push(format!(
            "a board of {} x {} mm is outside their sizes",
            mm(b.d.size.0),
            mm(b.d.size.1)
        ))
    }
    out
}
fn text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}
/// Equal parts together, with the places where they go.
fn parts(b: &Board) -> String {
    let mut all: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for p in &b.instances {
        all.entry((&p.ty, &p.value)).or_default().push(&p.name)
    }
    let mut o = String::new();
    for ((ty, value), names) in all {
        writeln!(o, "{} x {ty} {value}: {}", names.len(), names.join(" ")).unwrap()
    }
    o
}
pub fn button(b: &Board, kicad: &str) -> String {
    let bad = problems(b);
    let list = format!("<pre id=\"order-parts\">{}</pre>", text(&parts(b)));
    let area = b.d.size.0 as f64 * b.d.size.1 as f64 / 25_400_000f64.powi(2);
    let name = b.d.name.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let (title, body, form, file) = if bad.is_empty() {
        (
            "Order bare boards from OSH Park",
            format!(
                "<p>This sends the board to oshpark.com and opens their page with it. There you see a preview and the price, and nothing is ordered before you pay.</p><ul><li>{} x {} mm, about ${:.0} for three boards</li><li>Its proved limits meet what they ask for two layers</li><li>Check the footprints against the parts that you buy</li></ul>You also need these parts, for one board:{list}",
                mm(b.d.size.0), mm(b.d.size.1), area * PRICE
            ),
            format!("<form action=\"https://oshpark.com/import\" method=\"post\" enctype=\"multipart/form-data\" target=\"_blank\"><input type=\"file\" name=\"file\" id=\"order-file\" data-name=\"{name}.kicad_pcb\" hidden><button>Open at OSH Park</button></form>"),
            serde_json::to_string(kicad).unwrap().replace('<', "\\u003c"),
        )
    } else {
        let mut o = String::from(
            "<p>OSH Park may not be able to make this board, because of its limits:</p><ul>",
        );
        for p in bad {
            write!(o, "<li>{}</li>", text(&p)).unwrap()
        }
        (
            "Not ready to order",
            o + "</ul><p>Change them in the source and build again.</p>" + &list,
            String::new(),
            "null".into(),
        )
    };
    include_str!("order.html")
        .replace("@title@", title)
        .replace("@body@", &body)
        .replace("@form@", &form)
        .replace("@file@", &file)
}
