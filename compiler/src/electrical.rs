// SPDX-License-Identifier: Apache-2.0
use crate::{
    board::Board,
    explain::{pin, volts},
    lang::{Bound, Range},
};
use anyhow::{bail, ensure, Context, Result};
const SCALE: i128 = 1_000_000;
type Span = (i128, i128);
fn fixed(v: i64) -> i128 {
    i128::from(v) * SCALE
}
/// Back to microvolts, only to be read.
fn shown((a, b): Span) -> String {
    volts(((a / SCALE) as i64, (b / SCALE) as i64))
}

pub fn check(b: &Board, rails: &mut [Option<Range>]) -> Result<()> {
    let mut drivers = vec![None; b.names.len()];
    for (i, p) in b.pins.iter().enumerate() {
        if p.pin.drives.is_some() && p.reason == 0 {
            if let Some(j) = drivers[p.net].replace(i) {
                bail!(
                    "multiple voltage drivers on {}: {} and {}",
                    b.names[p.net],
                    pin(b, j),
                    pin(b, i)
                )
            }
        }
    }
    let eval = |i: usize, x: &Bound, values: &[Option<Range>]| -> Result<Option<Span>> {
        let Some(key) = &x.pin else {
            return Ok(Some((fixed(x.offset), fixed(x.offset))));
        };
        let part = &b.instances[b.pins[i].part];
        let n = b.pins[b.lookup(&format!("{}.{key}", part.name))?].net;
        let f = |v: i64| fixed(x.offset) + i128::from(v) * i128::from(x.factor);
        Ok(values[n].map(|(l, h)| (f(l), f(h))))
    };
    let mut done = vec![false; rails.len()];
    loop {
        let mut progress = false;
        for (net, &driver) in drivers.iter().enumerate() {
            let Some(i) = driver else { continue };
            if done[net] {
                continue;
            }
            let (a, z) = b.pins[i].pin.drives.as_ref().unwrap();
            let (Some(l), Some(h)) = (eval(i, a, rails)?, eval(i, z, rails)?) else {
                continue;
            };
            ensure!(l.0 <= h.1, "{} drives a reversed voltage range", pin(b, i));
            let range = (
                i64::try_from(l.0.div_euclid(SCALE))?,
                i64::try_from(-(-h.1).div_euclid(SCALE))?,
            );
            if let Some((min, max)) = rails[net] {
                ensure!(
                    range.0 >= min && range.1 <= max,
                    "{} drives net {} at {}, but the net is declared as {} · voltage outside rail limits",
                    pin(b, i),
                    b.names[net],
                    volts(range),
                    volts((min, max))
                )
            }
            rails[net] = Some(range);
            done[net] = true;
            progress = true;
        }
        if !progress {
            break;
        }
    }
    for (i, p) in b.pins.iter().enumerate() {
        if p.reason != 0 {
            continue;
        }
        let n = p.net;
        ensure!(
            drivers[n].is_none() || done[n],
            "the voltage of {} depends on a supply that is not known. Say it on that net, as in at 3.3 V",
            b.names[n]
        );
        let Some((lo, hi)) = &p.pin.accepts else {
            continue;
        };
        let (min, max) =
            rails[n].with_context(|| {
                format!(
                    "the voltage of net {} is not known, and {} has limits. Say what drives it, or declare it: net {} at 0 to 3.3 V",
                    b.names[n],
                    pin(b, i),
                    b.names[n].rsplit('.').next().unwrap_or("")
                )
            })?;
        let value = |i, x: &Bound| {
            eval(i, x, rails)?.with_context(|| {
                format!(
                    "a limit of {} follows {}, whose voltage is not known. Declare it on that net",
                    pin(b, i),
                    x.pin.as_deref().unwrap_or("a supply")
                )
            })
        };
        let supply = |i: usize, x: &Bound| -> Result<Option<usize>> {
            let part = &b.instances[b.pins[i].part].name;
            x.pin
                .as_ref()
                .map(|key| Ok(b.pins[b.lookup(&format!("{part}.{key}"))?].net))
                .transpose()
        };
        // Whether one bound is never above another. Two that follow the same
        // supply see the same voltage. Both are straight lines in it, so its
        // two ends decide. Otherwise the worst cases meet.
        let below = |i: usize, x: &Bound, j: usize, y: &Bound| -> Result<bool> {
            let (u, v) = (value(i, x)?, value(j, y)?);
            let s = supply(i, x)?;
            Ok(if s.is_some() && s == supply(j, y)? {
                u.0 <= v.0 && u.1 <= v.1
            } else {
                u.1 <= v.0
            })
        };
        let within = |x: &Bound, upper: bool| -> Result<bool> {
            let v = value(i, x)?;
            let same = supply(i, x)? == Some(n);
            if let (false, Some(k)) = (same, drivers[n]) {
                let (a, z) = b.pins[k].pin.drives.as_ref().unwrap();
                return if upper {
                    below(k, z, i, x)
                } else {
                    below(i, x, k, a)
                };
            }
            Ok(if same {
                if upper {
                    fixed(min) <= v.0 && fixed(max) <= v.1
                } else {
                    fixed(min) >= v.0 && fixed(max) >= v.1
                }
            } else if upper {
                fixed(max) <= v.0
            } else {
                fixed(min) >= v.1
            })
        };
        ensure!(
            within(lo, false)? && within(hi, true)?,
            "{} accepts {}, but net {} is {} · outside accepted voltage",
            pin(b, i),
            shown((value(i, lo)?.0, value(i, hi)?.1)),
            b.names[n],
            volts((min, max))
        );
        if let Some((l, h)) = &p.pin.levels {
            let declared = b.d.top.nets.get(n).and_then(|net| net.levels.as_ref());
            let k = drivers[n].unwrap_or(i);
            let given = declared.or(b.pins[k].pin.levels.as_ref().filter(|_| k != i));
            if given.is_none() && (within(l, true)? || within(h, false)?) {
                continue;
            }
            let (a, z) = given.with_context(|| {
                format!(
                    "cannot tell whether {} understands net {}: missing logic levels of what drives it. Add low and high there, or to the net",
                    pin(b, i),
                    b.names[n]
                )
            })?;
            let who = if declared.is_some() {
                format!("net {}", b.names[n])
            } else {
                pin(b, k)
            };
            ensure!(
                below(k, a, i, l)?,
                "{} takes at most {} as low, but {who} may give {} on net {} · logic low too high",
                pin(b, i),
                shown((value(i, l)?.0, value(i, l)?.0)),
                shown((value(k, a)?.1, value(k, a)?.1)),
                b.names[n]
            );
            ensure!(
                below(i, h, k, z)?,
                "{} needs {} for high, but {who} may give only {} on net {} · logic high too low",
                pin(b, i),
                shown((value(i, h)?.1, value(i, h)?.1)),
                shown((value(k, z)?.0, value(k, z)?.0)),
                b.names[n]
            );
        }
    }
    idle(b, rails)
}
/// Parts and nets that cannot do anything the way they are connected.
fn idle(b: &Board, rails: &[Option<Range>]) -> Result<()> {
    let mut errors = crate::diagnostics::Diagnostics::default();
    let lowest = rails.iter().flatten().map(|r| r.0).min();
    for (net, name) in b.names.iter().enumerate() {
        let mut on = (0..b.pins.len()).filter(|&i| b.pins[i].net == net);
        let (Some(i), None) = (on.next(), on.next()) else {
            continue;
        };
        let part = &b.instances[b.pins[i].part];
        // What is plugged in goes on from a plug.
        if b.pins[i].reason == 0 && b.d.parts[&part.ty].kind != "connector" {
            errors.add(format!(
                "net {name} goes nowhere: only {} is on it. Connect it, or say why not: unused {}.{}: \"...\"",
                pin(b, i),
                part.name,
                b.pins[i].pin.num
            ))
        }
    }
    for (i, part) in b.instances.iter().enumerate() {
        let kind = b.d.parts[&part.ty].kind.as_str();
        let pins: Vec<_> = (0..b.pins.len())
            .filter(|&k| b.pins[k].part == i && b.pins[k].reason == 0)
            .collect();
        let &[p, q] = &pins[..] else { continue };
        if b.pins[p].net == b.pins[q].net && !["ic", "connector", "mount"].contains(&kind) {
            errors.add(format!(
                "{} does nothing: both of its pins are on net {}",
                part.name, b.names[b.pins[p].net]
            ))
        } else if kind == "led" {
            for k in [p, q] {
                let name = b.pins[k].pin.alias.as_str();
                let most = rails[b.pins[k].net].map(|r| r.1);
                if (name == "A" || name == "Anode") && most.is_some() && most <= lowest {
                    errors.add(format!(
                        "{} never lights: its anode is on net {}, the lowest voltage of the board. Turn it round",
                        part.name, b.names[b.pins[k].net]
                    ))
                }
            }
        }
    }
    errors.finish()
}
