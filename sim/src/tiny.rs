// SPDX-License-Identifier: Apache-2.0
//! ATtiny1614: memories, pins, clock, USART0, TWI0 and SPI0 as hosts, RTC, TCB
//! and sleep.
//! Behaviour is from Microchip's datasheet DS40002204A. What is missing here
//! is reported when firmware uses it, and never passed over.
use crate::avr::Bus;
use std::collections::{BTreeSet, VecDeque};

/// Package pin, port and bit of the 14-pin SOIC.
pub const PINS: [(&str, usize, u8); 12] = [
    ("2", 0, 4),
    ("3", 0, 5),
    ("4", 0, 6),
    ("5", 0, 7),
    ("6", 1, 3),
    ("7", 1, 2),
    ("8", 1, 1),
    ("9", 1, 0),
    ("10", 0, 0),
    ("11", 0, 1),
    ("12", 0, 2),
    ("13", 0, 3),
];
pub const VDD: &str = "1";
pub const GND: &str = "14";
pub const RAM_END: u16 = 0x3fff;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drive {
    Open,
    Low,
    High,
    PullUp,
}

#[derive(Default, Clone)]
struct Port {
    dir: u8,
    out: u8,
    level: u8,
    /// What the input register holds. It stands still while the buffer is off.
    seen: u8,
    flags: u8,
    ctrl: [u8; 8],
}

impl Port {
    fn look(&mut self) {
        for k in 0..8 {
            let c = self.ctrl[k];
            if c & 7 != 4 {
                let on = (self.level >> k & 1 == 1) != (c & 0x80 != 0);
                self.seen = self.seen & !(1 << k) | u8::from(on) << k
            }
        }
    }
}

#[derive(Default)]
struct Usart {
    baud: u16,
    a: u8,
    b: u8,
    c: u8,
    next: Option<u8>,
    /// Bits still to send, lowest first, and their number.
    frame: Option<(u16, u8)>,
    phase: u32,
    line: bool,
    done: bool,
    got: VecDeque<u8>,
    lost: bool,
    /// Received bits, their number, and the time to the next sample.
    hearing: Option<(u16, u8, i64)>,
    was: bool,
}

#[derive(Clone, Copy, Debug)]
enum Act {
    Sda(bool),
    SclLow,
    SclHigh,
    /// The line has to be as it was sent, or another host has won.
    Mine(bool),
    Sample,
    Addressed,
    Written,
    Read,
    Stopped,
}
#[derive(Default)]
struct Twi {
    a: u8,
    b: u8,
    baud: u8,
    addr: u8,
    data: u8,
    status: u8,
    acts: VecDeque<(Act, u32)>,
    wait: u32,
    scl: bool,
    sda: bool,
    shift: u8,
    /// Cycles for which the line has been released but not risen.
    held: u32,
    reading: bool,
}
#[derive(Default)]
struct Spi {
    a: u8,
    b: u8,
    inter: u8,
    flag: bool,
    seen: bool,
    data: u8,
    shift: u8,
    /// Half clocks still to go, and cycles to the next one.
    left: u8,
    wait: u32,
    clock: bool,
}
#[derive(Default, Clone)]
struct Tcb {
    r: [u8; 16],
    count: u32,
    half: bool,
}

pub struct Tiny {
    pub flash: Vec<u8>,
    ram: [u8; 2048],
    eeprom: [u8; 256],
    port: [Port; 2],
    usart: Usart,
    twi: Twi,
    spi: Spi,
    tcb: [Tcb; 2],
    clk: [u8; 2],
    mux: [u8; 4],
    /// Instructions for which protected registers can be written.
    pub unlock: u8,
    slp: u8,
    pub asleep: bool,
    rtc: [u8; 32],
    rtc_count: u32,
    pit_count: u32,
    slow: u64,
    in_handler: bool,
    /// Set when a pin may drive something else than before.
    pub changed: bool,
    /// Set when the I2C host begins to use its lines.
    pub started: bool,
    pub notes: BTreeSet<String>,
    pub missing: BTreeSet<String>,
}
const RIF: u8 = 0x80;
const WIF: u8 = 0x40;
const HOLD: u8 = 0x20;
const NACK: u8 = 0x10;
const LOST: u8 = 0x08;

impl Tiny {
    pub fn new(flash: Vec<u8>, eeprom: &[u8]) -> Self {
        let mut e = [0xff; 256];
        e[..eeprom.len()].copy_from_slice(eeprom);
        let mut t = Self {
            flash,
            ram: [0; 2048],
            eeprom: e,
            port: Default::default(),
            usart: Usart {
                line: true,
                c: 3,
                was: true,
                ..Default::default()
            },
            twi: Twi {
                scl: true,
                sda: true,
                ..Default::default()
            },
            spi: Spi::default(),
            tcb: Default::default(),
            // The 20 MHz oscillator divided by 6.
            clk: [0, 0x11],
            mux: [0; 4],
            unlock: 0,
            slp: 0,
            asleep: false,
            rtc: [0; 32],
            rtc_count: 0,
            pit_count: 0,
            slow: 0,
            in_handler: false,
            changed: true,
            started: false,
            notes: BTreeSet::new(),
            missing: BTreeSet::new(),
        };
        t.rtc[0x0a] = 0xff;
        t.rtc[0x0b] = 0xff;
        t
    }
    /// Length of one clock cycle in ns.
    pub fn period(&self) -> u64 {
        let base = if self.clk[0] & 3 == 0 { 50 } else { 30518 };
        let div = if self.clk[1] & 1 == 0 {
            1
        } else {
            [2, 4, 8, 16, 32, 64, 1, 1, 6, 10, 12, 24, 48, 1, 1, 1]
                [usize::from(self.clk[1] >> 1 & 15)]
        };
        base * div
    }
    /// Standby and power-down stop the main clock.
    pub fn stopped(&self) -> bool {
        self.asleep && self.slp >> 1 & 3 != 0
    }
    pub fn drive(&self, port: usize, bit: u8) -> Drive {
        let p = &self.port[port];
        let c = p.ctrl[usize::from(bit)];
        let on = |v: u8| v >> bit & 1 == 1;
        let pull = if c & 8 != 0 {
            Drive::PullUp
        } else {
            Drive::Open
        };
        let level = |v: bool| {
            if v != (c & 0x80 != 0) {
                Drive::High
            } else {
                Drive::Low
            }
        };
        if self.twi.a & 1 != 0 {
            let line = match (port, bit, self.mux[1] & 0x10 != 0) {
                (1, 0, false) | (0, 2, true) => Some(self.twi.scl),
                (1, 1, false) | (0, 1, true) => Some(self.twi.sda),
                _ => None,
            };
            if let Some(high) = line {
                return if high { pull } else { Drive::Low };
            }
        }
        if self.usart.b & 0x40 != 0 && (port, bit) == self.txd() && on(p.dir) {
            return level(self.usart.line);
        }
        if self.spi.a & 0x21 == 0x21 && port == 0 && on(p.dir) {
            match bit {
                1 => return level(self.spi.data & 0x80 != 0),
                3 => return level(self.spi.clock),
                _ => {}
            }
        }
        if on(p.dir) {
            level(on(p.out))
        } else {
            pull
        }
    }
    fn txd(&self) -> (usize, u8) {
        if self.mux[1] & 1 != 0 {
            (0, 1)
        } else {
            (1, 2)
        }
    }
    fn rxd(&self) -> (usize, u8) {
        if self.mux[1] & 1 != 0 {
            (0, 2)
        } else {
            (1, 3)
        }
    }
    fn high(&self, (port, bit): (usize, u8)) -> bool {
        self.port[port].level >> bit & 1 == 1
    }
    fn wire(&self, sda: bool) -> bool {
        self.high(match (self.mux[1] & 0x10 != 0, sda) {
            (false, false) => (1, 0),
            (false, true) => (1, 1),
            (true, false) => (0, 2),
            (true, true) => (0, 1),
        })
    }
    /// The level that a pin sees has changed.
    pub fn sense(&mut self, port: usize, bit: u8, high: bool) {
        let p = &mut self.port[port];
        if (p.level >> bit & 1 == 1) == high {
            return;
        }
        p.level = p.level & !(1 << bit) | u8::from(high) << bit;
        p.look();
        let hit = match p.ctrl[usize::from(bit)] & 7 {
            1 => true,
            2 => high,
            3 | 5 => !high,
            _ => false,
        };
        if hit {
            p.flags |= 1 << bit
        }
    }
    /// Why the I2C bus does not move, if it does not.
    pub fn stuck(&self) -> bool {
        self.twi.held > 20_000
    }
    /// The interrupt to take now: its vector.
    pub fn pending(&self) -> Option<u8> {
        if self.in_handler {
            return None;
        }
        let deep = self.stopped();
        for (i, p) in self.port.iter().enumerate() {
            if p.flags != 0 {
                return Some(3 + i as u8);
            }
        }
        if self.rtc[2] & self.rtc[3] & 3 != 0 {
            return Some(6);
        }
        if self.rtc[0x12] & self.rtc[0x13] & 1 != 0 {
            return Some(7);
        }
        if deep {
            return None;
        }
        for (i, t) in self.tcb.iter().enumerate() {
            if t.r[5] & t.r[6] & 1 != 0 {
                return Some(13 + i as u8);
            }
        }
        if self.twi.status & self.twi.a & (RIF | WIF) != 0 {
            return Some(25);
        }
        if self.spi.flag && self.spi.inter & 1 != 0 {
            return Some(26);
        }
        let (u, s) = (&self.usart, self.usart_status());
        [(0x80, 27), (0x20, 28), (0x40, 29)]
            .iter()
            .find(|(m, _)| s & u.a & m != 0)
            .map(|x| x.1)
    }
    pub fn enter(&mut self) {
        self.in_handler = true
    }
    fn usart_status(&self) -> u8 {
        let u = &self.usart;
        u8::from(!u.got.is_empty()) << 7 | u8::from(u.done) << 6 | u8::from(u.next.is_none()) << 5
    }

    /// The 32.768 kHz clock runs in every sleep mode, for the PIT.
    pub fn elapse(&mut self, ns: u64) {
        self.slow += ns * 32768;
        while self.slow >= 1_000_000_000 {
            self.slow -= 1_000_000_000;
            let every = if self.rtc[7] & 3 == 1 { 32 } else { 1 };
            self.rtc_count += 1;
            if self.rtc_count % every != 0 {
                continue;
            }
            if self.rtc[0x10] & 1 != 0 {
                let n = self.rtc[0x10] >> 3 & 15;
                if n > 0 {
                    self.pit_count += 1;
                    if self.pit_count >= 2 << n {
                        self.pit_count = 0;
                        self.rtc[0x13] |= 1
                    }
                }
            }
            // The counter itself needs RUNSTDBY in standby and stops below.
            let runs = match self.slp >> 1 & 3 {
                1 if self.asleep => self.rtc[0] & 0x80 != 0,
                2 if self.asleep => false,
                _ => true,
            };
            let scale = 1 << (self.rtc[0] >> 3 & 15);
            if self.rtc[0] & 1 != 0 && runs && (self.rtc_count / every) % scale == 0 {
                let w = |r: &[u8; 32], i: usize| u16::from_le_bytes([r[i], r[i + 1]]);
                let (n, top) = (w(&self.rtc, 8), w(&self.rtc, 10));
                let n = if n >= top { 0 } else { n + 1 };
                [self.rtc[8], self.rtc[9]] = n.to_le_bytes();
                if n == 0 {
                    self.rtc[3] |= 1
                }
                if n == w(&self.rtc, 12) {
                    self.rtc[3] |= 2
                }
            }
        }
    }
    /// One cycle of the peripheral clock.
    pub fn tick(&mut self) {
        self.send();
        self.hear();
        if self.spi.left > 0 {
            self.shift()
        }
        if self.twi.wait > 0 || !self.twi.acts.is_empty() {
            self.bus()
        }
        for t in &mut self.tcb {
            if t.r[0] & 1 != 0 {
                t.half = !t.half;
                if t.r[0] & 6 == 0 || t.half {
                    let top = u32::from(u16::from_le_bytes([t.r[12], t.r[13]]));
                    t.count += 1;
                    if t.count > top {
                        t.count = 0;
                        t.r[6] |= 1
                    }
                }
            }
        }
    }
    fn half(&self) -> u32 {
        let c = [4, 16, 64, 128][usize::from(self.spi.a >> 1 & 3)];
        if self.spi.a & 0x10 != 0 {
            c / 4
        } else {
            c / 2
        }
    }
    /// SPI modes 0 and 3 take the data in on the rising edge, 1 and 2 on the falling one.
    fn shift(&mut self) {
        let half = self.half();
        let miso = self.high((0, 2));
        let s = &mut self.spi;
        s.wait -= 1;
        if s.wait > 0 {
            return;
        }
        s.wait = half;
        s.left -= 1;
        let leading = s.left & 1 == 1;
        s.clock = leading != (s.b & 2 != 0);
        let late = s.b & 1 != 0;
        if leading != late {
            s.shift = s.shift << 1 | u8::from(miso)
        }
        // The next bit goes out on the other edge.
        if !leading && !late && s.left > 0 || leading && late && s.left < 15 {
            s.data <<= 1
        }
        if s.left == 0 {
            s.flag = true
        }
        self.changed = true
    }
    fn spi_write(&mut self, i: u16, v: u8) {
        match i {
            0 => {
                if v & 0x40 != 0 || v & 1 != 0 && v & 0x20 == 0 {
                    self.lacks("SPI0 as a client or with the lowest bit first")
                }
                self.spi.a = v
            }
            1 => {
                if v & 0x80 != 0 {
                    self.lacks("SPI0 buffer mode")
                }
                self.spi.b = v;
                self.spi.clock = v & 2 != 0
            }
            2 => self.spi.inter = v,
            3 => {
                if v & 0x80 != 0 {
                    self.spi.flag = false
                }
            }
            _ => {
                if self.spi.a & 0x21 != 0x21 {
                    self.notes
                        .insert("SPI0 is written before it is enabled as host".into());
                } else if self.spi.b & 4 == 0 && self.port[0].dir & 0x10 == 0 && !self.high((0, 4))
                {
                    self.notes.insert("SPI0 stops being host, because its SS pin PA4 is an input and low. Set SSD".into());
                    self.spi.a &= !0x20;
                    self.spi.flag = true
                } else if self.spi.left > 0 {
                    self.notes.insert(
                        "SPI0 is written while it still sends, and that byte is lost".into(),
                    );
                } else {
                    self.spi.data = v;
                    self.spi.left = 16;
                    self.spi.wait = self.half();
                    self.done()
                }
            }
        }
        self.changed = true
    }
    /// Reading the flag and then using the data register clears it.
    fn done(&mut self) {
        if self.spi.seen {
            self.spi.flag = false;
            self.spi.seen = false
        }
    }
    /// Cycles for one bit, times 64.
    fn bit_time(&self) -> u32 {
        let double = self.usart.b >> 1 & 3 == 1;
        u32::from(self.usart.baud.max(64)) * if double { 8 } else { 16 }
    }
    fn send(&mut self) {
        let time = self.bit_time();
        let stops = 1 + (self.usart.c >> 3 & 1);
        let u = &mut self.usart;
        if u.b & 0x40 == 0 {
            return;
        }
        let Some((bits, left)) = u.frame else {
            if let Some(v) = u.next.take() {
                // Start bit, eight data bits, stop bits.
                u.frame = Some((u16::from(v) | 0x700, 9 + stops - 1));
                u.line = false;
                u.phase = 0;
                self.changed = true
            }
            return;
        };
        u.phase += 64;
        if u.phase < time {
            return;
        }
        u.phase -= time;
        if left == 0 {
            u.frame = None;
            if u.next.is_none() {
                u.done = true
            } else {
                self.send()
            }
            return;
        }
        u.line = bits & 1 == 1;
        u.frame = Some((bits >> 1, left - 1));
        self.changed = true
    }
    fn hear(&mut self) {
        if self.usart.b & 0x80 == 0 {
            return;
        }
        let (time, high) = (i64::from(self.bit_time()), self.high(self.rxd()));
        let u = &mut self.usart;
        match &mut u.hearing {
            None => {
                if u.was && !high {
                    u.hearing = Some((0, 0, time * 3 / 2))
                }
            }
            Some((bits, n, wait)) => {
                *wait -= 64;
                if *wait <= 0 {
                    *wait += time;
                    if *n < 8 {
                        *bits |= u16::from(high) << *n;
                        *n += 1
                    } else {
                        let v = *bits as u8;
                        u.hearing = None;
                        if !high {
                            self.notes
                                .insert("USART0 received a byte without a stop bit".into());
                        } else if u.got.len() < 2 {
                            u.got.push_back(v)
                        } else {
                            u.lost = true
                        }
                    }
                }
            }
        }
        self.usart.was = high
    }

    fn quarter(&self) -> u32 {
        (u32::from(self.twi.baud) + 5) / 2
    }
    fn put(&mut self, v: u8) {
        let q = self.quarter();
        for i in (0..8).rev() {
            let b = v >> i & 1 == 1;
            self.twi.acts.extend([
                (Act::Sda(b), q),
                (Act::SclHigh, 2 * q),
                (Act::Mine(b), 0),
                (Act::SclLow, q),
            ])
        }
        self.take(1)
    }
    fn take(&mut self, bits: usize) {
        let q = self.quarter();
        for _ in 0..bits {
            self.twi.acts.extend([
                (Act::Sda(true), q),
                (Act::SclHigh, q),
                (Act::Sample, q),
                (Act::SclLow, q),
            ])
        }
    }
    fn acknowledge(&mut self) {
        if self.twi.reading && self.twi.status & RIF != 0 {
            let q = self.quarter();
            let nack = self.twi.b & 4 != 0;
            self.twi
                .acts
                .extend([(Act::Sda(nack), q), (Act::SclHigh, 2 * q), (Act::SclLow, q)])
        }
    }
    /// The two I2C pins and the speed of the bus in Hz.
    pub fn bus_speed(&self) -> ([(usize, u8); 2], f64) {
        let pins = if self.mux[1] & 0x10 != 0 {
            [(0, 2), (0, 1)]
        } else {
            [(1, 0), (1, 1)]
        };
        let cycles = 10.0 + 2.0 * f64::from(self.twi.baud);
        (pins, 1e9 / self.period() as f64 / cycles)
    }
    fn start(&mut self) {
        self.started = true;
        let q = self.quarter();
        self.twi.acts.extend([
            (Act::Sda(true), q),
            (Act::SclHigh, 2 * q),
            (Act::Sda(false), 2 * q),
            (Act::SclLow, q),
        ]);
        self.put(self.twi.addr);
        self.twi.acts.push_back((Act::Addressed, 0));
        self.twi.status = self.twi.status & !(RIF | WIF | HOLD | 3) | 2;
    }
    fn bus(&mut self) {
        // The high time does not start before the line is high.
        if self.twi.scl && self.twi.wait > 0 && !self.wire(false) {
            self.twi.held = self.twi.held.saturating_add(1);
            return;
        }
        self.twi.held = 0;
        if self.twi.wait > 0 {
            self.twi.wait -= 1;
            if self.twi.wait > 0 {
                return;
            }
        }
        while let Some((act, wait)) = self.twi.acts.pop_front() {
            let sda = self.wire(true);
            let nack = self.twi.shift & 1 == 1;
            let t = &mut self.twi;
            match act {
                Act::Sda(v) => t.sda = v,
                Act::SclLow => t.scl = false,
                Act::SclHigh => t.scl = true,
                Act::Mine(v) => {
                    if v && !sda {
                        t.acts.clear();
                        t.status |= WIF | LOST | 3;
                        (t.scl, t.sda) = (true, true);
                        self.notes
                            .insert("TWI0 lost the bus: SDA is low while it sends a one".into());
                    }
                }
                Act::Sample => t.shift = t.shift << 1 | u8::from(sda),
                Act::Addressed => {
                    t.status = t.status & !NACK | HOLD | u8::from(nack) << 4;
                    t.reading = t.addr & 1 == 1;
                    if t.reading && !nack {
                        t.status &= !HOLD;
                        self.take(8);
                        self.twi.acts.push_back((Act::Read, 0))
                    } else {
                        t.status |= WIF
                    }
                }
                Act::Written => {
                    t.status = t.status & !NACK | WIF | HOLD | u8::from(nack) << 4;
                }
                Act::Read => {
                    t.data = t.shift;
                    t.status |= RIF | HOLD
                }
                Act::Stopped => {
                    // A start that waits for this stop owns the bus already.
                    if t.acts.is_empty() {
                        t.status = t.status & !3 | 1
                    }
                }
            }
            if matches!(act, Act::Sda(_) | Act::SclLow | Act::SclHigh | Act::Mine(_)) {
                self.changed = true
            }
            if wait > 0 {
                self.twi.wait = wait;
                return;
            }
        }
    }
    fn twi_write(&mut self, i: u16, v: u8) {
        match i {
            3 => {
                if self.twi.a & 1 != v & 1 {
                    self.twi.status &= !3;
                    self.changed = true
                }
                if v & 0x1e != 0 {
                    self.lacks("TWI0 smart mode, quick commands and time-outs")
                }
                self.twi.a = v
            }
            4 => {
                self.twi.b = v & 4;
                match v & 3 {
                    0 => return,
                    1 => {
                        self.acknowledge();
                        self.start()
                    }
                    2 if self.twi.reading => {
                        self.acknowledge();
                        self.take(8);
                        self.twi.acts.push_back((Act::Read, 0))
                    }
                    2 => {}
                    _ => {
                        self.acknowledge();
                        let q = self.quarter();
                        self.twi.acts.extend([
                            (Act::Sda(false), q),
                            (Act::SclHigh, 2 * q),
                            (Act::Sda(true), 2 * q),
                            (Act::Stopped, 0),
                        ])
                    }
                }
                self.twi.status &= !(RIF | WIF | HOLD)
            }
            5 => {
                self.twi.status &= !(v & (RIF | WIF | HOLD | LOST | 4));
                if v & 3 == 1 {
                    self.twi.status = self.twi.status & !3 | 1
                }
            }
            6 => self.twi.baud = v,
            7 => {
                self.twi.addr = v;
                self.twi.data = v;
                match (self.twi.a & 1, self.twi.status & 3) {
                    (0, _) => {
                        self.notes
                            .insert("TWI0 is used before it is enabled".into());
                    }
                    (_, 1 | 2) => self.start(),
                    _ => {
                        self.notes.insert(
                            "TWI0 sends nothing: its bus state is not idle. Write BUSSTATE after enabling it".into(),
                        );
                    }
                }
            }
            8 => {
                self.twi.data = v;
                if self.twi.status & 3 == 2 && !self.twi.reading {
                    self.twi.status &= !(RIF | WIF | HOLD);
                    self.put(v);
                    self.twi.acts.push_back((Act::Written, 0))
                } else {
                    self.notes.insert(
                        "TWI0 sends nothing: a data byte is written without a write address before it".into(),
                    );
                }
            }
            0 | 2 => {}
            _ if v == 0 => {}
            _ => self.lacks("TWI0 as a client"),
        }
    }
    fn lacks(&mut self, what: &str) {
        self.missing.insert(what.into());
    }
    fn port_write(&mut self, n: usize, i: u16, v: u8) {
        let p = &mut self.port[n];
        match i {
            0 => p.dir = v,
            1 => p.dir |= v,
            2 => p.dir &= !v,
            3 => p.dir ^= v,
            4 => p.out = v,
            5 => p.out |= v,
            6 => p.out &= !v,
            7 | 8 => p.out ^= v,
            9 => p.flags &= !v,
            16..=23 => {
                p.ctrl[usize::from(i) - 16] = v;
                p.look()
            }
            _ => {}
        }
        self.changed = true
    }
    fn port_read(&self, n: usize, i: u16) -> u8 {
        let p = &self.port[n];
        match i {
            0..=3 => p.dir,
            4..=7 => p.out,
            8 => p.seen,
            9 => p.flags,
            16..=23 => p.ctrl[usize::from(i) - 16],
            _ => 0,
        }
    }
}
fn block(at: u16) -> &'static str {
    match at {
        0x40..=0x4f => "RSTCTRL",
        0x80..=0x8f => "BOD",
        0xa0..=0xaf => "VREF",
        0x100..=0x10f => "WDT",
        0x110..=0x11f => "CPUINT",
        0x120..=0x12f => "CRCSCAN",
        0x180..=0x1bf => "EVSYS",
        0x1c0..=0x1ff => "CCL",
        0x600..=0x67f => "ADC",
        0x680..=0x69f => "AC",
        0x6a0..=0x6bf => "DAC",
        0xa00..=0xa3f => "TCA0",
        0xa80..=0xabf => "TCD0",
        0x1000..=0x100f => "NVMCTRL",
        _ => "a register that is not there",
    }
}
impl Bus for Tiny {
    fn read(&mut self, at: u16) -> u8 {
        let i = usize::from(at);
        match at {
            0..=7 => {
                let n = i / 4;
                self.port_read(n, [0, 4, 8, 9][i % 4])
            }
            0x1c..=0x1f | 0x34 => 0,
            // Power-on reset.
            0x40 => 1,
            0x50 => self.slp,
            0x60 | 0x61 => self.clk[i - 0x60],
            // The oscillators are stable.
            0x63 => 0x10,
            0x140..=0x15f => match at - 0x140 {
                1 | 0x11 => 0,
                k => self.rtc[usize::from(k)],
            },
            0x200..=0x203 => self.mux[i - 0x200],
            0x400..=0x43f => self.port_read((i - 0x400) / 32, at & 31),
            0x800 => {
                self.usart.lost = false;
                self.usart.got.pop_front().unwrap_or(0)
            }
            0x801 => u8::from(!self.usart.got.is_empty()) << 7 | u8::from(self.usart.lost) << 6,
            0x804 => self.usart_status(),
            0x805 => self.usart.a,
            0x806 => self.usart.b,
            0x807 => self.usart.c,
            0x808 | 0x809 => self.usart.baud.to_le_bytes()[i - 0x808],
            0x810..=0x81f => match at - 0x810 {
                3 => self.twi.a,
                4 => self.twi.b,
                5 => self.twi.status,
                6 => self.twi.baud,
                7 => self.twi.addr,
                8 => self.twi.data,
                _ => 0,
            },
            0x820 => self.spi.a,
            0x821 => self.spi.b,
            0x822 => self.spi.inter,
            0x823 => {
                self.spi.seen = self.spi.flag;
                u8::from(self.spi.flag) << 7
            }
            0x824 => {
                self.done();
                self.spi.shift
            }
            0xa40..=0xa5f => {
                let t = &self.tcb[(i - 0xa40) / 16];
                match i % 16 {
                    10 | 11 => (t.count as u16).to_le_bytes()[i % 16 - 10],
                    7 => t.r[0] & 1,
                    k => t.r[k],
                }
            }
            // The signature of an ATtiny1614.
            0x1100..=0x1102 => [0x1e, 0x94, 0x22][i - 0x1100],
            0x1103..=0x113f => 0,
            0x1280..=0x128a => [0, 0, 2, 0xff, 0, 0xf6, 7, 0, 0, 0xff, 0xc5][i - 0x1280],
            0x1400..=0x14ff => self.eeprom[i - 0x1400],
            0x3800..=0x3fff => self.ram[i - 0x3800],
            0x8000..=0xbfff => self.flash[i - 0x8000],
            _ => {
                self.lacks(block(at));
                0
            }
        }
    }
    fn write(&mut self, at: u16, v: u8) {
        let i = usize::from(at);
        match at {
            0..=7 => {
                let n = i / 4;
                self.port_write(n, [0, 4, 8, 9][i % 4], v)
            }
            0x1c..=0x1f => {}
            0x34 => {
                if v == 0xd8 {
                    // For four instructions after this one.
                    self.unlock = 5
                }
            }
            0x40 => {}
            0x50 => self.slp = v,
            0x60 | 0x61 => {
                if self.unlock == 0 {
                    self.notes.insert(
                        "the clock stays as it was: CLKCTRL is protected, and was written without unlocking it through CCP".into(),
                    );
                } else {
                    if at == 0x60 && v & 3 > 1 {
                        self.lacks("an external clock")
                    }
                    self.clk[i - 0x60] = v
                }
            }
            0x140..=0x15f => match at - 0x140 {
                k @ (3 | 0x13) => self.rtc[usize::from(k)] &= !v,
                7 => {
                    if v & 3 > 1 {
                        self.lacks("an external clock for the RTC")
                    }
                    self.rtc[7] = v
                }
                k => self.rtc[usize::from(k)] = v,
            },
            0x200..=0x203 => {
                self.mux[i - 0x200] = v;
                self.changed = true
            }
            0x400..=0x43f => self.port_write((i - 0x400) / 32, at & 31, v),
            0x802 => {
                if self.usart.b & 0x40 == 0 {
                    self.notes
                        .insert("USART0 is written before its transmitter is on".into());
                } else {
                    self.usart.next = Some(v);
                    if self.usart.frame.is_none() {
                        self.send()
                    }
                }
            }
            0x804 => {
                if v & 0x40 != 0 {
                    self.usart.done = false
                }
            }
            0x805 => self.usart.a = v,
            0x806 => {
                if v >> 1 & 3 > 1 || v & 9 != 0 {
                    self.lacks("USART0 automatic baud rate and open drain")
                }
                self.usart.b = v;
                self.changed = true
            }
            0x807 => {
                if v & 0xf7 != 3 {
                    self.lacks("USART0 frames other than 8 bits without parity")
                }
                self.usart.c = v
            }
            0x808 => self.usart.baud = self.usart.baud & 0xff00 | u16::from(v),
            0x809 => self.usart.baud = self.usart.baud & 0xff | u16::from(v) << 8,
            0x80a..=0x80f if v == 0 => {}
            0x810..=0x81f => self.twi_write(at - 0x810, v),
            0x820..=0x824 => self.spi_write(at - 0x820, v),
            0xa40..=0xa5f => {
                let t = &mut self.tcb[(i - 0xa40) / 16];
                match i % 16 {
                    6 => t.r[6] &= !v,
                    10 => t.count = t.count & 0xff00 | u32::from(v),
                    11 => t.count = t.count & 0xff | u32::from(v) << 8,
                    k => t.r[k] = v,
                }
                if t.r[1] & 7 != 0 || t.r[1] & 0x10 != 0 || t.r[0] & 6 > 2 {
                    self.lacks("TCB modes other than the periodic interrupt")
                }
            }
            0x3800..=0x3fff => self.ram[i - 0x3800] = v,
            _ => self.lacks(block(at)),
        }
    }
    fn write_bit(&mut self, at: u16, bit: u8, on: bool) {
        match at {
            // Here a one acts, and only on its own bit.
            2 | 3 | 6 | 7 => {
                if on {
                    self.write(at, 1 << bit)
                }
            }
            _ => {
                let v = self.read(at);
                self.write(at, v & !(1 << bit) | u8::from(on) << bit)
            }
        }
    }
    fn flash(&self, byte: u32) -> u8 {
        self.flash.get(byte as usize).copied().unwrap_or(0xff)
    }
    fn sleep(&mut self) {
        if self.slp & 1 != 0 {
            self.asleep = true;
            if self.stopped() && (self.usart.frame.is_some() || self.usart.next.is_some()) {
                self.notes.insert(
                    "the chip went to sleep while USART0 was still sending, which cuts the text off".into(),
                );
            }
        }
    }
    fn returned(&mut self) {
        self.in_handler = false
    }
}
