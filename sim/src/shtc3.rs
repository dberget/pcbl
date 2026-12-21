// SPDX-License-Identifier: Apache-2.0
//! Sensirion SHTC3. Commands as in Sensirion's own driver, times from the datasheet.
use crate::wire::Target;

pub const ADDRESS: u8 = 0x70;
/// The longest that a measurement takes.
const NORMAL: u64 = 12_100_000;
const QUICK: u64 = 800_000;
const WAKE: u64 = 240_000;

pub struct Shtc3 {
    pub temperature: f64,
    pub humidity: f64,
    pub measured: u32,
    asleep: bool,
    ready: u64,
    command: Vec<u8>,
    answer: Vec<u8>,
    said: usize,
    hold: bool,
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
            measured: 0,
            asleep: false,
            ready: now + WAKE,
            command: vec![],
            answer: vec![],
            said: 0,
            hold: false,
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
}
impl Target for Shtc3 {
    fn address(&mut self, byte: u8, now: u64) -> bool {
        let reads = byte & 1 == 1;
        self.command.clear();
        // It does not answer while it measures or wakes up.
        let free = now >= self.ready || reads && self.hold;
        byte >> 1 == ADDRESS && free && !(reads && self.answer.is_empty())
    }
    fn take(&mut self, byte: u8, _: bool, now: u64) -> bool {
        self.command.push(byte);
        self.command.len() == 1 || self.command.len() == 2 && self.run(now)
    }
    fn give(&mut self) -> u8 {
        self.said += 1;
        self.answer.get(self.said - 1).copied().unwrap_or(0xff)
    }
    fn hold(&self) -> u64 {
        self.ready
    }
}

#[test]
fn checksum() {
    // The example in Sensirion's datasheets.
    assert_eq!(crc(&[0xbe, 0xef]), 0x92)
}
