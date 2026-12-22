// SPDX-License-Identifier: Apache-2.0
//! Whether something that turns can hit something, at any angle of its range.
//!
//! The angles are taken one degree at a time, and what turns is made larger by how far
//! its tip gets in half a degree. So nothing between two angles is missed. All in whole
//! numbers, so that every computer decides the same.

/// The cosine of 0 to 90 degrees, in billionths.
const COS: [i64; 91] = [
    1_000_000_000,
    999_847_695,
    999_390_827,
    998_629_535,
    997_564_050,
    996_194_698,
    994_521_895,
    992_546_152,
    990_268_069,
    987_688_341,
    984_807_753,
    981_627_183,
    978_147_601,
    974_370_065,
    970_295_726,
    965_925_826,
    961_261_696,
    956_304_756,
    951_056_516,
    945_518_576,
    939_692_621,
    933_580_426,
    927_183_855,
    920_504_853,
    913_545_458,
    906_307_787,
    898_794_046,
    891_006_524,
    882_947_593,
    874_619_707,
    866_025_404,
    857_167_301,
    848_048_096,
    838_670_568,
    829_037_573,
    819_152_044,
    809_016_994,
    798_635_510,
    788_010_754,
    777_145_961,
    766_044_443,
    754_709_580,
    743_144_825,
    731_353_702,
    719_339_800,
    707_106_781,
    694_658_370,
    681_998_360,
    669_130_606,
    656_059_029,
    642_787_610,
    629_320_391,
    615_661_475,
    601_815_023,
    587_785_252,
    573_576_436,
    559_192_903,
    544_639_035,
    529_919_264,
    515_038_075,
    500_000_000,
    484_809_620,
    469_471_563,
    453_990_500,
    438_371_147,
    422_618_262,
    406_736_643,
    390_731_128,
    374_606_593,
    358_367_950,
    342_020_143,
    325_568_154,
    309_016_994,
    292_371_705,
    275_637_356,
    258_819_045,
    241_921_896,
    224_951_054,
    207_911_691,
    190_808_995,
    173_648_178,
    156_434_465,
    139_173_101,
    121_869_343,
    104_528_463,
    87_155_743,
    69_756_474,
    52_335_956,
    34_899_497,
    17_452_406,
    0,
];
const ONE: i128 = 1_000_000_000;

/// The sine and the cosine of whole degrees.
pub fn turn(degrees: i64) -> (i64, i64) {
    let d = degrees.rem_euclid(360) as usize;
    let cos = |d: usize| match d % 360 {
        d @ 0..=90 => COS[d],
        d @ 91..=180 => -COS[180 - d],
        d @ 181..=270 => -COS[d - 180],
        d => COS[360 - d],
    };
    (cos(d + 270), cos(d))
}

/// A rectangle at any angle.
#[derive(Clone, Copy)]
pub struct Rect {
    at: [i128; 2],
    /// Where its length points, in billionths.
    to: [i128; 2],
    half: [i128; 2],
}
impl Rect {
    pub fn flat(lo: [i64; 2], hi: [i64; 2], room: i64) -> Self {
        let half = |k: usize| i128::from(hi[k] - lo[k]) / 2 + 1 + i128::from(room);
        Self {
            at: [0, 1].map(|k| i128::from(lo[k] + hi[k]) / 2),
            to: [ONE, 0],
            half: [half(0), half(1)],
        }
    }
    /// Whether they have a point in common.
    pub fn meets(&self, other: &Self) -> bool {
        let dot = |a: [i128; 2], b: [i128; 2]| a[0] * b[0] + a[1] * b[1];
        let side = |a: [i128; 2]| [-a[1], a[0]];
        let between = [other.at[0] - self.at[0], other.at[1] - self.at[1]];
        // If any line keeps them apart, one along a side of either does.
        [self.to, side(self.to), other.to, side(other.to)]
            .iter()
            .all(|&n| {
                let reach = |r: &Self| {
                    r.half[0] * dot(r.to, n).abs() + r.half[1] * dot(side(r.to), n).abs()
                };
                dot(between, n).abs() * ONE <= reach(self) + reach(other)
            })
    }
}

/// A bar that turns around a point near one of its ends.
pub struct Swing {
    pub at: [i64; 2],
    /// Where it points at 0 and at 90 degrees.
    pub zero: [i64; 2],
    pub right: [i64; 2],
    pub length: i64,
    pub width: i64,
    pub range: [i64; 2],
}
impl Swing {
    pub fn reach(&self) -> i64 {
        self.length + self.width
    }
    pub fn bar(&self, degrees: i64) -> Rect {
        let (sin, cos) = turn(degrees);
        let to = [0, 1].map(|k| i128::from(self.zero[k] * cos + self.right[k] * sin));
        let mid = i128::from(self.length - self.width / 2) / 2;
        // Half a degree is less than 0.00873, and 10 nm are for rounding.
        let more = i128::from(self.reach()) * 873 / 100_000 + 10;
        Rect {
            at: [0, 1].map(|k| i128::from(self.at[k]) + to[k] * mid / ONE),
            to,
            half: [
                i128::from(self.length + self.width / 2) / 2 + more,
                i128::from(self.width) / 2 + more,
            ],
        }
    }
    fn angles(&self) -> impl Iterator<Item = i64> {
        self.range[0]..=self.range[1]
    }
    /// The first angle at which it hits something that stands still.
    pub fn hits(&self, still: &Rect) -> Option<i64> {
        self.angles().find(|&a| self.bar(a).meets(still))
    }
    /// The first two angles at which two bars hit each other. Each may be anywhere.
    pub fn clash(&self, other: &Self, room: i64) -> Option<(i64, i64)> {
        let far = i128::from(self.reach() + other.reach() + room);
        let d = [0, 1].map(|k| i128::from(self.at[k] - other.at[k]));
        if d[0] * d[0] + d[1] * d[1] > far * far {
            return None;
        }
        let theirs: Vec<_> = other
            .angles()
            .map(|a| {
                let mut r = other.bar(a);
                r.half = r.half.map(|v| v + i128::from(room));
                (a, r)
            })
            .collect();
        self.angles().find_map(|a| {
            let bar = self.bar(a);
            let hit = theirs.iter().find(|t| t.1.meets(&bar))?;
            Some((a, hit.0))
        })
    }
}

#[test]
fn turning() {
    let bar = |range| Swing {
        at: [0, 0],
        zero: [0, 1],
        right: [1, 0],
        length: 50_000,
        width: 10_000,
        range,
    };
    // To the right of it, so from the side of the bar on.
    let wall = Rect::flat([30_000, -5000], [40_000, 5000], 0);
    let first = bar([0, 90]).hits(&wall).unwrap();
    assert!((69..=73).contains(&first), "{first}");
    assert!(bar([-180, 60]).hits(&wall).is_none());
    // Something thin between two angles is not missed.
    for k in 0..2000 {
        let (x, y) = (49_000 * k / 2000, 49_000 - 49_000 * k / 2000);
        let pin = Rect::flat([x, y], [x + 1, y + 1], 0);
        assert!(bar([0, 90]).hits(&pin).is_some(), "{k}")
    }
    let mut other = bar([-90, 0]);
    other.at = [105_000, 0];
    assert!(bar([0, 90]).clash(&other, 0).is_none());
    other.at = [95_000, 0];
    assert!(bar([0, 90]).clash(&other, 0).is_some());
    // It only turns away from the other one.
    assert!(bar([-90, 0]).clash(&other, 0).is_none())
}
