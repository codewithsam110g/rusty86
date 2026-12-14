//! Keys as the XT keyboard sends them: scan code set 1, with 80h added for
//! a release.

/// The scan code of a key, by the name the window system gives it.
pub fn scan_code(key: &str) -> Option<u8> {
    let code = match key {
        "escape" => 0x01,
        "1" | "!" => 0x02,
        "2" | "@" => 0x03,
        "3" | "#" => 0x04,
        "4" | "$" => 0x05,
        "5" | "%" => 0x06,
        "6" | "^" => 0x07,
        "7" | "&" => 0x08,
        "8" | "*" => 0x09,
        "9" | "(" => 0x0A,
        "0" | ")" => 0x0B,
        "-" | "_" => 0x0C,
        "=" | "+" => 0x0D,
        "backspace" => 0x0E,
        "tab" => 0x0F,
        "q" => 0x10,
        "w" => 0x11,
        "e" => 0x12,
        "r" => 0x13,
        "t" => 0x14,
        "y" => 0x15,
        "u" => 0x16,
        "i" => 0x17,
        "o" => 0x18,
        "p" => 0x19,
        "[" | "{" => 0x1A,
        "]" | "}" => 0x1B,
        "enter" => 0x1C,
        "a" => 0x1E,
        "s" => 0x1F,
        "d" => 0x20,
        "f" => 0x21,
        "g" => 0x22,
        "h" => 0x23,
        "j" => 0x24,
        "k" => 0x25,
        "l" => 0x26,
        ";" | ":" => 0x27,
        "'" | "\"" => 0x28,
        "`" | "~" => 0x29,
        "\\" | "|" => 0x2B,
        "z" => 0x2C,
        "x" => 0x2D,
        "c" => 0x2E,
        "v" => 0x2F,
        "b" => 0x30,
        "n" => 0x31,
        "m" => 0x32,
        "," | "<" => 0x33,
        "." | ">" => 0x34,
        "/" | "?" => 0x35,
        "space" | " " => 0x39,
        "capslock" => 0x3A,
        "f1" => 0x3B,
        "f2" => 0x3C,
        "f3" => 0x3D,
        "f4" => 0x3E,
        "f5" => 0x3F,
        "f6" => 0x40,
        "f7" => 0x41,
        "f8" => 0x42,
        "f9" => 0x43,
        "f10" => 0x44,
        "numlock" => 0x45,
        "scrolllock" => 0x46,
        "home" => 0x47,
        "up" => 0x48,
        "pageup" => 0x49,
        "left" => 0x4B,
        "right" => 0x4D,
        "end" => 0x4F,
        "down" => 0x50,
        "pagedown" => 0x51,
        "insert" => 0x52,
        "delete" => 0x53,
        _ => return None,
    };
    Some(code)
}

/// The modifier keys, which the window reports as a set rather than as
/// presses.
pub const SHIFT: u8 = 0x2A;
pub const CONTROL: u8 = 0x1D;
pub const ALT: u8 = 0x38;

/// Make and break codes to go from one set of held modifiers to another:
/// (shift, control, alt).
pub fn modifier_changes(from: (bool, bool, bool), to: (bool, bool, bool)) -> Vec<u8> {
    let mut out = Vec::new();
    for (was, now, code) in [
        (from.0, to.0, SHIFT),
        (from.1, to.1, CONTROL),
        (from.2, to.2, ALT),
    ] {
        if now && !was {
            out.push(code);
        } else if was && !now {
            out.push(code | 0x80);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_set_1() {
        assert_eq!(scan_code("a"), Some(0x1E));
        assert_eq!(scan_code("enter"), Some(0x1C));
        assert_eq!(scan_code("!"), scan_code("1"));
        assert_eq!(scan_code("f10"), Some(0x44));
        assert_eq!(scan_code("f13"), None);
    }

    #[test]
    fn modifiers_press_and_release() {
        assert_eq!(
            modifier_changes((false, false, false), (true, true, false)),
            vec![0x2A, 0x1D]
        );
        assert_eq!(
            modifier_changes((true, true, false), (false, true, true)),
            vec![0xAA, 0x38]
        );
    }
}
