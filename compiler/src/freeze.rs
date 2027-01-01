//! Write a layout that the compiler solved with every place and track spelled out.
use crate::{board::layer_name, board::Shape, explain::mm, lang, lang::Pt, Made};
use anyhow::{bail, ensure, Context, Result};
use std::{fmt::Write, ops::Range};

/// Where `layout NAME ... { ... }` stands in a file, outside of everything else.
fn block(text: &str, name: &str) -> Option<Range<usize>> {
    let s = text.as_bytes();
    let (mut i, mut depth) = (0, 0);
    // The last two words, and where the first of them begins.
    let mut words = [("", 0), ("", 0)];
    let mut found = None;
    while i < s.len() {
        let start = i;
        i += 1;
        match s[start] {
            b'"' => i += text[i..].find('"')? + 1,
            b'/' if s.get(i) == Some(&b'/') => i += text[i..].find('\n').unwrap_or(s.len() - i),
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    if let Some(from) = found {
                        return Some(from..i);
                    }
                }
            }
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_') {
                    i += 1
                }
                words = [words[1], (&text[start..i], start)];
                if depth == 0 && words[0].0 == "layout" && words[1].0 == name {
                    found = Some(words[0].1)
                }
            }
            _ => {}
        }
    }
    None
}

fn at(p: Pt) -> String {
    format!("({}, {}) mm", mm(p.0), mm(p.1))
}

/// The lines of a KiCad board without their order and ids. Copper of blocks comes
/// before that of the router, but after what is drawn by hand.
fn drawn(kicad: &str) -> Vec<&str> {
    let mut v: Vec<_> = kicad
        .lines()
        .map(|l| l.split(" (uuid ").next().unwrap_or(l))
        .collect();
    v.sort();
    v
}

/// The file that has the layout, with that layout in coordinates.
pub fn freeze(src: &str, layout: Option<&str>) -> Result<String> {
    ensure!(
        !lang::product::is_product(src),
        "a product has several boards. Freeze them one by one"
    );
    let Made {
        design: d,
        copper,
        files,
        ..
    } = crate::compile(src, layout)?;
    if !d.chosen.is_empty() {
        let pins: Vec<_> = d
            .chosen
            .iter()
            .map(|(k, p)| format!("{k} is {}", p.alias))
            .collect();
        bail!(
            "the compiler chose pins from pools, and a layout cannot say which. Name them in the nets first: {}",
            pins.join(", ")
        )
    }
    let text = layout.unwrap_or(src);
    let place = block(text, &d.name).with_context(|| {
        format!(
            "there is no layout {} {{ ... }} to replace. Write a board block as a circuit and a layout",
            d.name
        )
    })?;
    let without = format!("{}{}", &text[..place.start], &text[place.end..]);
    // What the contract places, the layout must not.
    let fixed = lang::parse(if layout.is_some() { src } else { &without }, None)?
        .top
        .places;
    let mut o = format!(
        "layout {} {} x {} mm {{\n",
        d.name,
        mm(d.size.0),
        mm(d.size.1)
    );
    for (name, _, _) in &d.top.uses {
        if !fixed.contains_key(name) {
            let (p, turn) = d.top.places[name];
            writeln!(
                o,
                "    place {name} at {} rotate {}{};",
                at(p),
                turn % 4 * 90,
                if turn > 3 { " back" } else { "" }
            )?
        }
    }
    let layers = d.fab["copper_layers"] as usize;
    // Copper of a block is in the layout of its module.
    for f in copper.iter().filter(|f| f.block.is_empty()) {
        match &f.shape {
            Shape::Trace(points) => {
                let path: Vec<_> = points.iter().map(|&p| at(p)).collect();
                writeln!(
                    o,
                    "    route {} {} mm on {}: {};",
                    d.top.nets[f.net].name,
                    mm(f.size.0),
                    layer_name(f.layer, layers),
                    path.join(" -> ")
                )?
            }
            Shape::Via => writeln!(
                o,
                "    via {} at {} size {} mm drill {} mm;",
                d.top.nets[f.net].name,
                at(f.at),
                mm(f.size.0),
                mm(f.drill)
            )?,
            Shape::Pad(_) | Shape::Fill(_) => {}
        }
    }
    for p in crate::board::elaborate(&d)?.pours {
        let corners: Vec<_> = p.area.iter().map(|&q| at(q)).collect();
        writeln!(
            o,
            "    pour {} on {}{}{}{};",
            d.top.nets[p.net].name,
            layer_name(p.layer, layers),
            if corners.is_empty() { "" } else { " in " },
            corners.join(" -> "),
            if p.solid { " solid" } else { "" }
        )?
    }
    o += "}";
    let out = format!("{}{o}{}", &text[..place.start], &text[place.end..]);
    let again = match layout {
        Some(_) => crate::compile(src, Some(&out)),
        None => crate::compile(&out, None),
    }
    .context("the frozen layout does not compile")?;
    ensure!(
        drawn(&files["board.kicad_pcb"]) == drawn(&again.files["board.kicad_pcb"]),
        "the frozen layout gives another board. This is a fault in pcbl freeze"
    );
    Ok(out)
}

#[test]
fn finds_the_layout() {
    let t = "// layout A {\nlayout M { x }\ncircuit A { \"layout A {}\" }\nlayout A 1 x 2 mm { a { \"}\" } } fn";
    assert_eq!(
        &t[block(t, "A").unwrap()],
        "layout A 1 x 2 mm { a { \"}\" } }"
    );
    assert!(block(t, "B").is_none())
}
