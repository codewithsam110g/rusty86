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
    /// The mod-reg-r/m byte, taken on the decode clock.
    pub modrm: u8,
    /// The loader is to take the next instruction's first byte as soon as
    /// the queue has one and nothing else uses the queue on that clock.
    pub want_fc: bool,
    /// The next instruction's first byte, once the loader has taken it.
    pub next_op: Option<u8>,
    /// Microcode address of the line on the current clock (for display).
    pub mc: u16,
    /// An NMI edge has arrived and has not been taken yet.
    pub nmi: bool,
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

/// Whether an opcode has a mod-reg-r/m byte.
pub(super) fn has_modrm(op: u8) -> bool {
    matches!(op,
        0x00..=0x3F if op & 4 == 0)
        || matches!(op, 0x80..=0x8F | 0xC4..=0xC7 | 0xD0..=0xD3 | 0xD8..=0xDF | 0xF6 | 0xF7 | 0xFE | 0xFF)
}

impl<B: Bus> Cpu<B> {
    /// Run one instruction, with its prefixes, then take any pending
    /// interrupt or single-step trap. Returns once the loader has taken the
    /// first byte of the next instruction.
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
        self.eu.inhibit = false;

        let mut op = self.fetch_first();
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
            // A prefix has its own decode clock, then the loader takes the
            // next byte as a first byte.
            self.tick();
            op = self.fetch_first();
        }
        self.eu.opcode = op;
        self.eu.mc = 0;
        // The decode clock. The loader takes a mod-reg-r/m byte on it.
        if has_modrm(op) {
            self.eu.modrm = self.q_take(QueueOp::Subsequent);
        }
        self.tick();
        self.execute(op);

        if self.eu.halted {
            return StepResult::Halted;
        }
        // A waiting NMI or INTR comes before the single-step trap, which
        // the chip blocks while either is pending (Shirriff, "Reverse-
        // engineering the interrupt circuitry in the Intel 8086").
        if !self.eu.inhibit {
            if self.service_interrupts() {
                self.rni(0);
            } else if trap {
                self.interrupt(1);
                self.rni(0);
            }
        }
        StepResult::Normal
    }

    /// The first byte of the next instruction, waiting for the loader to
    /// take it if it has not already.
    fn fetch_first(&mut self) -> u8 {
        if let Some(op) = self.eu.next_op.take() {
            return op;
        }
        self.eu.want_fc = true;
        while self.eu.next_op.is_none() {
            self.tick();
        }
        self.eu.next_op.take().unwrap()
    }

    /// Whether an NMI, or an INTR with IF set, is waiting: the microcode's
    /// INT condition. An NMI edge is latched until it is taken.
    pub(super) fn interrupt_pending(&mut self) -> bool {
        if self.bus.take_nmi() {
            self.eu.nmi = true;
        }
        self.eu.nmi || (self.bus.intr() && self.flag(flag::IF))
    }

    /// Take an NMI or INTR if one is waiting. Returns whether it did.
    fn service_interrupts(&mut self) -> bool {
        if !self.interrupt_pending() {
            return false;
        }
        if std::mem::take(&mut self.eu.nmi) {
            self.interrupt(2);
        } else {
            // Two INTA cycles; the vector comes on the second.
            self.line_bus(0x19a, BusKind::IntAck, None, 0, None, 0);
            self.line_susp(0x19b);
            let v = self.line_bus(0x19c, BusKind::IntAck, None, 0, None, 0) as u8;
            self.interrupt(v);
        }
        true
    }

    // ---------------------------------------------------------------------
    // Microcode lines. Each takes one clock, plus any time it waits for the
    // queue or the bus.
    // ---------------------------------------------------------------------

    /// A plain line.
    pub(super) fn line(&mut self, mc: u16) {
        self.eu.mc = mc;
        self.tick();
    }

    /// A line marked NX: the loader may take the next instruction's first
    /// byte on it, so the RNI line after it overlaps the next decode clock.
    pub(super) fn line_nx(&mut self, mc: u16) {
        self.eu.mc = mc;
        self.eu.want_fc = true;
        self.tick();
    }

    /// The RNI line: the instruction ends once the loader has the next
    /// first byte. After an NX line it usually has it already, and this
    /// takes no clock of its own.
    pub(super) fn rni(&mut self, mc: u16) {
        self.eu.mc = mc;
        if self.eu.next_op.is_some() {
            return;
        }
        self.eu.want_fc = true;
        while self.eu.next_op.is_none() {
            self.tick();
        }
    }

    /// The extra clock a taken jump, call or return costs.
    pub(super) fn pen(&mut self) {
        self.tick();
    }

    /// A line that reads the queue (Q as a source). It waits for a byte.
    pub(super) fn line_q(&mut self, mc: u16) -> u8 {
        self.eu.mc = mc;
        let b = self.q_take(QueueOp::Subsequent);
        self.tick();
        b
    }

    /// A line that runs a bus cycle and holds until its data has moved.
    pub(super) fn line_bus(
        &mut self,
        mc: u16,
        kind: BusKind,
        seg: Option<SegReg>,
        addr: u32,
        hi: Option<u32>,
        data: u16,
    ) -> u16 {
        self.eu.mc = mc;
        self.bus_request(kind, seg, addr, hi, data);
        while !self.biu.eu_done {
            self.tick();
        }
        self.biu.eu_done = false;
        self.biu.eu_data
    }

    /// A W,RNI line: a write that ends the instruction. The loader takes the
    /// next first byte during the write's T3.
    pub(super) fn line_bus_rni(
        &mut self,
        mc: u16,
        kind: BusKind,
        seg: Option<SegReg>,
        addr: u32,
        hi: Option<u32>,
        data: u16,
    ) {
        self.eu.mc = mc;
        self.bus_request(kind, seg, addr, hi, data);
        while !self.bus_last_t3() {
            self.tick();
        }
        if self.eu.next_op.is_none() {
            self.eu.want_fc = true;
        }
        while !self.biu.eu_done {
            self.tick();
        }
        self.biu.eu_done = false;
        self.rni(mc);
    }

    /// Take a byte from the queue on this clock, waiting for one.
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
        let taken = self.eu.next_op.is_some() as u16;
        self.biu
            .pc
            .wrapping_sub(self.biu.queue.len() as u16)
            .wrapping_sub(taken)
    }

    /// Stop prefetching ahead of a change of flow.
    /// A SUSP line: prefetching stops from this clock on, and a prefetch
    /// still in its address phase is dropped. The line holds until a bus
    /// cycle under way has finished.
    pub(super) fn line_susp(&mut self, mc: u16) {
        self.eu.mc = mc;
        self.biu.suspended = true;
        self.biu.cancel_prefetch();
        self.tick();
        while self.biu.cycle.is_some() {
            self.tick();
        }
    }

    /// A CORR line: it takes two clocks.
    pub(super) fn line_corr(&mut self, mc: u16) {
        self.eu.mc = mc;
        self.tick();
        self.tick();
    }

    /// Empty the queue and continue fetching at `ip` in the current CS.
    pub(super) fn jump(&mut self, ip: u16) {
        self.queue_op = QueueOp::Flush;
        self.eu.next_op = None;
        self.eu.want_fc = false;
        self.biu.flush_to(ip);
    }

    // ---------------------------------------------------------------------
    // Operands
    // ---------------------------------------------------------------------

    /// The mod-reg-r/m byte taken on the decode clock, before any address
    /// is worked out.
    pub(super) fn modrm(&self) -> ModRm {
        let b = self.eu.modrm;
        ModRm {
            md: b >> 6,
            reg: (b >> 3) & 7,
            rm: b & 7,
            seg: SegReg::DS,
            ea: 0,
        }
    }

    /// Work out the effective address of a memory operand with the EA
    /// microcode, then read the operand (EALOAD) or not (EADONE). Returns
    /// the operand: the register for mod 3, the value read if `load`.
    ///
    /// Taking the subroutine costs a clock on entry, and each jump and the
    /// return cost one more. ROM addresses are from reenigne's disassembly.
    pub(super) fn ea(&mut self, m: &mut ModRm, w: Width, load: bool) -> u16 {
        if m.is_reg() {
            return self.get_reg(m.rm, w);
        }
        self.pen();
        let r = self.regs;
        let (ea, seg) = if m.md == 0 && m.rm == 6 {
            let lo = self.line_q(0x1dc) as u16;
            let hi = self.line_q(0x1dd) as u16;
            self.pen();
            (lo | hi << 8, SegReg::DS)
        } else {
            let (base, seg) = match m.rm {
                0 => {
                    self.line(0x1d4);
                    self.line(0x1d5);
                    self.line(0x1d6);
                    (r.bx.wrapping_add(r.si), SegReg::DS)
                }
                1 => {
                    self.line(0x1da);
                    self.pen();
                    self.line(0x1d8);
                    self.line(0x1d9);
                    (r.bx.wrapping_add(r.di), SegReg::DS)
                }
                2 => {
                    self.line(0x1db);
                    self.pen();
                    self.line(0x1d5);
                    self.line(0x1d6);
                    (r.bp.wrapping_add(r.si), SegReg::SS)
                }
                3 => {
                    self.line(0x1d7);
                    self.line(0x1d8);
                    self.line(0x1d9);
                    (r.bp.wrapping_add(r.di), SegReg::SS)
                }
                4 => {
                    self.line(0x003);
                    (r.si, SegReg::DS)
                }
                5 => {
                    self.line(0x01f);
                    (r.di, SegReg::DS)
                }
                6 => {
                    self.line(0x023);
                    (r.bp, SegReg::SS)
                }
                _ => {
                    self.line(0x037);
                    (r.bx, SegReg::DS)
                }
            };
            // The jump to EAOFFSET.
            self.pen();
            let disp = match m.md {
                1 => {
                    let d = self.line_q(0x1de) as i8 as u16;
                    self.pen();
                    self.line(0x1e0);
                    self.pen();
                    d
                }
                2 => {
                    let lo = self.line_q(0x1de) as u16;
                    let hi = self.line_q(0x1df) as u16;
                    self.line(0x1e0);
                    self.pen();
                    lo | hi << 8
                }
                _ => 0,
            };
            (base.wrapping_add(disp), seg)
        };
        m.ea = ea;
        m.seg = self.eu.seg_override.unwrap_or(seg);
        let v = if load {
            let v = self.rd(0x1e1, m.seg, ea, w);
            self.line(0x1e2);
            v
        } else {
            self.line(0x1e3);
            0
        };
        // The return.
        self.pen();
        v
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

    /// A line that reads memory at `seg:off`. A word at an odd offset takes
    /// two bus cycles, and its second byte wraps within the segment.
    pub(super) fn rd(&mut self, mc: u16, seg: SegReg, off: u16, w: Width) -> u16 {
        let base = self.regs.seg(seg);
        self.rd_at(mc, Some(seg), base, off, w)
    }

    pub(super) fn rd_at(
        &mut self,
        mc: u16,
        seg: Option<SegReg>,
        base: u16,
        off: u16,
        w: Width,
    ) -> u16 {
        let hi = (w == Width::Word).then(|| phys(base, off.wrapping_add(1)));
        let v = self.line_bus(mc, BusKind::MemRead, seg, phys(base, off), hi, 0);
        if w == Width::Byte { v & 0xFF } else { v }
    }

    /// A line that writes memory and holds until the write is done.
    pub(super) fn wr(&mut self, mc: u16, seg: SegReg, off: u16, w: Width, v: u16) {
        let base = self.regs.seg(seg);
        let hi = (w == Width::Word).then(|| phys(base, off.wrapping_add(1)));
        self.line_bus(mc, BusKind::MemWrite, Some(seg), phys(base, off), hi, v);
    }

    /// A W,RNI line: the write that ends an instruction.
    pub(super) fn wr_rni(&mut self, mc: u16, seg: SegReg, off: u16, w: Width, v: u16) {
        let base = self.regs.seg(seg);
        let hi = (w == Width::Word).then(|| phys(base, off.wrapping_add(1)));
        self.line_bus_rni(mc, BusKind::MemWrite, Some(seg), phys(base, off), hi, v);
    }

    /// Write `v` back to the operand: a register on the RNI line, memory
    /// with an extra W,RNI line.
    pub(super) fn wb_rni(&mut self, mc: u16, m: &ModRm, w: Width, v: u16) {
        if m.is_reg() {
            self.set_reg(m.rm, w, v);
            self.rni(mc);
        } else {
            self.line(mc);
            self.wr_rni(mc + 1, m.seg, m.ea, w, v);
        }
    }

    /// A line with WB,NX: NX unless the operand is memory and will be
    /// written back.
    pub(super) fn line_wb_nx(&mut self, mc: u16, m: &ModRm, writes: bool) {
        if m.is_reg() || !writes {
            self.line_nx(mc);
        } else {
            self.line(mc);
        }
    }

    pub(super) fn io_rd(&mut self, mc: u16, port: u16, w: Width) -> u16 {
        let hi = (w == Width::Word).then(|| port.wrapping_add(1) as u32);
        let v = self.line_bus(mc, BusKind::IoRead, None, port as u32, hi, 0);
        if w == Width::Byte { v & 0xFF } else { v }
    }

    pub(super) fn io_wr_rni(&mut self, mc: u16, port: u16, w: Width, v: u16) {
        let hi = (w == Width::Word).then(|| port.wrapping_add(1) as u32);
        self.line_bus_rni(mc, BusKind::IoWrite, None, port as u32, hi, v);
    }

    /// Enter an interrupt handler (the INTR routine and FARCALL2): read the
    /// vector, push flags, CS and IP, clear IF and TF, and jump.
    pub(super) fn interrupt(&mut self, vector: u8) {
        self.line_susp(0x19d);
        self.line(0x19e);
        self.line(0x19f);
        let addr = vector as u16 * 4;
        let ip = self.rd_at(0x1a0, None, 0, addr, Width::Word);
        self.line(0x1a1);
        let cs = self.rd_at(0x1a2, None, 0, addr.wrapping_add(2), Width::Word);
        self.line(0x1a3);
        let flags = self.regs.flags;
        self.set_flag(flag::IF, false);
        self.set_flag(flag::TF, false);
        self.line(0x1a4);
        let sp = self.regs.sp.wrapping_sub(2);
        self.wr(0x1a5, SegReg::SS, sp, Width::Word, flags);
        self.line(0x1a6);
        self.pen();
        self.far_call2(cs, ip, sp);
    }

    /// FARCALL2 and NEARCALL: push CS and IP below `sp` and jump to
    /// `cs:ip`.
    pub(super) fn far_call2(&mut self, cs: u16, ip: u16, sp: u16) {
        let ret_ip = self.ip();
        self.line_corr(0x06c);
        let sp = sp.wrapping_sub(2);
        let ret_cs = self.regs.cs;
        self.wr(0x06d, SegReg::SS, sp, Width::Word, ret_cs);
        self.regs.cs = cs;
        self.line(0x06e);
        self.line(0x06f);
        self.pen();
        self.near_call(ip, ret_ip, sp);
    }

    /// NEARCALL: jump to `ip` and push `ret` below `sp`.
    pub(super) fn near_call(&mut self, ip: u16, ret: u16, sp: u16) {
        self.jump(ip);
        self.line(0x077);
        self.line(0x078);
        self.line(0x079);
        let sp = sp.wrapping_sub(2);
        self.regs.sp = sp;
        self.wr_rni(0x07a, SegReg::SS, sp, Width::Word, ret);
    }
}

impl<B: Bus> Cpu<B> {
    /// Run clocks until the next instruction's first byte is in the queue,
    /// without taking it. After `step`, this ends an instruction the way the
    /// test captures do.
    pub fn run_to_next_instruction(&mut self) {
        if self.eu.halted {
            return;
        }
        if self.eu.next_op.is_none() {
            self.eu.want_fc = true;
        }
        while self.eu.next_op.is_none() {
            self.tick();
        }
    }
}
