//! Runs of many instructions in a row. The SingleStepTests check one
//! instruction at a time; these check that the hand-over between
//! instructions (the loader and the queue) holds over a whole program.

use rusty86_core::{Cpu, FlatMemory, Registers, StepResult};

/// Assembled with NASM from:
///
/// ```text
///     mov cx, 10
///     xor ax, ax
/// l1: add ax, cx
///     loop l1          ; ax = 55
///     mov bx, ax
///     push bx
///     push bx
///     call sub1        ; ret 4 drops both words
///     mov si, data
///     lodsw            ; ax = 1234h
///     rep movsb        ; cx = 0, so nothing moves
///     int 60h          ; the handler does inc dx; iret
///     mov [result], ax
///     mov [result+2], bx
///     mov [result+4], dx
///     hlt
/// sub1:
///     inc dx
///     ret 4
/// data:   dw 1234h
/// result: dw 0, 0, 0
/// ```
const PROGRAM: [u8; 48] = [
    0xB9, 0x0A, 0x00, 0x31, 0xC0, 0x01, 0xC8, 0xE2, 0xFC, 0x89, 0xC3, 0x53, 0x53, 0xE8, 0x14, 0x00,
    0xBE, 0x28, 0x01, 0xAD, 0xF3, 0xA4, 0xCD, 0x60, 0xA3, 0x2A, 0x01, 0x89, 0x1E, 0x2C, 0x01, 0x89,
    0x16, 0x2E, 0x01, 0xF4, 0x42, 0xC2, 0x04, 0x00, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

fn load() -> Cpu<FlatMemory> {
    let mut mem = FlatMemory::new();
    mem.load(0x100, &PROGRAM);
    mem.load(0x60 * 4, &[0x00, 0x02, 0x00, 0x00]);
    mem.load(0x200, &[0x42, 0xCF]); // inc dx; iret
    let mut cpu = Cpu::new(mem);
    cpu.set_registers(Registers {
        ip: 0x100,
        sp: 0x1000,
        ..Registers::default()
    });
    cpu
}

#[test]
fn program_runs_to_its_end() {
    let mut cpu = load();
    let mut steps = 0;
    while cpu.step() != StepResult::Halted {
        steps += 1;
        assert!(steps < 1000, "the program did not reach HLT");
    }

    let m = &cpu.bus.mem;
    let word = |a: usize| m[a] as u16 | (m[a + 1] as u16) << 8;
    assert_eq!(word(0x12A), 0x1234, "ax");
    assert_eq!(word(0x12C), 55, "bx");
    assert_eq!(word(0x12E), 2, "dx");
    let r = cpu.registers();
    assert_eq!(r.sp, 0x1000);
    assert_eq!(r.ip, 0x124, "ip after hlt");
}

#[test]
fn a_clone_is_a_snapshot() {
    let mut cpu = load();
    cpu.record_clocks(true);
    for _ in 0..12 {
        cpu.step();
    }
    let mut snapshot = cpu.clone();
    snapshot.take_clocks();
    cpu.take_clocks();
    while cpu.step() != StepResult::Halted {}
    while snapshot.step() != StepResult::Halted {}
    assert_eq!(cpu.take_clocks(), snapshot.take_clocks());
    assert_eq!(cpu.registers(), snapshot.registers());
    assert_eq!(cpu.bus.mem, snapshot.bus.mem);
}

#[test]
fn clocks_name_their_microcode_lines() {
    let mut cpu = load();
    cpu.record_clocks(true);
    // mov cx,10 runs line 01C, then RNI on 01E.
    cpu.step();
    let lines: Vec<u16> = cpu.take_clocks().iter().map(|c| c.mc).collect();
    assert!(lines.contains(&0x01c), "{lines:x?}");
}
