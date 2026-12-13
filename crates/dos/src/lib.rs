//! Just enough DOS to run a .COM program on the rusty86 CPU.
//!
//! This is not DOS. It loads one program the way DOS would, with a program
//! segment prefix (PSP) in front of it, and answers the handful of DOS
//! services that small test programs use. The real DOS arrives with the PC
//! machine, which boots it from a disk image.
//!
//! The CPU runs everything itself, interrupt instructions included. Each
//! service vector points at a stub in high memory whose only instruction is
//! `retf 2`. When the CPU is about to run a stub, the service is done here in
//! Rust, between two instructions, and the stub then returns to the program
//! with the flags the service set. So every clock the program spends is
//! still counted by the CPU model.

use rusty86_core::regs::{flag, phys};
use rusty86_core::{Bus, Cpu, FlatMemory, Registers, StepResult};

/// Where the program goes: its PSP is at `PSP_SEG:0000`, its code at
/// `PSP_SEG:0100`.
pub const PSP_SEG: u16 = 0x1000;

/// The segment that holds the service stubs.
const STUB_SEG: u16 = 0xF000;

/// The largest .COM file: a 64 KiB segment less the PSP and a word of stack.
pub const MAX_COM: usize = 0x10000 - 0x100 - 2;

/// The interrupts this module answers.
const SERVICES: [u8; 2] = [0x20, 0x21];

/// Where the console goes.
pub trait Console {
    fn write(&mut self, byte: u8);
    /// The next input byte, or `None` at the end of input.
    fn read(&mut self) -> Option<u8>;
}

/// A console in memory: input from a buffer, output collected.
#[derive(Debug, Default, Clone)]
pub struct BufferConsole {
    pub input: std::collections::VecDeque<u8>,
    pub output: Vec<u8>,
}

impl Console for BufferConsole {
    fn write(&mut self, byte: u8) {
        self.output.push(byte);
    }

    fn read(&mut self) -> Option<u8> {
        self.input.pop_front()
    }
}

/// What happened on a call to [`Dos::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// An instruction ran.
    Ran,
    /// The program ended with this exit code.
    Exited(u8),
    /// The CPU halted with interrupts off, so nothing can wake it.
    Halted,
    /// The program asked for a service this module does not have.
    Unsupported { int: u8, ah: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    TooLarge(usize),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::TooLarge(n) => {
                write!(
                    f,
                    "{n} bytes is too large for a .COM program (the limit is {MAX_COM})"
                )
            }
        }
    }
}

impl std::error::Error for LoadError {}

/// A CPU with one program loaded and the services behind it.
#[derive(Clone)]
pub struct Dos<C: Console> {
    pub cpu: Cpu<FlatMemory>,
    pub console: C,
    exit: Option<Event>,
}

fn stub_offset(int: u8) -> u16 {
    int as u16 * 4
}

impl<C: Console> Dos<C> {
    /// Load a .COM program. `tail` is the command line after the program
    /// name, as DOS would put it in the PSP (at most 126 bytes are kept).
    pub fn load_com(program: &[u8], tail: &[u8], console: C) -> Result<Self, LoadError> {
        if program.len() > MAX_COM {
            return Err(LoadError::TooLarge(program.len()));
        }
        let mut mem = FlatMemory::new();

        for &int in &SERVICES {
            let off = stub_offset(int);
            let v = int as u32 * 4;
            mem.load(
                v,
                &[
                    off as u8,
                    (off >> 8) as u8,
                    STUB_SEG as u8,
                    (STUB_SEG >> 8) as u8,
                ],
            );
            // retf 2: return past the flags INT pushed, keeping the ones set here.
            mem.load(phys(STUB_SEG, off), &[0xCA, 0x02, 0x00]);
        }

        let psp = phys(PSP_SEG, 0);
        // int 20h at PSP:0000, so a near RET to 0 ends the program.
        mem.load(psp, &[0xCD, 0x20]);
        // The first segment past the memory DOS would give the program.
        mem.load(psp + 2, &[0x00, 0xA0]);
        let tail = &tail[..tail.len().min(126)];
        mem.load(psp + 0x80, &[tail.len() as u8]);
        mem.load(psp + 0x81, tail);
        mem.load(psp + 0x81 + tail.len() as u32, &[0x0D]);
        mem.load(phys(PSP_SEG, 0x100), program);
        // A word of 0 on the stack: the return address for RET.
        mem.load(phys(PSP_SEG, 0xFFFE), &[0, 0]);

        let mut cpu = Cpu::new(mem);
        cpu.set_registers(Registers {
            cs: PSP_SEG,
            ds: PSP_SEG,
            es: PSP_SEG,
            ss: PSP_SEG,
            ip: 0x100,
            sp: 0xFFFE,
            cx: program.len() as u16,
            flags: flag::IF,
            ..Registers::default()
        });
        Ok(Dos {
            cpu,
            console,
            exit: None,
        })
    }

    /// Run one instruction, or the service the CPU is about to enter.
    pub fn step(&mut self) -> Event {
        if let Some(e) = self.exit {
            return e;
        }
        let r = self.cpu.registers();
        if r.cs == STUB_SEG
            && let Some(&int) = SERVICES.iter().find(|&&i| stub_offset(i) == r.ip)
            && let Some(e) = self.service(int)
        {
            self.exit = Some(e);
            return e;
        }
        match self.cpu.step() {
            StepResult::Halted if !self.cpu.registers().flag(flag::IF) => {
                self.exit = Some(Event::Halted);
                Event::Halted
            }
            _ => Event::Ran,
        }
    }

    /// How the program ended, once it has.
    pub fn ended(&self) -> Option<Event> {
        self.exit
    }

    /// Run until the program ends or `limit` instructions have run.
    /// Returns `None` if the limit was reached first.
    pub fn run(&mut self, limit: u64) -> Option<Event> {
        for _ in 0..limit {
            match self.step() {
                Event::Ran => {}
                e => return Some(e),
            }
        }
        None
    }

    /// Do service `int` with the registers as they are. Returns an event if
    /// the program should stop.
    fn service(&mut self, int: u8) -> Option<Event> {
        let r = self.cpu.registers();
        let ah = (r.ax >> 8) as u8;
        match (int, ah) {
            (0x20, _) | (0x21, 0x00) => Some(Event::Exited(0)),
            (0x21, 0x4C) => Some(Event::Exited(r.ax as u8)),
            (0x21, 0x01) => {
                let c = self.console.read().unwrap_or(0x1A);
                self.console.write(c);
                self.set_al(c);
                None
            }
            (0x21, 0x02) => {
                let c = r.dx as u8;
                self.console.write(c);
                // DOS leaves the character in AL.
                self.set_al(c);
                None
            }
            (0x21, 0x06) if r.dx as u8 == 0xFF => {
                let c = self.console.read();
                self.cpu.edit_registers(|r| {
                    r.ax = (r.ax & 0xFF00) | c.unwrap_or(0) as u16;
                    r.set_flag(flag::ZF, c.is_none());
                });
                None
            }
            (0x21, 0x06) => {
                self.console.write(r.dx as u8);
                self.set_al(r.dx as u8);
                None
            }
            (0x21, 0x09) => {
                let mut off = r.dx;
                // Stop after a segment's worth if there is no '$'.
                for _ in 0..0x10000 {
                    let c = self.cpu.bus.peek(phys(r.ds, off));
                    if c == b'$' {
                        break;
                    }
                    self.console.write(c);
                    off = off.wrapping_add(1);
                }
                self.set_al(b'$');
                None
            }
            (0x21, 0x25) => {
                let v = (r.ax as u8) as u32 * 4;
                let b = [r.dx as u8, (r.dx >> 8) as u8, r.ds as u8, (r.ds >> 8) as u8];
                for (i, x) in b.into_iter().enumerate() {
                    self.cpu.bus.write(v + i as u32, x);
                }
                None
            }
            (0x21, 0x30) => {
                // DOS 5.0, no OEM serial number.
                self.cpu.edit_registers(|r| {
                    r.ax = 0x0005;
                    r.bx = 0;
                    r.cx = 0;
                });
                None
            }
            (0x21, 0x35) => {
                let v = (r.ax as u8) as u32 * 4;
                let m = &self.cpu.bus;
                let w = |a: u32| m.peek(a) as u16 | (m.peek(a + 1) as u16) << 8;
                let (off, seg) = (w(v), w(v + 2));
                self.cpu.edit_registers(|r| {
                    r.bx = off;
                    r.es = seg;
                });
                None
            }
            _ => Some(Event::Unsupported { int, ah }),
        }
    }

    fn set_al(&mut self, v: u8) {
        self.cpu
            .edit_registers(|r| r.ax = (r.ax & 0xFF00) | v as u16);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(program: &[u8], input: &[u8]) -> (Event, String) {
        let console = BufferConsole {
            input: input.iter().copied().collect(),
            output: Vec::new(),
        };
        let mut dos = Dos::load_com(program, b"", console).unwrap();
        let e = dos.run(100_000).expect("program did not end");
        (e, String::from_utf8_lossy(&dos.console.output).into_owned())
    }

    #[test]
    fn print_string_and_exit_code() {
        // mov dx,msg; mov ah,9; int 21h; mov ax,4C07h; int 21h; msg: db "hi$"
        let p = [
            0xBA, 0x0D, 0x01, 0xB4, 0x09, 0xCD, 0x21, 0xB8, 0x07, 0x4C, 0xCD, 0x21, 0x90, b'h',
            b'i', b'$',
        ];
        assert_eq!(run(&p, b""), (Event::Exited(7), "hi".into()));
    }

    #[test]
    fn ret_to_psp_ends_the_program() {
        // mov dl,'x'; mov ah,2; int 21h; ret
        let p = [0xB2, b'x', 0xB4, 0x02, 0xCD, 0x21, 0xC3];
        assert_eq!(run(&p, b""), (Event::Exited(0), "x".into()));
    }

    #[test]
    fn read_with_echo() {
        // mov ah,1; int 21h; mov dl,al; inc dl; mov ah,2; int 21h; int 20h
        let p = [
            0xB4, 0x01, 0xCD, 0x21, 0x88, 0xC2, 0xFE, 0xC2, 0xB4, 0x02, 0xCD, 0x21, 0xCD, 0x20,
        ];
        assert_eq!(run(&p, b"a"), (Event::Exited(0), "ab".into()));
    }

    #[test]
    fn carry_set_by_the_program_survives_a_service() {
        // stc; mov ah,30h; int 21h; jc ok; mov ax,4C01h; int 21h; ok: mov ax,4C00h; int 21h
        let p = [
            0xF9, 0xB4, 0x30, 0xCD, 0x21, 0x72, 0x05, 0xB8, 0x01, 0x4C, 0xCD, 0x21, 0xB8, 0x00,
            0x4C, 0xCD, 0x21,
        ];
        assert_eq!(run(&p, b"").0, Event::Exited(0));
    }

    #[test]
    fn hlt_with_interrupts_off_stops() {
        // cli; hlt
        assert_eq!(run(&[0xFA, 0xF4], b"").0, Event::Halted);
    }

    #[test]
    fn unknown_service_is_reported() {
        // mov ah,3Dh; int 21h
        let p = [0xB4, 0x3D, 0xCD, 0x21];
        assert_eq!(
            run(&p, b"").0,
            Event::Unsupported {
                int: 0x21,
                ah: 0x3D
            }
        );
    }
}
