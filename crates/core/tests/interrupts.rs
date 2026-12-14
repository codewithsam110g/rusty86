//! What the SingleStepTests leave out: wait states, hardware interrupts,
//! NMI, the single-step trap, HLT, WAIT and interrupted string instructions.
//!
//! These check behaviour the 8086 manual and data sheet describe: which bus
//! cycles run, where execution resumes and what lands on the stack. The
//! exact number of clocks between an interrupt request and its acceptance
//! is not checked against a real chip.

use rusty86_core::{Bus, BusKind, Cpu, FlatMemory, Registers, StepResult, TState};

/// Memory plus interrupt, TEST and READY lines driven from a clock count.
#[derive(Default)]
struct Rig {
    mem: FlatMemory,
    clock: u64,
    /// INTR goes high at this clock and stays high until the first INTA.
    intr_at: Option<u64>,
    intr: bool,
    vector: u8,
    /// An NMI edge at this clock.
    nmi_at: Option<u64>,
    nmi: bool,
    /// TEST is high until this clock.
    test_high_until: u64,
    /// Wait states for every bus cycle.
    waits: u32,
    /// READY is low on clocks in this range (counted like `clock`, from 1).
    not_ready: std::ops::Range<u64>,
    inta_cycles: u32,
}

impl Bus for Rig {
    fn read(&mut self, addr: u32) -> u8 {
        self.mem.read(addr)
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.mem.write(addr, value)
    }
    fn peek(&self, addr: u32) -> u8 {
        self.mem.peek(addr)
    }
    fn wait_states(&mut self, _addr: u32, _io: bool) -> u32 {
        self.waits
    }
    fn ready(&mut self) -> bool {
        !self.not_ready.contains(&(self.clock + 1))
    }
    fn intr(&self) -> bool {
        self.intr
    }
    fn take_nmi(&mut self) -> bool {
        std::mem::take(&mut self.nmi)
    }
    fn inta(&mut self, _second: bool) -> u8 {
        self.inta_cycles += 1;
        self.intr = false;
        self.vector
    }
    fn test_pin(&self) -> bool {
        self.clock < self.test_high_until
    }
    fn clock(&mut self) {
        self.clock += 1;
        if self.intr_at == Some(self.clock) {
            self.intr = true;
        }
        if self.nmi_at == Some(self.clock) {
            self.nmi = true;
        }
    }
}

const CODE: u32 = 0x100;
const HANDLER: u16 = 0x400;
const STACK: u16 = 0x1000;

/// A CPU at 0000:0100 with `code` loaded and the handler for `vector` at
/// 0000:0400. The handler is `inc bp; iret`, so BP counts how often it ran.
fn rig(code: &[u8], vector: u8, flags: u16) -> Cpu<Rig> {
    let mut r = Rig {
        vector,
        ..Rig::default()
    };
    r.mem.load(CODE, code);
    for v in [vector, 1, 2] {
        r.mem
            .load(v as u32 * 4, &[HANDLER as u8, (HANDLER >> 8) as u8, 0, 0]);
    }
    r.mem.load(HANDLER as u32, &[0x45, 0xCF]); // inc bp; iret
    let mut cpu = Cpu::new(r);
    cpu.set_registers(Registers {
        ip: CODE as u16,
        sp: STACK,
        flags,
        ..Registers::default()
    });
    cpu
}

/// Step until IP is `ip` (at an instruction boundary), at most `limit` steps.
fn run_to(cpu: &mut Cpu<Rig>, ip: u16, limit: u32) {
    for _ in 0..limit {
        if cpu.registers().ip == ip {
            return;
        }
        cpu.step();
    }
    panic!("never reached {ip:04X}; IP is {:04X}", cpu.registers().ip);
}

fn word(cpu: &Cpu<Rig>, addr: u32) -> u16 {
    cpu.bus.peek(addr) as u16 | (cpu.bus.peek(addr + 1) as u16) << 8
}

const IF: u16 = 0x0200;
const TF: u16 = 0x0100;

#[test]
fn ready_low_holds_the_bus_cycle_in_tw() {
    // A run of NOPs: only code fetches on the bus.
    let mut cpu = rig(&[0x90; 32], 8, 0);
    cpu.bus.not_ready = 20..26;
    cpu.record_clocks(true);
    for _ in 0..20 {
        cpu.step();
    }
    let clocks = cpu.take_clocks();
    // Clock n in the record is the (n + 1)th the bus saw.
    let state = |clock: u64| clocks[clock as usize - 1].t;
    // The cycle that is in T3 or Tw while READY is low stays in Tw until
    // the clock after READY comes back, then finishes with T4.
    let t3 = (14..26).find(|&c| state(c) == TState::T3 && state(c + 1) == TState::Tw);
    let t3 = t3.expect("a cycle waits");
    let mut c = t3 + 1;
    while state(c) == TState::Tw {
        assert!(c <= 26, "Tw at clock {c}");
        c += 1;
    }
    assert_eq!(state(c), TState::T4);
    assert_eq!(c, 27, "READY high on clock 26 ends the waits");
    // No other cycle waits.
    let tw = clocks.iter().filter(|k| k.t == TState::Tw).count() as u64;
    assert_eq!(tw, 26 - t3);
}

#[test]
fn wait_states_stretch_every_bus_cycle() {
    // mov ax,[0x200]; add ax,ax; mov [0x202],ax; nop
    let code = [0xA1, 0x00, 0x02, 0x01, 0xC0, 0xA3, 0x02, 0x02, 0x90];
    let mut plain = rig(&code, 8, 0);
    let mut slow = rig(&code, 8, 0);
    slow.bus.waits = 2;
    for cpu in [&mut plain, &mut slow] {
        cpu.bus.mem.load(0x200, &[0x34, 0x12]);
        cpu.record_clocks(true);
        run_to(cpu, CODE as u16 + 8, 10);
    }
    assert_eq!(word(&plain, 0x202), 0x2468);
    assert_eq!(word(&slow, 0x202), 0x2468);

    // Every bus cycle shows T3, then exactly two Tw, then T4.
    let clocks = slow.take_clocks();
    let states: Vec<TState> = clocks.iter().map(|c| c.t).collect();
    let cycles = states.iter().filter(|&&t| t == TState::T1).count();
    assert!(cycles >= 5);
    assert!(states.contains(&TState::Tw));
    for (i, w) in states.windows(4).enumerate() {
        if w[0] == TState::T3 {
            assert_eq!(
                &w[1..],
                &[TState::Tw, TState::Tw, TState::T4],
                "at clock {i}"
            );
        }
    }
    assert!(slow.clocks() > plain.clocks());
}

#[test]
fn intr_runs_two_inta_cycles_and_returns_after_the_instruction() {
    // nop x 8; mov bx,1 (at 108)
    let mut code = vec![0x90; 8];
    code.extend([0xBB, 0x01, 0x00, 0x90]);
    let mut cpu = rig(&code, 0x08, IF);
    cpu.bus.intr_at = Some(6);
    cpu.record_clocks(true);
    run_to(&mut cpu, HANDLER, 20);
    let clocks = cpu.take_clocks();

    // Two INTA bus cycles, the vector read on the second.
    let inta_t1 = clocks
        .iter()
        .filter(|c| c.t == TState::T1 && c.status == BusKind::IntAck)
        .count();
    assert_eq!(inta_t1, 2);
    assert_eq!(cpu.bus.inta_cycles, 2);

    // Flags, CS and IP were pushed; IP is the instruction after the one
    // that was running, and IF and TF are clear in the handler.
    let r = cpu.registers();
    assert_eq!(r.sp, STACK - 6);
    let ret = word(&cpu, (STACK - 6) as u32);
    assert!((0x101..=0x108).contains(&ret), "return address {ret:04X}");
    assert_eq!(word(&cpu, (STACK - 2) as u32) & IF, IF);
    assert!(!r.flag(IF));

    run_to(&mut cpu, 0x10B, 20);
    let r = cpu.registers();
    assert_eq!((r.bp, r.bx, r.sp), (1, 1, STACK));
    assert!(r.flag(IF));
}

#[test]
fn intr_waits_while_if_is_clear() {
    // cli; nop x 4; sti; nop; nop
    let code = [0xFA, 0x90, 0x90, 0x90, 0x90, 0xFB, 0x90, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, IF);
    cpu.bus.intr_at = Some(2);
    run_to(&mut cpu, 0x105, 10);
    assert_eq!(cpu.bus.inta_cycles, 0);
    // rusty86 takes the interrupt right after STI. Later x86 chips wait one
    // more instruction; no capture from a real 8086 settles this yet.
    cpu.step();
    assert_eq!(cpu.bus.inta_cycles, 2);
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x106);
}

#[test]
fn nmi_is_taken_with_if_clear_and_has_no_inta() {
    let code = [0x90; 12];
    let mut cpu = rig(&code, 0x08, 0);
    cpu.bus.nmi_at = Some(5);
    run_to(&mut cpu, HANDLER, 20);
    assert_eq!(cpu.bus.inta_cycles, 0);
    let ret = word(&cpu, (STACK - 6) as u32);
    run_to(&mut cpu, ret, 5);
    assert_eq!(cpu.registers().bp, 1);
}

#[test]
fn interrupts_wait_one_instruction_after_mov_ss() {
    // mov ss,ax; nop; nop
    let code = [0x8E, 0xD0, 0x90, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, IF);
    cpu.bus.intr_at = Some(1);
    cpu.step();
    assert_eq!(cpu.bus.inta_cycles, 0, "taken right after MOV SS");
    cpu.step();
    assert_eq!(cpu.bus.inta_cycles, 2);
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x103);
}

#[test]
fn trap_follows_each_instruction_after_tf_is_set() {
    // pushf; pop ax; or ah,1; push ax; popf; nop; nop; nop
    let code = [0x9C, 0x58, 0x80, 0xCC, 0x01, 0x50, 0x9D, 0x90, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, 0);
    // Up to and including POPF, no trap: TF was clear when POPF started.
    run_to(&mut cpu, 0x107, 10);
    assert_eq!(cpu.registers().bp, 0);
    // The NOP after it is followed by INT 1.
    cpu.step();
    assert_eq!(cpu.registers().ip, HANDLER);
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x108);
    // The handler runs with TF clear, so it is not trapped itself.
    cpu.step();
    cpu.step();
    assert_eq!(cpu.registers().bp, 1);
}

#[test]
fn nmi_comes_before_the_trap() {
    // nop with TF set and an NMI waiting: the NMI is taken, not INT 1.
    let code = [0x90, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, TF);
    cpu.bus.mem.load(4, &[0x00, 0x05, 0, 0]); // INT 1 elsewhere, at 0500
    cpu.bus.nmi = true;
    cpu.step();
    assert_eq!(cpu.registers().ip, HANDLER);
    // The pushed flags still have TF set, so stepping resumes after IRET.
    assert_eq!(word(&cpu, (STACK - 2) as u32) & TF, TF);
}

#[test]
fn hlt_runs_a_halt_cycle_and_wakes_on_intr() {
    // hlt; mov bx,1; nop
    let code = [0xF4, 0xBB, 0x01, 0x00, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, IF);
    cpu.record_clocks(true);
    assert_eq!(cpu.step(), StepResult::Halted);
    let clocks = cpu.take_clocks();
    let halts = clocks
        .iter()
        .filter(|c| c.ale && c.status == BusKind::Halt)
        .count();
    assert_eq!(halts, 1);
    for _ in 0..20 {
        assert_eq!(cpu.step(), StepResult::Halted);
    }
    cpu.bus.intr_at = Some(cpu.bus.clock + 3);
    run_to(&mut cpu, HANDLER, 10);
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x101);
    run_to(&mut cpu, 0x104, 5);
    assert_eq!((cpu.registers().bp, cpu.registers().bx), (1, 1));
}

#[test]
fn hlt_with_if_clear_wakes_on_nmi() {
    let code = [0xF4, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, 0);
    cpu.bus.intr_at = Some(5);
    for _ in 0..10 {
        assert_eq!(cpu.step(), StepResult::Halted);
    }
    cpu.bus.nmi_at = Some(cpu.bus.clock + 2);
    run_to(&mut cpu, HANDLER, 10);
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x101);
}

#[test]
fn wait_holds_while_test_is_high_and_reruns_after_an_interrupt() {
    // wait; mov bx,1; nop
    let code = [0x9B, 0xBB, 0x01, 0x00, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, IF);
    cpu.bus.test_high_until = 200;
    cpu.bus.intr_at = Some(60);
    run_to(&mut cpu, HANDLER, 10);
    assert!(cpu.bus.clock < 200);
    // IP was backed up to the WAIT itself.
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x100);
    run_to(&mut cpu, 0x104, 10);
    assert!(cpu.bus.clock >= 200, "WAIT ended before TEST went low");
    assert_eq!((cpu.registers().bp, cpu.registers().bx), (1, 1));
}

#[test]
fn rep_movsb_is_interrupted_and_carries_on() {
    // cld; rep movsb; nop
    let code = [0xFC, 0xF3, 0xA4, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, IF);
    let src: Vec<u8> = (0..64).collect();
    cpu.bus.mem.load(0x2000, &src);
    let mut r = cpu.registers();
    r.si = 0x2000;
    r.di = 0x3000;
    r.cx = 64;
    cpu.set_registers(r);
    cpu.bus.intr_at = Some(150);
    run_to(&mut cpu, HANDLER, 10);

    // Stopped partway, with IP on the REP prefix.
    let left = cpu.registers().cx;
    assert!(0 < left && left < 64, "CX {left}");
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x101);

    run_to(&mut cpu, 0x103, 10);
    let r = cpu.registers();
    assert_eq!((r.cx, r.si, r.di, r.bp), (0, 0x2040, 0x3040, 1));
    let copied: Vec<u8> = (0..64).map(|i| cpu.bus.peek(0x3000 + i)).collect();
    assert_eq!(copied, src);
}

#[test]
fn rep_scasb_is_interrupted_and_carries_on() {
    // cld; repne scasb; nop  (looks for 0xFF at the end of 40 zero bytes)
    let code = [0xFC, 0xF2, 0xAE, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, IF);
    cpu.bus.mem.load(0x3000 + 40, &[0xFF]);
    let mut r = cpu.registers();
    r.ax = 0xFF;
    r.di = 0x3000;
    r.cx = 100;
    cpu.set_registers(r);
    cpu.bus.intr_at = Some(120);
    run_to(&mut cpu, HANDLER, 10);
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x101);
    run_to(&mut cpu, 0x103, 10);
    let r = cpu.registers();
    assert_eq!((r.di, r.cx, r.bp), (0x3029, 100 - 41, 1));
    assert!(r.flag(0x0040), "ZF set on the match");
}

#[test]
fn interrupted_rep_with_two_prefixes_resumes_at_the_second() {
    // cld; rep es movsb; nop: the 8086 comes back to the ES prefix, so the
    // rest of the copy runs once, without REP.
    let code = [0xFC, 0xF3, 0x26, 0xA4, 0x90, 0x90];
    let mut cpu = rig(&code, 0x08, IF);
    let mut r = cpu.registers();
    r.si = 0x2000;
    r.di = 0x3000;
    r.cx = 64;
    cpu.set_registers(r);
    cpu.bus.intr_at = Some(150);
    run_to(&mut cpu, HANDLER, 10);
    let left = cpu.registers().cx;
    assert!(0 < left && left < 64);
    assert_eq!(word(&cpu, (STACK - 6) as u32), 0x102);
    run_to(&mut cpu, 0x104, 10);
    assert_eq!(cpu.registers().cx, left);
}
