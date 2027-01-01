//! Outlines of pours over a part of a layer. The rest of the compiler knows only
//! rectangles, so an outline is turned into the rectangles around it.
use crate::{geometry::meets, geometry::Seg, lang::Pt};
use anyhow::{ensure, Result};

/// The height of the steps along a slanted side.
const STEP: i64 = 200_000;

fn sides(area: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    (0..area.len()).map(|i| (area[i], area[(i + 1) % area.len()]))
}

/// An outline goes around once and does not touch itself.
pub fn check(area: &[Pt]) -> Result<()> {
    use crate::explain::spot;
    let all: Vec<_> = sides(area).collect();
    for (i, &(a, b)) in all.iter().enumerate() {
        ensure!(
            a != b,
            "the area of a pour names {} twice in a row",
            spot(a)
        );
        for (j, &(c, d)) in all.iter().enumerate().skip(i + 2) {
            // The last side ends where the first begins.
            if i == 0 && j == all.len() - 1 {
                continue;
            }
            let line = |a, b| Seg {
                a,
                b,
                r: 0,
                face: 0,
            };
            // One nanometre more, so that a touch counts as well.
            ensure!(
                !meets(line(a, b), line(c, d), 1),
                "the outline of a pour touches itself near {}",
                spot(c)
            )
        }
    }
    let twice: i128 = sides(area)
        .map(|(a, b)| i128::from(a.0) * i128::from(b.1) - i128::from(b.0) * i128::from(a.1))
        .sum();
    ensure!(twice != 0, "the area of a pour is empty");
    Ok(())
}

/// Whether a place is in the area, by the even-odd rule.
pub fn covers(area: &[Pt], p: Pt) -> bool {
    let mut odd = false;
    for (a, b) in sides(area) {
        if (a.1 <= p.1) != (b.1 <= p.1) {
            let side = i128::from(b.0 - a.0) * i128::from(p.1 - a.1)
                - i128::from(b.1 - a.1) * i128::from(p.0 - a.0);
            odd ^= (side > 0) == (b.1 > a.1)
        }
    }
    odd
}

/// Rectangles over everything in the frame that is not in the area. Along slanted
/// sides they reach into it in steps, and never leave a part of the outside open.
pub fn outside(area: &[Pt], (lo, hi): (Pt, Pt)) -> Vec<(i64, i64, i64, i64)> {
    // Pours lie on even nanometres.
    let area: Vec<_> = area
        .iter()
        .map(|p| (p.0 - p.0.rem_euclid(2), p.1 - p.1.rem_euclid(2)))
        .collect();
    let mut ys = vec![lo.1, hi.1];
    ys.extend(area.iter().map(|p| p.1).filter(|&y| lo.1 < y && y < hi.1));
    ys.sort();
    ys.dedup();
    let mut out = vec![];
    for band in ys.windows(2) {
        // No corner is between these two, so the same sides cross all of it.
        let crossing: Vec<_> = sides(&area)
            .map(|(a, b)| if a.1 <= b.1 { (a, b) } else { (b, a) })
            .filter(|(a, b)| a.1 <= band[0] && b.1 >= band[1] && a.1 < b.1)
            .collect();
        let steps = if crossing.iter().all(|(a, b)| a.0 == b.0) {
            1
        } else {
            (band[1] - band[0] + STEP - 1) / STEP
        };
        let at = |i: i64| {
            let y = band[0] + (band[1] - band[0]) * i / steps;
            y - y.rem_euclid(2)
        };
        for i in 0..steps {
            let (t, b) = (at(i), at(i + 1));
            let mut cuts: Vec<_> = crossing
                .iter()
                .map(|&(p, q)| {
                    // Rounded down, and up, over the height of the step.
                    let x = |y: i64, up: i128| {
                        let run = i128::from(q.0 - p.0) * i128::from(y - p.1);
                        let rise = i128::from(q.1 - p.1);
                        p.0 + (run + up * (rise - 1)).div_euclid(rise) as i64
                    };
                    (x(t, 0).min(x(b, 0)), x(t, 1).max(x(b, 1)))
                })
                .collect();
            cuts.sort_by_key(|c| c.0 + c.1);
            let mut from = lo.0;
            for pair in cuts.chunks_exact(2) {
                if from < pair[0].1 {
                    out.push((from, t, pair[0].1, b))
                }
                from = from.max(pair[1].0)
            }
            if from < hi.0 {
                out.push((from, t, hi.0, b))
            }
        }
    }
    out
}

#[test]
fn outlines() {
    let frame = ((0, 0), (1000, 1000));
    let l = [
        (100, 100),
        (900, 100),
        (900, 300),
        (300, 300),
        (300, 900),
        (100, 900),
    ];
    check(&l).unwrap();
    assert!(covers(&l, (200, 800)) && !covers(&l, (400, 400)));
    let free = |v: &[(i64, i64, i64, i64)], p: Pt| {
        !v.iter()
            .any(|r| r.0 <= p.0 && p.0 < r.2 && r.1 <= p.1 && p.1 < r.3)
    };
    // With straight sides the rectangles are exact. With slanted ones they may take
    // some of the inside, but leave nothing outside open.
    let v = outside(&l, frame);
    let t = [(0, 1000), (501, -200), (1100, 1000)];
    let w = outside(&t, frame);
    for x in (1..1000).step_by(38) {
        for y in (1..1000).step_by(38) {
            assert_eq!(free(&v, (x, y)), covers(&l, (x, y)), "{x} {y}");
            assert!(!free(&w, (x, y)) || covers(&t, (x, y)), "{x} {y}");
        }
    }
    assert!(check(&[(0, 0), (10, 10), (10, 0), (0, 10)]).is_err());
    assert!(check(&[(0, 0), (10, 0), (20, 0)]).is_err())
}
