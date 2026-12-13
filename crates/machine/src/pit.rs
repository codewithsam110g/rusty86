//! The 8253 programmable interval timer: three counters clocked at
//! 1.193182 MHz, a quarter of the CPU clock.

/// How a count is read or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Lsb,
    Msb,
    /// Low byte, then high byte.
    Word,
}

#[derive(Debug, Clone)]
pub struct Counter {
    mode: u8,
    bcd: bool,
    access: Access,
    /// The count register (what was last written).
    reload: u16,
    /// The counting element.
    count: u16,
    /// A count written since the last load, waiting to be loaded.
    pending: bool,
    /// The low byte of a word write has arrived; the high byte is next.
    write_high: bool,
    /// The low byte of a word read has gone; the high byte is next.
    read_high: bool,
    /// A latched value, if the counter has been latched.
    latch: Option<u16>,
    /// Counting has started: a count has been loaded and, in modes 1 and 5,
    /// the gate has triggered.
    armed: bool,
    out: bool,
    gate: bool,
    /// Mode 3: which half of the square wave is running.
    high_half: bool,
    /// Mode 1 and 5: the gate rose since the last clock.
    triggered: bool,
}

impl Default for Counter {
    fn default() -> Self {
        Counter {
            mode: 0,
            bcd: false,
            access: Access::Word,
            reload: 0,
            count: 0,
            pending: false,
            write_high: false,
            read_high: false,
            latch: None,
            armed: false,
            out: false,
            gate: true,
            high_half: true,
            triggered: false,
        }
    }
}

/// Count down by `n` (1 or 2), in binary or BCD, wrapping.
fn decrement(v: u16, n: u16, bcd: bool) -> u16 {
    if !bcd {
        return v.wrapping_sub(n);
    }
    let mut d = [v & 0xF, (v >> 4) & 0xF, (v >> 8) & 0xF, v >> 12];
    for _ in 0..n {
        for digit in d.iter_mut() {
            if *digit == 0 {
                *digit = 9;
            } else {
                *digit -= 1;
                break;
            }
        }
    }
    d[0] | d[1] << 4 | d[2] << 8 | d[3] << 12
}

impl Counter {
    pub fn out(&self) -> bool {
        self.out
    }

    /// A count of 0 means the largest count.
    fn initial(&self) -> u16 {
        self.reload
    }

    fn set_mode(&mut self, control: u8) {
        self.access = match (control >> 4) & 3 {
            1 => Access::Lsb,
            2 => Access::Msb,
            _ => Access::Word,
        };
        self.mode = (control >> 1) & 7;
        if self.mode > 5 {
            self.mode -= 4; // 6 and 7 are 2 and 3.
        }
        self.bcd = control & 1 != 0;
        self.write_high = false;
        self.read_high = false;
        self.latch = None;
        self.armed = false;
        self.pending = false;
        self.out = self.mode != 0;
        self.high_half = true;
    }

    fn write(&mut self, value: u8) {
        let complete = match self.access {
            Access::Lsb => {
                self.reload = value as u16;
                true
            }
            Access::Msb => {
                self.reload = (value as u16) << 8;
                true
            }
            Access::Word if !self.write_high => {
                self.reload = (self.reload & 0xFF00) | value as u16;
                self.write_high = true;
                if self.mode == 0 {
                    // Writing the first byte stops a mode 0 count.
                    self.armed = false;
                    self.out = false;
                }
                false
            }
            Access::Word => {
                self.reload = (self.reload & 0x00FF) | (value as u16) << 8;
                self.write_high = false;
                true
            }
        };
        if !complete {
            return;
        }
        match self.mode {
            0 => {
                self.out = false;
                self.pending = true;
                self.armed = false;
            }
            // A new count in modes 2 and 3 takes effect at the next reload,
            // unless the counter has not started.
            2 | 3 if self.armed => {}
            1 | 5 => {}
            _ => {
                self.pending = true;
                self.armed = false;
            }
        }
        if self.mode == 4 {
            self.out = true;
        }
    }

    fn read(&mut self) -> u8 {
        let value = self.latch.unwrap_or(self.count);
        let (byte, done) = match self.access {
            Access::Lsb => (value as u8, true),
            Access::Msb => ((value >> 8) as u8, true),
            Access::Word if !self.read_high => {
                self.read_high = true;
                (value as u8, false)
            }
            Access::Word => {
                self.read_high = false;
                ((value >> 8) as u8, true)
            }
        };
        if done {
            self.latch = None;
        }
        byte
    }

    fn latch_count(&mut self) {
        if self.latch.is_none() {
            self.latch = Some(self.count);
        }
    }

    pub fn set_gate(&mut self, high: bool) {
        if high && !self.gate {
            self.triggered = true;
        }
        self.gate = high;
        if !high && matches!(self.mode, 2 | 3) {
            self.out = true;
        }
    }

    /// The count to load for the half of the square wave about to start:
    /// an odd count spends one clock longer high than low.
    fn square_count(&self) -> u16 {
        let n = self.initial();
        match (n & 1 != 0, self.high_half) {
            (false, _) => n,
            (true, true) => n.wrapping_add(1),
            (true, false) => n.wrapping_sub(1),
        }
    }

    /// One input clock.
    fn tick(&mut self) {
        let trigger = std::mem::take(&mut self.triggered);
        match self.mode {
            0 | 4 => {
                if self.pending {
                    self.pending = false;
                    self.count = self.initial();
                    self.armed = true;
                    return;
                }
                if self.mode == 4 && !self.out {
                    self.out = true;
                }
                if !self.gate {
                    return;
                }
                self.count = decrement(self.count, 1, self.bcd);
                if self.count == 0 && self.armed {
                    self.armed = false;
                    self.out = self.mode == 0;
                }
            }
            1 | 5 => {
                if trigger {
                    self.count = self.initial();
                    self.armed = true;
                    if self.mode == 1 {
                        self.out = false;
                    }
                    return;
                }
                if self.mode == 5 && !self.out {
                    self.out = true;
                }
                self.count = decrement(self.count, 1, self.bcd);
                if self.count == 0 && self.armed {
                    self.armed = false;
                    self.out = self.mode == 1;
                }
            }
            2 => {
                if self.pending || (trigger && self.armed) {
                    self.pending = false;
                    self.count = self.initial();
                    self.armed = true;
                    self.out = true;
                    return;
                }
                if !self.gate || !self.armed {
                    return;
                }
                if self.count == 1 {
                    self.count = self.initial();
                    self.out = true;
                } else {
                    self.count = decrement(self.count, 1, self.bcd);
                    if self.count == 1 {
                        self.out = false;
                    }
                }
            }
            3 => {
                if self.pending || (trigger && self.armed) {
                    self.pending = false;
                    self.armed = true;
                    self.high_half = true;
                    self.out = true;
                    self.count = self.square_count();
                    return;
                }
                if !self.gate || !self.armed {
                    return;
                }
                self.count = decrement(self.count, 2, self.bcd);
                if self.count == 0 {
                    self.high_half = !self.high_half;
                    self.out = self.high_half;
                    self.count = self.square_count();
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Pit {
    pub counters: [Counter; 3],
}

impl Pit {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ports 40h-43h; `reg` is the low two bits of the port.
    pub fn write(&mut self, reg: u8, value: u8) {
        if reg < 3 {
            self.counters[reg as usize].write(value);
            return;
        }
        let sel = (value >> 6) as usize;
        if sel == 3 {
            return; // Read-back is an 8254 command; the 8253 ignores it.
        }
        if value & 0x30 == 0 {
            self.counters[sel].latch_count();
        } else {
            self.counters[sel].set_mode(value);
        }
    }

    pub fn read(&mut self, reg: u8) -> u8 {
        if reg < 3 {
            self.counters[reg as usize].read()
        } else {
            0xFF
        }
    }

    /// One 1.19 MHz clock.
    pub fn tick(&mut self) {
        for c in &mut self.counters {
            c.tick();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clocks until counter `n`'s output changes, up to `limit`.
    fn until_change(p: &mut Pit, n: usize, limit: u32) -> Option<u32> {
        let start = p.counters[n].out();
        (1..=limit).find(|_| {
            p.tick();
            p.counters[n].out() != start
        })
    }

    #[test]
    fn mode_2_pulses_low_once_a_period() {
        let mut p = Pit::new();
        p.write(3, 0x54); // counter 1, LSB, mode 2
        p.write(1, 18);
        assert!(p.counters[1].out());
        // Load, then 17 clocks down to 1.
        assert_eq!(until_change(&mut p, 1, 100), Some(18));
        assert_eq!(until_change(&mut p, 1, 100), Some(1));
        assert_eq!(until_change(&mut p, 1, 100), Some(17));
    }

    #[test]
    fn mode_3_is_a_square_wave() {
        let mut p = Pit::new();
        p.write(3, 0x36); // counter 0, word, mode 3
        p.write(0, 10);
        p.write(0, 0);
        assert_eq!(until_change(&mut p, 0, 100), Some(6)); // load + 5
        assert_eq!(until_change(&mut p, 0, 100), Some(5));
        assert_eq!(until_change(&mut p, 0, 100), Some(5));
    }

    #[test]
    fn mode_0_raises_out_at_terminal_count() {
        let mut p = Pit::new();
        p.write(3, 0x30); // counter 0, word, mode 0
        p.write(0, 5);
        p.write(0, 0);
        assert!(!p.counters[0].out());
        assert_eq!(until_change(&mut p, 0, 100), Some(6));
        assert_eq!(until_change(&mut p, 0, 70_000), None);
    }

    #[test]
    fn a_latch_holds_the_count_until_read() {
        let mut p = Pit::new();
        p.write(3, 0x34);
        p.write(0, 0x00);
        p.write(0, 0x10); // 1000h
        for _ in 0..5 {
            p.tick();
        }
        p.write(3, 0x00); // latch counter 0
        for _ in 0..5 {
            p.tick();
        }
        let lo = p.read(0);
        let hi = p.read(0);
        assert_eq!(u16::from_le_bytes([lo, hi]), 0x1000 - 4);
    }

    #[test]
    fn bcd_counts_in_decimal() {
        assert_eq!(decrement(0x0100, 1, true), 0x0099);
        assert_eq!(decrement(0x0000, 1, true), 0x9999);
        assert_eq!(decrement(0x0010, 2, true), 0x0008);
    }
}
