//! What the CPU is plugged into: memory, I/O ports and the interrupt lines.

use crate::cpu::TState;

/// The system around the CPU.
///
/// The CPU calls the read and write methods at the clock where data moves on
/// a real bus (the end of T3), so a machine that counts clocks sees accesses
/// at the right time. The 8086 has a 16-bit data bus, but every access here
/// is a byte; a word transfer is two calls, low byte first.
pub trait Bus {
    fn read(&mut self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, value: u8);

    /// Read without side effects, for the debugger and the disassembler.
    fn peek(&self, addr: u32) -> u8;

    /// Read an I/O port. A port nothing answers reads as FFh.
    fn io_read(&mut self, _port: u16) -> u8 {
        0xFF
    }

    fn io_write(&mut self, _port: u16, _value: u8) {}

    /// Wait states to insert into the bus cycle that is in T3 now.
    fn wait_states(&mut self, _addr: u32, _io: bool) -> u32 {
        0
    }

    /// Level of the READY line on this clock. The CPU samples it in T3 and
    /// in each Tw, after any wait states from [`Bus::wait_states`] have run
    /// out; while it is low the cycle stays in Tw. A PC drops it while DMA
    /// owns the bus.
    fn ready(&mut self) -> bool {
        true
    }

    /// The BIU's T-state on this clock and on the next, told once a clock
    /// just before [`Bus::clock`]. A board uses it to see when the CPU's
    /// status lines are passive, so DMA may take the bus.
    fn cpu_bus(&mut self, _now: TState, _next: TState) {}

    /// Level of the INTR pin.
    fn intr(&self) -> bool {
        false
    }

    /// Whether an NMI edge has arrived since the last call. Reading it clears it.
    fn take_nmi(&mut self) -> bool {
        false
    }

    /// One of the two interrupt acknowledge cycles that answer INTR. An
    /// 8259 takes the request into service on the first (`second` false)
    /// and puts the vector byte on the bus in the second, which is the one
    /// the CPU reads.
    fn inta(&mut self, _second: bool) -> u8 {
        0xFF
    }

    /// Level of the TEST pin, sampled by WAIT. Low means "go on".
    fn test_pin(&self) -> bool {
        false
    }

    /// Called once per CPU clock, so devices can keep time with the CPU.
    fn clock(&mut self) {}
}

/// 1 MiB of RAM and nothing else: for tests and bare programs.
#[derive(Clone)]
pub struct FlatMemory {
    pub mem: Vec<u8>,
}

impl Default for FlatMemory {
    fn default() -> Self {
        FlatMemory {
            mem: vec![0; 0x10_0000],
        }
    }
}

impl FlatMemory {
    pub fn new() -> Self {
        Self::default()
    }

    /// Copy `data` into memory at `addr`, wrapping at 1 MiB.
    pub fn load(&mut self, addr: u32, data: &[u8]) {
        for (i, b) in data.iter().enumerate() {
            self.mem[(addr as usize + i) & 0xF_FFFF] = *b;
        }
    }
}

impl Bus for FlatMemory {
    fn read(&mut self, addr: u32) -> u8 {
        self.mem[(addr & 0xF_FFFF) as usize]
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.mem[(addr & 0xF_FFFF) as usize] = value;
    }

    fn peek(&self, addr: u32) -> u8 {
        self.mem[(addr & 0xF_FFFF) as usize]
    }
}
