// SPDX-License-Identifier: Apache-2.0
//! The order button of board.html. It hands the board to a shop, where the
//! person sees a preview and the price, and decides.
use crate::{
    board::{Board, Shape},
    explain::mm,
};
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
/// What JLCPCB needs for two layers without extra cost, from their page of
/// capabilities in December 2026. Holes of parts need more copper than vias.
fn problems_assembled(b: &Board) -> Vec<String> {
    let mut out = vec![];
    for (key, need) in [("min_trace_width", 100_000), ("min_clearance", 100_000)] {
        if b.d.fab[key] < need {
            out.push(format!("{key} has to be {} mm", mm(need)))
        }
    }
    if b.d.edge.unwrap_or(0) < 200_000 {
        out.push("edge_clearance has to be 0.2 mm".into())
    }
    if b.layers != 2 {
        out.push("this button is for boards with two layers".into())
    }
    for f in b.features.iter().filter(|f| f.drill > 0) {
        let via = matches!(f.shape, Shape::Via);
        let ring = if via { 75_000 } else { 180_000 };
        if f.drill < 300_000 || f.span() - f.drill < 2 * ring {
            let text = format!(
                "{} at {}: holes need 0.3 mm, with {} mm of copper around",
                if via { "a via" } else { "a pad" },
                crate::explain::spot(f.at),
                mm(ring)
            );
            out.push(text)
        }
    }
    if b.d.buys.is_empty() {
        out.push("the source has no buy lines, which say which parts to use".into())
    }
    out
}
fn list(rows: &[String]) -> String {
    rows.iter()
        .map(|r| format!("<li>{}</li>", text(r)))
        .collect()
}
pub fn button(
    b: &Board,
    kicad: &str,
    factory: &[(String, String)],
    bom: &str,
    places: &str,
) -> String {
    let area = b.d.size.0 as f64 * b.d.size.1 as f64 / 25_400_000f64.powi(2);
    let name = b.d.name.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let (bare, assembled) = (problems(b), problems_assembled(b));
    let mut body = String::from("<h3>Assembled, by JLCPCB</h3>");
    let mut data = serde_json::Map::new();
    if assembled.is_empty() {
        let left: Vec<String> = b
            .instances
            .iter()
            .filter(|p| !b.d.buys.contains_key(&(p.ty.clone(), p.value.clone())))
            .map(|p| format!("{} ({} {})", p.name, p.ty, p.value))
            .collect();
        write!(
            body,
            "<ol><li><button type=\"button\" data-get=\"zip\">Board</button> <button type=\"button\" data-get=\"bom\">Parts</button> <button type=\"button\" data-get=\"places\">Places</button> Save these three files.</li><li><a href=\"https://cart.jlcpcb.com/quote\" target=\"_blank\" rel=\"noopener\">Open JLCPCB</a> and add the board file. Turn on PCB Assembly for the top side, and set Confirm Parts Placement to Yes. The next step needs an account.</li><li>Add the other two files when it asks for BOM and CPL.</li><li>In their preview, check that pin 1 of every chip is at its dot and that the parts sit on their pads. Turn those that do not.</li></ol><p>Chips arrive empty. Firmware has to be loaded afterwards.{}</p>",
            if left.is_empty() { String::new() } else {
                format!(" Not in the parts list, so not placed: {}.", text(&left.join(", ")))
            }
        )
        .unwrap();
        data.insert(
            "zip".into(),
            factory
                .iter()
                .map(|(n, t)| (n.clone(), t.clone().into()))
                .collect::<serde_json::Map<_, _>>()
                .into(),
        );
        data.insert("bom".into(), bom.into());
        data.insert("places".into(), places.into());
    } else {
        write!(body, "<ul>{}</ul>", list(&assembled)).unwrap()
    }
    body += "<h3>Bare boards, by OSH Park</h3>";
    if bare.is_empty() {
        write!(
            body,
            "<p>{} x {} mm, about ${:.0} for three. This sends the board to oshpark.com and opens their page with a preview and the price. Nothing is ordered before you pay.</p><form action=\"https://oshpark.com/import\" method=\"post\" enctype=\"multipart/form-data\" target=\"_blank\"><input type=\"file\" name=\"file\" id=\"order-file\" data-name=\"{name}.kicad_pcb\" hidden><button>Open at OSH Park</button></form>",
            mm(b.d.size.0), mm(b.d.size.1), area * PRICE
        )
        .unwrap();
        data.insert("kicad".into(), kicad.into());
    } else {
        write!(
            body,
            "<p>The limits in the source have to be stricter:</p><ul>{}</ul>",
            list(&bare)
        )
        .unwrap()
    }
    write!(body, "<h3>Parts</h3><p>Check the footprints against the parts that you use.</p><pre id=\"order-parts\">{}</pre>", text(&parts(b))).unwrap();
    data.insert("name".into(), name.into());
    include_str!("order.html")
        .replacen("@body@", &body, 1)
        .replacen(
            "@data@",
            &serde_json::Value::from(data)
                .to_string()
                .replace('<', "\\u003c"),
            1,
        )
}
