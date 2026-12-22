// SPDX-License-Identifier: Apache-2.0
//! Whether a motor can move its arm, and whether printed parts hold what is on them.
//!
//! Beams of one material, held at one end, with the worst angle of the range. In whole
//! numbers: milligrams, micrometers, nanonewton meters and pascals.
use crate::{
    diagnostics::Diagnostics,
    explain::{decimal, mm},
    lang::product::{Arm, Bracket, Thing},
    sweep::turn,
};
use serde_json::{json, Value};

/// A motor has to give this many times what is needed, for friction and for what
/// nobody has written down, such as the weight of its own rotor.
const SPARE: i128 = 2;
/// How far an arm may sag along its shaft: half of the room that is kept there.
const ALONG: i128 = 500_000;

/// A plastic to print with.
pub struct Material {
    pub name: &'static str,
    /// Of a printed bar, in pascals. Half of the maker's figure, because plastic goes
    /// on giving way under a load that stays.
    stiff: i128,
    /// About a quarter of what makes it yield, in pascals.
    holds: i128,
    /// In hundredths of a gram for a cubic centimeter.
    dense: i128,
}
pub const MATERIALS: [Material; 2] = [
    Material {
        name: "PLA",
        stiff: 1_150_000_000,
        holds: 12_000_000,
        dense: 124,
    },
    Material {
        name: "PETG",
        stiff: 750_000_000,
        holds: 10_000_000,
        dense: 127,
    },
];
fn material(name: &str) -> &'static Material {
    MATERIALS.iter().find(|m| m.name == name).unwrap()
}

/// Divides and rounds up, so that a load is never made smaller.
fn up(a: i128, b: i128) -> i128 {
    (a + b - 1) / b
}
fn um(nm: i64) -> i128 {
    i128::from(nm / 1000)
}
/// What pulls at milligrams, in nanonewtons.
fn pull(mg: i128) -> i128 {
    up(mg * 980_665, 100)
}
fn newton_meters(n: i128) -> String {
    format!("{} mNm", decimal(up(n, 100_000), 1))
}
fn megapascals(p: i128) -> String {
    format!("{} MPa", decimal(up(p, 100_000), 1))
}

/// What an arm asks for.
struct Load {
    /// To hold it at the worst angle, and with that to move it.
    hold: i128,
    move_: i128,
    /// The most that bends it, at its shaft.
    stress: i128,
    sag: i128,
}
/// `up_down` if the arm turns in a plane that stands up.
fn load(a: &Arm, shaft: i64, torque: Option<i64>, up_down: bool, m: &Material) -> Load {
    let (l, w, t) = (um(a.length).max(um(a.width) / 2), um(a.width), um(a.thick));
    let hole = um(shaft) + 100;
    let bar = up((l + w / 2) * w * t * m.dense, 100_000_000_000);
    let tip = i128::from(a.carries.unwrap_or(0));
    // How much of the weight turns it, in billionths.
    let [from, to] = a.range;
    let part = if (from..=to).any(|d| (d - 90) % 180 == 0) {
        1_000_000_000
    } else {
        i128::from(turn(from).0.abs().max(turn(to).0.abs()))
    };
    let weight = up((2 * tip + bar) * l * 980_665, 200_000_000);
    let hold = if up_down {
        up(weight * part, 1_000_000_000)
    } else {
        0
    };
    // Half of the way faster and faster, then slower and slower.
    let faster = a.moves.map_or(0, |(deg, ms)| {
        let (deg, ms) = (i128::from(deg), i128::from(ms));
        let inert = up((3 * tip + bar) * l * l, 3);
        // 355 / 113 is a little more than pi.
        up(inert * 4 * deg * 355, 113 * 180 * ms * ms * 1000)
    });
    let move_ = hold + faster;
    // If something stops the arm, the motor bends it with all it has.
    let bends = move_.max(i128::from(torque.unwrap_or(0)) * 1000);
    let mut stress = up(
        6 * bends * w * 1_000_000_000,
        t * (w * w * w - hole * hole * hole),
    );
    let (wide, high) = if up_down { (t, w) } else { (w, t) };
    if !up_down {
        stress += up(6 * weight * 1_000_000_000, (w - hole) * t * t)
    }
    let sag = up(
        (8 * pull(tip) + 3 * pull(bar)) * l * l * l * 1_000_000,
        2 * m.stiff * wide * high * high * high,
    );
    Load {
        hold,
        move_,
        stress,
        sag: if up_down {
            up(sag * part, 1_000_000_000)
        } else {
            sag
        },
    }
}

fn motor<'a>(c: &'a Bracket, a: &Arm, things: &'a [Thing]) -> (&'a Thing, bool) {
    let f = c.fixed.iter().find(|f| f.name == a.on).unwrap();
    let kind = f.thing.as_ref().unwrap();
    (things.iter().find(|t| t.name == *kind).unwrap(), f.back)
}

/// What can be said of an arm once everything holds.
pub fn told(c: &Bracket, a: &Arm, things: &[Thing]) -> String {
    let (t, back) = motor(c, a, things);
    let Some((has, _)) = t.torque else {
        return format!(
            "strength of the motor not checked: {} has no torque",
            t.name
        );
    };
    let n = load(
        a,
        t.shaft.unwrap().0,
        Some(has),
        back,
        material(&c.material),
    );
    format!(
        "needs {} of the {} of its motor{}",
        newton_meters(n.move_),
        newton_meters(i128::from(has) * 1000),
        if a.carries.is_none() {
            ", with nothing at its tip"
        } else {
            ""
        }
    )
}

pub fn arm(c: &Bracket, a: &Arm, things: &[Thing], errors: &mut Diagnostics) -> Value {
    let m = material(&c.material);
    let (t, back) = motor(c, a, things);
    let shaft = t.shaft.unwrap().0;
    let has = t.torque.map(|t| t.0);
    let n = load(a, shaft, has, back, m);
    if (a.carries.is_some() || a.moves.is_some()) && has.is_none() {
        errors.add(format!(
            "arm {} has something to move, so thing {} needs a torque, as in torque 160 mNm at 300 rpm",
            a.name, t.name
        ))
    }
    if let Some((has, rpm)) = t.torque {
        let has = i128::from(has) * 1000;
        if n.move_ * SPARE > has {
            errors.add(format!(
                "arm {} needs {}{}, and with a margin of {SPARE} its motor has to give {}, but {} gives {}. Make the arm shorter, slower or lighter, or take a stronger motor",
                a.name,
                newton_meters(n.move_),
                if n.move_ > n.hold {
                    format!(", {} of that only to hold it", newton_meters(n.hold))
                } else {
                    String::new()
                },
                newton_meters(n.move_ * SPARE),
                t.name,
                newton_meters(has)
            ))
        }
        if let Some((deg, ms)) = a.moves {
            let fast = up(i128::from(deg) * 1000, 3 * i128::from(ms));
            match rpm {
                None => errors.add(format!(
                    "a motor is weaker when it turns fast, and arm {} gets to {fast} rpm. Write at how many rpm {} gives its torque",
                    a.name, t.name
                )),
                Some(rpm) if fast > i128::from(rpm) => errors.add(format!(
                    "arm {} gets to {fast} rpm, but the torque of {} is given at {rpm} rpm",
                    a.name, t.name
                )),
                _ => {}
            }
        }
    }
    let room = if back { i128::from(c.room) / 2 } else { ALONG };
    let weak = |n: &Load| n.stress > m.holds || n.sag > room;
    if weak(&n) {
        // The least that would do, with the weight that comes with it.
        let key = if back { "width" } else { "thick" };
        let now = if back { a.width } else { a.thick };
        let least = (now / 1_000_000 + 1..=100).find(|mm| {
            let mut b = a.clone();
            *if back { &mut b.width } else { &mut b.thick } = mm * 1_000_000;
            !weak(&load(&b, shaft, has, back, m))
        });
        let mut why = vec![];
        if n.stress > m.holds {
            why.push(format!(
                "bends with {} at its shaft, and printed {} takes {}",
                megapascals(n.stress),
                m.name,
                megapascals(m.holds)
            ))
        }
        if n.sag > room {
            why.push(format!(
                "sags by {} mm at its tip, and {} mm are free",
                mm(i64::try_from(up(n.sag, 10_000) * 10_000).unwrap_or(i64::MAX)),
                mm(room as i64)
            ))
        }
        errors.add(format!(
            "arm {} {}. {}",
            a.name,
            why.join(", and "),
            match least {
                Some(l) => format!("With {key}: {l} mm it holds"),
                None => "Make it shorter or lighter".into(),
            }
        ))
    }
    json!({"holds_nNm": n.hold, "moves_nNm": n.move_, "motor_nNm": has.map(|h| i128::from(h) * 1000),
        "bends_pa": n.stress, "sags_nm": n.sag, "carries_mg": a.carries})
}

/// The back plate, which stands on the floor and has the weight of the things on one
/// side and that of their arms on the other. `width` is what the holes leave of it,
/// and `high` the middle of the highest thing.
pub fn plate(
    c: &Bracket,
    things: &[Thing],
    width: i64,
    high: i64,
    errors: &mut Diagnostics,
) -> Value {
    let m = material(&c.material);
    let mut body = 0;
    for f in c.fixed.iter().filter(|f| f.back) {
        let Some(kind) = &f.thing else { continue };
        let t = things.iter().find(|t| t.name == *kind).unwrap();
        let Some(mg) = t.weight else {
            return json!({"not_checked": format!("{} has no weight", t.name)});
        };
        body += pull(i128::from(mg)) * (um(t.size[2]) / 2 + um(c.thick))
    }
    let mut arms = 0;
    for a in &c.arms {
        let (t, back) = motor(c, a, things);
        if back {
            let bar = up(
                (um(a.length) + um(a.width)) * um(a.width) * um(a.thick) * m.dense,
                100_000_000_000,
            );
            arms += pull(bar + i128::from(a.carries.unwrap_or(0))) * um(t.shaft.unwrap().1)
        }
    }
    // An arm may be left out while it is put together, so they do not help each other.
    let bends = up(body.max(arms), 1_000_000);
    let (w, t, h) = (um(width).max(1), um(c.thick), um(high));
    let stress = up(6 * bends * 1_000_000_000, w * t * t);
    let lean = up(
        6 * bends * h * h * 1_000_000_000_000,
        m.stiff * w * t * t * t,
    );
    if stress > m.holds || lean > i128::from(c.room) / 2 {
        errors.add(format!(
            "the back bends with {} and leans by {} mm under what is on it. Printed {} takes {}, and {} mm are free. Make thick larger",
            megapascals(stress),
            mm(i64::try_from(up(lean, 10_000) * 10_000).unwrap_or(i64::MAX)),
            m.name,
            megapascals(m.holds),
            mm(c.room / 2)
        ))
    }
    json!({"bends_pa": stress, "leans_nm": lean})
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Against sums done by hand: 100 g at 100 mm, on a bar of 12 x 6 mm.
    #[test]
    fn arm_by_hand() {
        let mut a = Arm {
            name: "A".into(),
            on: "M".into(),
            length: 100_000_000,
            width: 12_000_000,
            thick: 6_000_000,
            range: [-90, 90],
            carries: Some(100_000),
            moves: None,
        };
        let near = |a: i128, b: f64| assert!((a as f64 / b - 1.).abs() < 0.002, "{a} and {b}");
        let bar = 0.106 * 0.012 * 0.006 * 1240.;
        let hold = (0.1 + bar / 2.) * 9.80665 * 0.1;
        let n = load(&a, 5_000_000, None, true, &MATERIALS[0]);
        near(n.hold, hold * 1e9);
        assert_eq!(n.hold, n.move_);
        let solid = 0.006 * (0.012f64.powi(3) - 0.0051f64.powi(3)) / 6. / 0.012;
        near(n.stress, hold / solid);
        let i = 0.006 * 0.012f64.powi(3) / 12.;
        let sag = |i: f64| 9.80665 * (0.1 / 3. + bar / 8.) * 0.001 / 1.15e9 / i;
        near(n.sag, sag(i) * 1e9);
        // Lying down it does not pull at the motor, and bends the thin way.
        let flat = load(&a, 5_000_000, None, false, &MATERIALS[0]);
        assert_eq!(flat.hold, 0);
        near(flat.sag, sag(0.012 * 0.006f64.powi(3) / 12.) * 1e9);
        // Only 30 degrees to each side takes half as much.
        a.range = [-30, 30];
        near(
            load(&a, 5_000_000, None, true, &MATERIALS[0]).hold,
            hold * 5e8,
        );
        a.moves = Some((60, 200));
        let faster = (0.1 + bar / 3.) * 0.01 * 4. * 60f64.to_radians() / 0.04;
        let n = load(&a, 5_000_000, None, true, &MATERIALS[0]);
        near(n.move_ - n.hold, faster * 1e9);
    }
}
