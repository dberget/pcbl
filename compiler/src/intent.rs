// SPDX-License-Identifier: Apache-2.0
//! Encode the original requests independently of the optimizer's plan/report.
use crate::{board::*, lang::Goal, place};
use anyhow::{ensure, Context, Result};
use std::fmt::Write;

fn anchor(b: &Board, key: &str) -> Result<usize> {
    if let Some(i) = b.instances.iter().position(|p| p.name == key) {
        return Ok(i);
    }
    let pin = b.lookup(key)?;
    let mut ids = b.lands.iter().enumerate().filter(|(_, l)| l.pin == pin);
    let (i, _) = ids.next().context("missing anchor pad")?;
    ensure!(ids.next().is_none(), "ambiguous anchor {key}");
    Ok(b.instances.len() + i)
}

pub fn evidence(b: &Board, order: &[usize], start: usize, route: &str) -> Result<String> {
    let mut out = route.replacen("TPR3", "TPI2", 1);
    let d = b.d;
    let s = &d.top;
    writeln!(
        out,
        "{} {} {} {} {}",
        d.size.0,
        d.size.1,
        d.edge.unwrap_or(b.gap()),
        place::spacing(d),
        b.instances.len()
    )?;
    for p in &b.instances {
        let ((l, t), (r, u)) = place::footprint(&d.parts[&p.ty], p.rot, p.at);
        let spec = s.intents.get(&p.name);
        // A fixed edge connector can overhang the outline. Only its on-board
        // envelope participates in spacing against free parts.
        let (l, t) = if spec.is_none() {
            (l.max(0), t.max(0))
        } else {
            (l, t)
        };
        let turn = spec.map_or(p.rot, |g| g.rot.unwrap_or(8));
        let (k, a, c) = match spec.map(|g| &g.goal) {
            None => (0, p.at.0 as usize, p.at.1 as usize),
            Some(Goal::Auto) => (1, 0, 0),
            Some(Goal::Center) => (2, 0, 0),
            Some(Goal::Edge(side)) => (
                match side.as_str() {
                    "left" => 3,
                    "right" => 4,
                    "top" => 5,
                    "bottom" => 6,
                    _ => unreachable!(),
                },
                0,
                0,
            ),
            Some(Goal::Near(key, limit)) => (7, anchor(b, key)?, *limit as usize),
            Some(Goal::Between(x, y)) => (8, anchor(b, x)?, anchor(b, y)?),
        };
        writeln!(
            out,
            "{} {} {} {turn} {l} {t} {r} {u} {k} {a} {c} {}",
            p.at.0,
            p.at.1,
            p.rot,
            place::sides(&d.parts[&p.ty], p.rot)
        )?;
    }
    for l in &b.lands {
        write!(out, "{} ", b.pins[l.pin].part)?
    }
    writeln!(out)?;
    let mut count = vec![0usize; b.names.len()];
    for &i in order {
        let f = &b.features[i];
        let slot = if matches!(f.shape, Shape::Via) {
            count[f.net] += 1;
            count[f.net] - 1
        } else {
            0
        };
        write!(out, "{slot} ")?;
    }
    writeln!(out)?;
    let mut requests = vec![];
    for (net, n) in s.nets.iter().enumerate() {
        if b.features[b.lands.len()..start]
            .iter()
            .any(|f| f.net == net)
            || b.pours.iter().any(|p| p.net == net)
        {
            continue;
        }
        let Some((_, q)) = s.routes.get(&n.name).or_else(|| s.routes.get("all")) else {
            continue;
        };
        let width = b.width(net, q);
        let cap = u32::try_from(q.max_vias.unwrap_or(4)).context("via limit exceeds u32")?;
        let face = (1..=b.layers)
            .find(|&f| layer_name(f, b.layers) == q.prefer.as_deref().unwrap_or("F.Cu"))
            .context("unknown layer")?;
        let mut zones = q.avoid.iter().map(|id| s.keepouts[id]).collect::<Vec<_>>();
        if zones.is_empty() {
            zones.push(((0, 0), (0, 0)))
        }
        for ((x, y), (u, v)) in zones {
            requests.push(format!("{net} {width} {cap} {face} {x} {y} {u} {v}"))
        }
    }
    writeln!(out, "{} {}", b.bypasses.len(), requests.len())?;
    for (a, c, r, n) in &b.bypasses {
        writeln!(out, "{a} {c} {r} {n}")?
    }
    for row in requests {
        writeln!(out, "{row}")?
    }
    writeln!(out, "{} {}", d.edge.unwrap_or(0), b.limits.len())?;
    for (width, gap) in &b.limits {
        writeln!(out, "{width} {gap}")?;
    }
    Ok(out)
}
