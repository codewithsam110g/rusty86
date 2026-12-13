//! The 8255 programmable peripheral interface at ports 60h-63h, wired as on
//! the XT, and the keyboard that talks through it.
//!
//! Port A reads the scan code the keyboard shifted in. Port B drives the
//! timer 2 gate, the speaker, which half of the switch block port C shows,
//! and the keyboard's clock and clear lines. Port C reads the switches, the
//! timer 2 output and the error lines.

use std::collections::VecDeque;

/// Port B bits.
pub mod pb {
    pub const TIMER2_GATE: u8 = 0x01;
    pub const SPEAKER_DATA: u8 = 0x02;
    pub const HIGH_SWITCHES: u8 = 0x08;
    /// Low holds the keyboard clock low.
    pub const KB_CLOCK: u8 = 0x40;
    /// High clears the keyboard data and its interrupt, and holds the
    /// keyboard off.
    pub const KB_CLEAR: u8 = 0x80;
}

/// CPU clocks for the keyboard to shift one byte in (about 1 ms).
const BYTE_CLOCKS: u64 = 4_773;
/// CPU clocks from a reset (clock released after being held low) to the
/// keyboard's AAh. A real keyboard takes longer; the BIOS only waits.
const RESET_CLOCKS: u64 = 10 * BYTE_CLOCKS;

#[derive(Debug, Clone)]
pub struct Ppi {
    pub port_b: u8,
    /// The XT's switch block SW1, switch 1 in bit 0; a bit is 1 when the
    /// switch is off.
    pub switches: u8,
    /// The scan code in the shift register, waiting to be read.
    data: Option<u8>,
    /// Scan codes the keyboard has yet to send.
    queue: VecDeque<u8>,
    /// When the next byte may arrive.
    next_at: u64,
    /// When the clock line went low, while it is held low.
    clock_low_since: Option<u64>,
}

impl Ppi {
    pub fn new(switches: u8) -> Self {
        Ppi {
            port_b: 0,
            switches,
            data: None,
            queue: VecDeque::new(),
            next_at: 0,
            clock_low_since: Some(0),
        }
    }

    /// Level of the keyboard's IRQ 1.
    pub fn irq(&self) -> bool {
        self.data.is_some()
    }

    pub fn timer2_gate(&self) -> bool {
        self.port_b & pb::TIMER2_GATE != 0
    }

    /// The speaker sounds timer 2's output only while this is set.
    pub fn speaker_data(&self) -> bool {
        self.port_b & pb::SPEAKER_DATA != 0
    }

    /// A key was pressed or released.
    pub fn key(&mut self, scan_code: u8) {
        self.queue.push_back(scan_code);
    }

    pub fn read(&mut self, port: u8, timer2_out: bool) -> u8 {
        match port & 3 {
            0 => self.data.unwrap_or(0),
            1 => self.port_b,
            2 => {
                let nibble = if self.port_b & pb::HIGH_SWITCHES != 0 {
                    self.switches >> 4
                } else {
                    self.switches & 0x0F
                };
                nibble | if timer2_out { 0x20 } else { 0 }
            }
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, port: u8, value: u8, now: u64) {
        // Only port B is an output. Port C is all input and the mode word is
        // the XT's (99h), so a control write changes nothing here.
        if port & 3 != 1 {
            return;
        }
        let old = self.port_b;
        self.port_b = value;
        if value & pb::KB_CLEAR != 0 {
            self.data = None;
        }
        let was_low = old & pb::KB_CLOCK == 0;
        let low = value & pb::KB_CLOCK == 0;
        if low && !was_low {
            self.clock_low_since = Some(now);
        } else if !low && was_low {
            self.clock_low_since = None;
            // Releasing the clock after holding it low resets the keyboard,
            // which answers with AAh.
            self.queue.clear();
            self.queue.push_back(0xAA);
            self.next_at = now + RESET_CLOCKS;
        }
    }

    /// Let the keyboard shift a byte in if it can.
    pub fn clock(&mut self, now: u64) {
        if now < self.next_at
            || self.data.is_some()
            || self.port_b & (pb::KB_CLEAR) != 0
            || self.port_b & pb::KB_CLOCK == 0
        {
            return;
        }
        if let Some(b) = self.queue.pop_front() {
            self.data = Some(b);
            self.next_at = now + BYTE_CLOCKS;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releasing_the_clock_brings_aa() {
        let mut p = Ppi::new(0x2D);
        p.write(1, 0x08, 0); // clock low, clear off
        p.write(1, 0x48, 100); // clock high
        for t in 100..=100 + RESET_CLOCKS {
            p.clock(t);
        }
        assert!(p.irq());
        assert_eq!(p.read(0, false), 0xAA);
        p.write(1, 0xC8, 200_000); // clear
        assert!(!p.irq());
    }

    #[test]
    fn port_c_shows_the_switch_half_port_b_picks() {
        let mut p = Ppi::new(0x2D);
        p.write(1, 0x00, 0);
        assert_eq!(p.read(2, false), 0x0D);
        p.write(1, pb::HIGH_SWITCHES, 0);
        assert_eq!(p.read(2, true), 0x22);
    }
}
