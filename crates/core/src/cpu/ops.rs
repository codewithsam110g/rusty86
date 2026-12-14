//! The instructions, by opcode, as sequences of microcode lines.
//!
//! Each instruction runs the lines of its routine in the 8086's microcode
//! ROM, one clock each, with the extra clocks the hardware adds for taken
//! jumps, calls and returns, and for waiting on the queue and the bus. The
//! hex numbers are ROM addresses from reenigne's disassembly of the
//! microcode; they are shown in the teaching views.

use super::Cpu;
use super::alu::{AluOp, Width};
use super::biu::BusKind;
use super::eu::{ModRm, Rep};
use crate::bus::Bus;
use crate::regs::{Reg16, SegReg, flag::*};

impl<B: Bus> Cpu<B> {
    pub(super) fn execute(&mut self, op: u8) {
        match op {
            // ALU r/m,reg and reg,r/m (008-00B)
            0x00..=0x3F if op & 7 < 4 => {
                let alu = AluOp::from_index(op >> 3);
                let w = Width::from_w(op);
                let mut m = self.modrm();
                let v = self.ea(&mut m, w, true);
                let to_reg = op & 2 != 0;
                let r = self.get_reg(m.reg, w);
                let (a, b) = if to_reg { (r, v) } else { (v, r) };
                self.line(0x008);
                let writes = alu != AluOp::Cmp;
                self.line_wb_nx(0x009, &m, writes && !to_reg);
                let res = self.alu(alu, w, a, b);
                if !writes {
                    self.rni(0x00a);
                } else if to_reg {
                    self.set_reg(m.reg, w, res);
                    self.rni(0x00a);
                } else {
                    self.wb_rni(0x00a, &m, w, res);
                }
            }
            // ALU acc,imm (018-01B)
            0x00..=0x3F if op & 7 < 6 => {
                let alu = AluOp::from_index(op >> 3);
                let w = Width::from_w(op);
                let imm = self.imm(0x018, w);
                let a = self.get_reg(0, w);
                self.line_nx(0x01a);
                let res = self.alu(alu, w, a, imm);
                if alu != AluOp::Cmp {
                    self.set_reg(0, w, res);
                }
                self.rni(0x01b);
            }
            // PUSH sr (02C-02F)
            0x06 | 0x0E | 0x16 | 0x1E => {
                let s = self.regs.seg(SegReg::from_index(op >> 3));
                self.push_rni(0x02c, s);
            }
            // POP sr (038-03A). POP CS loads CS without emptying the queue.
            0x07 | 0x0F | 0x17 | 0x1F => {
                let v = self.pop_line(0x038);
                self.line_nx(0x039);
                self.regs.set_seg(SegReg::from_index(op >> 3), v);
                self.eu.inhibit = true;
                self.rni(0x03a);
            }
            // DAA, DAS (144-147)
            0x27 | 0x2F => {
                self.line(0x144);
                self.line(0x145);
                self.line_nx(0x146);
                if op == 0x27 {
                    self.daa();
                } else {
                    self.das();
                }
                self.rni(0x147);
            }
            // AAA, AAS (148-14F)
            0x37 | 0x3F => {
                self.line(0x148);
                self.line(0x149);
                self.line(0x14a);
                let adjust = if op == 0x37 { self.aaa() } else { self.aas() };
                self.line(0x14b);
                if op & 8 != 0 {
                    self.pen();
                } else {
                    self.line(0x14c);
                }
                self.line(0x14d);
                if adjust {
                    self.rni(0x14e);
                } else {
                    self.pen();
                    self.rni(0x14f);
                }
            }
            // INC/DEC r16 (17C-17D)
            0x40..=0x4F => {
                let r = op & 7;
                let v = self.get_reg(r, Width::Word);
                self.line_nx(0x17c);
                let v = if op < 0x48 {
                    self.inc(Width::Word, v)
                } else {
                    self.dec(Width::Word, v)
                };
                self.set_reg(r, Width::Word, v);
                self.rni(0x17d);
            }
            // PUSH r16 (028-02B). PUSH SP pushes SP after the decrement.
            0x50..=0x57 => {
                self.line(0x028);
                self.line(0x029);
                self.regs.sp = self.regs.sp.wrapping_sub(2);
                self.line(0x02a);
                let v = self.get_reg(op & 7, Width::Word);
                let sp = self.regs.sp;
                self.wr_rni(0x02b, SegReg::SS, sp, Width::Word, v);
            }
            // POP r16 (034-036)
            0x58..=0x5F => {
                let v = self.pop_line(0x034);
                self.line_nx(0x035);
                self.set_reg(op & 7, Width::Word, v);
                self.rni(0x036);
            }
            // Jcc (0E8-0EA). 60-6F are aliases of 70-7F on the 8086.
            0x60..=0x7F => {
                let rel = self.line_q(0x0e8) as i8 as u16;
                if self.condition(op & 0xF) {
                    self.line(0x0e9);
                    self.pen();
                    self.rel_jump(rel);
                } else {
                    self.line(0x0e9);
                    self.rni(0x0ea);
                }
            }
            // ALU r/m,imm (00C-010)
            0x80..=0x83 => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                let a = self.ea(&mut m, w, true);
                let imm = if op == 0x83 {
                    let v = self.line_q(0x00c) as i8 as u16;
                    self.pen();
                    v
                } else {
                    self.imm(0x00c, w)
                };
                let alu = AluOp::from_index(m.reg);
                let writes = alu != AluOp::Cmp;
                // Unlike 009, this line has no NX with a memory operand even
                // for CMP.
                self.line_wb_nx(0x00e, &m, true);
                let res = self.alu(alu, w, a, imm);
                if writes {
                    self.wb_rni(0x00f, &m, w, res);
                } else {
                    self.rni(0x00f);
                }
            }
            // TEST r/m,reg (094-096)
            0x84 | 0x85 => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                let a = self.ea(&mut m, w, true);
                let b = self.get_reg(m.reg, w);
                self.line(0x094);
                self.line_nx(0x095);
                self.logic(w, a & b);
                self.rni(0x096);
            }
            // XCHG r/m,reg (0A4-0A8)
            0x86 | 0x87 => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                let a = self.ea(&mut m, w, true);
                let b = self.get_reg(m.reg, w);
                self.line(0x0a4);
                self.line(0x0a5);
                self.line_wb_nx(0x0a6, &m, true);
                self.set_reg(m.reg, w, a);
                self.wb_rni(0x0a7, &m, w, b);
            }
            // MOV r/m,reg (000-002)
            0x88 | 0x89 => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                self.ea(&mut m, w, false);
                let v = self.get_reg(m.reg, w);
                self.line_wb_nx(0x000, &m, true);
                self.wb_rni(0x001, &m, w, v);
            }
            // MOV reg,r/m (000-001)
            0x8A | 0x8B => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                let v = self.ea(&mut m, w, true);
                self.line_nx(0x000);
                self.set_reg(m.reg, w, v);
                self.rni(0x001);
            }
            // MOV r/m,sr (0EC-0ED)
            0x8C => {
                let mut m = self.modrm();
                self.ea(&mut m, Width::Word, false);
                let v = self.regs.seg(SegReg::from_index(m.reg));
                self.wb_rni(0x0ec, &m, Width::Word, v);
            }
            // LEA (004)
            0x8D => {
                let mut m = self.modrm();
                self.ea(&mut m, Width::Word, false);
                // With a register operand the 8086 stores the last address it
                // computed; that is not modelled beyond the current EA.
                self.set_reg(m.reg, Width::Word, m.ea);
                self.rni(0x004);
            }
            // MOV sr,r/m (0EC)
            0x8E => {
                let mut m = self.modrm();
                let v = self.ea(&mut m, Width::Word, true);
                self.regs.set_seg(SegReg::from_index(m.reg), v);
                self.eu.inhibit = true;
                self.rni(0x0ec);
            }
            // POP r/m (040-045)
            0x8F => {
                let mut m = self.modrm();
                self.ea(&mut m, Width::Word, false);
                self.line(0x040);
                let v = self.pop_line(0x041);
                self.line(0x042);
                self.line_wb_nx(0x043, &m, true);
                self.wb_rni(0x044, &m, Width::Word, v);
            }
            // XCHG AX,r16 and NOP (084-086)
            0x90..=0x97 => {
                let r = op & 7;
                self.line(0x084);
                self.line_nx(0x085);
                let a = self.regs.ax;
                let b = self.get_reg(r, Width::Word);
                self.regs.ax = b;
                self.set_reg(r, Width::Word, a);
                self.rni(0x086);
            }
            // CBW (054-055)
            0x98 => {
                self.line_nx(0x054);
                self.regs.ax = self.regs.ax as u8 as i8 as i16 as u16;
                self.rni(0x055);
            }
            // CWD (058-05E)
            0x99 => {
                self.line(0x058);
                self.line(0x059);
                self.line(0x05a);
                if self.regs.ax & 0x8000 != 0 {
                    self.pen();
                    self.line_nx(0x05d);
                    self.regs.dx = 0xFFFF;
                    self.rni(0x05e);
                } else {
                    self.line_nx(0x05b);
                    self.regs.dx = 0;
                    self.rni(0x05c);
                }
            }
            // CALL far direct (070-073, then FARCALL)
            0x9A => {
                let lo = self.line_q(0x070) as u16;
                let hi = self.line_q(0x071) as u16;
                let ip = lo | hi << 8;
                let lo = self.line_q(0x072) as u16;
                let hi = self.line_q(0x073) as u16;
                self.pen();
                self.far_call(lo | hi << 8, ip);
            }
            // WAIT (0F8-0FF, 1EC). While TEST is high it loops; an
            // interrupt arriving meanwhile backs IP up to the WAIT, so it
            // runs again after the interrupt returns.
            0x9B => {
                while self.bus.test_pin() {
                    self.line(0x0f8);
                    self.pen();
                    let int = self.interrupt_pending();
                    self.line(0x0fb);
                    if int {
                        self.pen();
                        self.line_susp(0x0fd);
                        self.line_corr(0x0fe);
                        let ip = self.ip();
                        self.line(0x0ff);
                        self.jump(ip.wrapping_sub(1));
                        self.rni(0x1ec);
                        return;
                    }
                    self.line(0x0fc);
                    self.pen();
                }
                self.line(0x0f8);
                self.line(0x0f9);
                self.rni(0x0fa);
            }
            // PUSHF (030-033)
            0x9C => {
                let f = (self.regs.flags & MASK) | FIXED;
                self.push_rni(0x030, f);
            }
            // POPF (03C-03E)
            0x9D => {
                let f = self.pop_line(0x03c);
                self.line_nx(0x03d);
                self.regs.flags = (f & MASK) | FIXED;
                self.rni(0x03e);
            }
            // SAHF (100-103)
            0x9E => {
                self.line(0x100);
                self.line(0x101);
                self.line_nx(0x102);
                let ah = (self.regs.ax >> 8) & 0xD5;
                self.regs.flags = (self.regs.flags & 0xFF00) | ah | FIXED;
                self.rni(0x103);
            }
            // LAHF (104-105)
            0x9F => {
                self.line_nx(0x104);
                let f = (self.regs.flags & 0xFF) | 0x02;
                self.regs.ax = (self.regs.ax & 0x00FF) | (f << 8);
                self.rni(0x105);
            }
            // MOV acc,[addr] (060-063)
            0xA0 | 0xA1 => {
                let w = Width::from_w(op);
                let lo = self.line_q(0x060) as u16;
                let hi = self.line_q(0x061) as u16;
                let seg = self.data_seg();
                let v = self.rd(0x062, seg, lo | hi << 8, w);
                self.set_reg(0, w, v);
                self.rni(0x063);
            }
            // MOV [addr],acc (064-067)
            0xA2 | 0xA3 => {
                let w = Width::from_w(op);
                let lo = self.line_q(0x064) as u16;
                let hi = self.line_q(0x065) as u16;
                let seg = self.data_seg();
                self.line(0x066);
                let v = self.get_reg(0, w);
                self.wr_rni(0x067, seg, lo | hi << 8, w, v);
            }
            0xA4..=0xA7 | 0xAA..=0xAF => self.string_op(op),
            // TEST acc,imm (09C-09F)
            0xA8 | 0xA9 => {
                let w = Width::from_w(op);
                let imm = self.imm(0x09c, w);
                let a = self.get_reg(0, w);
                self.line_nx(0x09e);
                self.logic(w, a & imm);
                self.rni(0x09f);
            }
            // MOV reg,imm (01C-01E)
            0xB0..=0xBF => {
                let w = if op & 8 != 0 {
                    Width::Word
                } else {
                    Width::Byte
                };
                let v = self.imm(0x01c, w);
                self.set_reg(op & 7, w, v);
                self.rni(0x01e);
            }
            // RET, RET imm (0BC-0BF, 0CC-0CF, FARRET). C0/C1 are aliases of
            // C2/C3.
            0xC0 | 0xC2 => {
                let lo = self.line_q(0x0cc) as u16;
                let hi = self.line_q(0x0cd) as u16;
                self.pen();
                self.far_ret(false);
                self.line(0x0ce);
                self.regs.sp = self.regs.sp.wrapping_add(lo | hi << 8);
                self.rni(0x0cf);
            }
            0xC1 | 0xC3 => {
                let ip = self.pop_line(0x0bc);
                self.line_susp(0x0bd);
                self.jump(ip);
                self.line(0x0be);
                self.rni(0x0bf);
            }
            // LES, LDS (0F0-0F7)
            0xC4 | 0xC5 => {
                let mut m = self.modrm();
                let (off, seg) = if m.is_reg() {
                    self.far_pointer_reg(&m)
                } else {
                    let off = self.ea(&mut m, Width::Word, true);
                    self.line(0x0f0);
                    self.line(0x0f1);
                    let seg = self.rd(0x0f2, m.seg, m.ea.wrapping_add(2), Width::Word);
                    (off, seg)
                };
                self.set_reg(m.reg, Width::Word, off);
                if op == 0xC4 {
                    self.regs.es = seg;
                } else {
                    self.regs.ds = seg;
                }
                self.rni(0x0f3);
            }
            // MOV r/m,imm (014-017)
            0xC6 | 0xC7 => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                self.ea(&mut m, w, false);
                let v = self.imm(0x014, w);
                self.wb_rni(0x016, &m, w, v);
            }
            // RETF imm (0CC-0CF, FARRET). C8 is an alias of CA.
            0xC8 | 0xCA => {
                let lo = self.line_q(0x0cc) as u16;
                let hi = self.line_q(0x0cd) as u16;
                self.pen();
                self.far_ret(true);
                self.line(0x0ce);
                self.regs.sp = self.regs.sp.wrapping_add(lo | hi << 8);
                self.rni(0x0cf);
            }
            // RETF (0C0-0C1, FARRET). C9 is an alias of CB.
            0xC9 | 0xCB => {
                self.line(0x0c0);
                self.pen();
                self.far_ret(true);
                self.rni(0x0c1);
            }
            // INT 3 (1B0-1B2)
            0xCC => {
                self.line(0x1b0);
                self.pen();
                self.line(0x1b2);
                self.pen();
                self.interrupt(3);
            }
            // INT imm (1A8-1A9)
            0xCD => {
                let v = self.line_q(0x1a8);
                self.line(0x1a9);
                self.pen();
                self.interrupt(v);
            }
            // INTO (1AC-1AF)
            0xCE => {
                self.line(0x1ac);
                if self.flag(OF) {
                    self.line(0x1ad);
                    self.pen();
                    self.line(0x1af);
                    self.pen();
                    self.interrupt(4);
                } else {
                    self.line(0x1ad);
                    self.rni(0x1ae);
                }
            }
            // IRET (0C8-0CB, FARRET)
            0xCF => {
                self.line(0x0c8);
                self.pen();
                self.far_ret(true);
                let f = self.pop_line(0x0c9);
                self.regs.flags = (f & MASK) | FIXED;
                self.line(0x0ca);
                self.rni(0x0cb);
            }
            // Rotate and shift by 1 (088-08A)
            0xD0 | 0xD1 => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                let v = self.ea(&mut m, w, true);
                self.line_wb_nx(0x088, &m, true);
                let r = self.shift(m.reg, w, v, 1);
                self.wb_rni(0x089, &m, w, r);
            }
            // Rotate and shift by CL (08C-093)
            0xD2 | 0xD3 => {
                let w = Width::from_w(op);
                let mut m = self.modrm();
                let v = self.ea(&mut m, w, true);
                let count = self.regs.cx as u8;
                self.line(0x08c);
                self.line(0x08d);
                self.line(0x08e);
                self.pen();
                self.line(0x090);
                for _ in 0..count {
                    self.line(0x091);
                    self.pen();
                    self.line(0x08f);
                    self.line(0x090);
                }
                self.line(0x091);
                let r = self.shift(m.reg, w, v, count);
                self.wb_rni(0x092, &m, w, r);
            }
            // AAM (174-179, CORD)
            0xD4 => {
                let base = self.line_q(0x174);
                self.line(0x175);
                self.line(0x176);
                self.pen();
                let mut t = Temps::new(Width::Byte, self.eu.rep.is_some());
                t.c = self.regs.ax & 0xFF;
                t.b = base as u16;
                if !self.cord(&mut t) {
                    self.aam(base);
                    self.divide_error();
                    return;
                }
                self.line(0x177);
                self.aam(base);
                self.line_nx(0x178);
                self.rni(0x179);
            }
            // AAD (170-173, CORX, AAEND)
            0xD5 => {
                let base = self.line_q(0x170);
                self.line(0x171);
                self.pen();
                let ah = self.regs.ax >> 8;
                self.corx(Width::Byte, base as u16, ah);
                self.line(0x172);
                self.line(0x173);
                self.pen();
                self.aad(base);
                self.rni(0x179);
            }
            // SALC (0A0-0A2)
            0xD6 => {
                self.line(0x0a0);
                if self.flag(CF) {
                    self.pen();
                    self.set_reg(0, Width::Byte, 0xFF);
                    self.rni(0x0a2);
                } else {
                    self.set_reg(0, Width::Byte, 0);
                    self.rni(0x0a1);
                }
            }
            // XLAT (10C-110)
            0xD7 => {
                self.line(0x10c);
                self.line(0x10d);
                self.line(0x10e);
                let off = self.regs.bx.wrapping_add(self.regs.ax & 0xFF);
                let seg = self.data_seg();
                let v = self.rd(0x10f, seg, off, Width::Byte);
                self.set_reg(0, Width::Byte, v);
                self.rni(0x110);
            }
            // ESC (108): no coprocessor; a memory operand is still read.
            0xD8..=0xDF => {
                let mut m = self.modrm();
                self.ea(&mut m, Width::Word, true);
                self.rni(0x108);
            }
            // LOOPNE, LOOPE (138-13C)
            0xE0 | 0xE1 => {
                self.line(0x138);
                self.regs.cx = self.regs.cx.wrapping_sub(1);
                self.line(0x139);
                let rel = self.line_q(0x13a) as i8 as u16;
                if self.flag(ZF) != (op & 1 != 0) {
                    self.pen();
                    self.rni(0x13c);
                } else if self.regs.cx != 0 {
                    self.line(0x13b);
                    self.pen();
                    self.rel_jump(rel);
                } else {
                    self.line(0x13b);
                    self.rni(0x13c);
                }
            }
            // LOOP (140-143)
            0xE2 => {
                self.line(0x140);
                self.regs.cx = self.regs.cx.wrapping_sub(1);
                self.line(0x141);
                let rel = self.line_q(0x142) as i8 as u16;
                if self.regs.cx != 0 {
                    self.pen();
                    self.rel_jump(rel);
                } else {
                    self.rni(0x143);
                }
            }
            // JCXZ (134-137, 1FC)
            0xE3 => {
                self.line(0x134);
                self.line(0x135);
                let rel = self.line_q(0x136) as i8 as u16;
                if self.regs.cx == 0 {
                    self.line(0x137);
                    self.pen();
                    self.rel_jump(rel);
                } else {
                    self.pen();
                    self.rni(0x1fc);
                }
            }
            // IN acc,imm (0AC-0AF)
            0xE4 | 0xE5 => {
                let w = Width::from_w(op);
                let port = self.line_q(0x0ac) as u16;
                self.line(0x0ad);
                let v = self.io_rd(0x0ae, port, w);
                self.set_reg(0, w, v);
                self.rni(0x0af);
            }
            // OUT imm,acc (0B0-0B3)
            0xE6 | 0xE7 => {
                let w = Width::from_w(op);
                let port = self.line_q(0x0b0) as u16;
                self.line(0x0b1);
                self.line(0x0b2);
                let v = self.get_reg(0, w);
                self.io_wr_rni(0x0b3, port, w, v);
            }
            // CALL near direct (07C-083)
            0xE8 => {
                let lo = self.line_q(0x07c) as u16;
                let hi = self.line_q(0x07d) as u16;
                self.line_susp(0x07e);
                self.line_corr(0x07f);
                let ret = self.ip();
                self.line(0x080);
                self.jump(ret.wrapping_add(lo | hi << 8));
                self.line(0x081);
                self.line(0x082);
                self.pen();
                let sp = self.regs.sp.wrapping_sub(2);
                self.regs.sp = sp;
                self.wr_rni(0x083, SegReg::SS, sp, Width::Word, ret);
            }
            // JMP near, JMP short (0D0-0D5)
            0xE9 => {
                let lo = self.line_q(0x0d0) as u16;
                let hi = self.line_q(0x0d1) as u16;
                self.rel_jump(lo | hi << 8);
            }
            0xEB => {
                let rel = self.line_q(0x0d0) as i8 as u16;
                self.pen();
                self.rel_jump(rel);
            }
            // JMP far direct (0E0-0E6)
            0xEA => {
                let lo = self.line_q(0x0e0) as u16;
                let hi = self.line_q(0x0e1) as u16;
                let ip = lo | hi << 8;
                let lo = self.line_q(0x0e2) as u16;
                let hi = self.line_q(0x0e3) as u16;
                self.line_susp(0x0e4);
                self.line(0x0e5);
                self.regs.cs = lo | hi << 8;
                self.jump(ip);
                self.rni(0x0e6);
            }
            // IN acc,DX (0B4-0B5)
            0xEC | 0xED => {
                let w = Width::from_w(op);
                let port = self.regs.dx;
                let v = self.io_rd(0x0b4, port, w);
                self.set_reg(0, w, v);
                self.rni(0x0b5);
            }
            // OUT DX,acc (0B8-0B9)
            0xEE | 0xEF => {
                let w = Width::from_w(op);
                let port = self.regs.dx;
                self.line(0x0b8);
                let v = self.get_reg(0, w);
                self.io_wr_rni(0x0b9, port, w, v);
            }
            // HLT has no microcode. Prefetching stops, a bus cycle under way
            // finishes, and the bus unit runs a halt cycle: ALE with status
            // 011 and no data strobe, as the data sheet gives it. The clocks
            // around it are not in the SingleStepTests captures.
            0xF4 => {
                self.line_susp(0);
                self.line_bus(0, BusKind::Halt, None, 0, None, 0);
                self.eu.halted = true;
            }
            0xF6 | 0xF7 => self.group3(op),
            // FE/FF: INC, DEC, CALL, JMP, PUSH
            0xFE | 0xFF => self.group45(op),
            // CMC, CLC, STC, CLI, STI, CLD, STD: no microcode.
            _ => {
                match op {
                    0xF5 => {
                        let c = self.flag(CF);
                        self.set_flag(CF, !c);
                    }
                    0xF8 => self.set_flag(CF, false),
                    0xF9 => self.set_flag(CF, true),
                    0xFA => self.set_flag(IF, false),
                    0xFB => self.set_flag(IF, true),
                    0xFC => self.set_flag(DF, false),
                    0xFD => self.set_flag(DF, true),
                    _ => {}
                }
                self.rni(0);
            }
        }
    }

    /// An immediate operand: one Q line, then a second for a word or the
    /// L8 jump over it for a byte.
    fn imm(&mut self, mc: u16, w: Width) -> u16 {
        let lo = self.line_q(mc) as u16;
        match w {
            Width::Byte => {
                self.pen();
                lo
            }
            Width::Word => lo | (self.line_q(mc + 1) as u16) << 8,
        }
    }

    /// Lines that decrement SP by two, then a W,RNI line that writes `v` there.
    fn push_rni(&mut self, mc: u16, v: u16) {
        self.line(mc);
        self.line(mc + 1);
        self.regs.sp = self.regs.sp.wrapping_sub(2);
        self.line(mc + 2);
        let sp = self.regs.sp;
        self.wr_rni(mc + 3, SegReg::SS, sp, Width::Word, v);
    }

    /// A line that reads the word at SS:SP and adds two to SP.
    fn pop_line(&mut self, mc: u16) -> u16 {
        let sp = self.regs.sp;
        let v = self.rd(mc, SegReg::SS, sp, Width::Word);
        self.regs.sp = sp.wrapping_add(2);
        v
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

    /// RELJMP (0D2-0D5): stop prefetching, correct the PC for the queue,
    /// add the displacement and refill the queue from there.
    fn rel_jump(&mut self, rel: u16) {
        self.line_susp(0x0d2);
        self.line_corr(0x0d3);
        let ip = self.ip();
        self.line(0x0d4);
        self.jump(ip.wrapping_add(rel));
        self.rni(0x0d5);
    }

    /// FARCALL (06B), then FARCALL2.
    fn far_call(&mut self, cs: u16, ip: u16) {
        self.line_susp(0x06b);
        let sp = self.regs.sp;
        self.far_call2(cs, ip, sp);
    }

    /// FARRET (0C2-0C7): pop IP, and CS if `far`, and refill the queue.
    /// Ends with the return to the caller.
    fn far_ret(&mut self, far: bool) {
        let ip = self.pop_line(0x0c2);
        self.line_susp(0x0c3);
        if far {
            self.line(0x0c4);
            self.pen();
            let cs = self.pop_line(0x0c6);
            self.regs.cs = cs;
            self.jump(ip);
            self.line(0x0c7);
        } else {
            self.line(0x0c4);
            self.jump(ip);
            self.line(0x0c5);
        }
        self.pen();
    }

    // ---------------------------------------------------------------------
    // F6/F7: TEST, NOT, NEG, MUL, IMUL, DIV, IDIV
    // ---------------------------------------------------------------------

    fn group3(&mut self, op: u8) {
        let w = Width::from_w(op);
        let mut m = self.modrm();
        // These groups pick their routine from the reg field, which
        // costs a clock that a memory operand's EA calculation hides.
        if m.is_reg() {
            self.tick();
        }
        let v = self.ea(&mut m, w, true);
        match m.reg {
            // TEST r/m,imm (098-09B)
            0 | 1 => {
                let imm = self.imm(0x098, w);
                self.line_wb_nx(0x09a, &m, true);
                self.logic(w, v & imm);
                self.rni(0x09b);
            }
            // NOT (04C-04E)
            2 => {
                self.line_wb_nx(0x04c, &m, true);
                self.wb_rni(0x04d, &m, w, !v);
            }
            // NEG (050-052)
            3 => {
                self.line_wb_nx(0x050, &m, true);
                let r = self.sub(w, 0, v, false);
                self.wb_rni(0x051, &m, w, r);
            }
            4 | 5 => self.mul_lines(w, v, m.reg == 5),
            _ => self.div_lines(w, v, m.reg == 7),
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
    }

    /// Returns false on a divide error.
    fn divide(&mut self, w: Width, v: u16, signed: bool) -> bool {
        let negate = signed && self.eu.rep.is_some();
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
        let mut m = self.modrm();
        // These groups pick their routine from the reg field, which
        // costs a clock that a memory operand's EA calculation hides.
        if m.is_reg() {
            self.tick();
        }
        match m.reg {
            // INC/DEC r/m (020-022)
            0 | 1 => {
                let v = self.ea(&mut m, w, true);
                self.line_wb_nx(0x020, &m, true);
                let r = if m.reg == 0 {
                    self.inc(w, v)
                } else {
                    self.dec(w, v)
                };
                self.wb_rni(0x021, &m, w, r);
            }
            // CALL r/m (074-07A)
            2 => {
                let target = self.ea(&mut m, w, true);
                self.line_susp(0x074);
                self.line_corr(0x075);
                let ret = self.ip();
                self.line(0x076);
                let sp = self.regs.sp;
                self.near_call(target, ret, sp);
            }
            // CALL far r/m (068-06A, then FARCALL)
            3 => {
                let (ip, cs) = if m.is_reg() {
                    self.far_pointer_reg(&m)
                } else {
                    let ip = self.ea(&mut m, Width::Word, true);
                    self.line(0x068);
                    let cs = self.rd(0x069, m.seg, m.ea.wrapping_add(2), Width::Word);
                    self.line(0x06a);
                    (ip, cs)
                };
                self.far_call(cs, ip);
            }
            // JMP r/m (0D8-0D9)
            4 => {
                let target = self.ea(&mut m, w, true);
                self.line_susp(0x0d8);
                self.jump(target);
                self.rni(0x0d9);
            }
            // JMP far r/m (0DC-0DF)
            5 => {
                let (ip, cs) = if m.is_reg() {
                    let (ip, cs) = self.far_pointer_reg(&m);
                    self.line(0x0dc);
                    self.line_susp(0x0dd);
                    (ip, cs)
                } else {
                    let ip = self.ea(&mut m, Width::Word, true);
                    self.line(0x0dc);
                    self.line_susp(0x0dd);
                    let cs = self.rd(0x0de, m.seg, m.ea.wrapping_add(2), Width::Word);
                    (ip, cs)
                };
                self.regs.cs = cs;
                self.jump(ip);
                self.rni(0x0df);
            }
            // PUSH r/m (024-027). PUSH SP pushes SP after the decrement.
            _ => {
                let v = self.ea(&mut m, w, true);
                let v = if m.is_reg() && m.rm == 4 && w == Width::Word {
                    self.regs.sp.wrapping_sub(2)
                } else {
                    v
                };
                self.push_rni(0x024, v);
            }
        }
    }

    /// The offset and segment of an m16:16 operand given as a register. The
    /// 8086 reads from the last address it computed; this uses the register
    /// and the one after it.
    fn far_pointer_reg(&self, m: &ModRm) -> (u16, u16) {
        let ip = self.get_reg(m.rm, Width::Word);
        (ip, self.regs.get16(Reg16::from_index(m.rm + 1)))
    }

    // ---------------------------------------------------------------------
    // String instructions
    // ---------------------------------------------------------------------

    /// RPTS (112-116): with a REP prefix, end the instruction if CX is 0.
    /// Returns whether to go on.
    fn rpts(&mut self) -> bool {
        self.pen();
        self.line(0x112);
        self.line(0x113);
        if self.regs.cx == 0 {
            self.line(0x114);
            self.rni(0x115);
            false
        } else {
            self.line(0x114);
            self.pen();
            self.line(0x116);
            self.pen();
            true
        }
    }

    /// RPTI (118-11B): an interrupt is waiting in the middle of a repeated
    /// string instruction. CX keeps the count so far, and IP goes back two
    /// bytes, to the prefix just before the opcode, so the instruction
    /// carries on after the interrupt returns. With two prefixes only the
    /// second is run again, as on the real chip.
    fn rpti(&mut self) {
        self.pen();
        self.line_susp(0x118);
        self.line_corr(0x119);
        let ip = self.ip();
        self.line(0x11a);
        self.jump(ip.wrapping_sub(2));
        self.rni(0x11b);
    }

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
        match op {
            // STOS (11C-11F, 1F0-1F1)
            0xAA | 0xAB => {
                self.line(0x11c);
                if rep.is_some() && !self.rpts() {
                    return;
                }
                loop {
                    let v = self.get_reg(0, w);
                    let di = self.regs.di;
                    self.wr(0x11d, SegReg::ES, di, w, v);
                    self.regs.di = di.wrapping_add(step);
                    self.line(0x11e);
                    if rep.is_none() {
                        self.pen();
                        self.rni(0x1f1);
                        return;
                    }
                    self.regs.cx = self.regs.cx.wrapping_sub(1);
                    let int = self.interrupt_pending();
                    self.line(0x11f);
                    if int {
                        self.rpti();
                        return;
                    }
                    self.line(0x1f0);
                    if self.regs.cx == 0 {
                        self.rni(0x1f1);
                        return;
                    }
                    self.pen();
                }
            }
            // MOVS, LODS (12C-133, 1F8-1F9)
            0xA4 | 0xA5 | 0xAC | 0xAD => {
                let movs = op & 8 == 0;
                self.line(0x12c);
                if rep.is_some() && !self.rpts() {
                    return;
                }
                loop {
                    let si = self.regs.si;
                    let v = self.rd(0x12d, src, si, w);
                    self.regs.si = si.wrapping_add(step);
                    self.line(0x12e);
                    if movs {
                        let di = self.regs.di;
                        self.wr(0x12f, SegReg::ES, di, w, v);
                        self.regs.di = di.wrapping_add(step);
                        if rep.is_none() {
                            self.line(0x130);
                            self.pen();
                            self.rni(0x133);
                            return;
                        }
                        self.line(0x130);
                    } else {
                        self.pen();
                        self.set_reg(0, w, v);
                        self.line(0x1f8);
                        if rep.is_none() {
                            self.rni(0x1f9);
                            return;
                        }
                        self.pen();
                    }
                    self.regs.cx = self.regs.cx.wrapping_sub(1);
                    let int = self.interrupt_pending();
                    self.line(0x131);
                    if int {
                        self.rpti();
                        return;
                    }
                    self.line(0x132);
                    if self.regs.cx == 0 {
                        self.rni(0x133);
                        return;
                    }
                    self.pen();
                }
            }
            // CMPS, SCAS (120-12B, 1F4)
            _ => {
                let cmps = op & 8 == 0;
                self.line(0x120);
                if rep.is_some() && !self.rpts() {
                    return;
                }
                loop {
                    let a = if cmps {
                        self.line(0x121);
                        let si = self.regs.si;
                        let a = self.rd(0x122, src, si, w);
                        self.regs.si = si.wrapping_add(step);
                        self.line(0x123);
                        self.line(0x124);
                        a
                    } else {
                        self.line(0x121);
                        self.pen();
                        self.get_reg(0, w)
                    };
                    let di = self.regs.di;
                    let b = self.rd(0x125, SegReg::ES, di, w);
                    self.regs.di = di.wrapping_add(step);
                    self.line(0x126);
                    self.sub(w, a, b, false);
                    self.line(0x127);
                    let Some(rep) = rep else {
                        self.line(0x128);
                        self.pen();
                        self.rni(0x1f4);
                        return;
                    };
                    self.regs.cx = self.regs.cx.wrapping_sub(1);
                    self.line(0x128);
                    if self.flag(ZF) != (rep == Rep::Zero) {
                        self.line(0x129);
                        self.pen();
                        self.rni(0x1f4);
                        return;
                    }
                    self.line(0x129);
                    let int = self.interrupt_pending();
                    self.line(0x12a);
                    if int {
                        self.rpti();
                        return;
                    }
                    if self.regs.cx == 0 {
                        self.line(0x12b);
                        self.rni(0x1f4);
                        return;
                    }
                    self.line(0x12b);
                    self.pen();
                }
            }
        }
    }

    // ---------------------------------------------------------------------
    // Multiply and divide
    // ---------------------------------------------------------------------

    /// CORX (17F-187): the shift-and-add loop, one pass for each bit of the
    /// multiplier `mr`, low bit first. A set bit takes the ADD lines.
    fn corx(&mut self, w: Width, mr: u16, _md: u16) {
        self.line(0x17f);
        self.line(0x180);
        for i in 0..w.bits() {
            self.line(0x181);
            if mr >> i & 1 != 0 {
                self.line(0x182);
                self.line(0x183);
            } else {
                self.pen();
            }
            self.line(0x184);
            self.line(0x185);
            self.line(0x186);
            if i + 1 < w.bits() {
                self.pen();
            }
        }
        self.line(0x187);
        self.pen();
    }

    /// CORD (188-197): the shift-and-subtract loop on the temporaries.
    /// `t.a:t.c` is the dividend and `t.b` the divisor; it leaves the
    /// complemented quotient in `t.c` and the remainder in `t.a`. Returns
    /// false on a divide overflow, after jumping to INT0.
    fn cord(&mut self, t: &mut Temps) -> bool {
        self.line(0x188);
        // 189: the trial subtraction sets CY when it borrows.
        self.line(0x189);
        t.cy = t.a < t.b;
        let mut count = t.bits - 1;
        self.line(0x18a);
        if !t.cy {
            self.pen();
            return false;
        }
        loop {
            self.line(0x18b);
            self.line(0x18c);
            t.c = t.lrcy(t.c);
            self.line(0x18d);
            t.a = t.lrcy(t.a);
            self.line(0x18e);
            let diff = t.a.wrapping_sub(t.b) & t.mask;
            let borrow = t.a < t.b;
            if t.cy {
                // A bit came out of the top: the subtraction always fits.
                self.pen();
                self.line(0x195);
                t.cy = false;
            } else {
                self.line(0x18f);
                t.cy = borrow;
                self.line(0x190);
                if t.cy {
                    self.line(0x191);
                    if count != 0 {
                        count -= 1;
                        self.pen();
                        continue;
                    }
                    break;
                }
                self.pen();
            }
            self.line(0x196);
            t.a = diff;
            if count != 0 {
                count -= 1;
                self.pen();
                continue;
            }
            self.line(0x197);
            self.pen();
            break;
        }
        self.line(0x192);
        self.line(0x193);
        t.c = t.lrcy(t.c);
        self.line(0x194);
        self.pen();
        true
    }

    /// The jump to INT0 (1A7) and on to the interrupt routine. The traces
    /// show one extra clock over the two lines, not two; which jump it
    /// belongs to cannot be told from the bus.
    fn divide_error(&mut self) {
        self.pen();
        self.line(0x1a7);
        self.interrupt(0);
    }

    /// MUL and IMUL (150-157), with PREIMUL, CORX, NEGATE and the
    /// carry/overflow checks. The temporaries decide the path and so the
    /// timing; the registers and flags get the result from `multiply`.
    fn mul_lines(&mut self, w: Width, v: u16, signed: bool) {
        let mut t = Temps::new(w, self.eu.rep.is_some());
        self.line(0x150);
        t.c = self.get_reg(0, w) & t.mask;
        self.line(0x151);
        t.b = v & t.mask;
        t.cy = t.c & t.top != 0;
        if signed {
            self.pen();
            self.preimul(&mut t);
        }
        self.line(0x152);
        self.pen();
        self.corx(w, t.c, t.b);
        let p = t.c as u32 * t.b as u32;
        t.a = (p >> t.bits) as u16 & t.mask;
        t.c = p as u16 & t.mask;
        self.line(0x153);
        if t.f1 {
            self.pen();
            self.negate_ac(&mut t);
            self.check_b(&mut t);
        }
        self.multiply(w, v, signed);
        self.line(0x154);
        if signed {
            // IMULCOF (1CD-1D1): is the high half just the sign of the low?
            self.pen();
            self.line(0x1cd);
            self.line(0x1ce);
            let sign = (t.c & t.top != 0) as u16;
            self.line(0x1cf);
            let z = t.a.wrapping_add(sign) & t.mask == 0;
            self.cof_tail(z);
            self.line(0x155);
            self.pen();
        } else {
            self.line(0x155);
            self.line(0x156);
            // MULCOF (1D2-1D3): is the high half zero?
            self.pen();
            self.line(0x1d2);
            self.line(0x1d3);
            self.pen();
            self.cof_tail(t.a == 0);
        }
        self.rni(0x157);
    }

    /// 1D0-1D1 and 1CC: clear or set CF and OF, then return.
    fn cof_tail(&mut self, z: bool) {
        self.line(0x1d0);
        if z {
            self.pen();
            self.line(0x1cc);
        } else {
            self.line(0x1d1);
        }
        self.pen();
    }

    /// PREIMUL (1C0-1C3): make the multiplicand positive, flipping F1,
    /// then the multiplier through 1BB-1BF.
    fn preimul(&mut self, t: &mut Temps) {
        self.line(0x1c0);
        self.line(0x1c1);
        if t.cy {
            self.line(0x1c2);
            t.c = t.c.wrapping_neg() & t.mask;
            t.f1 = !t.f1;
            self.line(0x1c3);
        }
        self.pen();
        self.check_b(t);
    }

    /// DIV and IDIV (160-167), with PREIDIV, CORD and POSTIDIV. The
    /// temporaries decide the path and so the timing; the registers get the
    /// result from `divide`.
    fn div_lines(&mut self, w: Width, v: u16, signed: bool) {
        let (hi, lo) = match w {
            Width::Byte => (self.regs.ax >> 8, self.regs.ax & 0xFF),
            Width::Word => (self.regs.dx, self.regs.ax),
        };
        let mut t = Temps::new(w, self.eu.rep.is_some());
        self.line(0x160);
        t.a = hi;
        self.line(0x161);
        t.c = lo;
        self.line(0x162);
        t.b = v & t.mask;
        t.cy = t.a & t.top != 0;
        if signed {
            self.pen();
            self.preidiv(&mut t);
        }
        self.line(0x163);
        self.pen();
        if !self.cord(&mut t) {
            self.divide_error();
            return;
        }
        self.line(0x164);
        // 165: COM1 tmpc. Its carry out is the operand's top bit, which
        // POSTIDIV reads as "the quotient fits in a signed result".
        self.line(0x165);
        t.cy = t.c & t.top != 0;
        if signed {
            t.b = hi;
            self.pen();
            if !self.postidiv(&mut t) {
                // From POSTIDIV the traces show one clock more than from
                // CORD.
                self.pen();
                self.divide_error();
                return;
            }
        }
        if !self.divide(w, v, signed) {
            // The temporaries and `divide` disagree; trust `divide`.
            self.interrupt(0);
            return;
        }
        self.line_nx(0x166);
        self.rni(0x167);
    }

    /// PREIDIV (1B4-1BF): make the dividend and divisor positive, flipping
    /// F1 for each one that was negative.
    fn preidiv(&mut self, t: &mut Temps) {
        self.line(0x1b4);
        self.line(0x1b5);
        if !t.cy {
            self.pen();
        } else {
            self.negate_ac(t);
        }
        self.check_b(t);
    }

    /// NEGATE (1B6-1BA): negate `t.a:t.c`, flipping F1.
    fn negate_ac(&mut self, t: &mut Temps) {
        self.line(0x1b6);
        self.line(0x1b7);
        t.cy = t.c != 0;
        t.c = t.c.wrapping_neg() & t.mask;
        self.line(0x1b8);
        if t.cy {
            self.pen();
            t.a = !t.a & t.mask;
        } else {
            self.line(0x1b9);
            t.a = t.a.wrapping_neg() & t.mask;
        }
        self.line(0x1ba);
        t.f1 = !t.f1;
    }

    /// 1BB-1BF: make `t.b` positive, flipping F1 if it was negative, then
    /// return.
    fn check_b(&mut self, t: &mut Temps) {
        self.line(0x1bb);
        self.line(0x1bc);
        t.cy = t.b & t.top != 0;
        self.line(0x1bd);
        if t.cy {
            self.line(0x1be);
            t.b = t.b.wrapping_neg() & t.mask;
            t.f1 = !t.f1;
        } else {
            self.pen();
            self.line(0x1bf);
        }
        self.pen();
    }

    /// POSTIDIV (1C4-1CC): overflow check and signs of the results.
    fn postidiv(&mut self, t: &mut Temps) -> bool {
        self.line(0x1c4);
        if !t.cy {
            return false;
        }
        self.line(0x1c5);
        self.line(0x1c6);
        t.cy = t.b & t.top != 0;
        self.line(0x1c7);
        if t.cy {
            self.line(0x1c8);
        } else {
            self.pen();
        }
        self.line(0x1c9);
        self.line(0x1ca);
        if t.f1 {
            self.pen();
        } else {
            self.line(0x1cb);
        }
        self.line(0x1cc);
        self.pen();
        true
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
    }

    fn aaa(&mut self) -> bool {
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
        adjust
    }

    fn aas(&mut self) -> bool {
        let adjust = self.regs.ax & 0x0F > 9 || self.flag(AF);
        if adjust {
            let al = (self.regs.ax as u8).wrapping_sub(6);
            let ah = ((self.regs.ax >> 8) as u8).wrapping_sub(1);
            self.regs.ax = ((ah as u16) << 8) | al as u16;
        }
        self.set_flag(AF, adjust);
        self.set_flag(CF, adjust);
        self.regs.ax &= 0xFF0F;
        adjust
    }

    /// Returns false on a divide error.
    fn aam(&mut self, base: u8) -> bool {
        if base == 0 {
            // The divide error leaves the flags as for a logic result of 0.
            self.logic(Width::Byte, 0);
            return false;
        }
        let al = self.regs.ax as u8;
        let ah = al / base;
        let al = al % base;
        self.regs.ax = ((ah as u16) << 8) | al as u16;
        self.set_szp(Width::Byte, al as u32);
        true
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
    }
}

/// The microcode temporaries that multiply and divide work in.
pub(super) struct Temps {
    pub a: u16,
    pub b: u16,
    pub c: u16,
    pub cy: bool,
    pub f1: bool,
    pub mask: u16,
    pub top: u16,
    pub bits: u32,
}

impl Temps {
    fn new(w: Width, f1: bool) -> Self {
        Temps {
            a: 0,
            b: 0,
            c: 0,
            cy: false,
            f1,
            mask: w.mask() as u16,
            top: w.sign() as u16,
            bits: w.bits(),
        }
    }

    /// LRCY: rotate left through CY.
    fn lrcy(&mut self, v: u16) -> u16 {
        let out = v & self.top != 0;
        let r = ((v << 1) | self.cy as u16) & self.mask;
        self.cy = out;
        r
    }
}
