//! Arithmetic and logic, with the flags the 8086 sets.

use super::Cpu;
use crate::bus::Bus;
use crate::regs::flag::*;

/// Operand width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Byte,
    Word,
}

impl Width {
    pub fn mask(self) -> u32 {
        match self {
            Width::Byte => 0xFF,
            Width::Word => 0xFFFF,
        }
    }

    pub fn sign(self) -> u32 {
        match self {
            Width::Byte => 0x80,
            Width::Word => 0x8000,
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            Width::Byte => 8,
            Width::Word => 16,
        }
    }

    /// The w bit of an opcode.
    pub fn from_w(opcode: u8) -> Width {
        if opcode & 1 != 0 {
            Width::Word
        } else {
            Width::Byte
        }
    }
}

/// The eight ALU operations selected by bits 3-5 of opcodes 00-3F and by the
/// reg field of 80-83.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    Add,
    Or,
    Adc,
    Sbb,
    And,
    Sub,
    Xor,
    Cmp,
}

impl AluOp {
    pub fn from_index(i: u8) -> AluOp {
        [
            AluOp::Add,
            AluOp::Or,
            AluOp::Adc,
            AluOp::Sbb,
            AluOp::And,
            AluOp::Sub,
            AluOp::Xor,
            AluOp::Cmp,
        ][(i & 7) as usize]
    }
}

pub(super) fn parity(v: u32) -> bool {
    (v as u8).count_ones().is_multiple_of(2)
}

impl<B: Bus> Cpu<B> {
    pub(super) fn flag(&self, f: u16) -> bool {
        self.regs.flags & f != 0
    }

    pub(super) fn set_flag(&mut self, f: u16, on: bool) {
        if on {
            self.regs.flags |= f;
        } else {
            self.regs.flags &= !f;
        }
    }

    /// Set SF, ZF and PF from a result.
    pub(super) fn set_szp(&mut self, w: Width, r: u32) {
        let r = r & w.mask();
        self.set_flag(SF, r & w.sign() != 0);
        self.set_flag(ZF, r == 0);
        self.set_flag(PF, parity(r));
    }

    pub(super) fn alu(&mut self, op: AluOp, w: Width, a: u16, b: u16) -> u16 {
        match op {
            AluOp::Add => self.add(w, a, b, false),
            AluOp::Adc => {
                let c = self.flag(CF);
                self.add(w, a, b, c)
            }
            AluOp::Sub | AluOp::Cmp => self.sub(w, a, b, false),
            AluOp::Sbb => {
                let c = self.flag(CF);
                self.sub(w, a, b, c)
            }
            AluOp::Or => self.logic(w, a | b),
            AluOp::And => self.logic(w, a & b),
            AluOp::Xor => self.logic(w, a ^ b),
        }
    }

    pub(super) fn add(&mut self, w: Width, a: u16, b: u16, carry: bool) -> u16 {
        let (a, b) = (a as u32 & w.mask(), b as u32 & w.mask());
        let r = a + b + carry as u32;
        self.set_flag(CF, r > w.mask());
        self.set_flag(AF, (a ^ b ^ r) & 0x10 != 0);
        self.set_flag(OF, (r ^ a) & (r ^ b) & w.sign() != 0);
        self.set_szp(w, r);
        (r & w.mask()) as u16
    }

    pub(super) fn sub(&mut self, w: Width, a: u16, b: u16, borrow: bool) -> u16 {
        let (a, b) = (a as u32 & w.mask(), b as u32 & w.mask());
        let r = a.wrapping_sub(b).wrapping_sub(borrow as u32);
        self.set_flag(CF, b + borrow as u32 > a);
        self.set_flag(AF, (a ^ b ^ r) & 0x10 != 0);
        self.set_flag(OF, (a ^ b) & (a ^ r) & w.sign() != 0);
        self.set_szp(w, r);
        (r & w.mask()) as u16
    }

    pub(super) fn logic(&mut self, w: Width, r: u16) -> u16 {
        self.set_flag(CF, false);
        self.set_flag(OF, false);
        self.set_flag(AF, false);
        self.set_szp(w, r as u32);
        (r as u32 & w.mask()) as u16
    }

    pub(super) fn inc(&mut self, w: Width, a: u16) -> u16 {
        let c = self.flag(CF);
        let r = self.add(w, a, 1, false);
        self.set_flag(CF, c);
        r
    }

    pub(super) fn dec(&mut self, w: Width, a: u16) -> u16 {
        let c = self.flag(CF);
        let r = self.sub(w, a, 1, false);
        self.set_flag(CF, c);
        r
    }

    /// Shifts and rotates (D0-D3). `op` is the reg field; 6 is the
    /// undocumented SETMO/SETMOC, which sets the operand to all ones.
    pub(super) fn shift(&mut self, op: u8, w: Width, v: u16, count: u8) -> u16 {
        let mask = w.mask();
        let sign = w.sign();
        let bits = w.bits();
        let mut v = v as u32 & mask;
        if count == 0 {
            return v as u16;
        }
        for _ in 0..count {
            let cf = self.flag(CF);
            match op & 7 {
                0 => {
                    // ROL
                    let out = v & sign != 0;
                    v = ((v << 1) | out as u32) & mask;
                    self.set_flag(CF, out);
                }
                1 => {
                    // ROR
                    let out = v & 1 != 0;
                    v = (v >> 1) | if out { sign } else { 0 };
                    self.set_flag(CF, out);
                }
                2 => {
                    // RCL
                    let out = v & sign != 0;
                    v = ((v << 1) | cf as u32) & mask;
                    self.set_flag(CF, out);
                }
                3 => {
                    // RCR
                    let out = v & 1 != 0;
                    v = (v >> 1) | if cf { sign } else { 0 };
                    self.set_flag(CF, out);
                }
                4 => {
                    // SHL
                    let out = v & sign != 0;
                    v = (v << 1) & mask;
                    self.set_flag(CF, out);
                    self.set_flag(AF, v & 0x10 != 0);
                    self.set_szp(w, v);
                }
                5 => {
                    // SHR
                    let out = v & 1 != 0;
                    self.set_flag(AF, false);
                    v >>= 1;
                    self.set_flag(CF, out);
                    self.set_szp(w, v);
                }
                6 => {
                    // SETMO: the result is all ones, flags as for OR with FFh.
                    v = mask;
                    self.set_flag(CF, false);
                    self.set_flag(AF, false);
                    self.set_szp(w, v);
                }
                _ => {
                    // SAR
                    let out = v & 1 != 0;
                    v = (v >> 1) | (v & sign);
                    self.set_flag(CF, out);
                    self.set_flag(AF, false);
                    self.set_szp(w, v);
                }
            }
            // OF is defined for single-bit shifts; the 8086 sets it on every
            // step from the last step's result.
            let top = v & sign != 0;
            let next = v & (sign >> 1) != 0;
            let of = match op & 7 {
                0 | 2 | 4 => top != self.flag(CF),
                1 | 3 => top != next,
                5 => {
                    // SHR: the sign bit of the operand before the last step.
                    let before = ((v << 1) & mask) | self.flag(CF) as u32;
                    before & sign != 0
                }
                _ => false,
            };
            self.set_flag(OF, of);
            let _ = bits;
        }
        v as u16
    }
}
