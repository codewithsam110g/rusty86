//! The instructions, by opcode.

use super::Cpu;
use super::alu::{AluOp, Width};
use super::eu::{ModRm, Rep};
use crate::bus::Bus;
use crate::regs::{Reg16, SegReg, flag::*};

impl<B: Bus> Cpu<B> {
    pub(super) fn execute(&mut self, op: u8) {
        match op {
            // ALU r/m,reg / reg,r/m / acc,imm
            0x00..=0x3F if op & 7 < 6 => {
                let alu = AluOp::from_index(op >> 3);
                let w = Width::from_w(op);
                match op & 7 {
                    0..=3 => {
                        let m = self.modrm();
                        let to_reg = op & 2 != 0;
                        let r = self.get_reg(m.reg, w);
                        let v = self.get_rm(&m, w);
                        let (a, b) = if to_reg { (r, v) } else { (v, r) };
                        self.clk(if m.is_reg() { 2 } else { 1 });
                        let res = self.alu(alu, w, a, b);
                        if alu != AluOp::Cmp {
                            if to_reg {
                                self.set_reg(m.reg, w, res);
                            } else {
                                self.set_rm(&m, w, res);
                            }
                        }
                    }
                    _ => {
                        let imm = self.imm(w);
                        let a = self.get_reg(0, w);
                        self.clk(1);
                        let res = self.alu(alu, w, a, imm);
                        if alu != AluOp::Cmp {
                            self.set_reg(0, w, res);
                        }
                    }
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E => {
                let s = self.regs.seg(SegReg::from_index(op >> 3));
                self.clk(3);
                self.push(s);
            }
            0x07 | 0x0F | 0x17 | 0x1F => {
                let v = self.pop();
                let s = SegReg::from_index(op >> 3);
                self.regs.set_seg(s, v);
                self.eu.inhibit = true;
                if s == SegReg::CS {
                    let ip = self.ip();
                    self.jump(ip);
                }
            }
            0x27 => self.daa(),
            0x2F => self.das(),
            0x37 => self.aaa(),
            0x3F => self.aas(),
            0x40..=0x4F => {
                let r = op & 7;
                let v = self.get_reg(r, Width::Word);
                let v = if op < 0x48 {
                    self.inc(Width::Word, v)
                } else {
                    self.dec(Width::Word, v)
                };
                self.set_reg(r, Width::Word, v);
                self.clk(1);
            }
            0x50..=0x57 => {
                self.clk(3);
                // PUSH SP pushes the value SP has after the decrement.
                if op == 0x54 {
                    self.regs.sp = self.regs.sp.wrapping_sub(2);
                    let sp = self.regs.sp;
                    self.write(SegReg::SS, sp, Width::Word, sp);
                } else {
                    let v = self.get_reg(op & 7, Width::Word);
                    self.push(v);
                }
            }
            0x58..=0x5F => {
                let v = self.pop();
                self.set_reg(op & 7, Width::Word, v);
            }
            // 60-6F are aliases of 70-7F on the 8086.
            0x60..=0x7F => {
                let rel = self.q_byte() as i8 as u16;
                if self.condition(op & 0xF) {
                    self.rel_jump(rel);
                }
            }
            0x80..=0x83 => {
                let m = self.modrm();
                let w = Width::from_w(op);
                let imm = if op == 0x83 {
                    self.tick();
                    self.q_byte() as i8 as u16
                } else {
                    self.tick();
                    self.imm(w)
                };
                let a = self.get_rm(&m, w);
                let alu = AluOp::from_index(m.reg);
                self.clk(1);
                let res = self.alu(alu, w, a, imm);
                if alu != AluOp::Cmp {
                    self.set_rm(&m, w, res);
                }
            }
            0x84 | 0x85 => {
                let w = Width::from_w(op);
                let m = self.modrm();
                let a = self.get_rm(&m, w);
                let b = self.get_reg(m.reg, w);
                self.clk(1);
                self.logic(w, a & b);
            }
            0x86 | 0x87 => {
                let w = Width::from_w(op);
                let m = self.modrm();
                let a = self.get_rm(&m, w);
                let b = self.get_reg(m.reg, w);
                self.clk(2);
                self.set_reg(m.reg, w, a);
                self.set_rm(&m, w, b);
            }
            0x88..=0x8B => {
                let w = Width::from_w(op);
                let m = self.modrm();
                if op & 2 != 0 {
                    let v = self.get_rm(&m, w);
                    self.set_reg(m.reg, w, v);
                } else {
                    let v = self.get_reg(m.reg, w);
                    self.set_rm(&m, w, v);
                }
                self.clk(1);
            }
            0x8C => {
                let m = self.modrm();
                let v = self.regs.seg(SegReg::from_index(m.reg));
                self.set_rm(&m, Width::Word, v);
                self.clk(1);
            }
            0x8D => {
                let m = self.modrm();
                // With a register operand the 8086 stores the last address it
                // computed; that is not modelled beyond the current EA.
                self.set_reg(m.reg, Width::Word, m.ea);
                self.clk(1);
            }
            0x8E => {
                let m = self.modrm();
                let v = self.get_rm(&m, Width::Word);
                let s = SegReg::from_index(m.reg);
                self.regs.set_seg(s, v);
                self.eu.inhibit = true;
                if s == SegReg::CS {
                    let ip = self.ip();
                    self.jump(ip);
                }
                self.clk(1);
            }
            0x8F => {
                let m = self.modrm();
                let v = self.pop();
                self.set_rm(&m, Width::Word, v);
            }
            0x90..=0x97 => {
                let r = op & 7;
                let a = self.regs.ax;
                let b = self.get_reg(r, Width::Word);
                self.regs.ax = b;
                self.set_reg(r, Width::Word, a);
                self.clk(2);
            }
            0x98 => {
                self.regs.ax = self.regs.ax as u8 as i8 as i16 as u16;
                self.clk(1);
            }
            0x99 => {
                self.regs.dx = if self.regs.ax & 0x8000 != 0 {
                    0xFFFF
                } else {
                    0
                };
                self.clk(4);
            }
            0x9A => {
                let ip = self.q_word();
                self.tick();
                let cs = self.q_word();
                self.far_call(cs, ip);
            }
            0x9B => {
                // WAIT: until the TEST pin goes low.
                while self.bus.test_pin() {
                    self.tick();
                }
                self.clk(3);
            }
            0x9C => {
                self.clk(3);
                let f = (self.regs.flags & MASK) | FIXED;
                self.push(f);
            }
            0x9D => {
                let f = self.pop();
                self.regs.flags = (f & MASK) | FIXED;
            }
            0x9E => {
                let ah = (self.regs.ax >> 8) & 0xD5;
                self.regs.flags = (self.regs.flags & 0xFF00) | ah | FIXED;
                self.clk(3);
            }
            0x9F => {
                let f = (self.regs.flags & 0xFF) | 0x02;
                self.regs.ax = (self.regs.ax & 0x00FF) | (f << 8);
                self.clk(3);
            }
            0xA0..=0xA3 => {
                let w = Width::from_w(op);
                let off = self.q_word();
                let seg = self.data_seg();
                if op & 2 == 0 {
                    let v = self.read(seg, off, w);
                    self.set_reg(0, w, v);
                } else {
                    let v = self.get_reg(0, w);
                    self.write(seg, off, w, v);
                }
            }
            0xA4..=0xA7 | 0xAA..=0xAF => self.string_op(op),
            0xA8 | 0xA9 => {
                let w = Width::from_w(op);
                let imm = self.imm(w);
                let a = self.get_reg(0, w);
                self.logic(w, a & imm);
            }
            0xB0..=0xB7 => {
                let v = self.q_byte();
                self.set_reg(op & 7, Width::Byte, v as u16);
                self.clk(1);
            }
            0xB8..=0xBF => {
                let v = self.q_word();
                self.set_reg(op & 7, Width::Word, v);
                self.clk(1);
            }
            // C0/C1 and C8/C9 are aliases of C2/C3 and CA/CB.
            0xC0..=0xC3 => {
                let adj = if op & 1 == 0 { self.q_word() } else { 0 };
                self.suspend();
                let ip = self.pop();
                self.jump(ip);
                self.regs.sp = self.regs.sp.wrapping_add(adj);
                self.clk(2);
            }
            0xC4 | 0xC5 => {
                let m = self.modrm();
                let off = self.read(m.seg, m.ea, Width::Word);
                let seg = self.read(m.seg, m.ea.wrapping_add(2), Width::Word);
                self.set_reg(m.reg, Width::Word, off);
                if op == 0xC4 {
                    self.regs.es = seg;
                } else {
                    self.regs.ds = seg;
                }
            }
            0xC6 | 0xC7 => {
                let w = Width::from_w(op);
                let m = self.modrm();
                self.tick();
                let v = self.imm(w);
                self.set_rm(&m, w, v);
            }
            0xC8..=0xCB => {
                let adj = if op & 1 == 0 { self.q_word() } else { 0 };
                self.suspend();
                let ip = self.pop();
                let cs = self.pop();
                self.regs.cs = cs;
                self.jump(ip);
                self.regs.sp = self.regs.sp.wrapping_add(adj);
                self.clk(2);
            }
            0xCC => {
                self.clk(4);
                self.interrupt(3);
            }
            0xCD => {
                let v = self.q_byte();
                self.clk(2);
                self.interrupt(v);
            }
            0xCE => {
                self.clk(2);
                if self.flag(OF) {
                    self.clk(2);
                    self.interrupt(4);
                }
            }
            0xCF => {
                self.suspend();
                let ip = self.pop();
                let cs = self.pop();
                self.regs.cs = cs;
                self.jump(ip);
                let f = self.pop();
                self.regs.flags = (f & MASK) | FIXED;
            }
            0xD0..=0xD3 => {
                let w = Width::from_w(op);
                let m = self.modrm();
                let v = self.get_rm(&m, w);
                let count = if op & 2 != 0 { self.regs.cx as u8 } else { 1 };
                self.clk(2 + 4 * count as u32);
                let r = self.shift(m.reg, w, v, count);
                self.set_rm(&m, w, r);
            }
            0xD4 => {
                let base = self.q_byte();
                self.aam(base);
            }
            0xD5 => {
                let base = self.q_byte();
                self.aad(base);
            }
            0xD6 => {
                // SALC
                let v = if self.flag(CF) { 0xFF } else { 0 };
                self.set_reg(0, Width::Byte, v);
                self.clk(3);
            }
            0xD7 => {
                let off = self.regs.bx.wrapping_add(self.regs.ax & 0xFF);
                let seg = self.data_seg();
                let v = self.read(seg, off, Width::Byte);
                self.set_reg(0, Width::Byte, v);
                self.clk(4);
            }
            0xD8..=0xDF => {
                // ESC: no coprocessor; the memory operand is still read.
                let m = self.modrm();
                if !m.is_reg() {
                    self.read(m.seg, m.ea, Width::Word);
                }
                self.clk(1);
            }
            0xE0..=0xE3 => {
                let rel = self.q_byte() as i8 as u16;
                self.clk(1);
                let take = match op {
                    0xE3 => self.regs.cx == 0,
                    _ => {
                        self.regs.cx = self.regs.cx.wrapping_sub(1);
                        let cx = self.regs.cx != 0;
                        match op {
                            0xE0 => cx && !self.flag(ZF),
                            0xE1 => cx && self.flag(ZF),
                            _ => cx,
                        }
                    }
                };
                if take {
                    self.rel_jump(rel);
                }
            }
            0xE4..=0xE7 => {
                let w = Width::from_w(op);
                let port = self.q_byte() as u16;
                self.io(op, w, port);
            }
            0xEC..=0xEF => {
                let w = Width::from_w(op);
                let port = self.regs.dx;
                self.io(op, w, port);
            }
            0xE8 => {
                let rel = self.q_word();
                self.suspend();
                self.clk(1);
                let ret = self.ip();
                self.jump(ret.wrapping_add(rel));
                self.push(ret);
            }
            0xE9 => {
                let rel = self.q_word();
                self.rel_jump(rel);
            }
            0xEA => {
                let ip = self.q_word();
                self.tick();
                let cs = self.q_word();
                self.suspend();
                self.regs.cs = cs;
                self.jump(ip);
                self.clk(2);
            }
            0xEB => {
                let rel = self.q_byte() as i8 as u16;
                self.rel_jump(rel);
            }
            0xF4 => {
                self.eu.halted = true;
                self.clk(1);
            }
            0xF5 => {
                let c = self.flag(CF);
                self.set_flag(CF, !c);
            }
            0xF6 | 0xF7 => self.group3(op),
            0xF8 => self.set_flag(CF, false),
            0xF9 => self.set_flag(CF, true),
            0xFA => self.set_flag(IF, false),
            0xFB => self.set_flag(IF, true),
            0xFC => self.set_flag(DF, false),
            0xFD => self.set_flag(DF, true),
            0xFE | 0xFF => self.group45(op),
            // Prefixes are handled by `step`.
            _ => {}
        }
    }

    /// An immediate operand of width `w`.
    fn imm(&mut self, w: Width) -> u16 {
        match w {
            Width::Byte => self.q_byte() as u16,
            Width::Word => self.q_word(),
        }
    }

    fn condition(&self, cc: u8) -> bool {
        let f = |b| self.flag(b);
        let r = match cc >> 1 {
            0 => f(OF),
            1 => f(CF),
            2 => f(ZF),
            3 => f(CF) || f(ZF),
            4 => f(SF),
            5 => f(PF),
            6 => f(SF) != f(OF),
            _ => f(ZF) || (f(SF) != f(OF)),
        };
        r != (cc & 1 != 0)
    }

    fn rel_jump(&mut self, rel: u16) {
        self.suspend();
        self.clk(2);
        let ip = self.ip();
        self.jump(ip.wrapping_add(rel));
        self.clk(1);
    }

    fn far_call(&mut self, cs: u16, ip: u16) {
        self.suspend();
        self.clk(2);
        let ret_cs = self.regs.cs;
        self.push(ret_cs);
        let ret_ip = self.ip();
        self.regs.cs = cs;
        self.jump(ip);
        self.clk(2);
        self.push(ret_ip);
    }

    fn io(&mut self, op: u8, w: Width, port: u16) {
        if op & 2 == 0 {
            let v = self.io_in(port, w);
            self.set_reg(0, w, v);
        } else {
            let v = self.get_reg(0, w);
            self.io_out(port, w, v);
        }
    }

    // ---------------------------------------------------------------------
    // F6/F7: TEST, NOT, NEG, MUL, IMUL, DIV, IDIV
    // ---------------------------------------------------------------------

    fn group3(&mut self, op: u8) {
        let w = Width::from_w(op);
        let m = self.modrm();
        match m.reg {
            0 | 1 => {
                let v = self.get_rm(&m, w);
                self.tick();
                let imm = self.imm(w);
                self.logic(w, v & imm);
            }
            2 => {
                let v = self.get_rm(&m, w);
                self.clk(1);
                self.set_rm(&m, w, !v);
            }
            3 => {
                let v = self.get_rm(&m, w);
                self.clk(1);
                let r = self.sub(w, 0, v, false);
                self.set_rm(&m, w, r);
            }
            4 | 5 => {
                let v = self.get_rm(&m, w);
                self.multiply(w, v, m.reg == 5);
            }
            _ => {
                let v = self.get_rm(&m, w);
                if !self.divide(w, v, m.reg == 7) {
                    self.interrupt(0);
                }
            }
        }
    }

    fn multiply(&mut self, w: Width, v: u16, signed: bool) {
        // A REP prefix makes IMUL negate its product.
        let negate = signed && self.eu.rep.is_some();
        let (lo, hi, high_used) = match w {
            Width::Byte => {
                let a = self.regs.ax as u8;
                let p: u32 = if signed {
                    (a as i8 as i32 * v as u8 as i8 as i32) as u32
                } else {
                    a as u32 * v as u8 as u32
                };
                let p = if negate {
                    (p as i32).wrapping_neg() as u32
                } else {
                    p
                };
                let p16 = p as u16;
                let used = if signed {
                    p16 as i16 != p16 as u8 as i8 as i16
                } else {
                    p16 >> 8 != 0
                };
                self.regs.ax = p16;
                (p16 as u32 & 0xFF, p16 as u32 >> 8, used)
            }
            Width::Word => {
                let a = self.regs.ax;
                let p: u32 = if signed {
                    (a as i16 as i32).wrapping_mul(v as i16 as i32) as u32
                } else {
                    a as u32 * v as u32
                };
                let p = if negate {
                    (p as i32).wrapping_neg() as u32
                } else {
                    p
                };
                let used = if signed {
                    p as i32 != p as u16 as i16 as i32
                } else {
                    p >> 16 != 0
                };
                self.regs.ax = p as u16;
                self.regs.dx = (p >> 16) as u16;
                (p & 0xFFFF, p >> 16, used)
            }
        };
        let _ = (lo, hi);
        self.set_flag(CF, high_used);
        self.set_flag(OF, high_used);
        self.clk(if w == Width::Byte { 70 } else { 118 });
    }

    /// Returns false on a divide error.
    fn divide(&mut self, w: Width, v: u16, signed: bool) -> bool {
        let negate = signed && self.eu.rep.is_some();
        self.clk(if w == Width::Byte { 80 } else { 144 });
        match w {
            Width::Byte => {
                let num = self.regs.ax;
                if signed {
                    let d = v as u8 as i8 as i32;
                    if d == 0 {
                        return false;
                    }
                    let n = num as i16 as i32;
                    let mut q = n / d;
                    let r = n % d;
                    if negate {
                        q = -q;
                    }
                    if !(-127..=127).contains(&q) {
                        return false;
                    }
                    self.regs.ax = ((r as u8 as u16) << 8) | q as u8 as u16;
                } else {
                    let d = v as u8 as u32;
                    if d == 0 {
                        return false;
                    }
                    let q = num as u32 / d;
                    let r = num as u32 % d;
                    if q > 0xFF {
                        return false;
                    }
                    self.regs.ax = ((r as u16) << 8) | q as u16;
                }
            }
            Width::Word => {
                let num = ((self.regs.dx as u32) << 16) | self.regs.ax as u32;
                if signed {
                    let d = v as i16 as i64;
                    if d == 0 {
                        return false;
                    }
                    let n = num as i32 as i64;
                    let mut q = n / d;
                    let r = n % d;
                    if negate {
                        q = -q;
                    }
                    if !(-32767..=32767).contains(&q) {
                        return false;
                    }
                    self.regs.ax = q as u16;
                    self.regs.dx = r as u16;
                } else {
                    let d = v as u32;
                    if d == 0 {
                        return false;
                    }
                    let q = num / d;
                    let r = num % d;
                    if q > 0xFFFF {
                        return false;
                    }
                    self.regs.ax = q as u16;
                    self.regs.dx = r as u16;
                }
            }
        }
        true
    }

    // ---------------------------------------------------------------------
    // FE/FF: INC, DEC, CALL, JMP, PUSH
    // ---------------------------------------------------------------------

    fn group45(&mut self, op: u8) {
        let w = Width::from_w(op);
        let m = self.modrm();
        match m.reg {
            0 | 1 => {
                let v = self.get_rm(&m, w);
                self.clk(1);
                let r = if m.reg == 0 {
                    self.inc(w, v)
                } else {
                    self.dec(w, v)
                };
                self.set_rm(&m, w, r);
            }
            2 => {
                let target = self.get_rm(&m, w);
                self.suspend();
                self.clk(1);
                let ret = self.ip();
                self.jump(target);
                self.push(ret);
            }
            3 => {
                let (ip, cs) = self.far_pointer(&m);
                self.far_call(cs, ip);
            }
            4 => {
                let target = self.get_rm(&m, w);
                self.suspend();
                self.jump(target);
                self.clk(1);
            }
            5 => {
                let (ip, cs) = self.far_pointer(&m);
                self.suspend();
                self.regs.cs = cs;
                self.jump(ip);
                self.clk(1);
            }
            _ => {
                // PUSH SP pushes the value SP has after the decrement.
                let v = if m.is_reg() && m.rm == 4 && w == Width::Word {
                    self.regs.sp.wrapping_sub(2)
                } else {
                    self.get_rm(&m, w)
                };
                self.clk(1);
                self.push(v);
            }
        }
    }

    /// The offset and segment of an m16:16 operand. With a register operand
    /// the 8086 reads from the last address it computed; this uses the
    /// register value and the next register.
    fn far_pointer(&mut self, m: &ModRm) -> (u16, u16) {
        if m.is_reg() {
            let ip = self.get_reg(m.rm, Width::Word);
            return (ip, self.regs.get16(Reg16::from_index(m.rm + 1)));
        }
        let ip = self.read(m.seg, m.ea, Width::Word);
        let cs = self.read(m.seg, m.ea.wrapping_add(2), Width::Word);
        (ip, cs)
    }

    // ---------------------------------------------------------------------
    // String instructions
    // ---------------------------------------------------------------------

    fn string_op(&mut self, op: u8) {
        let w = Width::from_w(op);
        let step: u16 = match (w, self.flag(DF)) {
            (Width::Byte, false) => 1,
            (Width::Word, false) => 2,
            (Width::Byte, true) => 0xFFFF,
            (Width::Word, true) => 0xFFFE,
        };
        let rep = self.eu.rep;
        let src = self.data_seg();
        loop {
            if rep.is_some() {
                if self.regs.cx == 0 {
                    break;
                }
                self.clk(1);
            }
            let mut zf_test = false;
            match op {
                0xA4 | 0xA5 => {
                    let v = self.read(src, self.regs.si, w);
                    let di = self.regs.di;
                    self.write(SegReg::ES, di, w, v);
                    self.regs.si = self.regs.si.wrapping_add(step);
                    self.regs.di = self.regs.di.wrapping_add(step);
                }
                0xA6 | 0xA7 => {
                    let a = self.read(src, self.regs.si, w);
                    let b = self.read(SegReg::ES, self.regs.di, w);
                    self.sub(w, a, b, false);
                    self.regs.si = self.regs.si.wrapping_add(step);
                    self.regs.di = self.regs.di.wrapping_add(step);
                    zf_test = true;
                }
                0xAA | 0xAB => {
                    let v = self.get_reg(0, w);
                    let di = self.regs.di;
                    self.write(SegReg::ES, di, w, v);
                    self.regs.di = self.regs.di.wrapping_add(step);
                }
                0xAC | 0xAD => {
                    let v = self.read(src, self.regs.si, w);
                    self.set_reg(0, w, v);
                    self.regs.si = self.regs.si.wrapping_add(step);
                }
                _ => {
                    let a = self.get_reg(0, w);
                    let b = self.read(SegReg::ES, self.regs.di, w);
                    self.sub(w, a, b, false);
                    self.regs.di = self.regs.di.wrapping_add(step);
                    zf_test = true;
                }
            }
            self.clk(1);
            let Some(rep) = rep else {
                break;
            };
            self.regs.cx = self.regs.cx.wrapping_sub(1);
            if zf_test && self.flag(ZF) != (rep == Rep::Zero) {
                break;
            }
        }
    }

    // ---------------------------------------------------------------------
    // BCD adjustments
    // ---------------------------------------------------------------------

    fn daa(&mut self) {
        let al = self.regs.ax as u8;
        let cf = self.flag(CF);
        let af = self.flag(AF);
        let mut r = al;
        let mut new_cf = false;
        if al & 0x0F > 9 || af {
            r = r.wrapping_add(6);
            self.set_flag(AF, true);
        } else {
            self.set_flag(AF, false);
        }
        // The 8086 compares with 9Fh instead of 99h when AF was set.
        let limit = if af { 0x9F } else { 0x99 };
        if al > limit || cf {
            r = r.wrapping_add(0x60);
            new_cf = true;
        }
        self.set_flag(CF, new_cf);
        self.set_reg(0, Width::Byte, r as u16);
        self.set_szp(Width::Byte, r as u32);
        self.clk(3);
    }

    fn das(&mut self) {
        let al = self.regs.ax as u8;
        let cf = self.flag(CF);
        let af = self.flag(AF);
        let mut r = al;
        let mut new_cf = false;
        if al & 0x0F > 9 || af {
            r = r.wrapping_sub(6);
            self.set_flag(AF, true);
        } else {
            self.set_flag(AF, false);
        }
        // The 8086 compares with 9Fh instead of 99h when AF was set.
        let limit = if af { 0x9F } else { 0x99 };
        if al > limit || cf {
            r = r.wrapping_sub(0x60);
            new_cf = true;
        }
        self.set_flag(CF, new_cf);
        self.set_reg(0, Width::Byte, r as u16);
        self.set_szp(Width::Byte, r as u32);
        self.clk(3);
    }

    fn aaa(&mut self) {
        let adjust = self.regs.ax & 0x0F > 9 || self.flag(AF);
        if adjust {
            // The 8086 adds to AL and AH separately: a carry out of AL
            // does not reach AH (later chips add 106h to AX).
            let al = (self.regs.ax as u8).wrapping_add(6);
            let ah = ((self.regs.ax >> 8) as u8).wrapping_add(1);
            self.regs.ax = ((ah as u16) << 8) | al as u16;
        }
        self.set_flag(AF, adjust);
        self.set_flag(CF, adjust);
        self.regs.ax &= 0xFF0F;
        self.clk(7);
    }

    fn aas(&mut self) {
        let adjust = self.regs.ax & 0x0F > 9 || self.flag(AF);
        if adjust {
            let al = (self.regs.ax as u8).wrapping_sub(6);
            let ah = ((self.regs.ax >> 8) as u8).wrapping_sub(1);
            self.regs.ax = ((ah as u16) << 8) | al as u16;
        }
        self.set_flag(AF, adjust);
        self.set_flag(CF, adjust);
        self.regs.ax &= 0xFF0F;
        self.clk(7);
    }

    fn aam(&mut self, base: u8) {
        if base == 0 {
            // The divide error leaves the flags as for a logic result of 0.
            self.logic(Width::Byte, 0);
            self.interrupt(0);
            return;
        }
        let al = self.regs.ax as u8;
        let ah = al / base;
        let al = al % base;
        self.regs.ax = ((ah as u16) << 8) | al as u16;
        self.set_szp(Width::Byte, al as u32);
        self.clk(80);
    }

    fn aad(&mut self, base: u8) {
        let al = self.regs.ax as u8;
        let ah = (self.regs.ax >> 8) as u8;
        let r = self.add(
            Width::Byte,
            al as u16,
            (ah as u16 * base as u16) & 0xFF,
            false,
        );
        self.regs.ax = r;
        self.clk(56);
    }
}
