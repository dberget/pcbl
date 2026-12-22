// SPDX-License-Identifier: Apache-2.0
//! A board from board.net.json with firmware running on it.
use crate::{
    avr::{Cpu, I},
    circuit::{ohms, solve, Memory, Part},
    devices::{colour, Button, Buzzer, Kind, Place, Shift, Slave},
    json::Json,
    load::Image,
    shtc3::Shtc3,
    ssd1306::Ssd1306,
    tiny::{self, Drive, Tiny},
    wire::Lines,
};
use std::collections::{BTreeMap, VecDeque};

/// A pin's drive strength: 0.6 V at 7.5 mA is the worst in the datasheet.
const PIN: f64 = 1.0 / 80.0;
const PULL_UP: f64 = 1.0 / 35e3;
/// An output of a 74HC595 at 4.5 V.
const OUTPUT: f64 = 1.0 / 45.0;
const FIRM: f64 = 1e3;
/// Changes of voltage that are kept for the page.
const MOST: usize = 400_000;
/// A diode is lit from here.
const LIT: f64 = 1e-4;

struct Regulator {
    output: usize,
    volts: f64,
    /// Net, least and most volts.
    needs: Vec<(usize, f64, f64)>,
    on: bool,
}
struct Led {
    name: String,
    part: usize,
    lit: bool,
    amps: f64,
    pub count: u32,
}
/// A serial adapter on two nets of the board.
struct Serial {
    hears: usize,
    talks: Option<usize>,
    bit: u64,
    high: bool,
    /// Next sample, bits so far and their number.
    hearing: Option<(u64, u8, u8)>,
    queue: VecDeque<u8>,
    frame: Option<(u64, u16, u8)>,
    line: bool,
    text: Vec<u8>,
    shown: usize,
}
pub enum Event {
    Text(String),
    Led(usize, f64),
    Press(usize, bool),
    Tone(f64),
}
pub struct Sim {
    pub names: Vec<String>,
    fixed: Vec<Part>,
    supplies: BTreeMap<usize, f64>,
    regulators: Vec<Regulator>,
    leds: Vec<Led>,
    pub slaves: Vec<Slave>,
    shifts: Vec<Shift>,
    pub buttons: Vec<Button>,
    pub buzzers: Vec<Buzzer>,
    /// Which diodes conduct.
    conducts: Vec<bool>,
    memory: Memory,
    serial: Option<Serial>,
    chip: Tiny,
    cpu: Cpu,
    chip_name: String,
    chip_nets: Vec<Option<usize>>,
    power: (usize, usize),
    running: bool,
    pub now: u64,
    pub volts: Vec<f64>,
    event: u64,
    /// What the trace holds last for each net.
    last: Vec<f64>,
    /// When the trace takes the next change, once it is full.
    coarse: u64,
    pub trace: Vec<(u64, usize, f64)>,
    pub log: Vec<(u64, Event)>,
    pub problems: BTreeMap<String, u64>,
    pub quiet: bool,
    pub cycles: u64,
    /// Pins on each net, and the bus speed whose rise time was checked.
    touching: Vec<usize>,
    /// Metres of cable on each net of a product.
    cable: Vec<f64>,
    checked: f64,
    /// Where each LED is, and its colour.
    pub spots: Vec<(Place, &'static str)>,
}

fn volts(b: &Json) -> f64 {
    b.get("offset_uv").num().unwrap_or(0.0) / 1e6
}
fn constant(b: &Json) -> bool {
    b.get("pin") == &Json::Null
}

impl Sim {
    pub fn new(net: &Json, image: Image) -> Result<Self, String> {
        if net.get("schema").text() != Some("pcbl.net.v1") {
            return Err("this is not a board.net.json that I know".into());
        }
        let names: Vec<String> = net
            .get("nets")
            .list()
            .iter()
            .map(|n| n.get("name").text().unwrap_or("").to_string())
            .collect();
        let mut fixed = vec![];
        let mut supplies = BTreeMap::new();
        let mut regulators = vec![];
        let mut leds = vec![];
        let mut slaves = vec![];
        let mut shifts = vec![];
        let mut buttons = vec![];
        let mut buzzers = vec![];
        let mut chips = vec![];
        let mut problems = BTreeMap::new();
        let mut plain = vec![];
        let mut spots = vec![];
        let mut touching = vec![0; names.len()];
        let count = names.len();
        let cable = net
            .get("nets")
            .list()
            .iter()
            .map(|n| n.get("cable_nm").num().unwrap_or(0.0) / 1e9)
            .collect();
        for p in net.get("parts").list() {
            let get = |k: &str| p.get(k).text().unwrap_or("").to_string();
            let (name, kind, value) = (get("reference"), get("kind"), get("value"));
            let pins = p.get("pins").list();
            let place = Place::of(p);
            let on = |q: &Json| {
                q.get("net")
                    .num()
                    .map(|n| n as usize)
                    .filter(|n| *n < count)
            };
            pins.iter().filter_map(on).for_each(|n| touching[n] += 1);
            let by = |number: &str| {
                pins.iter()
                    .find(|q| q.get("number").text() == Some(number))
                    .and_then(on)
            };
            let named = |n: &[&str]| {
                pins.iter()
                    .find(|q| q.get("name").text().is_some_and(|t| n.contains(&t)))
                    .or(pins
                        .iter()
                        .find(|q| q.get("number").text().is_some_and(|t| n.contains(&t))))
                    .and_then(on)
            };
            match kind.as_str() {
                "resistor" | "inductor" if pins.len() == 2 => {
                    let r = if kind == "inductor" {
                        Some(0.1)
                    } else {
                        ohms(&value)
                    };
                    let r = r.ok_or(format!(
                        "{name} has the value {value:?}, which is not a resistance"
                    ))?;
                    if let (Some(a), Some(b)) = (on(&pins[0]), on(&pins[1])) {
                        fixed.push(Part::Wire(a, b, 1.0 / r.max(1e-3)))
                    }
                }
                "led" | "diode" => {
                    let (a, k) = (named(&["A"]), named(&["K"]));
                    if let (Some(a), Some(k)) = (a, k) {
                        if kind == "led" {
                            spots.push((place, colour(&value).1));
                            leds.push(Led {
                                name,
                                part: fixed.len(),
                                lit: false,
                                amps: 0.0,
                                count: 0,
                            })
                        }
                        let drop = if kind == "led" { colour(&value).0 } else { 0.6 };
                        fixed.push(Part::Diode(a, k, drop))
                    } else {
                        problems.insert(
                            format!("{name} is left out: its pins are not called A and K"),
                            0,
                        );
                    }
                }
                "ic" if value.starts_with("ATtiny1614") => {
                    let vdd = by(tiny::VDD).ok_or(format!("{name} has no supply on pin 1"))?;
                    let gnd = by(tiny::GND).ok_or(format!("{name} has no ground on pin 14"))?;
                    // The names that the board gives the pins go into its
                    // header, so they have to be those of the real chip.
                    for (number, port, bit) in tiny::PINS {
                        let real = format!("P{}{bit}", ["A", "B"][port]);
                        let given = pins
                            .iter()
                            .find(|q| q.get("number").text() == Some(number))
                            .and_then(|q| q.get("name").text())
                            .unwrap_or("missing");
                        if given.rsplit('_').next() != Some(&real) {
                            problems.insert(
                                format!("pin {number} of {name} is {real} on an ATtiny1614, but the board calls it {given}"),
                                0,
                            );
                        }
                    }
                    let nets = tiny::PINS.iter().map(|p| by(p.0)).collect();
                    chips.push((name, nets, (vdd, gnd)))
                }
                "ic" if value.starts_with("SHTC3") => slaves.push(Slave {
                    name,
                    kind: Kind::Sensor(Shtc3::new(0)),
                    lines: Lines::new(),
                    nets: [by("1"), by("2"), by("3"), by("4")],
                    range: (1.62, 3.6),
                    powered: false,
                    place,
                }),
                _ if value.starts_with("SSD1306") => slaves.push(Slave {
                    name,
                    kind: Kind::Screen(Box::new(Ssd1306::new(0))),
                    lines: Lines::new(),
                    // Modules with four pins: ground, supply, clock, data.
                    nets: [by("2"), by("3"), by("4"), by("1")],
                    range: (3.0, 5.5),
                    powered: false,
                    place,
                }),
                "ic" if value.starts_with("74HC595") => {
                    let nets = std::array::from_fn(|i| by(&(i + 1).to_string()));
                    shifts.push(Shift::new(nets))
                }
                _ if value.starts_with("button") || value.starts_with("buzzer") => {
                    let (Some(a), Some(b)) = (by("1"), by("2")) else {
                        return Err(format!("{name} needs a net on its pins 1 and 2"));
                    };
                    if value.starts_with("buzzer") {
                        buzzers.push(Buzzer::new(name, (a, b)))
                    } else {
                        buttons.push(Button {
                            name,
                            nets: (a, b),
                            closed: false,
                            plan: VecDeque::new(),
                            place,
                        })
                    }
                }
                "ic" => {
                    let mut found = false;
                    for q in pins {
                        let d = q.get("drives").list();
                        let (Some(output), [a, z]) = (on(q), d) else {
                            continue;
                        };
                        if q.get("kind").text() != Some("Power") || !constant(a) || !constant(z) {
                            continue;
                        }
                        let needs = pins
                            .iter()
                            .filter_map(|q| {
                                let [a, z] = q.get("accepts").list() else {
                                    return None;
                                };
                                let least = match q.get("levels").list() {
                                    [_, high] if constant(high) => volts(high),
                                    _ => volts(a),
                                };
                                let most = if constant(z) { volts(z) } else { 1e9 };
                                Some((on(q)?, least, most))
                            })
                            .collect();
                        found = true;
                        regulators.push(Regulator {
                            output,
                            volts: (volts(a) + volts(z)) / 2.0,
                            needs,
                            on: false,
                        })
                    }
                    if !found {
                        plain.push(format!("{name} ({value})"))
                    }
                }
                _ => {}
            }
        }
        for p in plain {
            problems.insert(format!("{p} is not simulated, its pins are left open"), 0);
        }
        for (i, n) in net.get("nets").list().iter().enumerate() {
            let driven = regulators.iter().any(|r| r.output == i);
            if let ([a, z], false) = (n.get("volts_uv").list(), driven) {
                let (a, z) = (a.num().unwrap_or(0.0) / 1e6, z.num().unwrap_or(0.0) / 1e6);
                // A range that begins at zero is that of a signal.
                if a > 0.0 || a == z {
                    supplies.insert(i, (a + z) / 2.0);
                }
            }
        }
        if chips.len() != 1 {
            return Err(format!(
                "the board has {} chips that I can run firmware on, and I need one ATtiny1614",
                chips.len()
            ));
        }
        let (chip_name, chip_nets, power) = chips.remove(0);
        let mut s = Self {
            volts: vec![0.0; names.len()],
            names,
            fixed,
            supplies,
            regulators,
            leds,
            slaves,
            shifts,
            buttons,
            buzzers,
            conducts: vec![],
            memory: Memory::default(),
            serial: None,
            chip: Tiny::new(image.flash, &image.eeprom),
            cpu: Cpu::new(tiny::RAM_END),
            chip_name,
            chip_nets,
            power,
            running: false,
            now: 0,
            event: u64::MAX,
            last: vec![f64::NAN; count],
            coarse: 0,
            trace: vec![],
            log: vec![],
            problems,
            quiet: false,
            cycles: 0,
            touching,
            cable,
            checked: 0.0,
            spots,
        };
        s.settle();
        Ok(s)
    }
    pub fn net(&self, name: &str) -> Result<usize, String> {
        self.names
            .iter()
            .position(|n| n == name)
            .ok_or(format!("the board has no net {name}"))
    }
    pub fn supply(&mut self, net: &str, volts: f64) -> Result<(), String> {
        let n = self.net(net)?;
        self.supplies.insert(n, volts);
        self.settle();
        Ok(())
    }
    pub fn attach(&mut self, hears: &str, talks: Option<&str>, baud: u64) -> Result<(), String> {
        if !(50..=2_000_000).contains(&baud) {
            return Err(format!("{baud} is not a usual baud rate"));
        }
        self.serial = Some(Serial {
            hears: self.net(hears)?,
            talks: talks.map(|t| self.net(t)).transpose()?,
            bit: 1_000_000_000 / baud,
            high: false,
            hearing: None,
            queue: VecDeque::new(),
            frame: None,
            line: true,
            text: vec![],
            shown: 0,
        });
        self.settle();
        Ok(())
    }
    pub fn send(&mut self, text: &str) -> Result<(), String> {
        let now = self.now;
        let s = self.serial.as_mut().filter(|s| s.talks.is_some());
        let s = s.ok_or("nothing to send on. First say serial TX RX 9600")?;
        s.queue.extend(text.bytes());
        if s.frame.is_none() {
            self.event = self.event.min(now)
        }
        Ok(())
    }
    pub fn text(&self) -> Option<String> {
        self.serial
            .as_ref()
            .map(|s| s.text.iter().map(|&b| char::from(b)).collect())
    }
    /// Lit or not, how often it was lit so far, and its current.
    pub fn led(&self, name: &str) -> Option<(bool, u32, f64)> {
        let l = self.leds.iter().find(|l| l.name == name)?;
        Some((l.lit, l.count, l.amps))
    }
    pub fn led_names(&self) -> Vec<&str> {
        self.leds.iter().map(|l| l.name.as_str()).collect()
    }
    pub fn set(&mut self, part: &str, what: &str, v: f64) -> Result<(), String> {
        let s = self.slaves.iter_mut().find(|s| s.name == part);
        let Some(Kind::Sensor(s)) = s.map(|s| &mut s.kind) else {
            return Err(format!("{part} is not a sensor that I know"));
        };
        match what {
            "temperature" if (-40.0..=125.0).contains(&v) => s.temperature = v,
            "humidity" if (0.0..=100.0).contains(&v) => s.humidity = v,
            _ => return Err(format!("{part} cannot have {what} {v}")),
        }
        Ok(())
    }
    pub fn press(&mut self, name: &str, down: bool) -> Result<(), String> {
        let i = self.buttons.iter().position(|b| b.name == name);
        let i = i.ok_or(format!("the board has no button {name}"))?;
        self.buttons[i].press(down, self.now);
        self.log.push((self.now, Event::Press(i, down)));
        self.say(&format!(
            "{name} is {}",
            if down { "pressed" } else { "released" }
        ));
        self.event = self.now;
        Ok(())
    }
    pub fn tone(&self, name: &str) -> Option<f64> {
        self.buzzers.iter().find(|b| b.name == name).map(|b| b.hz)
    }
    /// Current of each LED on average over the last 20 ms, as an eye sees it.
    pub fn seen(&self) -> Vec<f64> {
        let from = self.now.saturating_sub(20_000_000);
        let mut end = vec![self.now; self.leds.len()];
        let mut sum = vec![0.0; self.leds.len()];
        for (t, e) in self.log.iter().rev() {
            if let Event::Led(i, a) = e {
                let a = if *a > LIT { *a } else { 0.0 };
                let begin = (*t).max(from);
                sum[*i] += a * end[*i].saturating_sub(begin) as f64;
                end[*i] = begin
            }
            if *t < from && end.iter().all(|e| *e <= from) {
                break;
            }
        }
        let span = (self.now - from).max(1) as f64;
        sum.iter().map(|s| s / span).collect()
    }
    /// A screen, or all LEDs, as text.
    pub fn picture(&self, name: &str) -> Result<String, String> {
        let mut o = String::new();
        if name == "leds" {
            let seen = self.seen();
            let mut rows: BTreeMap<i64, Vec<(f64, bool)>> = BTreeMap::new();
            for ((p, _), a) in self.spots.iter().zip(seen) {
                let y = (p.y * 2.0).round() as i64;
                rows.entry(y).or_default().push((p.x, a > 5e-5))
            }
            for r in rows.values_mut() {
                r.sort_by(|a, b| a.0.total_cmp(&b.0));
                r.iter().for_each(|l| o += if l.1 { "# " } else { ". " });
                o.push('\n')
            }
            return Ok(o);
        }
        let s = self.slaves.iter().find(|s| s.name == name);
        let Some(Kind::Screen(s)) = s.map(|s| &s.kind) else {
            return Err(format!(
                "{name} is not a screen. For the LEDs, say show leds"
            ));
        };
        for y in (0..64).step_by(2) {
            let row: String = (0..128)
                .map(|x| match (s.pixel(x, y), s.pixel(x, y + 1)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    _ => ' ',
                })
                .collect();
            o += row.trim_end();
            o.push('\n')
        }
        Ok(o)
    }
    pub fn lit(&self, name: &str) -> Option<bool> {
        let s = self.slaves.iter().find(|s| s.name == name)?;
        match &s.kind {
            Kind::Screen(d) => Some(s.powered && d.lit()),
            _ => None,
        }
    }
    pub fn measured(&self) -> u32 {
        let n = |s: &Slave| match &s.kind {
            Kind::Sensor(s) => s.measured,
            _ => 0,
        };
        self.slaves.iter().map(n).sum()
    }
    pub fn stamp(&self) -> String {
        format!("{:10.3} ms", self.now as f64 / 1e6)
    }
    pub fn say(&self, text: &str) {
        if !self.quiet {
            println!("{}  {text}", self.stamp())
        }
    }
    fn problem(&mut self, text: String) {
        if !self.problems.contains_key(&text) {
            self.say(&format!("PROBLEM  {text}"));
            self.problems.insert(text, self.now);
        }
    }

    /// Work out all voltages, and let everything that listens react.
    fn settle(&mut self) {
        for _ in 0..40 {
            let mut parts = self.fixed.clone();
            for (&n, &v) in &self.supplies {
                parts.push(Part::Source(n, v, FIRM))
            }
            for r in self.regulators.iter().filter(|r| r.on) {
                parts.push(Part::Source(r.output, r.volts, FIRM / 10.0))
            }
            let (vdd, gnd) = self.power;
            let first = parts.len();
            let mut driven = vec![];
            if self.running {
                for (net, (_, port, bit)) in self.chip_nets.iter().zip(tiny::PINS) {
                    let Some(net) = *net else { continue };
                    let (to, g) = match self.chip.drive(port, bit) {
                        Drive::Open => continue,
                        Drive::Low => (gnd, PIN),
                        Drive::High => (vdd, PIN),
                        Drive::PullUp => (vdd, PULL_UP),
                    };
                    parts.push(Part::Wire(to, net, g));
                    driven.push((port, bit))
                }
            }
            for s in &self.slaves {
                if let (true, [_, Some(scl), Some(sda), Some(ground)]) = (s.powered, s.nets) {
                    for (net, low) in [(scl, s.lines.stretch), (sda, s.lines.low)] {
                        if low {
                            parts.push(Part::Wire(net, ground, 1.0 / 50.0))
                        }
                    }
                }
            }
            for s in &self.shifts {
                let (Some(vcc), Some(gnd)) = (s.nets[15], s.nets[7]) else {
                    continue;
                };
                for (i, high) in s.outputs() {
                    if let Some(n) = s.nets[i] {
                        parts.push(Part::Wire(if high { vcc } else { gnd }, n, OUTPUT))
                    }
                }
            }
            for b in self.buttons.iter().filter(|b| b.closed) {
                parts.push(Part::Wire(b.nets.0, b.nets.1, 10.0))
            }
            if let Some(s) = &self.serial {
                if let Some(n) = s.talks {
                    parts.push(Part::Source(n, if s.line { 3.3 } else { 0.0 }, 0.01))
                }
            }
            let solved = match self.memory.solve(
                self.names.len(),
                &parts,
                self.fixed.len(),
                &mut self.conducts,
            ) {
                Ok(s) => s,
                Err(e) => return self.problem(e),
            };
            self.volts.clone_from(&solved.volts);
            let mut again = false;
            for r in &mut self.regulators {
                let on = r
                    .needs
                    .iter()
                    .all(|&(n, a, z)| self.volts[n] >= a - 1e-6 && self.volts[n] <= z + 1e-6);
                again |= on != r.on;
                r.on = on
            }
            let supply = self.volts[vdd] - self.volts[gnd];
            let alive = supply >= 1.8;
            if alive != self.running {
                self.running = alive;
                again = true;
                if alive {
                    self.say(&format!(
                        "{} starts at {supply:.2} V, {:.2} MHz",
                        self.chip_name,
                        1e3 / self.chip.period() as f64
                    ))
                } else {
                    self.problem(format!("{} has lost its supply", self.chip_name))
                }
            }
            if again {
                continue;
            }
            let heavy: Vec<_> = driven
                .iter()
                .zip(&solved.amps[first..])
                .filter(|(_, a)| a.abs() > 0.02)
                .map(|(&(port, bit), a)| {
                    format!(
                        "{} drives {:.0} mA out of P{}{bit}. Something else drives that net too, or it is shorted",
                        self.chip_name,
                        a.abs() * 1e3,
                        ["A", "B"][port]
                    )
                })
                .collect();
            for h in heavy {
                self.problem(h)
            }
            for (net, (_, port, bit)) in self.chip_nets.iter().zip(tiny::PINS) {
                let Some(net) = *net else { continue };
                let v = self.volts[net] - self.volts[gnd];
                if v > 0.7 * supply {
                    self.chip.sense(port, bit, true)
                } else if v < 0.3 * supply {
                    self.chip.sense(port, bit, false)
                }
            }
            for s in &mut self.slaves {
                let [Some(vdd), Some(scl), Some(sda), Some(gnd)] = s.nets else {
                    continue;
                };
                let zero = self.volts[gnd];
                let supply = self.volts[vdd] - zero;
                let alive = (s.range.0..=s.range.1).contains(&supply);
                if alive != s.powered {
                    s.powered = alive;
                    s.start(self.now)
                }
                if !alive {
                    continue;
                }
                let high = |n: usize| self.volts[n] - zero > 0.5 * supply;
                let (scl, sda, now) = (high(scl), high(sda), self.now);
                let before = (s.lines.low, s.lines.stretch);
                let (chip, lines) = s.target();
                lines.change(chip, scl, sda, now);
                again |= before != (s.lines.low, s.lines.stretch)
            }
            for s in &mut self.shifts {
                let (Some(vcc), Some(gnd)) = (s.nets[15], s.nets[7]) else {
                    continue;
                };
                let (zero, volts, nets) = (self.volts[gnd], &self.volts, s.nets);
                let half = (volts[vcc] - zero) / 2.0;
                // An input that is open reads as high here, which a real one may not.
                again |=
                    half > 0.9 && s.sense(|p| nets[p - 1].is_none_or(|n| volts[n] - zero > half));
            }
            if let Some(s) = &mut self.serial {
                let v = self.volts[s.hears];
                let high = if s.high { v > 0.8 } else { v > 2.0 };
                if s.high && !high && s.hearing.is_none() {
                    s.hearing = Some((self.now + s.bit * 3 / 2, 0, 0))
                }
                s.high = high
            }
            if again {
                continue;
            }
            for (i, l) in self.leds.iter_mut().enumerate() {
                l.amps = solved.amps[l.part];
                let lit = l.amps > LIT;
                if lit != l.lit {
                    l.lit = lit;
                    l.count += u32::from(lit);
                    self.log.push((self.now, Event::Led(i, l.amps)))
                }
            }
            for b in &mut self.buzzers {
                let v = (self.volts[b.nets.0] - self.volts[b.nets.1]).abs();
                if b.sense(v, self.now) {
                    self.log.push((self.now, Event::Tone(b.hz)))
                }
            }
            self.record();
            self.plan();
            return;
        }
        self.problem("the board does not settle: parts keep switching each other".into())
    }
    fn record(&mut self) {
        // After that many, only one change per millisecond and net.
        let full = self.trace.len() > MOST;
        if full && self.now < self.coarse {
            return;
        }
        if full {
            if self.coarse == 0 {
                self.say("from here on, the page shows signals once per millisecond")
            }
            self.coarse = self.now + 1_000_000
        }
        for (i, &v) in self.volts.iter().enumerate() {
            if self.last[i].is_nan() || (self.last[i] - v).abs() > 0.05 {
                self.last[i] = v;
                self.trace.push((self.now, i, v))
            }
        }
    }
    /// When something other than the chip acts next.
    fn plan(&mut self) {
        let mut t = u64::MAX;
        for s in &self.slaves {
            t = t.min(s.lines.next().unwrap_or(u64::MAX))
        }
        for b in &self.buttons {
            t = t.min(b.plan.front().map_or(u64::MAX, |p| p.0))
        }
        for b in &self.buzzers {
            t = t.min(b.end().unwrap_or(u64::MAX))
        }
        if let Some(s) = &self.serial {
            t = t.min(s.hearing.map_or(u64::MAX, |h| h.0));
            t = t.min(s.frame.map_or(u64::MAX, |f| f.0));
            if s.frame.is_none() && !s.queue.is_empty() {
                t = t.min(self.now)
            }
        }
        self.event = t
    }
    fn events(&mut self) {
        let now = self.now;
        for s in &mut self.slaves {
            s.lines.wake(now)
        }
        for b in &mut self.buttons {
            while let Some((_, closed)) = b.plan.pop_front_if(|p| p.0 <= now) {
                b.closed = closed
            }
        }
        for b in &mut self.buzzers {
            if b.end().is_some_and(|t| now >= t) {
                b.hz = 0.0;
                self.log.push((now, Event::Tone(0.0)))
            }
        }
        let mut line = None;
        if let Some(s) = &mut self.serial {
            if let Some((t, bits, n)) = s.hearing {
                if now >= t {
                    if n < 8 {
                        s.hearing = Some((t + s.bit, bits >> 1 | u8::from(s.high) << 7, n + 1))
                    } else {
                        s.hearing = None;
                        s.text.push(if s.high { bits } else { b'?' });
                        if bits == b'\n' {
                            line = Some(s.shown);
                            s.shown = s.text.len()
                        }
                    }
                }
            }
            if let Some((t, bits, left)) = s.frame {
                if now >= t {
                    s.line = bits & 1 == 1;
                    s.frame = (left > 0).then_some((t + s.bit, bits >> 1, left - 1))
                }
            } else if let Some(b) = s.queue.pop_front() {
                s.line = false;
                // Eight bits, then a stop bit and a pause of one.
                s.frame = Some((now + s.bit, u16::from(b) | 0x300, 9))
            }
        }
        if let Some(from) = line {
            self.show(from)
        }
        self.settle()
    }
    fn show(&mut self, from: usize) {
        let text = self.text().unwrap_or_default();
        let text: String = text.chars().skip(from).collect();
        self.say(&format!("serial  {}", text.trim_end().escape_debug()));
        self.log.push((self.now, Event::Text(text)))
    }
    /// Text without an end of line is shown when the run is over.
    pub fn finish(&mut self) {
        if let Some(s) = &mut self.serial {
            let from = s.shown;
            s.shown = s.text.len();
            if from < s.text.len() {
                self.show(from)
            }
        }
        if self.chip.stuck() {
            let mut text = format!(
                "the I2C bus of {} is stuck: SCL does not rise",
                self.chip_name
            );
            for (net, (_, port, bit)) in self.chip_nets.iter().zip(tiny::PINS) {
                if let (Some(n), 1, 0) = (net, port, bit) {
                    text += &format!(
                        ". Net {} is at {:.2} V. Does it have a pull-up?",
                        self.names[*n], self.volts[*n]
                    )
                }
            }
            self.problem(text)
        }
        self.gather()
    }
    fn gather(&mut self) {
        for i in 0..self.slaves.len() {
            if let Kind::Screen(d) = &mut self.slaves[i].kind {
                if let Some(c) = d.odd.take() {
                    let name = self.slaves[i].name.clone();
                    self.problem(format!(
                        "{name} gets {c:#04x}, which is no command that I know"
                    ))
                }
            }
        }
        for n in std::mem::take(&mut self.chip.notes) {
            self.problem(format!("{}: {n}", self.chip_name))
        }
        for m in std::mem::take(&mut self.chip.missing) {
            self.problem(format!("the firmware uses {m}, which is not simulated"))
        }
    }
    fn spend(&mut self, cycles: u32) {
        for _ in 0..cycles {
            let p = self.chip.period();
            self.chip.tick();
            self.chip.elapse(p);
            self.now += p;
            self.cycles += 1;
            if self.chip.changed {
                self.chip.changed = false;
                self.settle()
            }
            if self.now >= self.event {
                self.events()
            }
        }
    }
    pub fn run(&mut self, until: u64) {
        while self.now < until {
            if !self.running {
                self.now = until.min(self.event.max(self.now + 1));
                if self.now >= self.event {
                    self.events()
                }
                continue;
            }
            if self.chip.stopped() {
                let t = (self.now + 30_518)
                    .min(until)
                    .min(self.event.max(self.now + 1));
                self.chip.elapse(t - self.now);
                self.now = t;
                if t >= self.event {
                    self.events()
                }
            } else if self.chip.asleep {
                self.spend(1)
            } else {
                let speed = self.chip.period();
                match self.cpu.step(&mut self.chip) {
                    Ok(n) => {
                        self.chip.unlock = self.chip.unlock.saturating_sub(1);
                        self.spend(n)
                    }
                    Err(e) => {
                        self.problem(format!("{} stops: {e}", self.chip_name));
                        self.running = false
                    }
                }
                if self.chip.started {
                    self.chip.started = false;
                    self.rise()
                }
                if speed != self.chip.period() {
                    self.speed()
                }
                if !self.chip.notes.is_empty() || !self.chip.missing.is_empty() {
                    self.gather()
                }
            }
            let ready = self.cpu.sreg >> I & 1 == 1;
            if self.chip.asleep && !ready {
                self.problem(format!(
                    "{} sleeps with interrupts off, and never wakes up",
                    self.chip_name
                ))
            }
            if let (true, Some(v)) = (ready, self.chip.pending()) {
                if self.chip.asleep {
                    self.chip.asleep = false;
                    self.spend(6)
                }
                self.chip.enter();
                let n = self.cpu.interrupt(&mut self.chip, v);
                self.spend(n)
            }
        }
    }
    /// I2C lines are pulled up by resistors only, and that takes time.
    fn rise(&mut self) {
        let (pins, hz) = self.chip.bus_speed();
        if self.checked == hz {
            return;
        }
        self.checked = hz;
        // The longest rise that the I2C specification allows.
        let most = match hz {
            _ if hz <= 100_500.0 => 1000.0,
            _ if hz <= 402_000.0 => 300.0,
            _ => 120.0,
        };
        for (net, (_, port, bit)) in self.chip_nets.clone().iter().zip(tiny::PINS) {
            let (Some(net), true) = (*net, pins.contains(&(port, bit))) else {
                continue;
            };
            // How much the net gives way to a small current is its resistance.
            let mut parts = self.fixed.clone();
            for &n in self.supplies.keys() {
                parts.push(Part::Source(n, 0.0, FIRM))
            }
            for r in self.regulators.iter().filter(|r| r.on) {
                parts.push(Part::Source(r.output, 0.0, FIRM))
            }
            if self.chip.drive(port, bit) == Drive::PullUp {
                parts.push(Part::Wire(self.power.0, net, PULL_UP))
            }
            parts.push(Part::Source(net, 1.0, 1e-6));
            let Ok(s) = solve(self.names.len(), &parts) else {
                return;
            };
            let ohms = s.volts[net] / s.amps[s.amps.len() - 1].max(1e-15);
            // A plain cable has 50 to 100 pF for each metre.
            let farads = 20e-12 + 10e-12 * self.touching[net] as f64 + 100e-12 * self.cable[net];
            // From 30 to 70 % of the supply.
            let ns = 0.8473 * ohms * farads * 1e9;
            if ns > most {
                self.problem(format!(
                    "net {} is pulled up through {:.1} kOhm and needs about {:.1} us to rise. At {:.0} kHz, I2C allows {:.1} us",
                    self.names[net],
                    ohms / 1e3,
                    ns / 1e3,
                    hz / 1e3,
                    most / 1e3
                ))
            }
        }
    }
    fn speed(&mut self) {
        let mhz = 1e3 / self.chip.period() as f64;
        self.say(&format!("{} runs at {mhz:.2} MHz", self.chip_name));
        let v = self.volts[self.power.0] - self.volts[self.power.1];
        // The safe area in the datasheet, straight between its corners.
        let most = if v < 2.7 {
            5.0 + (v - 1.8) / 0.9 * 5.0
        } else {
            10.0 + (v.min(4.5) - 2.7) / 1.8 * 10.0
        };
        if mhz > most + 0.01 {
            self.problem(format!(
                "{} runs at {mhz:.1} MHz, but at {v:.2} V it can only do {most:.1} MHz",
                self.chip_name
            ))
        }
    }
}
