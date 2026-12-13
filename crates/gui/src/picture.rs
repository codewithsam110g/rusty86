//! A CGA graphics screen as an image the window can draw.

use rusty86_machine::cga::{GraphicsScreen, PALETTE};

/// The size the window draws a graphics screen at: 640x400, so 320x200
/// pixels are doubled both ways and 640x200 pixels are doubled down.
pub const WIDTH: usize = 640;
pub const HEIGHT: usize = 400;

/// The picture as 4-byte pixels in blue, green, red, alpha order, each
/// screen pixel repeated to fill [`WIDTH`] x [`HEIGHT`] as nearly as whole
/// steps allow. Returns the width, the height and the bytes. A screen with
/// video turned off is black.
pub fn bgra(g: &GraphicsScreen) -> (usize, usize, Vec<u8>) {
    let sx = (WIDTH / g.width.max(1)).max(1);
    let sy = (HEIGHT / g.height.max(1)).max(1);
    let (w, h) = (g.width * sx, g.height * sy);
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..g.height {
        let line = out.len();
        for &p in &g.pixels[y * g.width..(y + 1) * g.width] {
            let c = if g.enabled {
                PALETTE[p as usize & 15]
            } else {
                0
            };
            let px = [c as u8, (c >> 8) as u8, (c >> 16) as u8, 0xFF];
            for _ in 0..sx {
                out.extend_from_slice(&px);
            }
        }
        for _ in 1..sy {
            out.extend_from_within(line..line + w * 4);
        }
    }
    (w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: usize, height: usize, enabled: bool) -> GraphicsScreen {
        let mut pixels = vec![0; width * height];
        pixels[0] = 4; // red
        pixels[1] = 15; // white
        GraphicsScreen {
            width,
            height,
            pixels,
            border: 0,
            enabled,
        }
    }

    #[test]
    fn a_320_screen_is_doubled_both_ways() {
        let (w, h, b) = bgra(&screen(320, 200, true));
        assert_eq!((w, h, b.len()), (640, 400, 640 * 400 * 4));
        let red = [0x00, 0x00, 0xAA, 0xFF];
        let white = [0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(&b[0..4], &red);
        assert_eq!(&b[4..8], &red);
        assert_eq!(&b[8..12], &white);
        assert_eq!(&b[640 * 4..640 * 4 + 4], &red);
        assert_eq!(&b[640 * 8..640 * 8 + 4], &[0, 0, 0, 0xFF]);
    }

    #[test]
    fn a_640_screen_is_doubled_down_only_and_blank_when_off() {
        let (w, h, b) = bgra(&screen(640, 200, true));
        assert_eq!((w, h), (640, 400));
        assert_eq!(&b[4..8], &[0xFF, 0xFF, 0xFF, 0xFF]);
        let (_, _, b) = bgra(&screen(640, 200, false));
        assert!(b.chunks(4).all(|p| p == [0, 0, 0, 0xFF]));
    }
}
