//! An 8086 disassembler with NASM-style output.
//!
//! [`disassemble`] decodes one instruction, prefixes included, and writes
//! it the way NASM reads it: lower case, hex numbers as `0x..`, memory
//! operands in brackets with any segment override inside them, and a size
//! word (`byte`, `word`, `far`) only where no register gives the size.
//!
//! It decodes every first byte the 8086 accepts, including the aliases and
//! undocumented forms, and names them by what the 8086 does with them:
//! `60`-`6F` are the conditional jumps, `C0`/`C1`/`C8`/`C9` are returns,
//! `D0`-`D3` `/6` are `setmo`/`setmoc`, `D6` is `salc` and `0F` is
//! `pop cs`. Those few have no NASM spelling, so their text documents the
//! instruction rather than assembles.

use std::fmt::Write as _;

/// One decoded instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    /// Bytes used, prefixes included.
    pub len: usize,
    /// NASM-style text.
    pub text: String,
}

const REG8: [&str; 8] = ["al", "cl", "dl", "bl", "ah", "ch", "dh", "bh"];
const REG16: [&str; 8] = ["ax", "cx", "dx", "bx", "sp", "bp", "si", "di"];
const SEG: [&str; 4] = ["es", "cs", "ss", "ds"];
const ALU: [&str; 8] = ["add", "or", "adc", "sbb", "and", "sub", "xor", "cmp"];
const SHIFT: [&str; 8] = ["rol", "ror", "rcl", "rcr", "shl", "shr", "setmo", "sar"];
const JCC: [&str; 16] = [
    "jo", "jno", "jb", "jae", "jz", "jnz", "jbe", "ja", "js", "jns", "jp", "jnp", "jl", "jge",
    "jle", "jg",
];
const EA: [&str; 8] = ["bx+si", "bx+di", "bp+si", "bp+di", "si", "di", "bp", "bx"];

/// Runs out of bytes partway through an instruction.
struct Short;

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8, Short> {
        let b = *self.bytes.get(self.pos).ok_or(Short)?;
        self.pos += 1;
        Ok(b)
    }

    fn u16(&mut self) -> Result<u16, Short> {
        let lo = self.u8()? as u16;
        let hi = self.u8()? as u16;
        Ok(lo | hi << 8)
    }
}

/// A number the way NASM reads it: small ones in decimal, the rest in hex.
fn num(v: u16) -> String {
    if v < 10 {
        v.to_string()
    } else {
        format!("0x{v:x}")
    }
}

/// A signed displacement, with its sign: `+0x12`, `-0x4`.
fn disp(v: i16) -> String {
    if v < 0 {
        format!("-{}", num(v.unsigned_abs()))
    } else {
        format!("+{}", num(v as u16))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Byte,
    Word,
}

impl Size {
    fn of(op: u8) -> Size {
        if op & 1 == 0 { Size::Byte } else { Size::Word }
    }

    fn reg(self, r: u8) -> &'static str {
        match self {
            Size::Byte => REG8[r as usize & 7],
            Size::Word => REG16[r as usize & 7],
        }
    }

    fn word(self) -> &'static str {
        match self {
            Size::Byte => "byte",
            Size::Word => "word",
        }
    }
}

/// A decoded ModRM byte with its displacement.
struct ModRm {
    md: u8,
    reg: u8,
    rm: u8,
    /// The memory operand without size, e.g. `[es:bx+si+0x4]`.
    mem: String,
}

impl ModRm {
    fn is_reg(&self) -> bool {
        self.md == 3
    }

    /// The r/m operand: a register, or memory with `size` in front when
    /// `sized` is set.
    fn rm(&self, size: Size, sized: bool) -> String {
        if self.is_reg() {
            size.reg(self.rm).to_string()
        } else if sized {
            format!("{} {}", size.word(), self.mem)
        } else {
            self.mem.clone()
        }
    }
}

struct Decoder<'a> {
    r: Reader<'a>,
    ip: u16,
    /// The segment override in force (the last segment prefix).
    seg: Option<u8>,
    /// Whether a memory operand used the override.
    seg_used: bool,
}

impl Decoder<'_> {
    fn modrm(&mut self) -> Result<ModRm, Short> {
        let b = self.r.u8()?;
        let md = b >> 6;
        let reg = (b >> 3) & 7;
        let rm = b & 7;
        let mut mem = String::from("[");
        if md != 3 {
            if let Some(s) = self.seg {
                mem.push_str(SEG[s as usize]);
                mem.push(':');
                self.seg_used = true;
            }
            match (md, rm) {
                (0, 6) => mem.push_str(&num(self.r.u16()?)),
                (0, _) => mem.push_str(EA[rm as usize]),
                (1, _) => {
                    let d = self.r.u8()? as i8 as i16;
                    mem.push_str(EA[rm as usize]);
                    if d != 0 {
                        mem.push_str(&disp(d));
                    }
                }
                _ => {
                    let d = self.r.u16()? as i16;
                    mem.push_str(EA[rm as usize]);
                    if d != 0 {
                        mem.push_str(&disp(d));
                    }
                }
            }
        }
        mem.push(']');
        Ok(ModRm { md, reg, rm, mem })
    }

    /// A direct address operand, `[seg:0x1234]`.
    fn moffs(&mut self) -> Result<String, Short> {
        let a = self.r.u16()?;
        let mut s = String::from("[");
        if let Some(sg) = self.seg {
            s.push_str(SEG[sg as usize]);
            s.push(':');
            self.seg_used = true;
        }
        s.push_str(&num(a));
        s.push(']');
        Ok(s)
    }

    fn imm(&mut self, size: Size) -> Result<String, Short> {
        Ok(match size {
            Size::Byte => num(self.r.u8()? as u16),
            Size::Word => num(self.r.u16()?),
        })
    }

    /// The target of a relative jump, from the end of the instruction.
    fn rel8(&mut self) -> Result<String, Short> {
        let d = self.r.u8()? as i8 as u16;
        let end = self.ip.wrapping_add(self.r.pos as u16);
        Ok(num(end.wrapping_add(d)))
    }

    fn rel16(&mut self) -> Result<String, Short> {
        let d = self.r.u16()?;
        let end = self.ip.wrapping_add(self.r.pos as u16);
        Ok(num(end.wrapping_add(d)))
    }

    fn far_ptr(&mut self) -> Result<String, Short> {
        let off = self.r.u16()?;
        let seg = self.r.u16()?;
        Ok(format!("{}:{}", num(seg), num(off)))
    }

    /// Decode the instruction after the prefixes. `rep` is the repeat
    /// prefix (0xF2 or 0xF3) if any; returns the text and whether the
    /// instruction used it.
    fn body(&mut self, op: u8, rep: Option<u8>) -> Result<(String, bool), Short> {
        let w = Size::of(op);
        let t = match op {
            0x00..=0x3F if op & 7 < 6 => {
                let alu = ALU[(op >> 3) as usize];
                match op & 7 {
                    0 | 1 => {
                        let m = self.modrm()?;
                        format!("{alu} {},{}", m.rm(w, false), w.reg(m.reg))
                    }
                    2 | 3 => {
                        let m = self.modrm()?;
                        format!("{alu} {},{}", w.reg(m.reg), m.rm(w, false))
                    }
                    _ => format!("{alu} {},{}", w.reg(0), self.imm(w)?),
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E => format!("push {}", SEG[(op >> 3) as usize]),
            0x07 | 0x0F | 0x17 | 0x1F => format!("pop {}", SEG[(op >> 3) as usize]),
            0x27 => "daa".into(),
            0x2F => "das".into(),
            0x37 => "aaa".into(),
            0x3F => "aas".into(),
            0x40..=0x47 => format!("inc {}", REG16[(op & 7) as usize]),
            0x48..=0x4F => format!("dec {}", REG16[(op & 7) as usize]),
            0x50..=0x57 => format!("push {}", REG16[(op & 7) as usize]),
            0x58..=0x5F => format!("pop {}", REG16[(op & 7) as usize]),
            // 60-6F repeat the conditional jumps on the 8086.
            0x60..=0x7F => format!("{} {}", JCC[(op & 15) as usize], self.rel8()?),
            0x80..=0x83 => {
                let m = self.modrm()?;
                let imm = match op {
                    0x81 => num(self.r.u16()?),
                    0x83 => num(self.r.u8()? as i8 as u16),
                    _ => num(self.r.u8()? as u16),
                };
                format!("{} {},{imm}", ALU[m.reg as usize], m.rm(w, true))
            }
            0x84 | 0x85 => {
                let m = self.modrm()?;
                format!("test {},{}", m.rm(w, false), w.reg(m.reg))
            }
            0x86 | 0x87 => {
                let m = self.modrm()?;
                format!("xchg {},{}", w.reg(m.reg), m.rm(w, false))
            }
            0x88 | 0x89 => {
                let m = self.modrm()?;
                format!("mov {},{}", m.rm(w, false), w.reg(m.reg))
            }
            0x8A | 0x8B => {
                let m = self.modrm()?;
                format!("mov {},{}", w.reg(m.reg), m.rm(w, false))
            }
            // Segment registers take two bits of reg; 4-7 repeat 0-3.
            0x8C => {
                let m = self.modrm()?;
                format!(
                    "mov {},{}",
                    m.rm(Size::Word, false),
                    SEG[(m.reg & 3) as usize]
                )
            }
            0x8D => {
                let m = self.modrm()?;
                format!("lea {},{}", REG16[m.reg as usize], m.rm(Size::Word, false))
            }
            0x8E => {
                let m = self.modrm()?;
                format!(
                    "mov {},{}",
                    SEG[(m.reg & 3) as usize],
                    m.rm(Size::Word, false)
                )
            }
            0x8F => {
                let m = self.modrm()?;
                format!("pop {}", m.rm(Size::Word, true))
            }
            0x90 => "nop".into(),
            0x91..=0x97 => format!("xchg ax,{}", REG16[(op & 7) as usize]),
            0x98 => "cbw".into(),
            0x99 => "cwd".into(),
            0x9A => format!("call {}", self.far_ptr()?),
            0x9B => "wait".into(),
            0x9C => "pushf".into(),
            0x9D => "popf".into(),
            0x9E => "sahf".into(),
            0x9F => "lahf".into(),
            0xA0 | 0xA1 => format!("mov {},{}", w.reg(0), self.moffs()?),
            0xA2 | 0xA3 => {
                let m = self.moffs()?;
                format!("mov {m},{}", w.reg(0))
            }
            0xA4..=0xA7 | 0xAA..=0xAF => return self.string_op(op, rep),
            0xA8 | 0xA9 => format!("test {},{}", w.reg(0), self.imm(w)?),
            0xB0..=0xB7 => format!("mov {},{}", REG8[(op & 7) as usize], self.imm(Size::Byte)?),
            0xB8..=0xBF => format!("mov {},{}", REG16[(op & 7) as usize], self.imm(Size::Word)?),
            // C0-C3 and C8-CB: bit 1 clear repeats the form with it set.
            0xC0 | 0xC2 => format!("ret {}", num(self.r.u16()?)),
            0xC1 | 0xC3 => "ret".into(),
            0xC8 | 0xCA => format!("retf {}", num(self.r.u16()?)),
            0xC9 | 0xCB => "retf".into(),
            0xC4 | 0xC5 => {
                let m = self.modrm()?;
                let name = if op == 0xC4 { "les" } else { "lds" };
                format!(
                    "{name} {},{}",
                    REG16[m.reg as usize],
                    m.rm(Size::Word, false)
                )
            }
            0xC6 | 0xC7 => {
                let m = self.modrm()?;
                let rm = m.rm(w, true);
                format!("mov {rm},{}", self.imm(w)?)
            }
            0xCC => "int3".into(),
            0xCD => format!("int {}", num(self.r.u8()? as u16)),
            0xCE => "into".into(),
            0xCF => "iret".into(),
            0xD0..=0xD3 => {
                let m = self.modrm()?;
                let by_cl = op & 2 != 0;
                let mut name = SHIFT[m.reg as usize].to_string();
                if m.reg == 6 && by_cl {
                    name.push('c');
                }
                let count = if by_cl { "cl" } else { "1" };
                format!("{name} {},{count}", m.rm(w, true))
            }
            0xD4 | 0xD5 => {
                let base = self.r.u8()?;
                let name = if op == 0xD4 { "aam" } else { "aad" };
                if base == 10 {
                    name.into()
                } else {
                    format!("{name} {}", num(base as u16))
                }
            }
            0xD6 => "salc".into(),
            0xD7 => {
                // XLAT reads [seg:bx+al]; NASM writes an override as a prefix.
                let s = self.seg.map(|s| {
                    self.seg_used = true;
                    SEG[s as usize]
                });
                match s {
                    Some(s) => format!("{s} xlatb"),
                    None => "xlatb".into(),
                }
            }
            0xD8..=0xDF => {
                let m = self.modrm()?;
                let code = (op & 7) << 3 | m.reg;
                format!("esc {},{}", num(code as u16), m.rm(Size::Word, false))
            }
            0xE0 => format!("loopne {}", self.rel8()?),
            0xE1 => format!("loope {}", self.rel8()?),
            0xE2 => format!("loop {}", self.rel8()?),
            0xE3 => format!("jcxz {}", self.rel8()?),
            0xE4 | 0xE5 => format!("in {},{}", w.reg(0), num(self.r.u8()? as u16)),
            0xE6 | 0xE7 => format!("out {},{}", num(self.r.u8()? as u16), w.reg(0)),
            0xE8 => format!("call {}", self.rel16()?),
            0xE9 => format!("jmp near {}", self.rel16()?),
            0xEA => format!("jmp {}", self.far_ptr()?),
            0xEB => format!("jmp short {}", self.rel8()?),
            0xEC | 0xED => format!("in {},dx", w.reg(0)),
            0xEE | 0xEF => format!("out dx,{}", w.reg(0)),
            0xF4 => "hlt".into(),
            0xF5 => "cmc".into(),
            0xF6 | 0xF7 => {
                let m = self.modrm()?;
                let rm = m.rm(w, true);
                match m.reg {
                    // reg 1 repeats TEST.
                    0 | 1 => format!("test {rm},{}", self.imm(w)?),
                    2 => format!("not {rm}"),
                    3 => format!("neg {rm}"),
                    4 => format!("mul {rm}"),
                    5 => format!("imul {rm}"),
                    6 => format!("div {rm}"),
                    _ => format!("idiv {rm}"),
                }
            }
            0xF8 => "clc".into(),
            0xF9 => "stc".into(),
            0xFA => "cli".into(),
            0xFB => "sti".into(),
            0xFC => "cld".into(),
            0xFD => "std".into(),
            0xFE | 0xFF => {
                let m = self.modrm()?;
                // FE runs the FF routines on a byte operand.
                match m.reg {
                    0 => format!("inc {}", m.rm(w, true)),
                    1 => format!("dec {}", m.rm(w, true)),
                    2 => format!("call {}", m.rm(w, true)),
                    3 => format!("call far {}", m.mem),
                    4 => format!("jmp {}", m.rm(w, true)),
                    5 => format!("jmp far {}", m.mem),
                    // reg 7 repeats PUSH.
                    _ => format!("push {}", m.rm(w, true)),
                }
            }
            // Prefixes are taken before `body` is called.
            0x26 | 0x2E | 0x36 | 0x3E | 0xF0..=0xF3 => unreachable!(),
            _ => unreachable!("every first byte is covered"),
        };
        Ok((t, false))
    }

    fn string_op(&mut self, op: u8, rep: Option<u8>) -> Result<(String, bool), Short> {
        let (base, compares) = match op & !1 {
            0xA4 => ("movs", false),
            0xA6 => ("cmps", true),
            0xAA => ("stos", false),
            0xAC => ("lods", false),
            _ => ("scas", true),
        };
        let mut t = String::new();
        // STOS and SCAS write or read ES:DI only; the others read the
        // overridable DS:SI.
        if let Some(s) = self.seg
            && !matches!(base, "stos" | "scas")
        {
            self.seg_used = true;
            let _ = write!(t, "{} ", SEG[s as usize]);
        }
        let used = match rep {
            Some(0xF2) => {
                t.push_str("repne ");
                true
            }
            Some(_) => {
                t.push_str(if compares { "repe " } else { "rep " });
                true
            }
            None => false,
        };
        t.push_str(base);
        t.push(if op & 1 == 0 { 'b' } else { 'w' });
        Ok((t, used))
    }
}

/// Decode the instruction at the start of `bytes`, which sits at offset
/// `ip` (for jump targets). If `bytes` ends partway through it, the result
/// is a `db` line for the first byte.
pub fn disassemble(bytes: &[u8], ip: u16) -> Instruction {
    decode(bytes, ip).unwrap_or_else(|Short| match bytes.first() {
        Some(b) => Instruction {
            len: 1,
            text: format!("db 0x{b:02x}"),
        },
        None => Instruction {
            len: 0,
            text: String::new(),
        },
    })
}

fn decode(bytes: &[u8], ip: u16) -> Result<Instruction, Short> {
    let mut d = Decoder {
        r: Reader { bytes, pos: 0 },
        ip,
        seg: None,
        seg_used: false,
    };
    // Prefixes, in order. A later segment prefix replaces an earlier one;
    // the replaced ones are written out on their own.
    let mut prefixes: Vec<&str> = Vec::new();
    let mut seg_idx: Option<usize> = None;
    let mut lock = false;
    let mut rep: Option<u8> = None;
    let op = loop {
        let b = d.r.u8()?;
        match b {
            0x26 | 0x2E | 0x36 | 0x3E => {
                if let Some(i) = seg_idx {
                    prefixes[i] = SEG[d.seg.unwrap() as usize];
                }
                seg_idx = Some(prefixes.len());
                prefixes.push("");
                d.seg = Some((b >> 3) & 3);
            }
            // F1 repeats LOCK.
            0xF0 | 0xF1 => lock = true,
            0xF2 | 0xF3 => rep = Some(b),
            _ => break b,
        }
    };
    let (body, rep_used) = d.body(op, rep)?;
    let mut text = String::new();
    if lock {
        text.push_str("lock ");
    }
    if let (Some(r), false) = (rep, rep_used) {
        text.push_str(if r == 0xF2 { "repne " } else { "rep " });
    }
    // The last segment prefix shows inside the operand if one used it.
    if let Some(i) = seg_idx
        && !d.seg_used
    {
        prefixes[i] = SEG[d.seg.unwrap() as usize];
    }
    let mut out = String::new();
    for p in prefixes.iter().filter(|p| !p.is_empty()) {
        out.push_str(p);
        out.push(' ');
    }
    out.push_str(&text);
    out.push_str(&body);
    Ok(Instruction {
        len: d.r.pos,
        text: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dis(bytes: &[u8]) -> String {
        let i = disassemble(bytes, 0x100);
        assert_eq!(i.len, bytes.len(), "length of {bytes:02x?}");
        i.text
    }

    #[test]
    fn basic_forms() {
        assert_eq!(dis(&[0x01, 0xD8]), "add ax,bx");
        assert_eq!(dis(&[0x02, 0x47, 0x05]), "add al,[bx+5]");
        assert_eq!(dis(&[0x8B, 0x86, 0x44, 0xF7]), "mov ax,[bp-0x8bc]");
        assert_eq!(dis(&[0x8B, 0x0E, 0x34, 0x12]), "mov cx,[0x1234]");
        assert_eq!(dis(&[0x26, 0x8B, 0x07]), "mov ax,[es:bx]");
        assert_eq!(dis(&[0x83, 0xFB, 0x80]), "cmp bx,0xff80");
        assert_eq!(dis(&[0x80, 0x0F, 0x00]), "or byte [bx],0");
        assert_eq!(
            dis(&[0xC7, 0x06, 0x00, 0x01, 0x34, 0x12]),
            "mov word [0x100],0x1234"
        );
        assert_eq!(dis(&[0xB4, 0x4C]), "mov ah,0x4c");
        assert_eq!(dis(&[0xCD, 0x21]), "int 0x21");
    }

    #[test]
    fn jumps_and_calls() {
        assert_eq!(dis(&[0x74, 0xFE]), "jz 0x100");
        assert_eq!(dis(&[0x64, 0x02]), "jz 0x104");
        assert_eq!(dis(&[0xEB, 0x00]), "jmp short 0x102");
        assert_eq!(dis(&[0xE9, 0xFD, 0xFF]), "jmp near 0x100");
        assert_eq!(dis(&[0xE8, 0x00, 0x00]), "call 0x103");
        assert_eq!(dis(&[0x9A, 0x10, 0x94, 0x4A, 0x93]), "call 0x934a:0x9410");
        assert_eq!(dis(&[0xFF, 0x1F]), "call far [bx]");
        assert_eq!(dis(&[0xFF, 0xE0]), "jmp ax");
        assert_eq!(dis(&[0xE2, 0xFE]), "loop 0x100");
        assert_eq!(dis(&[0xC2, 0x04, 0x00]), "ret 4");
        assert_eq!(dis(&[0xC9]), "retf");
    }

    #[test]
    fn prefixes() {
        assert_eq!(dis(&[0xF3, 0xA4]), "rep movsb");
        assert_eq!(dis(&[0xF3, 0xA6]), "repe cmpsb");
        assert_eq!(dis(&[0xF2, 0xAF]), "repne scasw");
        assert_eq!(dis(&[0x2E, 0xA5]), "cs movsw");
        assert_eq!(dis(&[0xF0, 0x2E, 0x87, 0x07]), "lock xchg ax,[cs:bx]");
        assert_eq!(dis(&[0x26, 0x3E, 0x8B, 0x07]), "es mov ax,[ds:bx]");
        assert_eq!(dis(&[0x2E, 0x90]), "cs nop");
        assert_eq!(dis(&[0xF3, 0xF6, 0xFB]), "rep idiv bl");
    }

    #[test]
    fn undocumented() {
        assert_eq!(dis(&[0xD6]), "salc");
        assert_eq!(dis(&[0x0F]), "pop cs");
        assert_eq!(dis(&[0xD0, 0xF0]), "setmo al,1");
        assert_eq!(dis(&[0xD3, 0xF0]), "setmoc ax,cl");
        assert_eq!(dis(&[0xD4, 0x0A]), "aam");
        assert_eq!(dis(&[0xD5, 0x07]), "aad 7");
        assert_eq!(dis(&[0x8C, 0xE0]), "mov ax,es");
        assert_eq!(dis(&[0xFE, 0xD0]), "call al");
    }

    #[test]
    fn truncated() {
        let i = disassemble(&[0x8B], 0);
        assert_eq!((i.len, i.text.as_str()), (1, "db 0x8b"));
    }
}
