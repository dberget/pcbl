// SPDX-License-Identifier: Apache-2.0
//! What to do with the board, and what has to happen.
use crate::sim::Sim;

pub const HELP: &str = "  supply VBUS 5 V                  another voltage on a supply net
  serial TX RX 115200              an adapter that hears net TX and talks on RX
  set U3.temperature 23.5          what a sensor feels, also .humidity
  send \"text\"                      over the adapter
  wait 100 ms
  expect serial \"text\" within 2 s  after what was expected before
  expect D1 on within 1 s          or off
  expect D1 blinks 3 within 5 s
  expect V3V3 3.2 to 3.4 V";

struct Words<'a> {
    v: Vec<String>,
    i: usize,
    line: &'a str,
}
impl Words<'_> {
    fn next(&mut self) -> Result<String, String> {
        self.i += 1;
        self.v.get(self.i - 1).cloned().ok_or(format!(
            "something is missing at the end of {:?}",
            self.line
        ))
    }
    fn need(&mut self, w: &str) -> Result<(), String> {
        let got = self.next()?;
        if got != w {
            return Err(format!("expected {w}, found {got}"));
        }
        Ok(())
    }
    fn num(&mut self) -> Result<f64, String> {
        let w = self.next()?;
        w.parse()
            .ok()
            .filter(|n: &f64| n.is_finite())
            .ok_or(format!("{w} is not a number"))
    }
    fn time(&mut self) -> Result<u64, String> {
        let n = self.num()?;
        let unit = match self.next()?.as_str() {
            "s" => 1e9,
            "ms" => 1e6,
            "us" => 1e3,
            u => return Err(format!("{u} is not a time. Use s, ms or us")),
        };
        if !(0.0..=3600.0 * 1e9).contains(&(n * unit)) {
            return Err("a time has to be between 0 and an hour".into());
        }
        Ok((n * unit) as u64)
    }
    fn within(&mut self) -> Result<u64, String> {
        if self.i == self.v.len() {
            return Ok(0);
        }
        self.need("within")?;
        self.time()
    }
}
fn split(line: &str) -> Result<Vec<String>, String> {
    let mut v = vec![];
    let mut c = line.chars().peekable();
    while let Some(&k) = c.peek() {
        if k.is_whitespace() {
            c.next();
        } else if k == '#' {
            break;
        } else if k == '"' {
            c.next();
            let mut s = String::new();
            loop {
                match c.next().ok_or("text without an end")? {
                    '"' => break,
                    '\\' => s.push(match c.next().ok_or("text without an end")? {
                        'n' => '\n',
                        'r' => '\r',
                        x => x,
                    }),
                    x => s.push(x),
                }
            }
            v.push(s)
        } else {
            let mut s = String::new();
            while let Some(k) = c.next_if(|k| !k.is_whitespace()) {
                s.push(k)
            }
            v.push(s)
        }
    }
    Ok(v)
}

/// Run on until something is so, or the time is over.
fn until(sim: &mut Sim, time: u64, mut done: impl FnMut(&Sim) -> bool) -> bool {
    let end = sim.now + time;
    loop {
        if done(sim) {
            return true;
        }
        if sim.now >= end {
            return false;
        }
        sim.run(end.min(sim.now + 100_000))
    }
}

/// The number of things that were expected and did not happen.
pub fn run(sim: &mut Sim, text: &str) -> Result<u32, String> {
    let mut failed = 0;
    let mut heard = 0;
    for (n, line) in text.lines().enumerate() {
        let v = split(line).map_err(|e| format!("line {}: {e}", n + 1))?;
        if v.is_empty() {
            continue;
        }
        let mut w = Words { v, i: 0, line };
        match step(sim, &mut w, &mut heard) {
            Ok(None) => {}
            Ok(Some(why)) => {
                failed += 1;
                sim.say(&format!("FAILED  line {}: {} · {why}", n + 1, line.trim()))
            }
            Err(e) => return Err(format!("line {}: {e}", n + 1)),
        }
        if w.i < w.v.len() {
            return Err(format!("line {}: {} is too much", n + 1, w.v[w.i]));
        }
    }
    Ok(failed)
}
fn step(sim: &mut Sim, w: &mut Words, heard: &mut usize) -> Result<Option<String>, String> {
    match w.next()?.as_str() {
        "supply" => {
            let (net, v) = (w.next()?, w.num()?);
            w.need("V")?;
            sim.supply(&net, v)?
        }
        "serial" => {
            let (tx, rx, baud) = (w.next()?, w.next()?, w.num()?);
            sim.attach(&tx, Some(&rx), baud as u64)?
        }
        "set" => {
            let (what, v) = (w.next()?, w.num()?);
            let (part, key) = what.rsplit_once('.').ok_or("say set U3.temperature 23.5")?;
            sim.set(part, key, v)?
        }
        "send" => {
            let t = w.next()?;
            sim.say(&format!("send    {}", t.escape_debug()));
            sim.send(&t)?
        }
        "wait" => {
            let t = w.time()?;
            sim.run(sim.now + t)
        }
        "expect" => return expect(sim, w, heard),
        x => return Err(format!("{x} is unknown. These lines work:\n{HELP}")),
    }
    Ok(None)
}
fn expect(sim: &mut Sim, w: &mut Words, heard: &mut usize) -> Result<Option<String>, String> {
    let what = w.next()?;
    if what == "serial" {
        let (t, time) = (w.next()?, w.within()?);
        if sim.text().is_none() {
            return Err("nothing listens. First say serial TX RX 9600".into());
        }
        // One character for each byte that was received.
        let find = |s: &Sim| {
            let all: Vec<char> = s.text().unwrap_or_default().chars().collect();
            let t: Vec<char> = t.chars().collect();
            (*heard..=all.len().saturating_sub(t.len()))
                .find(|&i| all[i..].starts_with(&t))
                .map(|i| i + t.len())
        };
        if until(sim, time, |s| find(s).is_some()) {
            *heard = find(sim).unwrap();
            return Ok(None);
        }
        let rest: String = sim
            .text()
            .unwrap_or_default()
            .chars()
            .skip(*heard)
            .collect();
        return Ok(Some(if rest.is_empty() {
            "nothing came".into()
        } else {
            format!("only {:?} came", rest)
        }));
    }
    if let Some((_, before, _)) = sim.led(&what) {
        let kind = w.next()?;
        let mut count = 0;
        if kind == "blinks" {
            count = w.num()? as u32
        } else if kind != "on" && kind != "off" {
            return Err(format!("{kind}? Say on, off or blinks 3"));
        }
        let time = w.within()?;
        let ok = until(sim, time, |s| {
            let (lit, n, _) = s.led(&what).unwrap();
            match kind.as_str() {
                "blinks" => n >= before + count,
                "on" => lit,
                _ => !lit,
            }
        });
        let (lit, n, amps) = sim.led(&what).unwrap();
        return Ok((!ok).then(|| {
            format!(
                "it is {} with {:.2} mA, and was lit {} times",
                if lit { "on" } else { "off" },
                amps * 1e3,
                n - before
            )
        }));
    }
    let n = sim.net(&what).map_err(|_| {
        format!(
            "{what} is neither a net nor an LED. LEDs: {}",
            sim.led_names().join(", ")
        )
    })?;
    let a = w.num()?;
    w.need("to")?;
    let z = w.num()?;
    w.need("V")?;
    let v = sim.volts[n];
    Ok((!(a..=z).contains(&v)).then(|| format!("it is at {v:.3} V")))
}
