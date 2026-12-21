// SPDX-License-Identifier: Apache-2.0
//! Sensirion SHTC3, as seen from its two I2C lines.
//! Commands as in Sensirion's own driver, times from the datasheet.

pub const ADDRESS: u8 = 0x70;
/// The longest that a measurement takes.
const NORMAL: u64 = 12_100_000;
const QUICK: u64 = 800_000;
const WAKE: u64 = 240_000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Idle,
    Address,
    Listen,
    Talk,
}
pub struct Shtc3 {
    pub temperature: f64,
    pub humidity: f64,
    pub asleep: bool,
    pub measured: u32,
    state: State,
    bit: u8,
    shift: u8,
    slot: bool,
    ready: u64,
    command: Vec<u8>,
    answer: Vec<u8>,
    said: usize,
    hold: bool,
    scl: bool,
    sda: bool,
    /// True while it pulls a line low.
    pub low: bool,
    pub stretch: bool,
}

pub fn crc(v: &[u8]) -> u8 {
    v.iter().fold(0xff, |c, b| {
        (0..8).fold(
            c ^ b,
            |c, _| if c & 0x80 != 0 { c << 1 ^ 0x31 } else { c << 1 },
        )
    })
}

impl Shtc3 {
    pub fn new(now: u64) -> Self {
        Self {
            temperature: 23.5,
            humidity: 41.0,
            asleep: false,
            measured: 0,
            state: State::Idle,
            bit: 0,
            shift: 0,
            slot: false,
            ready: now + WAKE,
            command: vec![],
            answer: vec![],
            said: 0,
            hold: false,
            scl: true,
            sda: true,
            low: false,
            stretch: false,
        }
    }
    /// When it changes a line by itself, if it will.
    pub fn next(&self) -> Option<u64> {
        self.stretch.then_some(self.ready)
    }
    pub fn wake(&mut self, now: u64) {
        if self.stretch && now >= self.ready {
            self.stretch = false
        }
    }
    fn words(&mut self, v: &[u16]) {
        self.answer.clear();
        for w in v {
            let b = w.to_be_bytes();
            self.answer.extend([b[0], b[1], crc(&b)])
        }
        self.said = 0
    }
    /// Whether the two bytes are a command that it takes now.
    fn run(&mut self, now: u64) -> bool {
        let c = u16::from_be_bytes([self.command[0], self.command[1]]);
        if self.asleep {
            if c == 0x3517 {
                self.asleep = false;
                self.ready = now + WAKE;
                return true;
            }
            return false;
        }
        let quick = matches!(c, 0x6458 | 0x609c | 0x44de | 0x401a);
        self.hold = matches!(c, 0x7ca2 | 0x5c24 | 0x6458 | 0x44de);
        match c {
            0x3517 => {}
            0xb098 => self.asleep = true,
            0x805d => {
                self.ready = now + WAKE;
                self.answer.clear()
            }
            0xefc8 => self.words(&[0x0887]),
            0x7ca2 | 0x7866 | 0x6458 | 0x609c | 0x5c24 | 0x58e0 | 0x44de | 0x401a => {
                let raw = |v: f64| (v * 65536.0).round().clamp(0.0, 65535.0) as u16;
                let t = raw((self.temperature + 45.0) / 175.0);
                let h = raw(self.humidity / 100.0);
                let first = matches!(c, 0x7ca2 | 0x7866 | 0x6458 | 0x609c);
                self.words(&if first { [t, h] } else { [h, t] });
                self.ready = now + if quick { QUICK } else { NORMAL };
                self.measured += 1
            }
            _ => return false,
        }
        true
    }
    fn speak(&mut self) {
        let v = self.answer.get(self.said).copied().unwrap_or(0xff);
        self.low = v >> (7 - self.bit) & 1 == 0
    }
    pub fn lines(&mut self, scl: bool, sda: bool, now: u64) {
        let (was_scl, was_sda) = (self.scl, self.sda);
        (self.scl, self.sda) = (scl, sda);
        if scl && was_scl && sda != was_sda {
            self.low = false;
            self.slot = false;
            self.bit = 0;
            self.command.clear();
            self.state = if sda { State::Idle } else { State::Address };
            return;
        }
        if self.state == State::Idle || scl == was_scl {
            return;
        }
        if scl {
            if self.state == State::Talk {
                if self.slot && sda {
                    // The host has had enough.
                    self.state = State::Idle
                }
            } else if !self.slot {
                self.shift = self.shift << 1 | u8::from(sda);
                self.bit += 1
            }
            return;
        }
        // The clock has fallen: time to change the data line.
        if self.state == State::Talk {
            if self.slot {
                self.slot = false;
                self.bit = 0;
                self.said += 1;
                self.speak()
            } else if self.bit == 7 {
                self.low = false;
                self.slot = true
            } else {
                self.bit += 1;
                self.speak()
            }
            return;
        }
        if self.slot {
            self.slot = false;
            self.low = false;
            self.bit = 0;
            if self.state == State::Address {
                self.state = State::Listen;
                if self.shift & 1 == 1 {
                    self.state = State::Talk;
                    self.speak();
                    self.stretch = now < self.ready
                }
            }
            return;
        }
        if self.bit < 8 {
            return;
        }
        let yes = if self.state == State::Address {
            let reads = self.shift & 1 == 1;
            // It does not answer while it measures or wakes up.
            let free = now >= self.ready || reads && self.hold;
            self.shift >> 1 == ADDRESS && free && !(reads && self.answer.is_empty())
        } else {
            self.command.push(self.shift);
            self.command.len() == 1 || self.command.len() == 2 && self.run(now)
        };
        if yes {
            self.slot = true;
            self.low = true
        } else {
            self.state = State::Idle
        }
    }
}

#[test]
fn checksum() {
    // The example in Sensirion's datasheets.
    assert_eq!(crc(&[0xbe, 0xef]), 0x92)
}
