//! A CGA text screen as rows of same-coloured runs, ready to draw.

use rusty86_machine::cga::{PALETTE, TextScreen, cp437};

/// Characters that share colours, drawn together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    /// Colours as 0xRRGGBB.
    pub foreground: u32,
    pub background: u32,
}

/// Frames the cursor stays on or off for, and characters twice as long, as
/// the 6845 and the CGA's blink counter time them.
const CURSOR_FRAMES: u64 = 8;
const BLINK_FRAMES: u64 = 16;

/// Lay out `screen` as it looks on frame `frame` (which sets the blink
/// phases). Each row is one or more runs.
pub fn rows(screen: &TextScreen, frame: u64) -> Vec<Vec<Run>> {
    let cursor_on = (frame / CURSOR_FRAMES).is_multiple_of(2);
    let blink_on = (frame / BLINK_FRAMES).is_multiple_of(2);
    (0..screen.rows)
        .map(|row| {
            let mut runs: Vec<Run> = Vec::new();
            for col in 0..screen.columns {
                let (ch, attr) = screen.cells[row * screen.columns + col];
                let (mut fg, mut bg) = if !screen.enabled {
                    (0, 0)
                } else if screen.blink {
                    let fg = if attr & 0x80 != 0 && !blink_on {
                        attr >> 4 & 7
                    } else {
                        attr & 0x0F
                    };
                    (fg, attr >> 4 & 7)
                } else {
                    (attr & 0x0F, attr >> 4)
                };
                // A cursor that reaches the bottom of the cell shows as a
                // block of the character's colour there; drawn here as the
                // cell in reverse.
                if screen.enabled
                    && cursor_on
                    && screen.cursor == Some((row, col))
                    && screen.cursor_lines.0 <= screen.cursor_lines.1
                {
                    std::mem::swap(&mut fg, &mut bg);
                    if fg == bg {
                        fg = 7;
                    }
                }
                let c = if screen.enabled { cp437(ch) } else { ' ' };
                // Keep the grid even: show NUL and the non-breaking space
                // as plain spaces.
                let c = if c == '\u{a0}' { ' ' } else { c };
                let (foreground, background) = (PALETTE[fg as usize], PALETTE[bg as usize]);
                match runs.last_mut() {
                    Some(r) if r.foreground == foreground && r.background == background => {
                        r.text.push(c)
                    }
                    _ => runs.push(Run {
                        text: c.to_string(),
                        foreground,
                        background,
                    }),
                }
            }
            runs
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(cells: &[(u8, u8)]) -> TextScreen {
        let mut all = vec![(b' ', 0x07); 80 * 25];
        all[..cells.len()].copy_from_slice(cells);
        TextScreen {
            columns: 80,
            rows: 25,
            cells: all,
            cursor: None,
            cursor_lines: (6, 7),
            blink: true,
            enabled: true,
        }
    }

    #[test]
    fn runs_split_where_colours_change() {
        let s = screen(&[(b'A', 0x1E), (b'B', 0x1E), (b'C', 0x07)]);
        let r = rows(&s, 0);
        assert_eq!(r.len(), 25);
        assert_eq!(r[0][0].text, "AB");
        assert_eq!(
            (r[0][0].foreground, r[0][0].background),
            (0xFFFF55, 0x0000AA)
        );
        assert_eq!(r[0][1].text.chars().count(), 78);
        assert_eq!(r[0][1].foreground, 0xAAAAAA);
    }

    #[test]
    fn bit_7_blinks_or_brightens_the_background() {
        let mut s = screen(&[(b'X', 0x9F)]);
        assert_eq!(rows(&s, 0)[0][0].foreground, 0xFFFFFF);
        assert_eq!(rows(&s, BLINK_FRAMES)[0][0].foreground, 0x0000AA);
        s.blink = false;
        assert_eq!(rows(&s, BLINK_FRAMES)[0][0].background, 0x5555FF);
    }

    #[test]
    fn the_cursor_blinks() {
        let mut s = screen(&[]);
        s.cursor = Some((0, 2));
        assert_eq!(rows(&s, 0)[0][1].background, 0xAAAAAA);
        assert_eq!(rows(&s, CURSOR_FRAMES)[0].len(), 1);
    }
}
