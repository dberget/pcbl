// SPDX-License-Identifier: Apache-2.0
//! The AVRxt processor core of the tinyAVR 0 and 1 series. Cycle counts are
//! from Microchip's AVR Instruction Set Manual, DS40002198B, column AVRxt.

/// What the core sees around it. Addresses are those of the data space.
pub trait Bus {
    fn read(&mut self, at: u16) -> u8;
    fn write(&mut self, at: u16, v: u8);
    /// SBI and CBI, which touch one bit only, also in registers where writing
    /// a one has an effect.
    fn write_bit(&mut self, at: u16, bit: u8, on: bool);
    fn flash(&self, byte: u32) -> u8;
    fn sleep(&mut self);
    /// The handler of an interrupt has returned.
    fn returned(&mut self);
}

const C: u8 = 0;
const Z: u8 = 1;
const N: u8 = 2;
const V: u8 = 3;
const S: u8 = 4;
const H: u8 = 5;
const T: u8 = 6;
pub const I: u8 = 7;

pub struct Cpu {
    pub r: [u8; 32],
    /// In words.
    pub pc: u16,
    pub sp: u16,
    pub sreg: u8,
}
impl Cpu {
    pub fn new(sp: u16) -> Self {
        Self {
            r: [0; 32],
            pc: 0,
            sp,
            sreg: 0,
        }
    }
    fn flag(&self, f: u8) -> bool {
        self.sreg >> f & 1 == 1
    }
    fn set(&mut self, f: u8, on: bool) {
        self.sreg = self.sreg & !(1 << f) | u8::from(on) << f
    }
    fn word(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.r[i], self.r[i + 1]])
    }
    fn set_word(&mut self, i: usize, v: u16) {
        [self.r[i], self.r[i + 1]] = v.to_le_bytes()
    }
    fn load<B: Bus>(&self, b: &mut B, at: u16) -> u8 {
        match at {
            0x3d => self.sp as u8,
            0x3e => (self.sp >> 8) as u8,
            0x3f => self.sreg,
            _ => b.read(at),
        }
    }
    fn store<B: Bus>(&mut self, b: &mut B, at: u16, v: u8) {
        match at {
            0x3d => self.sp = self.sp & 0xff00 | u16::from(v),
            0x3e => self.sp = self.sp & 0xff | u16::from(v) << 8,
            0x3f => self.sreg = v,
            _ => b.write(at, v),
        }
    }
    fn push<B: Bus>(&mut self, b: &mut B, v: u8) {
        self.store(b, self.sp, v);
        self.sp = self.sp.wrapping_sub(1)
    }
    fn pop<B: Bus>(&mut self, b: &mut B) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        self.load(b, self.sp)
    }
    fn push_pc<B: Bus>(&mut self, b: &mut B) {
        let [lo, hi] = self.pc.to_le_bytes();
        self.push(b, lo);
        self.push(b, hi)
    }
    fn pop_pc<B: Bus>(&mut self, b: &mut B) {
        let hi = self.pop(b);
        let lo = self.pop(b);
        self.pc = u16::from_le_bytes([lo, hi])
    }
    /// Go to a vector of two words, as on chips with more than 8 KB of flash.
    pub fn interrupt<B: Bus>(&mut self, b: &mut B, vector: u8) -> u32 {
        self.push_pc(b);
        self.pc = u16::from(vector) * 2;
        2
    }
    fn fetch<B: Bus>(&self, b: &B, pc: u16) -> u16 {
        let at = u32::from(pc) * 2;
        u16::from_le_bytes([b.flash(at), b.flash(at + 1)])
    }
    fn logic(&mut self, v: u8) {
        self.set(V, false);
        self.sign(v)
    }
    fn sign(&mut self, v: u8) {
        self.set(Z, v == 0);
        self.set(N, v & 0x80 != 0);
        self.set(S, self.flag(N) != self.flag(V))
    }
    fn add(&mut self, a: u8, c: u8, carry: bool) -> u8 {
        let v = a.wrapping_add(c).wrapping_add(carry.into());
        let k = a & c | c & !v | !v & a;
        self.set(H, k & 8 != 0);
        self.set(C, k & 0x80 != 0);
        self.set(V, (a & c & !v | !a & !c & v) & 0x80 != 0);
        self.sign(v);
        v
    }
    /// Zero only stays set through a chain with a carry.
    fn sub(&mut self, a: u8, c: u8, carry: Option<bool>) -> u8 {
        let v = a
            .wrapping_sub(c)
            .wrapping_sub(carry.unwrap_or(false).into());
        let k = !a & c | c & v | v & !a;
        let zero = self.flag(Z);
        self.set(H, k & 8 != 0);
        self.set(C, k & 0x80 != 0);
        self.set(V, (a & !c & !v | !a & c & v) & 0x80 != 0);
        self.sign(v);
        if carry.is_some() {
            self.set(Z, v == 0 && zero)
        }
        v
    }
    fn skip<B: Bus>(&mut self, b: &B, yes: bool) -> u32 {
        if !yes {
            return 1;
        }
        let op = self.fetch(b, self.pc);
        // LDS, STS, JMP and CALL have two words.
        let long = op & 0xfc0f == 0x9000 || op & 0xfe0c == 0x940c;
        self.pc = self.pc.wrapping_add(1 + u16::from(long));
        2 + u32::from(long)
    }
    /// Run one instruction and give the cycles that it took.
    pub fn step<B: Bus>(&mut self, b: &mut B) -> Result<u32, String> {
        let at = self.pc;
        let op = self.fetch(b, at);
        self.pc = at.wrapping_add(1);
        let d = usize::from(op >> 4 & 31);
        let r = usize::from(op >> 5 & 16 | op & 15);
        let k = (op >> 4 & 0xf0 | op & 15) as u8;
        let hi = 16 + usize::from(op >> 4 & 15);
        let carry = self.flag(C);
        let bit = (op & 7) as u8;
        match op >> 12 {
            0 | 1 | 2 => {
                let (a, c) = (self.r[d], self.r[r]);
                match op >> 10 {
                    0 => match op >> 8 {
                        0 if op == 0 => {}
                        1 => {
                            let v = self.word(usize::from(op & 15) * 2);
                            self.set_word(usize::from(op >> 4 & 15) * 2, v)
                        }
                        2 | 3 => {
                            let (x, y, shift) = if op >> 8 == 2 {
                                let y = self.r[16 + usize::from(op & 15)];
                                (self.r[hi] as i8 as i32, y as i8 as i32, 0)
                            } else {
                                let x = self.r[16 + usize::from(op >> 4 & 7)];
                                let y = self.r[16 + usize::from(op & 7)];
                                match (op >> 7 & 1, op >> 3 & 1) {
                                    (0, 0) => (x as i8 as i32, i32::from(y), 0),
                                    (0, _) => (i32::from(x), i32::from(y), 1),
                                    (_, 0) => (x as i8 as i32, y as i8 as i32, 1),
                                    _ => (x as i8 as i32, i32::from(y), 1),
                                }
                            };
                            self.product((x * y) as u16, shift);
                            return Ok(2);
                        }
                        _ => return Err(self.unknown(at, op)),
                    },
                    1 => {
                        self.sub(a, c, Some(carry));
                    }
                    2 => self.r[d] = self.sub(a, c, Some(carry)),
                    3 => self.r[d] = self.add(a, c, false),
                    4 => return Ok(self.skip(b, a == c)),
                    5 => {
                        self.sub(a, c, None);
                    }
                    6 => self.r[d] = self.sub(a, c, None),
                    7 => self.r[d] = self.add(a, c, carry),
                    11 => self.r[d] = c,
                    x => {
                        self.r[d] = match x {
                            8 => a & c,
                            9 => a ^ c,
                            _ => a | c,
                        };
                        self.logic(self.r[d])
                    }
                }
            }
            3 => {
                self.sub(self.r[hi], k, None);
            }
            4 => self.r[hi] = self.sub(self.r[hi], k, Some(carry)),
            5 => self.r[hi] = self.sub(self.r[hi], k, None),
            6 => {
                self.r[hi] |= k;
                self.logic(self.r[hi])
            }
            7 => {
                self.r[hi] &= k;
                self.logic(self.r[hi])
            }
            8 | 10 => {
                let q = op >> 8 & 0x20 | op >> 7 & 0x18 | op & 7;
                let base = if op & 8 != 0 { 28 } else { 30 };
                let p = self.word(base).wrapping_add(q);
                if op & 0x200 == 0 {
                    self.r[d] = self.load(b, p);
                    return Ok(2);
                }
                self.store(b, p, self.r[d])
            }
            9 => return self.nine(b, at, op),
            11 => {
                let io = op >> 5 & 0x30 | op & 15;
                if op & 0x800 == 0 {
                    self.r[d] = self.load(b, io)
                } else {
                    self.store(b, io, self.r[d])
                }
            }
            12 | 13 => {
                let to = self
                    .pc
                    .wrapping_add((op << 4) as i16 as u16 >> 4 | op_sign(op));
                if op >> 12 == 13 {
                    self.push_pc(b)
                }
                self.pc = to;
                return Ok(2);
            }
            14 => self.r[hi] = k,
            _ => match op >> 9 & 7 {
                0..=3 => {
                    let set = op & 0x400 == 0;
                    if self.flag(bit) == set {
                        let far = (op >> 3 & 0x7f) as i16;
                        let far = if far > 63 { far - 128 } else { far };
                        self.pc = self.pc.wrapping_add(far as u16);
                        return Ok(2);
                    }
                }
                _ if op & 8 != 0 => return Err(self.unknown(at, op)),
                4 => self.r[d] = self.r[d] & !(1 << bit) | u8::from(self.flag(T)) << bit,
                5 => self.set(T, self.r[d] >> bit & 1 == 1),
                x => return Ok(self.skip(b, (self.r[d] >> bit & 1 == 1) == (x == 7))),
            },
        }
        Ok(1)
    }
    fn product(&mut self, v: u16, shift: u32) {
        self.set(C, v & 0x8000 != 0);
        let v = v << shift;
        self.set(Z, v == 0);
        self.set_word(0, v)
    }
    fn unknown(&self, at: u16, op: u16) -> String {
        format!("instruction {op:#06x} at {:#06x} does not exist", at * 2)
    }
    fn nine<B: Bus>(&mut self, b: &mut B, at: u16, op: u16) -> Result<u32, String> {
        let d = usize::from(op >> 4 & 31);
        let next = self.fetch(b, self.pc);
        let bit = (op & 7) as u8;
        match op >> 9 & 7 {
            0 | 1 => {
                let write = op & 0x200 != 0;
                // Pointer register, and whether it moves before or after.
                let (base, before, after) = match op & 15 {
                    0 => {
                        self.pc = self.pc.wrapping_add(1);
                        if write {
                            self.store(b, next, self.r[d]);
                            return Ok(2);
                        }
                        self.r[d] = self.load(b, next);
                        return Ok(3);
                    }
                    15 if write => {
                        self.push(b, self.r[d]);
                        return Ok(1);
                    }
                    15 => {
                        self.r[d] = self.pop(b);
                        return Ok(2);
                    }
                    x @ (4 | 5) if !write => {
                        let z = self.word(30);
                        self.r[d] = b.flash(z.into());
                        if x == 5 {
                            self.set_word(30, z.wrapping_add(1))
                        }
                        return Ok(3);
                    }
                    1 => (30, false, true),
                    2 => (30, true, false),
                    9 => (28, false, true),
                    10 => (28, true, false),
                    12 => (26, false, false),
                    13 => (26, false, true),
                    14 => (26, true, false),
                    _ => return Err(self.unknown(at, op)),
                };
                let mut p = self.word(base);
                let v = self.r[d];
                if before {
                    p = p.wrapping_sub(1);
                    self.set_word(base, p)
                }
                if after {
                    self.set_word(base, p.wrapping_add(1))
                }
                if write {
                    self.store(b, p, v);
                    return Ok(1);
                }
                self.r[d] = self.load(b, p);
                Ok(2)
            }
            2 => {
                let v = self.r[d];
                let c = self.flag(C);
                match op & 15 {
                    0 => {
                        self.r[d] = !v;
                        self.logic(!v);
                        self.set(C, true)
                    }
                    1 => {
                        self.r[d] = self.sub(0, v, None);
                    }
                    2 => self.r[d] = v.rotate_left(4),
                    3 => {
                        self.r[d] = v.wrapping_add(1);
                        self.set(V, v == 0x7f);
                        self.sign(self.r[d])
                    }
                    10 => {
                        self.r[d] = v.wrapping_sub(1);
                        self.set(V, v == 0x80);
                        self.sign(self.r[d])
                    }
                    x @ 5..=7 => {
                        let top = match x {
                            5 => v & 0x80,
                            6 => 0,
                            _ => u8::from(c) << 7,
                        };
                        let w = v >> 1 | top;
                        self.r[d] = w;
                        self.set(C, v & 1 == 1);
                        self.set(V, (w & 0x80 != 0) != (v & 1 == 1));
                        self.sign(w)
                    }
                    8 if op & 0x100 == 0 => {
                        self.set((op >> 4 & 7) as u8, op & 0x80 == 0);
                    }
                    8 => match op {
                        0x9508 | 0x9518 => {
                            self.pop_pc(b);
                            if op == 0x9518 {
                                b.returned()
                            }
                            return Ok(4);
                        }
                        0x9588 => b.sleep(),
                        0x9598 | 0x95a8 => {}
                        0x95c8 => {
                            self.r[0] = b.flash(self.word(30).into());
                            return Ok(3);
                        }
                        _ => return Err(self.unknown(at, op)),
                    },
                    9 if op == 0x9409 => {
                        self.pc = self.word(30);
                        return Ok(2);
                    }
                    9 if op == 0x9509 => {
                        self.push_pc(b);
                        self.pc = self.word(30);
                        return Ok(2);
                    }
                    12..=15 => {
                        self.pc = self.pc.wrapping_add(1);
                        if op & 2 != 0 {
                            self.push_pc(b)
                        }
                        self.pc = next;
                        return Ok(3);
                    }
                    _ => return Err(self.unknown(at, op)),
                }
                Ok(1)
            }
            3 => {
                let i = 24 + usize::from(op >> 4 & 3) * 2;
                let k = op >> 2 & 0x30 | op & 15;
                let a = self.word(i);
                let minus = op & 0x100 != 0;
                let v = if minus {
                    a.wrapping_sub(k)
                } else {
                    a.wrapping_add(k)
                };
                let (was, is) = (a & 0x8000 != 0, v & 0x8000 != 0);
                self.set(V, if minus { was && !is } else { !was && is });
                self.set(C, if minus { is && !was } else { !is && was });
                self.set(N, is);
                self.set(Z, v == 0);
                self.set(S, self.flag(N) != self.flag(V));
                self.set_word(i, v);
                Ok(2)
            }
            4 | 5 => {
                let io = op >> 3 & 31;
                match op >> 8 & 3 {
                    0 => b.write_bit(io, bit, false),
                    2 => b.write_bit(io, bit, true),
                    x => {
                        let on = self.load(b, io) >> bit & 1 == 1;
                        return Ok(self.skip(b, on == (x == 3)));
                    }
                }
                Ok(1)
            }
            _ => {
                let r = usize::from(op >> 5 & 16 | op & 15);
                self.product(u16::from(self.r[d]) * u16::from(self.r[r]), 0);
                Ok(2)
            }
        }
    }
}
/// The upper bits of a 12-bit distance.
fn op_sign(op: u16) -> u16 {
    if op & 0x800 != 0 {
        0xf000
    } else {
        0
    }
}
