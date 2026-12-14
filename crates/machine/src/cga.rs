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
/// CPU clocks in one frame (about 59.92 a second).
pub const FRAME_CLOCKS: u64 = DOTS_PER_LINE * LINES / DOTS_PER_CLOCK;

/// The 16 colours of the CGA's RGBI output, as 0xRRGGBB. Colour 6 is brown:
/// the IBM monitor halves its green.
pub const PALETTE: [u32; 16] = [
    0x000000, 0x0000AA, 0x00AA00, 0x00AAAA, 0xAA0000, 0xAA00AA, 0xAA5500, 0xAAAAAA, 0x555555,
    0x5555FF, 0x55FF55, 0x55FFFF, 0xFF5555, 0xFF55FF, 0xFFFF55, 0xFFFFFF,
];

/// A text mode screen as the card would show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextScreen {
    pub columns: usize,
    pub rows: usize,
    /// Character and attribute of each cell, row by row.
    pub cells: Vec<(u8, u8)>,
    /// Row and column of the cursor, if it is on the screen and not turned
    /// off.
    pub cursor: Option<(usize, usize)>,
    /// First and last scan line of the cursor, 0 to 7.
    pub cursor_lines: (u8, u8),
    /// Attribute bit 7 blinks the character (rather than brightening the
    /// background).
    pub blink: bool,
    /// The mode register's video enable: when clear the screen is blank.
    pub enabled: bool,
}

/// A graphics mode screen as the card would show it: one colour number
/// (an index into [`PALETTE`]) for each pixel, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsScreen {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    /// The border colour around the picture.
    pub border: u8,
    /// The mode register's video enable: when clear the screen is blank.
    pub enabled: bool,
}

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

    /// Where the beam is at CPU clock `now`: scan line (0 to 261) and dot
    /// (0 to 911) of the frame. The picture is lines 0 to 199 and dots 0 to
    /// 639; vertical retrace is lines 224 to 239.
    /// Wait states for a CPU access to video memory whose read or write
    /// command starts (T2) on clock `now`.
    ///
    /// The card holds I/O CH RDY low until its 16-dot character cycle
    /// comes round: the access waits for the next rising edge of Q1 and
    /// then of RAS. The dots to wait depend on where in that cycle the
    /// access lands, and the CPU waits a third as many clocks, rounded up:
    /// 3 at the least, 8 at the most and 5.8 on average. The CPU's clock is
    /// three dots, so successive clocks land on every one of the 16 places.
    /// Here dot 0 of the cycle is dot 0 of the beam; on a real PC the two
    /// cycles keep whatever relation they had at power on.
    ///
    /// Source: "Exploring CGA Wait States", the MartyPC blog (May 2023),
    /// from logic analyser traces of a 5150 with a CGA.
    pub fn wait_states(now: u64) -> u32 {
        const DOTS_TO_WAIT: [u64; 16] = [
            14, 13, 12, 11, 10, 9, 24, 23, 22, 21, 20, 19, 18, 17, 16, 15,
        ];
        let place = (now * DOTS_PER_CLOCK) % 16;
        DOTS_TO_WAIT[place as usize].div_ceil(DOTS_PER_CLOCK) as u32
    }

    pub fn beam(now: u64) -> (u16, u16) {
        let dot = (now * DOTS_PER_CLOCK) % (DOTS_PER_LINE * LINES);
        ((dot / DOTS_PER_LINE) as u16, (dot % DOTS_PER_LINE) as u16)
    }

    /// Bit 0: the beam is outside the displayed area, so memory can be
    /// touched without snow. Bit 3: vertical retrace.
    pub fn status(&self, now: u64) -> u8 {
        let (line, col) = Self::beam(now);
        let (line, col) = (line as u64, col as u64);
        let mut s = 0xF0;
        if line >= ACTIVE_LINES || col >= ACTIVE_DOTS {
            s |= 0x01;
        }
        if (VSYNC_LINE..VSYNC_LINE + 16).contains(&line) {
            s |= 0x08;
        }
        s
    }

    /// A graphics mode (320x200 or 640x200) rather than text.
    pub fn graphics(&self) -> bool {
        self.mode & 0x02 != 0
    }

    fn columns(&self) -> usize {
        if self.mode & 0x01 != 0 { 80 } else { 40 }
    }

    fn start(&self) -> usize {
        (self.crtc[12] as usize) << 8 | self.crtc[13] as usize
    }

    /// The text screen with its attributes and cursor.
    pub fn text_screen(&self) -> TextScreen {
        let columns = self.columns();
        let rows = 25;
        let start = self.start();
        let cells = (0..rows * columns)
            .map(|i| {
                let at = (start + i) * 2;
                (self.memory[at % MEMORY], self.memory[(at + 1) % MEMORY])
            })
            .collect();
        // Register 10's bits 5 and 6 at 01 turn the cursor off.
        let shown = self.crtc[10] & 0x60 != 0x20;
        let at =
            ((self.crtc[14] as usize) << 8 | self.crtc[15] as usize).wrapping_sub(start) & 0x3FFF;
        let cursor = (shown && at < rows * columns).then(|| (at / columns, at % columns));
        TextScreen {
            columns,
            rows,
            cells,
            cursor,
            cursor_lines: (self.crtc[10] & 0x1F, self.crtc[11] & 0x1F),
            blink: self.mode & 0x20 != 0,
            enabled: self.mode & 0x08 != 0,
        }
    }

    /// The colours a 320x200 pixel value of 0 to 3 shows. 0 is the colour
    /// register's low four bits. The colour register's bit 5 picks green,
    /// red and brown or cyan, magenta and white; with the mode register's
    /// black-and-white bit set the card gives cyan, red and white. Bit 4
    /// brightens the three.
    fn four_colours(&self) -> [u8; 4] {
        let bright = (self.colour >> 1) & 0x08;
        let [a, b, c] = if self.mode & 0x04 != 0 {
            [3, 4, 7]
        } else if self.colour & 0x20 != 0 {
            [3, 5, 7]
        } else {
            [2, 4, 6]
        };
        [self.colour & 0x0F, a | bright, b | bright, c | bright]
    }

    /// The graphics screen. Each character row of the 6845 is
    /// `crtc[9] + 1` scan lines; the card fetches two bytes for each
    /// character from the address the 6845 gives, with the scan line's
    /// lowest bit choosing the second 8 KB. 640x200 shows black and the
    /// colour register's colour; 320x200 shows two bits a pixel.
    pub fn graphics_screen(&self) -> GraphicsScreen {
        let chars = match self.crtc[1] as usize {
            0 => 40,
            n => n,
        };
        let rows = match self.crtc[6] as usize {
            0 => 100,
            n => n,
        };
        let lines = self.crtc[9] as usize % 32 + 1;
        let high = self.mode & 0x10 != 0;
        // A character's two bytes are 16 pixels at 640 wide, 8 at 320.
        let width = if high { chars * 16 } else { chars * 8 };
        let height = rows * lines;
        let start = self.start();
        let colours = self.four_colours();
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            let row = y / lines;
            let bank = ((y % lines) & 1) << 13;
            for c in 0..chars {
                let ma = start + row * chars + c;
                for k in 0..2 {
                    let at = ((ma * 2 + k) & 0x1FFF) | bank;
                    let byte = self.memory[at];
                    if high {
                        for bit in (0..8).rev() {
                            let on = (byte >> bit) & 1 != 0;
                            pixels.push(if on { self.colour & 0x0F } else { 0 });
                        }
                    } else {
                        for pair in (0..4).rev() {
                            pixels.push(colours[((byte >> (pair * 2)) & 3) as usize]);
                        }
                    }
                }
            }
        }
        GraphicsScreen {
            width,
            height,
            pixels,
            border: if high { 0 } else { self.colour & 0x0F },
            enabled: self.mode & 0x08 != 0,
        }
    }

    /// The text screen as lines of characters, using the start address and
    /// width the BIOS set: 80 or 40 columns by 25 rows.
    pub fn text(&self) -> Vec<String> {
        let cols = self.columns();
        let start = self.start() * 2;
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

    #[test]
    fn memory_waits_go_round_every_place_in_the_character_cycle() {
        let waits: Vec<u32> = (0..16).map(Cga::wait_states).collect();
        assert_eq!(waits.iter().sum::<u32>(), 93);
        assert_eq!(*waits.iter().min().unwrap(), 3);
        assert_eq!(*waits.iter().max().unwrap(), 8);
        assert_eq!(Cga::wait_states(16), waits[0]);
    }

    #[test]
    fn graphics_at_320_interleave_the_lines_and_use_the_palette() {
        let mut c = Cga::new();
        c.mode = 0x0A; // graphics, video on
        c.crtc[1] = 40;
        c.crtc[6] = 100;
        c.crtc[9] = 1;
        c.colour = 0x01; // blue background, green, red, brown
        c.memory[0] = 0b00_01_10_11;
        c.memory[0x2000] = 0b11_00_00_00; // line 1
        c.memory[80] = 0b01_00_00_00; // line 2
        let g = c.graphics_screen();
        assert_eq!((g.width, g.height), (320, 200));
        assert_eq!(&g.pixels[..4], &[1, 2, 4, 6]);
        assert_eq!(g.pixels[320], 6);
        assert_eq!(g.pixels[640], 2);
        assert_eq!(g.border, 1);
        c.colour = 0x30; // the bright cyan, magenta and white palette
        assert_eq!(&c.graphics_screen().pixels[..4], &[0, 11, 13, 15]);
        c.mode |= 0x04; // black and white: cyan, red and white
        assert_eq!(&c.graphics_screen().pixels[..4], &[0, 11, 12, 15]);
    }

    #[test]
    fn graphics_at_640_use_one_bit_a_pixel_and_the_colour_register() {
        let mut c = Cga::new();
        c.mode = 0x1A;
        c.crtc[1] = 40;
        c.crtc[6] = 100;
        c.crtc[9] = 1;
        c.colour = 0x0E;
        c.memory[1] = 0x81;
        let g = c.graphics_screen();
        assert_eq!((g.width, g.height), (640, 200));
        assert_eq!(&g.pixels[8..16], &[14, 0, 0, 0, 0, 0, 0, 14]);
        assert_eq!(g.border, 0);
    }

    #[test]
    fn the_text_screen_has_attributes_and_the_cursor() {
        let mut c = Cga::new();
        c.mode = 0x29; // 80 columns, video on, blink
        c.crtc[13] = 80; // start at row 1
        c.memory[160] = b'A';
        c.memory[161] = 0x1E;
        c.crtc[14] = 0;
        c.crtc[15] = 80 + 81; // row 1, column 1
        c.crtc[10] = 6;
        c.crtc[11] = 7;
        let t = c.text_screen();
        assert_eq!((t.columns, t.rows), (80, 25));
        assert_eq!(t.cells[0], (b'A', 0x1E));
        assert_eq!(t.cursor, Some((1, 1)));
        assert_eq!(t.cursor_lines, (6, 7));
        assert!(t.blink && t.enabled);
        c.crtc[10] = 0x20;
        assert_eq!(c.text_screen().cursor, None);
    }
}
