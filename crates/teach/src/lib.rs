//! Teaching mode: walk through what the 8086 does, one clock, bus cycle,
//! microcode line or instruction at a time, forwards and back.
//!
//! The CPU runs whole instructions and records every clock of each one. A
//! [`Session`] then shows those clocks one by one. Going back within an
//! instruction just moves along the recorded clocks; going back past its
//! start restores a snapshot taken earlier and runs forward again to the
//! instruction before, which gives the same clocks because the machine is
//! deterministic.
//!
//! The front ends (the `rusty86 teach` command and the window) only draw
//! what a session reports.

use rusty86_core::regs::phys;
use rusty86_core::{Bus, Clock, Cpu, Registers, TState, disassemble};
use rusty86_dos::{Console, Dos, Event};
use std::collections::VecDeque;

pub mod text;

/// Something with an 8086 in it that a session can step and copy.
pub trait Machine: Clone {
    type Bus: Bus;
    fn cpu(&self) -> &Cpu<Self::Bus>;
    fn cpu_mut(&mut self) -> &mut Cpu<Self::Bus>;
    /// Run one instruction. Returns `false` once nothing more will run.
    fn step(&mut self) -> bool;
}

impl<B: Bus + Clone> Machine for Cpu<B> {
    type Bus = B;
    fn cpu(&self) -> &Cpu<B> {
        self
    }
    fn cpu_mut(&mut self) -> &mut Cpu<B> {
        self
    }
    fn step(&mut self) -> bool {
        Cpu::step(self);
        true
    }
}

impl<C: Console + Clone> Machine for Dos<C> {
    type Bus = rusty86_core::FlatMemory;
    fn cpu(&self) -> &Cpu<Self::Bus> {
        &self.cpu
    }
    fn cpu_mut(&mut self) -> &mut Cpu<Self::Bus> {
        &mut self.cpu
    }
    fn step(&mut self) -> bool {
        Dos::step(self) == Event::Ran
    }
}

/// How far one step goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// One clock.
    Clock,
    /// To the next T1 or the next instruction.
    BusCycle,
    /// To the next clock on which another microcode line runs.
    Line,
    /// To the first clock of the next instruction.
    Instruction,
}

/// One instruction as it ran: where, what, the registers either side and
/// every clock it took.
#[derive(Debug, Clone)]
pub struct Executed {
    /// Its number, counting from 0 for the first instruction run.
    pub index: u64,
    pub cs: u16,
    pub ip: u16,
    pub bytes: Vec<u8>,
    /// NASM-syntax text.
    pub text: String,
    pub before: Registers,
    pub after: Registers,
    pub clocks: Vec<Clock>,
}

/// Snapshots are taken every this many instructions.
const CHECKPOINT_EVERY: u64 = 256;
/// And this many are kept, so rewinding reaches back about
/// `CHECKPOINT_EVERY * CHECKPOINTS` instructions.
const CHECKPOINTS: usize = 32;

/// A machine being walked through.
pub struct Session<M: Machine> {
    machine: M,
    /// The instruction on show, once one has run.
    current: Option<Executed>,
    /// The clock on show, as an index into `current.clocks`.
    pos: usize,
    /// Instructions run so far.
    count: u64,
    /// Copies of the machine before instruction `n`, oldest first.
    checkpoints: VecDeque<(u64, M)>,
    ended: bool,
}

impl<M: Machine> Session<M> {
    /// Start a session. The first instruction runs straight away, so there
    /// is a clock to show.
    pub fn new(mut machine: M) -> Self {
        machine.cpu_mut().record_clocks(true);
        let mut s = Session {
            machine,
            current: None,
            pos: 0,
            count: 0,
            checkpoints: VecDeque::new(),
            ended: false,
        };
        s.run_one();
        s
    }

    pub fn machine(&self) -> &M {
        &self.machine
    }

    /// The instruction on show.
    pub fn instruction(&self) -> Option<&Executed> {
        self.current.as_ref()
    }

    /// The clock on show, and its index within the instruction.
    pub fn clock(&self) -> Option<(usize, &Clock)> {
        let c = self.current.as_ref()?;
        c.clocks.get(self.pos).map(|k| (self.pos, k))
    }

    /// Whether the machine has stopped (the program ended).
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Run the next instruction and show its first clock.
    fn run_one(&mut self) -> bool {
        if self.ended {
            return false;
        }
        if self.count.is_multiple_of(CHECKPOINT_EVERY) {
            if self.checkpoints.len() == CHECKPOINTS {
                self.checkpoints.pop_front();
            }
            self.checkpoints
                .push_back((self.count, self.machine.clone()));
        }
        let cpu = self.machine.cpu();
        let before = cpu.registers();
        let mut bytes = [0u8; 6];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = cpu
                .bus
                .peek(phys(before.cs, before.ip.wrapping_add(i as u16)));
        }
        let decoded = disassemble(&bytes, before.ip);
        let running = self.machine.step();
        let clocks = self.machine.cpu_mut().take_clocks();
        let after = self.machine.cpu().registers();
        if !running {
            self.ended = true;
        }
        if clocks.is_empty() {
            // The program ended without running an instruction.
            return false;
        }
        self.current = Some(Executed {
            index: self.count,
            cs: before.cs,
            ip: before.ip,
            bytes: bytes[..decoded.len].to_vec(),
            text: decoded.text,
            before,
            after,
            clocks,
        });
        self.count += 1;
        self.pos = 0;
        true
    }

    /// Move forward by `unit`. Returns `false` if nothing more can run.
    pub fn forward(&mut self, unit: Unit) -> bool {
        let Some(cur) = &self.current else {
            return self.run_one();
        };
        let clocks = &cur.clocks;
        let here = &clocks[self.pos];
        let next = match unit {
            Unit::Clock => Some(self.pos + 1),
            Unit::Line => (self.pos + 1..clocks.len()).find(|&i| clocks[i].mc != here.mc),
            Unit::BusCycle => (self.pos + 1..clocks.len()).find(|&i| clocks[i].t == TState::T1),
            Unit::Instruction => None,
        };
        match next {
            Some(i) if i < clocks.len() => {
                self.pos = i;
                true
            }
            _ => self.run_one(),
        }
    }

    /// Move back by `unit`. Returns `false` at the oldest point that can
    /// be reached.
    pub fn back(&mut self, unit: Unit) -> bool {
        let Some(cur) = &self.current else {
            return false;
        };
        let clocks = &cur.clocks;
        let prev = match unit {
            Unit::Clock => self.pos.checked_sub(1),
            Unit::Line => {
                let mc = clocks[self.pos].mc;
                // The start of this line, or of the one before if already there.
                let start = (0..self.pos)
                    .rev()
                    .find(|&i| clocks[i].mc != mc)
                    .map(|i| i + 1);
                match start {
                    Some(s) if s < self.pos => Some(s),
                    Some(s) => {
                        let mc = clocks[s - 1].mc;
                        Some(
                            (0..s)
                                .rev()
                                .find(|&i| clocks[i].mc != mc)
                                .map_or(0, |i| i + 1),
                        )
                    }
                    None if self.pos > 0 => Some(0),
                    None => None,
                }
            }
            Unit::BusCycle => (0..self.pos).rev().find(|&i| clocks[i].t == TState::T1),
            Unit::Instruction => None,
        };
        if let Some(p) = prev {
            self.pos = p;
            return true;
        }
        // Back to the instruction before, at its first clock (or its last
        // for a single clock or line).
        let index = cur.index;
        if index == 0 || !self.rewind_to(index - 1) {
            return false;
        }
        if unit != Unit::Instruction {
            self.pos = self.current.as_ref().map_or(0, |c| c.clocks.len() - 1);
        }
        true
    }

    /// Show instruction `target` again by restoring the nearest snapshot
    /// before it and running forward.
    fn rewind_to(&mut self, target: u64) -> bool {
        let Some((n, m)) = self
            .checkpoints
            .iter()
            .rev()
            .find(|(n, _)| *n <= target)
            .cloned()
        else {
            return false;
        };
        // Later snapshots are no longer on this timeline's future; they
        // are taken again as the run passes them.
        while self.checkpoints.back().is_some_and(|(k, _)| *k > n) {
            self.checkpoints.pop_back();
        }
        self.checkpoints.pop_back();
        self.machine = m;
        self.count = n;
        self.ended = false;
        self.current = None;
        while self.count <= target {
            if !self.run_one() {
                break;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty86_core::FlatMemory;

    /// mov cx,3; l: add ax,cx; loop l; mov [0x200],ax; hlt
    const PROGRAM: [u8; 13] = [
        0xB9, 0x03, 0x00, 0x01, 0xC8, 0xE2, 0xFC, 0xA3, 0x00, 0x02, 0xF4, 0x90, 0x90,
    ];

    fn session() -> Session<Cpu<FlatMemory>> {
        let mut mem = FlatMemory::new();
        mem.load(0x100, &PROGRAM);
        let mut cpu = Cpu::new(mem);
        cpu.set_registers(Registers {
            ip: 0x100,
            sp: 0x1000,
            ..Registers::default()
        });
        Session::new(cpu)
    }

    #[test]
    fn first_instruction_is_shown_at_its_first_clock() {
        let s = session();
        let i = s.instruction().unwrap();
        assert_eq!((i.ip, i.text.as_str(), i.index), (0x100, "mov cx,3", 0));
        assert_eq!(s.clock().unwrap().0, 0);
        assert_eq!(i.after.cx, 3);
    }

    #[test]
    fn clock_steps_walk_through_then_into_the_next_instruction() {
        let mut s = session();
        let n = s.instruction().unwrap().clocks.len();
        for k in 1..n {
            assert!(s.forward(Unit::Clock));
            assert_eq!(s.clock().unwrap().0, k);
        }
        assert!(s.forward(Unit::Clock));
        assert_eq!(s.instruction().unwrap().text, "add ax,cx");
        assert_eq!(s.clock().unwrap().0, 0);
    }

    #[test]
    fn line_steps_change_the_microcode_line() {
        let mut s = session();
        let before = s.clock().unwrap().1.mc;
        s.forward(Unit::Line);
        let (i, c) = s.clock().unwrap();
        assert!(i > 0 && c.mc != before);
    }

    #[test]
    fn bus_cycle_steps_land_on_t1() {
        let mut s = session();
        for _ in 0..6 {
            s.forward(Unit::BusCycle);
            let (i, c) = s.clock().unwrap();
            assert!(i == 0 || c.t == TState::T1);
        }
    }

    #[test]
    fn back_and_forward_give_the_same_clocks() {
        let mut s = session();
        for _ in 0..5 {
            s.forward(Unit::Instruction);
        }
        let shown = s.instruction().unwrap().clone();
        s.back(Unit::Instruction);
        s.back(Unit::Instruction);
        assert_eq!(s.instruction().unwrap().index, shown.index - 2);
        s.forward(Unit::Instruction);
        s.forward(Unit::Instruction);
        let again = s.instruction().unwrap();
        assert_eq!(again.index, shown.index);
        assert_eq!(again.clocks, shown.clocks);
        assert_eq!(again.after, shown.after);
    }

    #[test]
    fn back_a_clock_from_the_start_goes_to_the_end_of_the_one_before() {
        let mut s = session();
        s.forward(Unit::Instruction);
        assert!(s.back(Unit::Clock));
        let i = s.instruction().unwrap();
        assert_eq!(i.index, 0);
        assert_eq!(s.clock().unwrap().0, i.clocks.len() - 1);
        assert!(!s.back(Unit::Instruction));
    }

    #[test]
    fn a_dos_program_runs_to_its_end() {
        // mov dl,'x'; mov ah,2; int 21h; ret
        let p = [0xB2, b'x', 0xB4, 0x02, 0xCD, 0x21, 0xC3];
        let dos = Dos::load_com(&p, b"", rusty86_dos::BufferConsole::default()).unwrap();
        let mut s = Session::new(dos);
        let mut steps = 0;
        while s.forward(Unit::Instruction) {
            steps += 1;
            assert!(steps < 100);
        }
        assert!(s.ended());
        assert_eq!(s.machine().console.output, b"x");
    }
}
