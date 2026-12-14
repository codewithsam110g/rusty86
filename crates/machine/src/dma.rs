//! The 8237A DMA controller at ports 00h-0Fh, with the XT's page registers
//! at 80h-83h. Channel 0 refreshes DRAM; channel 2 serves the floppy
//! controller.

#[derive(Debug, Clone, Copy, Default)]
pub struct Channel {
    pub base_address: u16,
    pub base_count: u16,
    pub address: u16,
    pub count: u16,
    pub mode: u8,
    /// Top four bits of the 20-bit address, from the page register.
    pub page: u8,
}

impl Channel {
    pub fn auto_init(&self) -> bool {
        self.mode & 0x10 != 0
    }

    pub fn decrementing(&self) -> bool {
        self.mode & 0x20 != 0
    }

    /// 0 verify, 1 write (device to memory), 2 read (memory to device).
    pub fn transfer_type(&self) -> u8 {
        (self.mode >> 2) & 3
    }
}

#[derive(Debug, Clone)]
pub struct Dma {
    pub channels: [Channel; 4],
    command: u8,
    /// Bits 0-3: terminal count reached; bits 4-7: requests.
    status: u8,
    /// Bit n masks channel n.
    pub mask: u8,
    /// Software requests (request register).
    request: u8,
    /// The byte pointer flip-flop: false means the low byte is next.
    high_byte: bool,
    temp: u8,
}

impl Default for Dma {
    fn default() -> Self {
        Dma {
            channels: [Channel::default(); 4],
            command: 0,
            status: 0,
            mask: 0x0F,
            request: 0,
            high_byte: false,
            temp: 0,
        }
    }
}

impl Dma {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enabled(&self) -> bool {
        self.command & 0x04 == 0
    }

    /// Ports 00h-0Fh.
    pub fn write(&mut self, port: u8, value: u8) {
        match port {
            0x00..=0x07 => {
                let ch = &mut self.channels[(port >> 1) as usize];
                let shift = if self.high_byte { 8 } else { 0 };
                let keep = if self.high_byte { 0x00FF } else { 0xFF00 };
                let v = (value as u16) << shift;
                if port & 1 == 0 {
                    ch.base_address = (ch.base_address & keep) | v;
                    ch.address = ch.base_address;
                } else {
                    ch.base_count = (ch.base_count & keep) | v;
                    ch.count = ch.base_count;
                }
                self.high_byte = !self.high_byte;
            }
            0x08 => self.command = value,
            0x09 => {
                let bit = 1 << (value & 3);
                if value & 4 != 0 {
                    self.request |= bit;
                } else {
                    self.request &= !bit;
                }
            }
            0x0A => {
                let bit = 1 << (value & 3);
                if value & 4 != 0 {
                    self.mask |= bit;
                } else {
                    self.mask &= !bit;
                }
            }
            0x0B => self.channels[(value & 3) as usize].mode = value,
            0x0C => self.high_byte = false,
            0x0D => {
                // Master clear.
                self.command = 0;
                self.status = 0;
                self.request = 0;
                self.temp = 0;
                self.high_byte = false;
                self.mask = 0x0F;
            }
            0x0E => self.mask = 0,
            0x0F => self.mask = value & 0x0F,
            _ => {}
        }
    }

    pub fn read(&mut self, port: u8) -> u8 {
        match port {
            0x00..=0x07 => {
                let ch = &self.channels[(port >> 1) as usize];
                let v = if port & 1 == 0 { ch.address } else { ch.count };
                let byte = if self.high_byte { v >> 8 } else { v } as u8;
                self.high_byte = !self.high_byte;
                byte
            }
            0x08 => {
                let s = self.status | (self.request << 4);
                self.status &= 0xF0;
                s
            }
            0x0D => self.temp,
            _ => 0xFF,
        }
    }

    /// Page registers at 81h (channel 2), 82h (channel 3) and 83h
    /// (channels 0 and 1, which share it on the XT).
    pub fn write_page(&mut self, port: u8, value: u8) {
        let page = value & 0x0F;
        match port & 3 {
            1 => self.channels[2].page = page,
            2 => self.channels[3].page = page,
            3 => {
                self.channels[0].page = page;
                self.channels[1].page = page;
            }
            _ => {}
        }
    }

    /// Whether channel `n` would answer a DREQ now.
    pub fn ready(&self, n: usize) -> bool {
        self.enabled() && self.mask & (1 << n) == 0
    }

    /// Run one transfer on channel `n`, returning its 20-bit memory
    /// address and whether it reached terminal count (the TC pin the device
    /// sees). Updates address and count.
    pub fn transfer(&mut self, n: usize) -> (u32, bool) {
        let ch = &mut self.channels[n];
        let addr = (ch.page as u32) << 16 | ch.address as u32;
        ch.address = if ch.decrementing() {
            ch.address.wrapping_sub(1)
        } else {
            ch.address.wrapping_add(1)
        };
        let (count, wrapped) = ch.count.overflowing_sub(1);
        ch.count = count;
        if wrapped {
            self.status |= 1 << n;
            self.request &= !(1 << n);
            if ch.auto_init() {
                ch.address = ch.base_address;
                ch.count = ch.base_count;
            } else {
                self.mask |= 1 << n;
            }
        }
        (addr, wrapped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_read_back_through_the_flip_flop() {
        let mut d = Dma::new();
        d.write(0x0C, 0);
        d.write(0x02, 0x34);
        d.write(0x02, 0x12);
        d.write(0x03, 0xCD);
        d.write(0x03, 0xAB);
        d.write(0x0C, 0);
        assert_eq!([d.read(0x02), d.read(0x02)], [0x34, 0x12]);
        assert_eq!([d.read(0x03), d.read(0x03)], [0xCD, 0xAB]);
    }

    #[test]
    fn terminal_count_sets_status_and_auto_init_reloads() {
        let mut d = Dma::new();
        d.write(0x0B, 0x58); // channel 0, read, auto-init
        d.write(0x00, 0x00);
        d.write(0x00, 0x00);
        d.write(0x01, 0x01); // two transfers
        d.write(0x01, 0x00);
        d.write(0x0A, 0x00); // unmask
        assert!(d.ready(0));
        assert_eq!(d.transfer(0), (0, false));
        assert_eq!(d.read(0x08) & 1, 0);
        assert_eq!(d.transfer(0), (1, true));
        assert_eq!(d.read(0x08) & 1, 1);
        assert_eq!(d.read(0x08) & 1, 0, "reading clears it");
        assert_eq!(d.channels[0].count, 1);
        assert!(d.ready(0));
    }
}
