// SPDX-License-Identifier: Apache-2.0
//! Expand blocks, resolve pin aliases and elaborate the physical board.
use crate::lang::*;
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap as Map;

pub fn add(a: Pt, b: Pt) -> Pt {
    (a.0 + b.0, a.1 + b.1)
}
/// Quarter turns of a place in a part. Turns 4 to 7 are for the back: seen from the
/// front, such a part is mirrored from left to right and then turned by 4 less.
pub fn rotate(p: Pt, r: usize) -> Pt {
    let p = if r < 4 { p } else { (-p.0, p.1) };
    match r % 4 {
        1 => (p.1, -p.0),
        2 => (-p.0, -p.1),
        3 => (-p.1, p.0),
        _ => p,
    }
}
/// The turn of a part in a block that is turned itself.
pub fn turned(r: usize, by: usize) -> usize {
    r / 4 * 4 + (r + by) % 4
}
pub fn size(p: Pt, r: usize) -> Pt {
    if r % 2 == 1 {
        (p.1, p.0)
    } else {
        p
    }
}
pub fn dist(a: Pt, b: Pt) -> i128 {
    let (x, y) = ((a.0 - b.0) as i128, (a.1 - b.1) as i128);
    x * x + y * y
}
pub fn layer_name(i: usize, n: usize) -> String {
    if i == 1 {
        "F.Cu".into()
    } else if i == n {
        "B.Cu".into()
    } else {
        format!("In{}.Cu", i - 1)
    }
}

pub struct Instance {
    pub name: String,
    pub ty: String,
    pub value: String,
    pub at: Pt,
    pub rot: usize,
}
impl Instance {
    pub fn back(&self) -> bool {
        self.rot > 3
    }
}
pub struct Terminal {
    pub part: usize,
    pub pin: Pin,
    pub net: usize,
    pub reason: usize,
    pub locations: Vec<Pt>,
}
pub struct Land {
    pub pin: usize,
    pub pad: Pad,
}
pub enum Shape {
    Pad(usize),
    Trace(Vec<Pt>),
    Via,
    /// A piece of a pour, by its place in `pours`.
    Fill(usize),
}
#[derive(Clone)]
pub struct Pour {
    pub net: usize,
    pub layer: usize,
    /// Pads are joined fully, without spokes.
    pub solid: bool,
    /// Its corners, or none for the whole layer.
    pub area: Vec<Pt>,
    pub site: Site,
}
pub struct Feature {
    pub site: Site,
    pub shape: Shape,
    pub net: usize,
    pub at: Pt,
    pub size: Pt,
    pub corner: i64,
    pub drill: i64,
    pub layer: usize,
    /// The block that it was written for, such as A.
    pub block: String,
}
impl Feature {
    pub fn span(&self) -> i64 {
        self.size.0.min(self.size.1)
    }
    pub fn faces(&self, n: usize) -> std::ops::RangeInclusive<usize> {
        if self.layer == 0 {
            1..=n
        } else {
            self.layer..=self.layer
        }
    }
}
pub struct Board<'a> {
    pub d: &'a Design,
    pub instances: Vec<Instance>,
    pub pins: Vec<Terminal>,
    pub lands: Vec<Land>,
    pub features: Vec<Feature>,
    pub names: Vec<String>,
    pub limits: Vec<Pt>,
    /// The current that made the least width of a net larger, in nanoamperes.
    pub warm: Map<usize, i128>,
    pub layers: usize,
    lookup: Map<String, usize>,
    /// Where two meet, the first takes the place.
    pub pours: Vec<Pour>,
    pub bypasses: Vec<(usize, usize, i64, usize)>,
}
impl Board<'_> {
    pub fn holes(&self) -> impl Iterator<Item = (Pt, i64)> + '_ {
        self.instances.iter().flat_map(|p| {
            self.d.parts[&p.ty]
                .holes
                .iter()
                .map(move |&(at, d)| (add(p.at, rotate(at, p.rot)), d))
        })
    }
    /// The heads of screws, where no copper may be: the name, and the area.
    pub fn mounts(&self) -> impl Iterator<Item = (&str, (Pt, Pt))> + '_ {
        self.instances.iter().filter_map(|p| {
            let part = &self.d.parts[&p.ty];
            let (w, h) = size(part.body?, p.rot);
            let c = add(p.at, rotate(part.offset, p.rot));
            let area = (
                (c.0 - w / 2, c.1 - h / 2),
                (c.0 + (w + 1) / 2, c.1 + (h + 1) / 2),
            );
            (part.kind == "mount").then_some((p.name.as_str(), area))
        })
    }
    pub fn why(&self, net: usize) -> String {
        self.warm.get(&net).map_or(String::new(), |&i| {
            format!(" for {}", crate::power::milliamps(i))
        })
    }
    /// How wide to draw a net. What is said for all nets gives way to what one needs.
    pub fn width(&self, net: usize, spec: &crate::lang::RouteSpec) -> i64 {
        let least = self.limits[net].0 + self.limits[net].0 % 2;
        match spec.width {
            None => least,
            Some(w)
                if self.warm.contains_key(&net)
                    && !self.d.top.routes.contains_key(&self.names[net]) =>
            {
                w.max(least)
            }
            Some(w) => w,
        }
    }
    pub fn gap(&self) -> i64 {
        self.d.fab["min_clearance"]
    }
    pub(crate) fn lookup(&self, k: &str) -> Result<usize> {
        self.lookup
            .get(k)
            .copied()
            .with_context(|| format!("unknown pin {k}"))
    }
    fn center(&self, k: &str) -> Result<Pt> {
        let p = &self.pins[self.lookup(k)?];
        ensure!(p.locations.len() == 1, "ambiguous location {k}");
        Ok(p.locations[0])
    }
    fn turn(&self, prefix: &str) -> usize {
        self.d
            .top
            .places
            .get(prefix.trim_end_matches('.'))
            .map_or(0, |p| p.1)
    }
    fn point(&self, q: &Point, prefix: &str, origin: Pt, net: usize) -> Result<Pt> {
        let pt = self.corner(q, prefix, origin, net)?;
        ensure!(
            pt.0 >= 0 && pt.1 >= 0 && pt.0 <= self.d.size.0 && pt.1 <= self.d.size.1,
            "point {} is outside the board, which is {} x {} mm",
            crate::explain::spot(pt),
            crate::explain::mm(self.d.size.0),
            crate::explain::mm(self.d.size.1)
        );
        Ok(pt)
    }
    /// A point that may also be outside of the board.
    fn corner(&self, q: &Point, prefix: &str, origin: Pt, net: usize) -> Result<Pt> {
        let turn = self.turn(prefix);
        let axis = |a: &Axis| -> Result<i64> {
            match a {
                Axis::Length(n) => Ok(*n),
                Axis::Pin(pin, j, offset) => {
                    let c = self.center(&format!("{prefix}{pin}"))?;
                    let c = rotate((c.0 - origin.0, c.1 - origin.1), (4 - turn) % 4);
                    Ok(if *j == 0 { c.0 } else { c.1 } + offset)
                }
            }
        };
        Ok(match q {
            Point::Pin(p) => {
                let key = format!("{prefix}{p}");
                ensure!(
                    self.pins[self.lookup(&key)?].net == net,
                    "{key} belongs to another net"
                );
                self.center(&key)?
            }
            Point::XY(a, b) => add(origin, rotate((axis(a)?, axis(b)?), turn)),
        })
    }
    fn assign(&mut self, k: &str, n: usize, reason: usize) -> Result<()> {
        let i = self.lookup(k)?;
        let p = &mut self.pins[i];
        ensure!(p.net == usize::MAX, "multiple assignments to {k}");
        p.net = n;
        p.reason = reason;
        Ok(())
    }
    pub fn pin_name(&self, i: usize) -> String {
        let p = &self.pins[i];
        format!("{}.{}", self.instances[p.part].name, p.pin.num)
    }
    /// Voltages and levels, then currents and heat.
    pub fn check_electrical(
        &self,
    ) -> Result<(
        Vec<Option<crate::lang::Range>>,
        Option<crate::power::Report>,
    )> {
        let mut rails: Vec<_> = self.d.top.nets.iter().map(|n| n.volts).collect();
        rails.resize(self.names.len(), None);
        crate::electrical::check(self, &mut rails)?;
        for (i, inst) in self.instances.iter().enumerate() {
            if let Some(r) = self.d.parts[&inst.ty].rating {
                let values = self
                    .pins
                    .iter()
                    .filter(|p| p.part == i)
                    .map(|p| {
                        rails[p.net].with_context(|| {
                            format!(
                                "{} is rated for {}, but the voltage of net {} is not known. Declare it on the net",
                                inst.name,
                                crate::explain::volts((r, r)),
                                self.names[p.net]
                            )
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                let most = values.iter().map(|v| v.1).max().unwrap()
                    - values.iter().map(|v| v.0).min().unwrap();
                ensure!(
                    most <= r,
                    "{} is rated for {}, but can see {} between its pins · exceeds voltage rating",
                    inst.name,
                    crate::explain::volts((r, r)),
                    crate::explain::volts((most, most))
                );
            }
        }
        let report = crate::power::check(self, &rails, &[])?;
        Ok((rails, report))
    }
    fn rules(&mut self, prefix: &str, s: &Scope, nets: &Map<String, usize>) -> Result<()> {
        let mut errors = crate::diagnostics::Diagnostics::default();
        for (name, r) in &s.rules {
            errors.record((|| -> Result<()> {
                let selected = |p: &&Terminal| self.instances[p.part].name.starts_with(prefix);
                let kind = |p: &Terminal| self.d.parts[&self.instances[p.part].ty].kind.as_str();
                match r {
                    Rule::Check(expr) => crate::lang::rules::check(expr, self, prefix, nets)
                        .with_context(|| format!("rule {prefix}{name}"))?,
                    Rule::Inputs => {
                        for p in self
                            .pins
                            .iter()
                            .filter(selected)
                            .filter(|p| p.pin.dir == "Input" && p.reason == 0)
                        {
                            ensure!(
                                self.pins.iter().filter(|q| q.net == p.net).count() > 1,
                                "{prefix}{name}: floating input on {}",
                                self.names[p.net]
                            );
                        }
                    }
                    Rule::Bypass(g, max) => {
                        let ground = *nets.get(g).with_context(|| format!("rule {prefix}{name}: unknown net {g}"))?;
                        for (pin, p) in self.pins.iter().enumerate().filter(|(_, p)| {
                            selected(p)
                                && kind(p) == "ic"
                                && p.pin.dir == "Power"
                                && p.net != ground
                        }) {
                            let mut found = None;
                            let mut nearest: Option<(i128, usize)> = None;
                            'pads: for (i, _) in
                                self.lands.iter().enumerate().filter(|(_, l)| l.pin == pin)
                            {
                                for (j, m) in self.lands.iter().enumerate() {
                                    let c = &self.pins[m.pin];
                                    if selected(&c)
                                        && kind(c) == "capacitor"
                                        && c.net == p.net
                                        && self
                                            .pins
                                            .iter()
                                            .any(|q| q.part == c.part && q.net == ground)
                                    {
                                        let d = dist(self.features[i].at, self.features[j].at);
                                        if d > i128::from(*max).pow(2) {
                                            if nearest.is_none_or(|n| d < n.0) {
                                                nearest = Some((d, m.pin));
                                            }
                                            continue;
                                        }
                                        found = Some((i, j, *max, p.net + 1));
                                        break 'pads;
                                    }
                                }
                            }
                            self.bypasses.push(found.with_context(|| {
                                let far = nearest.map_or("there is no capacitor".into(), |(d, c)| {
                                    format!(
                                        "the nearest is {}, {:.3} mm away",
                                        crate::explain::pin(self, c),
                                        (d as f64).sqrt() / 1e6
                                    )
                                });
                                format!(
                                    "rule {prefix}{name}: no nearby bypass on {} for {} · {far}, and the limit is {} mm",
                                    self.names[p.net],
                                    crate::explain::pin(self, pin),
                                    crate::explain::mm(*max)
                                )
                            })?);
                        }
                    }
                }
                Ok(())
            })());
        }
        errors.finish()
    }
}
pub fn elaborate(d: &Design) -> Result<Board<'_>> {
    let layers = d.fab["copper_layers"] as usize;
    let mut b = Board {
        d,
        instances: vec![],
        pins: vec![],
        lands: vec![],
        features: vec![],
        names: vec![],
        limits: vec![],
        warm: Map::new(),
        layers,
        lookup: Map::new(),
        pours: vec![],
        bypasses: vec![],
    };
    let mut netids = Map::new();
    let mut ports = Map::new();
    let mut errors = crate::diagnostics::Diagnostics::default();
    for (i, n) in d.top.nets.iter().enumerate() {
        b.names.push(n.name.clone());
        netids.insert(n.name.clone(), i);
        let (w, g) = if n.class.is_empty() {
            (0, 0)
        } else {
            *d.classes
                .get(&n.class)
                .with_context(|| format!("net {}: unknown netclass {}", n.name, n.class))?
        };
        b.limits
            .push((w.max(d.fab["min_trace_width"]), g.max(b.gap())));
        for p in &n.pins {
            if ports.insert(p.clone(), i).is_some() {
                errors.add(format!("duplicate terminal {p}"));
            }
        }
    }
    let mut scopes = vec![(String::new(), (0, 0), &d.top, netids)];
    for (name, ty, _) in &d.top.uses {
        if let Some(m) = d.modules.get(ty) {
            let (org, turn) = d
                .top
                .places
                .get(name)
                .copied()
                .with_context(|| format!("block {name} is not placed"))?;
            ensure!(
                turn < 4,
                "block {name} cannot be on the back. Write back at the parts in its layout"
            );
            let mut map = Map::new();
            for n in &m.nets {
                let key = format!("{name}.{}", n.name);
                let i = ports
                    .remove(&key)
                    .with_context(|| format!("unassigned port {key}"))?;
                ensure!(
                    n.private || n.volts.is_none(),
                    "port {key} gives a voltage. Say it on the net outside"
                );
                let outside = &d.top.nets[i];
                ensure!(
                    n.class.is_empty() || outside.class == n.class,
                    "port {key} asks for net class {}, but net {} has {}",
                    n.class,
                    outside.name,
                    if outside.class.is_empty() {
                        "none"
                    } else {
                        &outside.class
                    }
                );
                map.insert(n.name.clone(), i);
            }
            scopes.push((format!("{name}."), org, m, map))
        }
    }
    for (prefix, origin, s, _) in &scopes {
        ensure!(
            s.places.len() == s.uses.len(),
            "missing or extraneous placement in {prefix}"
        );
        for (name, ty, value) in &s.uses {
            let (pos, rot) = s
                .places
                .get(name)
                .copied()
                .with_context(|| format!("unplaced {prefix}{name}"))?;
            if prefix.is_empty() && d.modules.contains_key(ty) {
                continue;
            }
            let part = d
                .parts
                .get(ty)
                .with_context(|| format!("unknown or nested part {ty}"))?;
            let turn = b.turn(prefix);
            let at = add(rotate(pos, turn), *origin);
            let rot = turned(rot, turn);
            let value = if let Some(param) = s.values.get(name) {
                &d.top.args[prefix.trim_end_matches('.')][param]
            } else {
                value
            };
            let name = format!("{prefix}{name}");
            let part_id = b.instances.len();
            ensure!(
                at.0 >= 0 && at.1 >= 0 && at.0 <= d.size.0 && at.1 <= d.size.1,
                "{name} origin off board"
            );
            b.instances.push(Instance {
                name: name.clone(),
                ty: ty.clone(),
                value: value.clone(),
                at,
                rot,
            });
            for pin in &part.pins {
                let i = b.pins.len();
                let mut locations = vec![];
                for label in [&pin.num, &pin.alias] {
                    if label != &pin.num
                        && part.pins.iter().filter(|q| q.alias == *label).count() > 1
                    {
                        continue;
                    }
                    b.lookup.insert(format!("{name}.{label}"), i);
                }
                for pad in part.pads.iter().filter(|a| a.num == pin.num) {
                    locations.push(add(at, rotate(pad.at, rot)));
                    b.lands.push(Land {
                        pin: i,
                        pad: pad.clone(),
                    })
                }
                let key = format!("{name}.{}", pin.num);
                b.pins.push(Terminal {
                    part: part_id,
                    pin: d.chosen.get(&key).unwrap_or(pin).clone(),
                    net: usize::MAX,
                    reason: 0,
                    locations,
                });
            }
        }
    }
    for (k, n) in ports {
        errors.record(b.assign(&k, n, 0));
    }
    for (prefix, _, s, nets) in &scopes {
        if !prefix.is_empty() {
            for n in &s.nets {
                for p in &n.pins {
                    errors.record(b.assign(&format!("{prefix}{p}"), nets[&n.name], 0));
                }
            }
        }
        for (pin, reason) in &s.unused {
            let key = format!("{prefix}{pin}");
            errors.record(b.assign(&key, b.names.len(), reason.trim().len()));
            b.names.push(format!("unused {key}"));
            b.limits.push((d.fab["min_trace_width"], b.gap()));
        }
    }
    for (i, p) in b.pins.iter().enumerate() {
        if p.net == usize::MAX {
            errors.add(format!(
                "{} is never connected · unassigned pin. Add it to a net, or write unused {}: \"reason\";",
                crate::explain::pin(&b, i),
                b.pin_name(i)
            ))
        }
    }
    errors.finish()?;
    let mut errors = crate::diagnostics::Diagnostics::default();
    for (i, l) in b.lands.iter().enumerate() {
        let p = &b.pins[l.pin];
        let inst = &b.instances[p.part];
        let a = &l.pad;
        let wh = size(a.size, inst.rot);
        b.features.push(Feature {
            site: a.site,
            shape: Shape::Pad(i),
            net: p.net,
            at: add(inst.at, rotate(a.at, inst.rot)),
            size: wh,
            corner: if a.shape == 1 { wh.0 / 2 } else { a.corner },
            drill: a.drill,
            layer: if a.drill > 0 {
                0
            } else if a.back != inst.back() {
                layers
            } else {
                1
            },
            block: String::new(),
        })
    }
    match b.check_electrical() {
        Err(e) => errors.add(format!("{e:#}")),
        Ok((_, None)) => {}
        Ok((_, Some(report))) => {
            for (net, amps) in report.tracks.iter().enumerate() {
                let Some(amps) = *amps else { continue };
                match crate::power::width(amps, layers) {
                    Some(w) if w > b.limits[net].0 => {
                        b.limits[net].0 = w;
                        b.warm.insert(net, amps);
                    }
                    Some(_) => {}
                    None => errors.add(format!(
                        "net {} may carry {}, and tracks are only worked out up to 30 A",
                        b.names[net],
                        crate::power::milliamps(amps)
                    )),
                }
            }
        }
    }
    for (prefix, origin, s, nets) in &scopes {
        errors.record(b.rules(prefix, s, nets));
        let face = |f: &str| {
            (1..=layers)
                .find(|&j| layer_name(j, layers) == f)
                .with_context(|| format!("invalid layer {f}"))
        };
        for (site, c) in &s.copper {
            let result = (|| -> Result<()> {
                let key = match c {
                    Copper::Route(k, ..) | Copper::Via(k, ..) | Copper::Pour(k, ..) => k,
                };
                let net = *nets
                    .get(key)
                    .with_context(|| format!("unknown net {key}"))?;
                let (shape, at, w, drill, layer) = match c {
                    Copper::Route(_, w, f, pts) => {
                        ensure!(
                            *w >= b.limits[net].0,
                            "route {key} is {} mm wide, but this net needs {} mm{} · trace too narrow",
                            crate::explain::mm(*w),
                            crate::explain::mm(b.limits[net].0),
                            b.why(net)
                        );
                        let pts = pts
                            .iter()
                            .map(|p| b.point(p, prefix, *origin, net))
                            .collect::<Result<Vec<_>>>()?;
                        ensure!(
                            pts.windows(2).all(|w| w[0] != w[1]),
                            "route {key} names the same point twice in a row · zero-length segment"
                        );
                        (Shape::Trace(pts), (0, 0), *w, 0, face(f)?)
                    }
                    Copper::Via(_, q, w, h) => {
                        (Shape::Via, b.point(q, prefix, *origin, net)?, *w, *h, 0)
                    }
                    Copper::Pour(_, f, solid, area) => {
                        let layer = face(f)?;
                        if let Some(p) = b
                            .pours
                            .iter()
                            .find(|p| p.layer == layer && p.area.is_empty())
                        {
                            bail!(
                                "the pour of {} already has all of {f}. Write this one before it, as the first takes the place",
                                b.names[p.net]
                            )
                        }
                        let area = area
                            .iter()
                            .map(|q| b.corner(q, prefix, *origin, net))
                            .collect::<Result<Vec<_>>>()?;
                        if !area.is_empty() {
                            crate::area::check(&area)?
                        }
                        b.pours.push(Pour {
                            net,
                            layer,
                            solid: *solid,
                            area,
                            site: *site,
                        });
                        return Ok(());
                    }
                };
                b.features.push(Feature {
                    site: *site,
                    shape,
                    net,
                    at,
                    size: (w, w),
                    corner: w / 2,
                    drill,
                    layer,
                    block: prefix.trim_end_matches('.').to_string(),
                });
                Ok(())
            })();
            errors.record(result.with_context(|| format!("{}:{}", site.file, site.line)));
        }
    }
    errors.finish()?;
    Ok(b)
}

/// Several finished boards side by side as one circuit, for the checks and files
/// of a product. `to` has the new number of each net of each board.
pub fn join<'a>(
    d: &'a Design,
    boards: &[(String, Board)],
    copper: Vec<Vec<Feature>>,
    shift: &[i64],
    names: Vec<String>,
    to: &Map<(usize, usize), usize>,
) -> Result<Board<'a>> {
    let layers = boards.iter().map(|b| b.1.layers).max().unwrap_or(2);
    let mut all = Board {
        d,
        instances: vec![],
        pins: vec![],
        lands: vec![],
        features: vec![],
        limits: vec![(0, 0); names.len()],
        warm: Map::new(),
        names,
        layers,
        lookup: Map::new(),
        pours: vec![],
        bypasses: vec![],
    };
    for (i, ((name, b), copper)) in boards.iter().zip(copper).enumerate() {
        let (parts, pins, lands) = (all.instances.len(), all.pins.len(), all.lands.len());
        for p in &b.instances {
            all.instances.push(Instance {
                name: format!("{name}.{}", p.name),
                ty: format!("{name}/{}", p.ty),
                value: p.value.clone(),
                at: (p.at.0 + shift[i], p.at.1),
                rot: p.rot,
            })
        }
        for p in &b.pins {
            all.pins.push(Terminal {
                part: p.part + parts,
                pin: p.pin.clone(),
                net: to[&(i, p.net)],
                reason: p.reason,
                locations: p.locations.iter().map(|a| (a.0 + shift[i], a.1)).collect(),
            })
        }
        for (k, &q) in &b.lookup {
            all.lookup.insert(format!("{name}.{k}"), q + pins);
        }
        for l in &b.lands {
            all.lands.push(Land {
                pin: l.pin + pins,
                pad: l.pad.clone(),
            })
        }
        for f in copper {
            let net = to[&(i, f.net)];
            all.features.push(crate::product::moved(
                f,
                shift[i],
                net,
                lands,
                (b.layers, layers),
            ))
        }
    }
    Ok(all)
}
