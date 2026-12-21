// SPDX-License-Identifier: Apache-2.0
//! The I2C side of a chip that is addressed, seen from its two lines.

pub trait Target {
    /// Whether it answers this address byte.
    fn address(&mut self, byte: u8, now: u64) -> bool;
    /// Whether it takes the byte. `first` is true right after the address.
    fn take(&mut self, byte: u8, first: bool, now: u64) -> bool;
    fn give(&mut self) -> u8;
    /// Until when it holds the clock before it sends.
    fn hold(&self) -> u64 {
        0
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Idle,
    Address,
    Listen,
    Talk,
}
pub struct Lines {
    state: State,
    bit: u8,
    shift: u8,
    slot: bool,
    first: bool,
    scl: bool,
    sda: bool,
    until: u64,
    /// True while it pulls the line low.
    pub low: bool,
    pub stretch: bool,
}
impl Lines {
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            bit: 0,
            shift: 0,
            slot: false,
            first: true,
            scl: true,
            sda: true,
            until: 0,
            low: false,
            stretch: false,
        }
    }
    /// When it changes a line by itself, if it will.
    pub fn next(&self) -> Option<u64> {
        self.stretch.then_some(self.until)
    }
    pub fn wake(&mut self, now: u64) {
        if self.stretch && now >= self.until {
            self.stretch = false
        }
    }
    fn speak(&mut self) {
        self.low = self.shift >> (7 - self.bit) & 1 == 0
    }
    pub fn change(&mut self, chip: &mut dyn Target, scl: bool, sda: bool, now: u64) {
        let (was_scl, was_sda) = (self.scl, self.sda);
        (self.scl, self.sda) = (scl, sda);
        if scl && was_scl && sda != was_sda {
            self.low = false;
            self.slot = false;
            self.bit = 0;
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
                self.shift = chip.give();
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
                self.first = true;
                if self.shift & 1 == 1 {
                    self.state = State::Talk;
                    self.shift = chip.give();
                    self.speak();
                    self.until = chip.hold();
                    self.stretch = now < self.until
                }
            }
            return;
        }
        if self.bit < 8 {
            return;
        }
        let yes = if self.state == State::Address {
            chip.address(self.shift, now)
        } else {
            let first = std::mem::take(&mut self.first);
            chip.take(self.shift, first, now)
        };
        if yes {
            self.slot = true;
            self.low = true
        } else {
            self.state = State::Idle
        }
    }
}
