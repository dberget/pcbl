// SPDX-License-Identifier: Apache-2.0
//! The board as a network of resistors, diodes and sources, in steady state.
//! Capacitors are open and inductors are wires. Tracks have no resistance.

use std::{collections::HashMap, rc::Rc};

#[derive(Clone, Debug)]
pub enum Part {
    /// Between two nets, in siemens.
    Wire(usize, usize, f64),
    /// From anode to cathode: forward voltage.
    Diode(usize, usize, f64),
    /// A source of so many volts against ground, behind a conductance.
    Source(usize, f64, f64),
}
/// So that a net that nothing drives still has a voltage.
const LEAK: f64 = 1e-9;
const DIODE: f64 = 0.1;

pub struct Solved {
    pub volts: Vec<f64>,
    /// Through each part, in amperes.
    pub amps: Vec<f64>,
}

/// Answers by what can change: a board goes through few states, many times.
#[derive(Default)]
pub struct Memory {
    known: HashMap<Vec<u64>, Rc<Solved>>,
}
impl Memory {
    /// Like `solve_from`. The first `fixed` parts are the same in every call.
    pub fn solve(
        &mut self,
        nets: usize,
        parts: &[Part],
        fixed: usize,
        on: &mut Vec<bool>,
    ) -> Result<Rc<Solved>, String> {
        let mut key = Vec::with_capacity(3 * (parts.len() - fixed));
        for p in &parts[fixed..] {
            key.extend(match *p {
                Part::Wire(a, b, g) => [1 << 32 | a as u64, b as u64, g.to_bits()],
                Part::Diode(a, k, f) => [2 << 32 | a as u64, k as u64, f.to_bits()],
                Part::Source(n, v, g) => [3 << 32 | n as u64, v.to_bits(), g.to_bits()],
            })
        }
        if let Some(s) = self.known.get(&key) {
            return Ok(s.clone());
        }
        let s = Rc::new(solve_from(nets, parts, on)?);
        if self.known.len() > 5000 {
            self.known.clear()
        }
        self.known.insert(key, s.clone());
        Ok(s)
    }
}

pub fn solve(nets: usize, parts: &[Part]) -> Result<Solved, String> {
    solve_from(nets, parts, &mut vec![])
}
/// The same, beginning with the diodes that conducted before.
pub fn solve_from(nets: usize, parts: &[Part], on: &mut Vec<bool>) -> Result<Solved, String> {
    on.resize(parts.len(), false);
    for round in 0..400 {
        let volts = linear(nets, parts, on)?;
        let mut flips = vec![];
        let mut amps = vec![];
        for (i, p) in parts.iter().enumerate() {
            amps.push(match *p {
                Part::Wire(a, b, g) => (volts[a] - volts[b]) * g,
                Part::Source(n, v, g) => (v - volts[n]) * g,
                Part::Diode(a, k, f) => {
                    let over = volts[a] - volts[k] - f;
                    if on[i] != (over > 0.0) {
                        flips.push(i)
                    }
                    if on[i] {
                        over * DIODE
                    } else {
                        0.0
                    }
                }
            })
        }
        if flips.is_empty() {
            return Ok(Solved { volts, amps });
        }
        // All at once is quick, and one at a time always comes to an end.
        flips.truncate(if round < 20 { usize::MAX } else { 1 });
        for i in flips {
            on[i] = !on[i]
        }
    }
    Err("the diodes of this board do not settle".into())
}

fn linear(n: usize, parts: &[Part], on: &[bool]) -> Result<Vec<f64>, String> {
    let mut m = vec![vec![0.0; n + 1]; n];
    for (i, r) in m.iter_mut().enumerate() {
        r[i] = LEAK
    }
    let mut join = |a: usize, b: usize, g: f64, drop: f64| {
        if a != b {
            m[a][a] += g;
            m[b][b] += g;
            m[a][b] -= g;
            m[b][a] -= g;
            m[a][n] += g * drop;
            m[b][n] -= g * drop
        }
    };
    for (p, &on) in parts.iter().zip(on) {
        match *p {
            Part::Wire(a, b, g) => join(a, b, g, 0.0),
            Part::Diode(a, k, f) if on => join(a, k, DIODE, f),
            _ => {}
        }
    }
    for p in parts {
        if let Part::Source(k, v, g) = *p {
            m[k][k] += g;
            m[k][n] += g * v
        }
    }
    for i in 0..n {
        let best = (i..n)
            .max_by(|&a, &b| m[a][i].abs().total_cmp(&m[b][i].abs()))
            .unwrap();
        m.swap(i, best);
        if m[i][i].abs() < 1e-15 {
            return Err("the circuit has no single solution".into());
        }
        let (top, rest) = m.split_at_mut(i + 1);
        let row = &top[i];
        for r in rest {
            let f = r[i] / row[i];
            if f != 0.0 {
                for k in i..=n {
                    r[k] -= f * row[k]
                }
            }
        }
    }
    let mut v = vec![0.0; n];
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|k| m[i][k] * v[k]).sum();
        v[i] = (m[i][n] - s) / m[i][i]
    }
    Ok(v)
}

/// Ohms from a value such as 4k7, 330, 5k1 1%, 1M, 0R1 or 330 Ohm.
pub fn ohms(value: &str) -> Option<f64> {
    let mut words = value.split_whitespace();
    let word = words.next()?;
    let unit = words.next().unwrap_or("");
    let scale = |c: char| match c {
        'R' | 'r' | 'Ω' => Some(1.0),
        'k' | 'K' => Some(1e3),
        'M' => Some(1e6),
        'm' => Some(1e-3),
        _ => None,
    };
    let word = word.trim_end_matches("Ohm").trim_end_matches("ohm");
    let n = match word.find(|c| scale(c).is_some()) {
        None => word.parse::<f64>().ok()?,
        Some(i) => {
            let c = word[i..].chars().next()?;
            let (a, b) = (&word[..i], &word[i + c.len_utf8()..]);
            let b = b.trim_end_matches(['Ω', 'R']);
            format!("{a}.{b}0").parse::<f64>().ok()? * scale(c)?
        }
    };
    let n = match unit {
        "kOhm" => n * 1e3,
        "MOhm" => n * 1e6,
        "mOhm" => n * 1e-3,
        _ => n,
    };
    (n.is_finite() && n >= 0.0).then_some(n)
}

#[test]
fn values() {
    for (t, v) in [
        ("4k7", 4700.0),
        ("5k1 1%", 5100.0),
        ("330", 330.0),
        ("330 Ohm", 330.0),
        ("4.7 kOhm", 4700.0),
        ("1M", 1e6),
        ("0R1", 0.1),
        ("10k", 1e4),
    ] {
        assert!((ohms(t).unwrap() - v).abs() < 1e-6 * v, "{t}")
    }
    assert_eq!(ohms("green"), None)
}
#[test]
fn led_behind_a_resistor() {
    // 3.3 V, 1 kOhm, a diode of 2 V with 10 Ohm.
    let p = [
        Part::Source(0, 3.3, 1e3),
        Part::Source(3, 0.0, 1e3),
        Part::Wire(0, 1, 1e-3),
        Part::Diode(1, 3, 2.0),
        Part::Diode(3, 2, 2.0),
    ];
    let s = solve(4, &p).unwrap();
    assert!((s.amps[2] - 1.3 / 1010.0).abs() < 1e-6);
    assert_eq!(s.amps[4], 0.0)
}
