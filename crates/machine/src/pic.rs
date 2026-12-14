//! The 8259A programmable interrupt controller, as an XT uses it: one
//! controller, no cascade, at ports 20h and 21h.

/// Where the next write to the data port goes during initialisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Init {
    Ready,
    Icw2,
    Icw3,
    Icw4,
}

#[derive(Debug, Clone)]
pub struct Pic {
    /// Interrupt request register: lines that have asked and not yet been
    /// acknowledged.
    irr: u8,
    /// In-service register: interrupts acknowledged and not yet ended.
    isr: u8,
    /// Interrupt mask register.
    imr: u8,
    /// Current level of each IR input, to find rising edges.
    lines: u8,
    /// Vector base from ICW2 (its top five bits).
    base: u8,
    init: Init,
    /// ICW1 said an ICW4 follows.
    need_icw4: bool,
    /// ICW1 said single mode, so no ICW3.
    single: bool,
    /// Level-triggered rather than edge-triggered (ICW1 LTIM).
    level: bool,
    /// Automatic end of interrupt (ICW4 AEOI).
    auto_eoi: bool,
    /// Reading the command port gives the ISR rather than the IRR.
    read_isr: bool,
    /// Special mask mode (OCW3).
    special_mask: bool,
    /// Lowest priority line for rotation; the highest is the one after it.
    lowest: u8,
    /// Rotate on automatic EOI.
    rotate_aeoi: bool,
    /// The next read of the command port is a poll (OCW3 P).
    poll: bool,
    /// The line the last first INTA pulse chose, for the second pulse.
    acked: u8,
}

impl Default for Pic {
    fn default() -> Self {
        Pic {
            irr: 0,
            isr: 0,
            imr: 0,
            lines: 0,
            base: 0,
            init: Init::Ready,
            need_icw4: false,
            single: true,
            level: false,
            auto_eoi: false,
            read_isr: false,
            special_mask: false,
            lowest: 7,
            rotate_aeoi: false,
            poll: false,
            acked: 7,
        }
    }
}

impl Pic {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the level of IR line `n`.
    pub fn set_line(&mut self, n: u8, high: bool) {
        let bit = 1 << n;
        let was = self.lines & bit != 0;
        if high {
            self.lines |= bit;
            if !was || self.level {
                self.irr |= bit;
            }
        } else {
            self.lines &= !bit;
            // An edge-triggered request stays latched; a level-triggered one
            // goes when the line drops.
            if self.level {
                self.irr &= !bit;
            }
        }
    }

    /// Lines in priority order, highest first.
    fn priority(&self) -> impl Iterator<Item = u8> {
        let first = (self.lowest + 1) & 7;
        (0..8).map(move |i| (first + i) & 7)
    }

    /// The line that would be served next, if any beats what is in service.
    fn pending(&self) -> Option<u8> {
        let req = self.irr & !self.imr;
        for n in self.priority() {
            let bit = 1 << n;
            if self.isr & bit != 0 && !self.special_mask {
                // Something of higher or equal priority is in service.
                return None;
            }
            if req & bit != 0 && (self.isr & bit == 0) {
                return Some(n);
            }
        }
        None
    }

    /// The interrupt request register: lines waiting for service.
    /// The level of each IR input.
    pub fn lines(&self) -> u8 {
        self.lines
    }

    pub fn irr(&self) -> u8 {
        self.irr
    }

    /// The in-service register: interrupts being handled.
    pub fn isr(&self) -> u8 {
        self.isr
    }

    /// The interrupt mask register.
    pub fn imr(&self) -> u8 {
        self.imr
    }

    /// Level of the INT output.
    pub fn int(&self) -> bool {
        self.init == Init::Ready && self.pending().is_some()
    }

    /// The first INTA pulse, or a poll: take the highest-priority request
    /// into service and return its vector. With no request, the 8259 answers
    /// with IR7.
    pub fn acknowledge(&mut self) -> u8 {
        let n = self.pending().unwrap_or(7);
        self.acked = n;
        let bit = 1 << n;
        if self.irr & bit != 0 {
            self.irr &= !bit;
            if self.level && self.lines & bit != 0 {
                // Still asserted: asks again once served.
            }
            if self.auto_eoi {
                if self.rotate_aeoi {
                    self.lowest = n;
                }
            } else {
                self.isr |= bit;
            }
        }
        self.base | n
    }

    /// The second INTA pulse: the vector of the line the first one chose.
    pub fn vector(&self) -> u8 {
        self.base | self.acked
    }

    fn highest_in_service(&self) -> Option<u8> {
        self.priority().find(|&n| self.isr & (1 << n) != 0)
    }

    /// Port 20h (`a0` false) or 21h (`a0` true).
    pub fn write(&mut self, a0: bool, value: u8) {
        if !a0 {
            if value & 0x10 != 0 {
                // ICW1.
                self.need_icw4 = value & 0x01 != 0;
                self.single = value & 0x02 != 0;
                self.level = value & 0x08 != 0;
                self.imr = 0;
                self.isr = 0;
                self.irr = 0;
                self.lowest = 7;
                self.special_mask = false;
                self.read_isr = false;
                self.auto_eoi = false;
                self.init = Init::Icw2;
            } else if value & 0x08 == 0 {
                self.ocw2(value);
            } else {
                // OCW3.
                if value & 0x02 != 0 {
                    self.read_isr = value & 0x01 != 0;
                }
                if value & 0x40 != 0 {
                    self.special_mask = value & 0x20 != 0;
                }
                self.poll = value & 0x04 != 0;
            }
            return;
        }
        match self.init {
            Init::Icw2 => {
                self.base = value & 0xF8;
                self.init = if !self.single {
                    Init::Icw3
                } else if self.need_icw4 {
                    Init::Icw4
                } else {
                    Init::Ready
                };
            }
            Init::Icw3 => {
                self.init = if self.need_icw4 {
                    Init::Icw4
                } else {
                    Init::Ready
                };
            }
            Init::Icw4 => {
                self.auto_eoi = value & 0x02 != 0;
                self.init = Init::Ready;
            }
            Init::Ready => self.imr = value,
        }
    }

    fn ocw2(&mut self, value: u8) {
        let level = value & 7;
        match value >> 5 {
            // Non-specific EOI.
            0b001 => {
                if let Some(n) = self.highest_in_service() {
                    self.isr &= !(1 << n);
                }
            }
            // Specific EOI.
            0b011 => self.isr &= !(1 << level),
            // Rotate on non-specific EOI.
            0b101 => {
                if let Some(n) = self.highest_in_service() {
                    self.isr &= !(1 << n);
                    self.lowest = n;
                }
            }
            // Rotate in automatic EOI mode, set and clear.
            0b100 => self.rotate_aeoi = true,
            0b000 => self.rotate_aeoi = false,
            // Rotate on specific EOI.
            0b111 => {
                self.isr &= !(1 << level);
                self.lowest = level;
            }
            // Set priority.
            0b110 => self.lowest = level,
            _ => {}
        }
    }

    pub fn read(&mut self, a0: bool) -> u8 {
        if self.poll {
            self.poll = false;
            return match self.pending() {
                Some(_) => 0x80 | (self.acknowledge() & 7),
                None => 0,
            };
        }
        if a0 {
            self.imr
        } else if self.read_isr {
            self.isr
        } else {
            self.irr
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xt() -> Pic {
        let mut p = Pic::new();
        p.write(false, 0x13); // edge, single, ICW4
        p.write(true, 0x08); // vectors 08h-0Fh
        p.write(true, 0x09); // buffered, 8086 mode
        p.write(true, 0x00);
        p
    }

    #[test]
    fn a_rising_edge_raises_int_and_gives_its_vector() {
        let mut p = xt();
        assert!(!p.int());
        p.set_line(1, true);
        assert!(p.int());
        assert_eq!(p.acknowledge(), 0x09);
        assert!(!p.int());
        assert_eq!(p.read(true), 0);
        p.write(false, 0x0B); // read ISR
        assert_eq!(p.read(false), 0x02);
        p.write(false, 0x20); // EOI
        assert_eq!(p.read(false), 0x00);
    }

    #[test]
    fn lower_lines_wait_for_the_higher_one_to_end() {
        let mut p = xt();
        p.set_line(1, true);
        assert_eq!(p.acknowledge(), 0x09);
        p.set_line(3, true);
        assert!(!p.int(), "IR3 waits while IR1 is in service");
        p.set_line(0, true);
        assert!(p.int(), "IR0 beats IR1");
        assert_eq!(p.acknowledge(), 0x08);
        p.write(false, 0x20); // ends IR0
        assert!(!p.int());
        p.write(false, 0x20); // ends IR1
        assert_eq!(p.acknowledge(), 0x0B);
    }

    #[test]
    fn masked_lines_stay_requested() {
        let mut p = xt();
        p.write(true, 0xFF);
        p.set_line(0, true);
        assert!(!p.int());
        p.write(false, 0x0A); // read IRR
        assert_eq!(p.read(false), 0x01);
        p.write(true, 0xFE);
        assert!(p.int());
    }

    #[test]
    fn an_edge_needs_the_line_to_fall_first() {
        let mut p = xt();
        p.set_line(0, true);
        assert_eq!(p.acknowledge(), 0x08);
        p.write(false, 0x20);
        p.set_line(0, true);
        assert!(!p.int(), "still high, no new edge");
        p.set_line(0, false);
        p.set_line(0, true);
        assert!(p.int());
    }

    #[test]
    fn the_second_inta_pulse_gives_the_vector_the_first_chose() {
        let mut p = xt();
        p.set_line(0, true);
        p.acknowledge();
        // The request has moved into service, but the second pulse still
        // answers for it rather than for IR7.
        assert!(!p.int());
        assert_eq!(p.vector(), 0x08);
        p.write(false, 0x0B);
        assert_eq!(p.read(false), 0x01);
    }
}
