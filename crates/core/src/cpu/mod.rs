//! The 8086 itself: a bus interface unit (BIU) that runs the bus and keeps the
//! prefetch queue full, and an execution unit (EU) that runs instructions.
//!
//! The model is clocked. Instruction code in the EU calls [`Cpu::tick`] for
//! every clock it spends, and each tick also moves the BIU on by one clock, so
//! the two units overlap as they do on the chip. The bus model follows Ken
//! Shirriff's description of the 8086 bus state machine: an address phase of
//! two hidden states, TS and T0, before T1, overlapping T3 and T4 of the cycle
//! before it.

mod alu;
mod biu;
mod eu;
mod ops;

use crate::bus::Bus;
use crate::regs::{Registers, SegReg};

pub use biu::{BusKind, TState};

/// What the EU did to the queue on a clock (the QS0/QS1 pins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QueueOp {
    #[default]
    Idle,
    /// First byte of an instruction (prefixes count as instructions).
    First,
    /// Any later byte.
    Subsequent,
    /// The queue was emptied.
    Flush,
}

/// The state of the pins and the queue on one clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Clocks since reset.
    pub n: u64,
    pub t: TState,
    /// S0-S2: the cycle type during T1 and T2, passive otherwise.
    pub status: BusKind,
    pub ale: bool,
    /// The address latched at T1.
    pub addr: u32,
    /// S3-S4: the segment register used for the address, `None` for an
    /// access with no segment (interrupt vectors).
    pub seg: Option<SegReg>,
    pub bhe: bool,
    /// 8288 commands, `true` when asserted.
    pub mrdc: bool,
    pub amwc: bool,
    pub mwtc: bool,
    pub iorc: bool,
    pub aiowc: bool,
    pub iowc: bool,
    pub inta: bool,
    pub queue_op: QueueOp,
    pub queue_byte: u8,
    pub queue: [u8; 6],
    pub queue_len: u8,
    /// ROM address of the microcode line the EU ran on this clock, or of
    /// the last line it ran if it is between lines. Instructions without
    /// microcode show 0.
    pub mc: u16,
}

/// Why `step` returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    /// An instruction (or a prefix) finished.
    Normal,
    /// The CPU is halted.
    Halted,
}

/// The CPU. Cloning it, with its bus, takes a snapshot to come back to.
#[derive(Clone)]
pub struct Cpu<B: Bus> {
    pub bus: B,
    regs: Registers,
    biu: biu::Biu,
    eu: eu::EuState,
    clocks: u64,
    /// What the EU does to the queue on the current clock.
    queue_op: QueueOp,
    queue_byte: u8,
    /// What it did on the clock before: the QS pins show a queue operation
    /// one clock after it happens.
    shown_op: QueueOp,
    shown_byte: u8,
    trace: Option<Vec<Clock>>,
}

impl<B: Bus> Cpu<B> {
    /// A CPU just out of reset: CS = FFFFh, IP = 0, flags clear, queue empty.
    pub fn new(bus: B) -> Self {
        let mut cpu = Cpu {
            bus,
            regs: Registers::default(),
            biu: biu::Biu::default(),
            eu: eu::EuState::default(),
            clocks: 0,
            queue_op: QueueOp::Idle,
            queue_byte: 0,
            shown_op: QueueOp::Idle,
            shown_byte: 0,
            trace: None,
        };
        cpu.reset();
        cpu
    }

    pub fn reset(&mut self) {
        self.regs = Registers {
            cs: 0xFFFF,
            flags: crate::regs::flag::FIXED,
            ..Registers::default()
        };
        self.biu = biu::Biu::default();
        self.eu = eu::EuState::default();
    }

    /// The registers, with `ip` as the address of the next instruction.
    pub fn registers(&self) -> Registers {
        let mut r = self.regs;
        r.ip = self.ip();
        r.flags = (r.flags & crate::regs::flag::MASK) | crate::regs::flag::FIXED;
        r
    }

    /// Set every register. The queue is emptied and fetching restarts at CS:IP.
    pub fn set_registers(&mut self, r: Registers) {
        self.regs = r;
        self.regs.flags = (r.flags & crate::regs::flag::MASK) | crate::regs::flag::FIXED;
        self.eu.next_op = None;
        self.eu.want_fc = false;
        self.biu.flush_to(r.ip);
    }

    /// Change registers other than CS and IP without touching the queue, as
    /// a handler outside the CPU would between instructions. Changes made to
    /// CS or IP here are dropped; use [`Cpu::set_registers`] to jump.
    pub fn edit_registers(&mut self, f: impl FnOnce(&mut Registers)) {
        let mut r = self.registers();
        f(&mut r);
        r.cs = self.regs.cs;
        r.ip = self.regs.ip;
        self.regs = r;
        self.regs.flags = (r.flags & crate::regs::flag::MASK) | crate::regs::flag::FIXED;
    }

    /// Put bytes in the queue as if they had been fetched from CS:IP onward.
    /// Used to start from a captured state.
    pub fn preload_queue(&mut self, bytes: &[u8]) {
        let ip = self.registers().ip;
        self.biu.flush_to(ip);
        for &b in bytes {
            self.biu.queue.push(b);
        }
        self.biu.pc = ip.wrapping_add(bytes.len() as u16);
        self.biu.fetch_pc = self.biu.pc;
    }

    /// Bytes in the prefetch queue, oldest first.
    pub fn queue(&self) -> Vec<u8> {
        self.biu.queue.bytes()
    }

    pub fn clocks(&self) -> u64 {
        self.clocks
    }

    pub fn is_halted(&self) -> bool {
        self.eu.halted
    }

    /// Start or stop recording a [`Clock`] for every clock.
    pub fn record_clocks(&mut self, on: bool) {
        self.trace = if on { Some(Vec::new()) } else { None };
    }

    /// Take the clocks recorded so far.
    pub fn take_clocks(&mut self) -> Vec<Clock> {
        self.trace.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Spend one clock. Everything that takes time goes through here.
    ///
    /// The instruction loader runs first: when the EU has asked for the next
    /// instruction and nothing else uses the queue on this clock, it takes
    /// the first byte. Then the clock is recorded and the BIU moves on.
    pub(crate) fn tick(&mut self) {
        if self.eu.want_fc
            && self.queue_op == QueueOp::Idle
            && let Some(b) = self.biu.queue.pop()
        {
            self.eu.want_fc = false;
            self.eu.next_op = Some(b);
            self.queue_op = QueueOp::First;
            self.queue_byte = b;
        }
        if self.trace.is_some() {
            let c = self.clock_state();
            if let Some(trace) = &mut self.trace {
                trace.push(c);
            }
        }
        self.shown_op = self.queue_op;
        self.shown_byte = self.queue_byte;
        self.queue_op = QueueOp::Idle;
        let now = self.biu.t;
        self.biu_clock();
        self.bus.cpu_bus(now, self.biu.t);
        self.bus.clock();
        self.clocks += 1;
    }

    fn clock_state(&self) -> Clock {
        let b = &self.biu;
        let cyc = b.cycle.as_ref();
        let t = b.t;
        let kind = cyc.map_or(BusKind::Passive, |c| c.kind);
        let in_t12 = matches!(t, TState::T1 | TState::T2);
        let rd_phase = matches!(t, TState::T2 | TState::T3 | TState::Tw);
        let wr_late = matches!(t, TState::T3 | TState::Tw);
        let mut q = [0u8; 6];
        let bytes = b.queue.bytes();
        q[..bytes.len()].copy_from_slice(&bytes);
        Clock {
            n: self.clocks,
            t,
            status: if in_t12 { kind } else { BusKind::Passive },
            ale: t == TState::T1,
            addr: b.addr_latch,
            seg: cyc.and_then(|c| c.seg),
            bhe: cyc.is_some_and(|c| c.bhe),
            mrdc: rd_phase && matches!(kind, BusKind::MemRead | BusKind::Code),
            amwc: rd_phase && kind == BusKind::MemWrite,
            mwtc: wr_late && kind == BusKind::MemWrite,
            iorc: rd_phase && kind == BusKind::IoRead,
            aiowc: rd_phase && kind == BusKind::IoWrite,
            iowc: wr_late && kind == BusKind::IoWrite,
            inta: rd_phase && kind == BusKind::IntAck,
            queue_op: self.shown_op,
            queue_byte: self.shown_byte,
            queue: q,
            queue_len: bytes.len() as u8,
            mc: self.eu.mc,
        }
    }
}
