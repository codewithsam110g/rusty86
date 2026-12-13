//! The execution unit: the instruction loop, prefixes, operand decoding and
//! the helpers instructions use to reach memory, the stack and the queue.

use super::alu::Width;
use super::biu::BusKind;
use super::{Cpu, QueueOp, StepResult};
use crate::bus::Bus;
use crate::regs::{Reg8, Reg16, SegReg, flag, phys};

/// REP prefix kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rep {
    /// F2: repeat while not zero (for CMPS and SCAS).
    NotZero,
    /// F3: repeat while zero (for CMPS and SCAS), or plain repeat.
    Zero,
}

#[derive(Debug, Clone, Default)]
pub(super) struct EuState {
    pub halted: bool,
    pub seg_override: Option<SegReg>,
    pub rep: Option<Rep>,
    pub lock: bool,
    /// Interrupts are held off until after the next instruction (after a
    /// prefix, MOV/POP to a segment register, STI is not one on the 8086).
    pub inhibit: bool,
    pub opcode: u8,
}

/// A decoded mod-reg-r/m byte, with its effective address if it names memory.
#[derive(Debug, Clone, Copy)]
pub(super) struct ModRm {
    pub md: u8,
    pub reg: u8,
    pub rm: u8,
    pub seg: SegReg,
    pub ea: u16,
}

impl ModRm {
    pub fn is_reg(&self) -> bool {
        self.md == 3
    }
}

impl<B: Bus> Cpu<B> {
    /// Run one instruction, with its prefixes, then take any pending
    /// interrupt or single-step trap.
    pub fn step(&mut self) -> StepResult {
        if self.eu.halted {
            if self.interrupt_pending() {
                self.eu.halted = false;
                self.service_interrupts();
                return StepResult::Normal;
            }
            self.tick();
            return StepResult::Halted;
        }

        let trap = self.flag(flag::TF);
        self.eu.seg_override = None;
        self.eu.rep = None;
        self.eu.lock = false;
        let was_inhibited = std::mem::take(&mut self.eu.inhibit);

        let mut op = self.q_first();
        loop {
            match op {
                0x26 | 0x2E | 0x36 | 0x3E => {
                    self.eu.seg_override = Some(SegReg::from_index((op >> 3) & 3));
                }
                0xF0 | 0xF1 => self.eu.lock = true,
                0xF2 => self.eu.rep = Some(Rep::NotZero),
                0xF3 => self.eu.rep = Some(Rep::Zero),
                _ => break,
            }
            self.tick();
            op = self.q_first();
        }
        self.eu.opcode = op;
        self.execute(op);

        if self.eu.halted {
            return StepResult::Halted;
        }
        if !was_inhibited && !self.eu.inhibit {
            if trap {
                self.interrupt(1);
            } else {
                self.service_interrupts();
            }
        }
        StepResult::Normal
    }

    fn interrupt_pending(&self) -> bool {
        self.bus.intr() && self.flag(flag::IF)
    }

    fn service_interrupts(&mut self) {
        if self.bus.take_nmi() {
            self.interrupt(2);
        } else if self.interrupt_pending() {
            // Two INTA cycles; the vector comes on the second.
            self.bus_cycle(BusKind::IntAck, None, 0, false, 0);
            let v = self.bus_cycle(BusKind::IntAck, None, 0, false, 0) as u8;
            self.interrupt(v);
        }
    }

    /// Take the first byte of an instruction from the queue.
    pub(super) fn q_first(&mut self) -> u8 {
        self.q_take(QueueOp::First)
    }

    /// Take the next instruction byte from the queue.
    pub(super) fn q_byte(&mut self) -> u8 {
        self.q_take(QueueOp::Subsequent)
    }

    pub(super) fn q_word(&mut self) -> u16 {
        let lo = self.q_byte() as u16;
        self.tick();
        let hi = self.q_byte() as u16;
        lo | (hi << 8)
    }

    fn q_take(&mut self, op: QueueOp) -> u8 {
        loop {
            if self.queue_op == QueueOp::Idle
                && let Some(b) = self.biu.queue.pop()
            {
                self.queue_op = op;
                self.queue_byte = b;
                return b;
            }
            self.tick();
        }
    }

    /// The address of the next instruction byte (IP corrected for the queue).
    pub(super) fn ip(&self) -> u16 {
        self.biu.pc.wrapping_sub(self.biu.queue.len() as u16)
    }

    /// Stop prefetching ahead of a change of flow.
    pub(super) fn suspend(&mut self) {
        self.biu.suspended = true;
    }

    /// Empty the queue and continue fetching at `ip` in the current CS.
    pub(super) fn jump(&mut self, ip: u16) {
        self.queue_op = QueueOp::Flush;
        self.biu.flush_to(ip);
    }

    /// Spend `n` clocks.
    pub(super) fn clk(&mut self, n: u32) {
        for _ in 0..n {
            self.tick();
        }
    }

    // ---------------------------------------------------------------------
    // Operands
    // ---------------------------------------------------------------------

    /// Read a mod-reg-r/m byte and any displacement, and work out the
    /// effective address.
    pub(super) fn modrm(&mut self) -> ModRm {
        let b = self.q_byte();
        let md = b >> 6;
        let reg = (b >> 3) & 7;
        let rm = b & 7;
        let mut m = ModRm {
            md,
            reg,
            rm,
            seg: SegReg::DS,
            ea: 0,
        };
        if md == 3 {
            return m;
        }
        let r = &self.regs;
        let (base, default_seg, clocks) = match rm {
            0 => (r.bx.wrapping_add(r.si), SegReg::DS, 7),
            1 => (r.bx.wrapping_add(r.di), SegReg::DS, 8),
            2 => (r.bp.wrapping_add(r.si), SegReg::SS, 8),
            3 => (r.bp.wrapping_add(r.di), SegReg::SS, 7),
            4 => (r.si, SegReg::DS, 5),
            5 => (r.di, SegReg::DS, 5),
            6 => (r.bp, SegReg::SS, 5),
            _ => (r.bx, SegReg::DS, 5),
        };
        let (ea, seg, clocks) = match md {
            0 if rm == 6 => {
                self.tick();
                let d = self.q_word();
                (d, SegReg::DS, 6)
            }
            0 => (base, default_seg, clocks),
            1 => {
                self.tick();
                let d = self.q_byte() as i8 as u16;
                (base.wrapping_add(d), default_seg, clocks + 4)
            }
            _ => {
                self.tick();
                let d = self.q_word();
                (base.wrapping_add(d), default_seg, clocks + 4)
            }
        };
        self.clk(clocks);
        m.ea = ea;
        m.seg = self.eu.seg_override.unwrap_or(seg);
        m
    }

    pub(super) fn get_rm(&mut self, m: &ModRm, w: Width) -> u16 {
        if m.is_reg() {
            self.get_reg(m.rm, w)
        } else {
            self.read(m.seg, m.ea, w)
        }
    }

    pub(super) fn set_rm(&mut self, m: &ModRm, w: Width, v: u16) {
        if m.is_reg() {
            self.set_reg(m.rm, w, v);
        } else {
            self.write(m.seg, m.ea, w, v);
        }
    }

    pub(super) fn get_reg(&self, i: u8, w: Width) -> u16 {
        match w {
            Width::Byte => self.regs.get8(Reg8::from_index(i)) as u16,
            Width::Word => self.regs.get16(Reg16::from_index(i)),
        }
    }

    pub(super) fn set_reg(&mut self, i: u8, w: Width, v: u16) {
        match w {
            Width::Byte => self.regs.set8(Reg8::from_index(i), v as u8),
            Width::Word => self.regs.set16(Reg16::from_index(i), v),
        }
    }

    /// The segment for a default-DS access, after any override.
    pub(super) fn data_seg(&self) -> SegReg {
        self.eu.seg_override.unwrap_or(SegReg::DS)
    }

    // ---------------------------------------------------------------------
    // Memory, I/O and the stack
    // ---------------------------------------------------------------------

    /// Read memory at `seg:off`. A word at an odd offset takes two bus cycles,
    /// and its second byte wraps within the segment.
    pub(super) fn read(&mut self, seg: SegReg, off: u16, w: Width) -> u16 {
        let base = self.regs.seg(seg);
        self.read_at(Some(seg), base, off, w)
    }

    pub(super) fn read_at(&mut self, seg: Option<SegReg>, base: u16, off: u16, w: Width) -> u16 {
        match w {
            Width::Byte => self.bus_cycle(BusKind::MemRead, seg, phys(base, off), false, 0) & 0xFF,
            Width::Word if off & 1 == 0 => {
                self.bus_cycle(BusKind::MemRead, seg, phys(base, off), true, 0)
            }
            Width::Word => {
                let lo = self.bus_cycle(BusKind::MemRead, seg, phys(base, off), false, 0) & 0xFF;
                let hi = self.bus_cycle(
                    BusKind::MemRead,
                    seg,
                    phys(base, off.wrapping_add(1)),
                    false,
                    0,
                ) & 0xFF;
                lo | (hi << 8)
            }
        }
    }

    pub(super) fn write(&mut self, seg: SegReg, off: u16, w: Width, v: u16) {
        let base = self.regs.seg(seg);
        self.write_at(Some(seg), base, off, w, v);
    }

    pub(super) fn write_at(&mut self, seg: Option<SegReg>, base: u16, off: u16, w: Width, v: u16) {
        match w {
            Width::Byte => {
                self.bus_cycle(BusKind::MemWrite, seg, phys(base, off), false, v & 0xFF);
            }
            Width::Word if off & 1 == 0 => {
                self.bus_cycle(BusKind::MemWrite, seg, phys(base, off), true, v);
            }
            Width::Word => {
                self.bus_cycle(BusKind::MemWrite, seg, phys(base, off), false, v & 0xFF);
                self.bus_cycle(
                    BusKind::MemWrite,
                    seg,
                    phys(base, off.wrapping_add(1)),
                    false,
                    v >> 8,
                );
            }
        }
    }

    pub(super) fn io_in(&mut self, port: u16, w: Width) -> u16 {
        match w {
            Width::Byte => self.bus_cycle(BusKind::IoRead, None, port as u32, false, 0) & 0xFF,
            Width::Word if port & 1 == 0 => {
                self.bus_cycle(BusKind::IoRead, None, port as u32, true, 0)
            }
            Width::Word => {
                let lo = self.bus_cycle(BusKind::IoRead, None, port as u32, false, 0) & 0xFF;
                let hi =
                    self.bus_cycle(BusKind::IoRead, None, port.wrapping_add(1) as u32, false, 0)
                        & 0xFF;
                lo | (hi << 8)
            }
        }
    }

    pub(super) fn io_out(&mut self, port: u16, w: Width, v: u16) {
        match w {
            Width::Byte => {
                self.bus_cycle(BusKind::IoWrite, None, port as u32, false, v & 0xFF);
            }
            Width::Word if port & 1 == 0 => {
                self.bus_cycle(BusKind::IoWrite, None, port as u32, true, v);
            }
            Width::Word => {
                self.bus_cycle(BusKind::IoWrite, None, port as u32, false, v & 0xFF);
                self.bus_cycle(
                    BusKind::IoWrite,
                    None,
                    port.wrapping_add(1) as u32,
                    false,
                    v >> 8,
                );
            }
        }
    }

    pub(super) fn push(&mut self, v: u16) {
        self.regs.sp = self.regs.sp.wrapping_sub(2);
        let sp = self.regs.sp;
        self.write(SegReg::SS, sp, Width::Word, v);
    }

    pub(super) fn pop(&mut self) -> u16 {
        let sp = self.regs.sp;
        let v = self.read(SegReg::SS, sp, Width::Word);
        self.regs.sp = sp.wrapping_add(2);
        v
    }

    /// Enter an interrupt handler: push flags, CS and IP, clear IF and TF,
    /// and load CS:IP from the vector table.
    pub(super) fn interrupt(&mut self, vector: u8) {
        let addr = vector as u16 * 4;
        let ip = self.read_at(None, 0, addr, Width::Word);
        let cs = self.read_at(None, 0, addr.wrapping_add(2), Width::Word);
        self.suspend();
        let flags = self.regs.flags;
        self.push(flags);
        self.set_flag(flag::IF, false);
        self.set_flag(flag::TF, false);
        let ret_cs = self.regs.cs;
        self.push(ret_cs);
        let ret_ip = self.ip();
        self.regs.cs = cs;
        self.jump(ip);
        self.push(ret_ip);
    }
}

impl<B: Bus> Cpu<B> {
    /// Run clocks until the next instruction's first byte is in the queue,
    /// without taking it. After `step`, this ends an instruction the way the
    /// test captures do.
    pub fn run_to_next_instruction(&mut self) {
        while self.biu.queue.len() == 0 && !self.eu.halted {
            self.tick();
        }
    }
}
