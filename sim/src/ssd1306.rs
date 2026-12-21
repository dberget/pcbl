// SPDX-License-Identifier: Apache-2.0
//! A display module of 128 x 64 pixels with an SSD1306 on I2C.
use crate::wire::Target;

pub struct Ssd1306 {
    ram: [u8; 1024],
    /// Each byte that changed, and when.
    pub log: Vec<(u64, u16, u8)>,
    /// Lit, upside down in columns and rows, inverted: when it changed.
    pub looks: Vec<(u64, [bool; 4])>,
    look: [bool; 4],
    on: bool,
    pump: bool,
    command: Vec<u8>,
    /// Data, or a command, and whether only one byte follows.
    data: bool,
    single: bool,
    control: bool,
    mode: u8,
    columns: (u8, u8),
    pages: (u8, u8),
    column: u8,
    page: u8,
    pub odd: Option<u8>,
}
impl Ssd1306 {
    pub fn new(now: u64) -> Self {
        // After power-up its memory holds anything.
        let mut x = 0x2545_f491u32;
        let ram = std::array::from_fn(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        });
        let look = [false, true, true, false];
        Self {
            ram,
            log: (0..1024u16)
                .map(|i| (now, i, ram[usize::from(i)]))
                .collect(),
            looks: vec![(now, look)],
            look,
            on: false,
            pump: false,
            command: vec![],
            data: false,
            single: false,
            control: true,
            mode: 2,
            columns: (0, 127),
            pages: (0, 7),
            column: 0,
            page: 0,
            odd: None,
        }
    }
    pub fn lit(&self) -> bool {
        self.look[0]
    }
    /// A pixel as it is seen.
    pub fn pixel(&self, x: usize, y: usize) -> bool {
        let x = if self.look[1] { 127 - x } else { x };
        let y = if self.look[2] { 63 - y } else { y };
        self.look[0] && (self.ram[y / 8 * 128 + x] >> (y % 8) & 1 == 1) != self.look[3]
    }
    fn draw(&mut self, v: u8, now: u64) {
        let at = u16::from(self.page) * 128 + u16::from(self.column);
        if std::mem::replace(&mut self.ram[usize::from(at)], v) != v {
            self.log.push((now, at, v))
        }
        let next = |v: &mut u8, (a, z): (u8, u8), top: u8| {
            let end = *v == z;
            *v = if end { a } else { (*v + 1) & top };
            end
        };
        match self.mode {
            0 => {
                if next(&mut self.column, self.columns, 127) {
                    next(&mut self.page, self.pages, 7);
                }
            }
            1 => {
                if next(&mut self.page, self.pages, 7) {
                    next(&mut self.column, self.columns, 127);
                }
            }
            _ => self.column = (self.column + 1) & 127,
        }
    }
    fn run(&mut self, now: u64) {
        let c = &self.command;
        let needs = match c[0] {
            0x20 | 0x81 | 0x8d | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb => 2,
            0x21 | 0x22 | 0xa3 => 3,
            0x26 | 0x27 => 7,
            0x29 | 0x2a => 6,
            _ => 1,
        };
        if c.len() < needs {
            return;
        }
        let b = |i: usize| c[i];
        match c[0] {
            v @ 0..=0x0f => self.column = self.column & 0x70 | v,
            v @ 0x10..=0x17 => self.column = self.column & 0x0f | (v & 7) << 4,
            0x20 => self.mode = b(1) & 3,
            0x21 => {
                self.columns = (b(1) & 127, b(2) & 127);
                self.column = self.columns.0
            }
            0x22 => {
                self.pages = (b(1) & 7, b(2) & 7);
                self.page = self.pages.0
            }
            // The voltage for the pixels. Without it all stays dark.
            0x8d => self.pump = b(1) & 4 != 0,
            v @ (0xa0 | 0xa1) => self.look[1] = v == 0xa0,
            v @ (0xc0..=0xcf) => self.look[2] = v < 0xc8,
            v @ (0xa6 | 0xa7) => self.look[3] = v == 0xa7,
            v @ (0xae | 0xaf) => self.on = v == 0xaf,
            v @ (0xb0..=0xb7) => self.page = v & 7,
            0x81 | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb | 0xa4 | 0xe3 | 0x2e => {}
            0x40 => {}
            v => self.odd = Some(v),
        }
        self.command.clear();
        self.look[0] = self.on && self.pump;
        if self.looks.last().map(|l| l.1) != Some(self.look) {
            self.looks.push((now, self.look))
        }
    }
}
impl Target for Ssd1306 {
    fn address(&mut self, byte: u8, _: u64) -> bool {
        byte == 0x3c << 1
    }
    fn take(&mut self, byte: u8, first: bool, now: u64) -> bool {
        if first || self.control {
            self.single = byte & 0x80 != 0;
            self.data = byte & 0x40 != 0;
            self.control = false;
            return true;
        }
        self.control = self.single;
        if self.data {
            self.draw(byte, now)
        } else {
            self.command.push(byte);
            self.run(now)
        }
        true
    }
    fn give(&mut self) -> u8 {
        0xff
    }
}

#[test]
fn draws() {
    let mut d = Ssd1306::new(0);
    let mut send = |v: &[u8]| {
        for (i, b) in v.iter().enumerate() {
            assert!(d.take(*b, i == 0, 1));
        }
    };
    send(&[0, 0x8d, 0x14, 0x20, 0, 0x21, 0, 127, 0x22, 0, 7, 0xa1, 0xc8]);
    send(&[0x40; 1025]);
    send(&[0, 0xaf]);
    // 0x40 is the seventh pixel from the top in each page.
    for y in 0..64 {
        assert_eq!(d.pixel(5, y), y % 8 == 6)
    }
    assert!(d.lit())
}
