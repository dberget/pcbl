// SPDX-License-Identifier: Apache-2.0
//! The parts around the chip that do something by themselves.
use crate::{
    json::Json,
    shtc3::Shtc3,
    ssd1306::Ssd1306,
    wire::{Lines, Target},
};
use std::collections::VecDeque;

/// Where a part's body is, in mm and degrees.
#[derive(Clone, Copy)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub turn: f64,
}
impl Place {
    pub fn of(p: &Json) -> Self {
        let get =
            |k: &str, i: usize| p.get(k).list().get(i).and_then(Json::num).unwrap_or(0.0) / 1e6;
        let turn = p.get("rotation").num().unwrap_or(0.0);
        // The body can be beside the origin, and turns with the part.
        let (dx, dy) = (get("body_at_nm", 0), get("body_at_nm", 1));
        let (dx, dy) = match turn as i64 {
            90 => (dy, -dx),
            180 => (-dx, -dy),
            270 => (-dy, dx),
            _ => (dx, dy),
        };
        Self {
            x: get("at_nm", 0) + dx,
            y: get("at_nm", 1) + dy,
            w: get("body_nm", 0),
            h: get("body_nm", 1),
            turn,
        }
    }
}

pub enum Kind {
    Sensor(Shtc3),
    Screen(Box<Ssd1306>),
}
/// A chip on the I2C bus.
pub struct Slave {
    pub name: String,
    pub kind: Kind,
    pub lines: Lines,
    /// Supply, SCL, SDA and ground.
    pub nets: [Option<usize>; 4],
    pub range: (f64, f64),
    pub powered: bool,
    pub place: Place,
}
impl Slave {
    pub fn target(&mut self) -> (&mut dyn Target, &mut Lines) {
        let t: &mut dyn Target = match &mut self.kind {
            Kind::Sensor(s) => s,
            Kind::Screen(s) => s.as_mut(),
        };
        (t, &mut self.lines)
    }
    /// It gets its supply, and begins anew.
    pub fn start(&mut self, now: u64) {
        self.lines = Lines::new();
        match &mut self.kind {
            Kind::Sensor(s) => {
                let (t, h, n) = (s.temperature, s.humidity, s.measured);
                *s = Shtc3::new(now);
                (s.temperature, s.humidity, s.measured) = (t, h, n)
            }
            Kind::Screen(s) => **s = Ssd1306::new(now),
        }
    }
}

/// 74HC595 in a package of 16 pins.
pub struct Shift {
    pub nets: [Option<usize>; 16],
    bits: u8,
    held: u8,
    clock: bool,
    latch: bool,
    pub enabled: bool,
}
impl Shift {
    pub fn new(nets: [Option<usize>; 16]) -> Self {
        Self {
            nets,
            // Anything can be in it after power-up.
            bits: 0b1011_0010,
            held: 0b0110_1001,
            clock: false,
            latch: false,
            enabled: false,
        }
    }
    /// Outputs that drive: index into the pins, and their level.
    pub fn outputs(&self) -> impl Iterator<Item = (usize, bool)> + '_ {
        let q = (0..8).map(|i| (if i == 0 { 14 } else { i - 1 }, self.held >> i & 1 == 1));
        q.filter(|_| self.enabled)
            .chain([(8, self.bits & 0x80 != 0)])
    }
    /// Whether an output changes. `level` is that of a pin, by its number.
    pub fn sense(&mut self, level: impl Fn(usize) -> bool) -> bool {
        let before = (self.bits, self.held, self.enabled);
        let (clock, latch) = (level(11), level(12));
        // Both together: the latch takes what was there before.
        if latch && !self.latch {
            self.held = self.bits
        }
        if clock && !self.clock {
            self.bits = self.bits << 1 | u8::from(level(14))
        }
        if !level(10) {
            self.bits = 0
        }
        (self.clock, self.latch) = (clock, latch);
        self.enabled = !level(13);
        before != (self.bits, self.held, self.enabled)
    }
}

pub struct Button {
    pub name: String,
    pub nets: (usize, usize),
    pub closed: bool,
    /// When its contact opens or closes next.
    pub plan: VecDeque<(u64, bool)>,
    pub place: Place,
}
impl Button {
    /// Contacts bounce for a while.
    pub fn press(&mut self, down: bool, now: u64) {
        let times: &[u64] = if down {
            &[0, 180, 420, 900, 1100, 1900, 2000]
        } else {
            &[0, 150, 260, 700, 760]
        };
        self.plan = times
            .iter()
            .enumerate()
            .map(|(i, t)| (now + t * 1000, (i % 2 == 0) == down))
            .collect()
    }
}

/// A buzzer without electronics: it sounds as fast as its voltage changes.
pub struct Buzzer {
    pub name: String,
    pub nets: (usize, usize),
    pub hz: f64,
    high: bool,
    rose: u64,
}
impl Buzzer {
    pub fn new(name: String, nets: (usize, usize)) -> Self {
        Self {
            name,
            nets,
            hz: 0.0,
            high: false,
            rose: 0,
        }
    }
    /// Whether the tone is another one now.
    pub fn sense(&mut self, volts: f64, now: u64) -> bool {
        let high = if self.high { volts > 0.5 } else { volts > 1.5 };
        let rises = high && !self.high;
        self.high = high;
        if !rises {
            return false;
        }
        let hz = 1e9 / (now - self.rose).max(1) as f64;
        self.rose = now;
        let new = (20.0..20_000.0).contains(&hz) && (hz / self.hz.max(1.0) - 1.0).abs() > 0.02;
        if new {
            self.hz = hz
        }
        new
    }
    /// When it is silent, if nothing more happens.
    pub fn end(&self) -> Option<u64> {
        (self.hz > 0.0).then(|| self.rose + (2.5e9 / self.hz) as u64)
    }
}

/// Forward voltage and the colour on a screen.
pub fn colour(value: &str) -> (f64, &'static str) {
    let v = value.to_lowercase();
    for (name, volts, hex) in [
        ("red", 1.9, "#ff5a4d"),
        ("orange", 2.0, "#ff9a3c"),
        ("yellow", 2.0, "#ffd84d"),
        ("green", 2.0, "#5dff8a"),
        ("blue", 3.0, "#5aa2ff"),
        ("white", 3.0, "#f4f7ff"),
    ] {
        if v.contains(name) {
            return (volts, hex);
        }
    }
    (2.0, "#7dff9a")
}

#[test]
fn shifts() {
    let mut s = Shift::new([None; 16]);
    let mut set = |ser: bool, clock: bool, latch: bool| {
        s.sense(|p| match p {
            10 => true,
            11 => clock,
            12 => latch,
            14 => ser,
            _ => false,
        })
    };
    for i in (0..8).rev() {
        let b = 0b1100_0101u8 >> i & 1 == 1;
        set(b, false, false);
        set(b, true, false);
    }
    set(false, false, true);
    let q: Vec<_> = s.outputs().collect();
    // QA is pin 15 and holds the bit that came last.
    assert_eq!(q[0], (14, true));
    assert_eq!(q[1], (0, false));
    assert_eq!(q[2], (1, true));
    assert_eq!(q[7], (6, true));
    assert_eq!(q[8], (8, true))
}
