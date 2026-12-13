//! The IBM Color Graphics Adapter: 16 KB of video memory at B8000h, the
//! 6845 CRT controller at 3D4h/3D5h, and the mode, colour and status
//! registers.
//!
//! The beam position comes from the CPU clock count: the CGA's 14.318 MHz
//! dot clock is three CPU clocks' worth, each scan line is 912 dots and a
//! frame 262 lines.

pub const MEMORY: usize = 0x4000;

const DOTS_PER_LINE: u64 = 912;
const LINES: u64 = 262;
const DOTS_PER_CLOCK: u64 = 3;
const ACTIVE_DOTS: u64 = 640;
const ACTIVE_LINES: u64 = 200;
/// Vertical sync starts after this many lines and lasts 16.
const VSYNC_LINE: u64 = 224;

#[derive(Debug, Clone)]
pub struct Cga {
    pub memory: Vec<u8>,
    pub crtc: [u8; 18],
    index: u8,
    pub mode: u8,
    pub colour: u8,
}

impl Default for Cga {
    fn default() -> Self {
        Cga {
            memory: vec![0; MEMORY],
            crtc: [0; 18],
            index: 0,
            mode: 0,
            colour: 0,
        }
    }
}

impl Cga {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ports 3D0h-3DFh; `reg` is the low four bits.
    pub fn write(&mut self, reg: u8, value: u8) {
        match reg {
            0x0 | 0x2 | 0x4 | 0x6 => self.index = value & 0x1F,
            0x1 | 0x3 | 0x5 | 0x7 => {
                if let Some(r) = self.crtc.get_mut(self.index as usize) {
                    *r = value;
                }
            }
            0x8 => self.mode = value,
            0x9 => self.colour = value,
            _ => {}
        }
    }

    pub fn read(&mut self, reg: u8, now: u64) -> u8 {
        match reg {
            // Only the cursor and start address registers (12-17) read back.
            0x1 | 0x3 | 0x5 | 0x7 => match self.index {
                12..=17 => self.crtc[self.index as usize],
                _ => 0,
            },
            0xA => self.status(now),
            _ => 0xFF,
        }
    }

    /// Bit 0: the beam is outside the displayed area, so memory can be
    /// touched without snow. Bit 3: vertical retrace.
    fn status(&self, now: u64) -> u8 {
        let dot = (now * DOTS_PER_CLOCK) % (DOTS_PER_LINE * LINES);
        let line = dot / DOTS_PER_LINE;
        let col = dot % DOTS_PER_LINE;
        let mut s = 0xF0;
        if line >= ACTIVE_LINES || col >= ACTIVE_DOTS {
            s |= 0x01;
        }
        if (VSYNC_LINE..VSYNC_LINE + 16).contains(&line) {
            s |= 0x08;
        }
        s
    }

    /// The text screen as lines of characters, using the start address and
    /// width the BIOS set: 80 or 40 columns by 25 rows.
    pub fn text(&self) -> Vec<String> {
        let cols = if self.mode & 0x01 != 0 { 80 } else { 40 };
        let start = ((self.crtc[12] as usize) << 8 | self.crtc[13] as usize) * 2;
        (0..25)
            .map(|row| {
                (0..cols)
                    .map(|col| {
                        let b = self.memory[(start + (row * cols + col) * 2) % MEMORY];
                        cp437(b)
                    })
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }
}

/// A code page 437 character as Unicode, for showing text screens.
pub fn cp437(b: u8) -> char {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»\
░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀\
αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    const LOW: &str = " ☺☻♥♦♣♠•◘○◙♂♀♪♫☼►◄↕‼¶§▬↨↑↓→←∟↔▲▼";
    match b {
        0x00..=0x1F => LOW.chars().nth(b as usize).unwrap_or(' '),
        0x7F => '⌂',
        0x80..=0xFF => HIGH.chars().nth((b - 0x80) as usize).unwrap_or(' '),
        _ => b as char,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_shows_retrace_once_a_frame() {
        let c = Cga::new();
        let frame = DOTS_PER_LINE * LINES / DOTS_PER_CLOCK;
        let retrace = (0..frame).filter(|&t| c.status(t) & 0x08 != 0).count() as u64;
        assert_eq!(retrace, 16 * DOTS_PER_LINE / DOTS_PER_CLOCK);
        assert_eq!(c.status(0) & 0x01, 0);
        assert_eq!(c.status(ACTIVE_DOTS / DOTS_PER_CLOCK + 1) & 0x01, 1);
    }

    #[test]
    fn text_reads_characters_from_the_start_address() {
        let mut c = Cga::new();
        c.mode = 0x01;
        c.memory[0] = b'H';
        c.memory[2] = b'i';
        c.memory[160] = 0xC9;
        let t = c.text();
        assert_eq!(t[0], "Hi");
        assert_eq!(t[1], "╔");
        assert_eq!(cp437(0xFF), '\u{a0}');
        assert_eq!(cp437(0xB0), '░');
    }
}
