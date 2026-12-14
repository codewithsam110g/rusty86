//! An XT-class PC around the rusty86 8086.
//!
//! The board has up to 640 KB of RAM, a CGA, a BIOS ROM at the top of the
//! address space, and the XT's support chips: the 8259 interrupt
//! controller, the 8253 timer, the 8237 DMA controller and the 8255 that
//! reads the keyboard and the configuration switches. Timer 1 asks DMA
//! channel 0 for a refresh cycle every 15 µs, as on the real board.
//!
//! Each DMA transfer takes the bus from the CPU the way the XT's wait-state
//! logic does (see [`DmaCycle`]): the CPU loses at least six clocks to a
//! bus cycle that runs into one. CGA memory adds 3 to 8 wait states to
//! every CPU access (see [`cga::Cga::wait_states`]).
//!
//! Not yet modelled: the hard disk controller, and the LOCK prefix holding
//! DMA off (the core does not drive LOCK yet).

pub mod cga;
pub mod dma;
pub mod fdc;
pub mod pic;
pub mod pit;
pub mod ppi;
pub mod speaker;

use rusty86_core::{Bus, Cpu, StepResult, TState};

/// The CPU clock: 14.31818 MHz divided by 3.
pub const CPU_HZ: f64 = 14_318_180.0 / 3.0;

/// What to build.
#[derive(Debug, Clone)]
pub struct Config {
    /// The BIOS ROM image. It is mapped so that it ends at FFFFFh.
    pub bios: Vec<u8>,
    /// RAM in KB, from 64 to 640.
    pub ram_kb: u32,
    /// Floppy drives the switches report, 1 to 4.
    pub floppies: u8,
}

impl Config {
    pub fn new(bios: Vec<u8>) -> Self {
        Config {
            bios,
            ram_kb: 640,
            floppies: 1,
        }
    }

    /// The XT's switch block: no POST loop, no FPU, all memory banks, CGA
    /// at 80 columns, and the floppy count. Switch 1 says whether there
    /// are any floppy drives at all.
    fn switches(&self) -> u8 {
        let drives = (self.floppies.clamp(1, 4) - 1) << 6;
        drives | 0b10 << 4 | 0b11 << 2 | u8::from(self.floppies > 0)
    }
}

#[derive(Debug)]
pub enum ConfigError {
    /// The BIOS image is empty, larger than 64 KB or not a multiple of 2 KB.
    BadBios(usize),
    BadRam(u32),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            ConfigError::BadBios(n) => write!(
                f,
                "a BIOS image must be 2 KB to 64 KB in steps of 2 KB; this one is {n} bytes"
            ),
            ConfigError::BadRam(kb) => write!(f, "RAM must be 64 to 640 KB, not {kb}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Everything the CPU is plugged into.
#[derive(Clone)]
pub struct Board {
    pub ram: Vec<u8>,
    /// ROM, ending at FFFFFh.
    pub rom: Vec<u8>,
    rom_start: u32,
    pub cga: cga::Cga,
    pub pic: pic::Pic,
    pub pit: pit::Pit,
    pub dma: dma::Dma,
    pub ppi: ppi::Ppi,
    pub fdc: fdc::Fdc,
    pub speaker: speaker::Speaker,
    /// NMI mask register at A0h.
    pub nmi_enabled: bool,
    /// CPU clocks since power on.
    pub clocks: u64,
    refresh_line: bool,
    /// Refresh transfers DMA channel 0 has made.
    pub refreshes: u64,
    /// Each clock's signals, while recording.
    signals: Option<Vec<Signals>>,
    floppy_moved: bool,
    /// A refresh request from timer 1 that DMA has not served yet.
    refresh_request: bool,
    /// Where DMA is in taking the bus.
    pub dma_cycle: DmaCycle,
    /// The CPU's T-state on this clock and the next, from [`Bus::cpu_bus`].
    cpu_now: TState,
    cpu_next: TState,
    /// The clocks on which the CPU's READY is low.
    ready_low: std::ops::Range<u64>,
}

/// DMA taking the bus from the CPU, as the XT's wait-state logic does it.
///
/// A DMA request raises HRQ one clock later. The board passes HRQ on as
/// HLDA only while the CPU's status lines are passive: on an idle bus, or
/// in T3 or T4 with no cycle starting next. HLDA then rises one and a half
/// clocks later, rounded here to two. The 8237 runs S1 to S4 from HLDA,
/// moving the byte in S2 and S3. Two clocks after HLDA the logic pulls the
/// CPU's READY low for five clocks, and the 8284 lets it rise one clock
/// late, so a CPU bus cycle that reaches T3 in those six clocks waits.
///
/// Source for the timings: "Exploring DMA on the IBM PC", the MartyPC
/// blog (May 2023), from logic analyser traces of a 5160. The 5150's board
/// is stricter and grants HLDA only on an idle bus; this models the 5160.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DmaCycle {
    #[default]
    Idle,
    /// HRQ is high from this clock, waiting for the CPU's bus to be free.
    Requested { channel: u8, hrq: u64 },
    /// HLDA rose at this clock; DMA owns the bus.
    Granted { channel: u8, hlda: u64 },
}

/// Clocks from HLDA to the transfer (S3), to the end of S4, and the clocks
/// READY is low for, starting two after HLDA.
const DMA_MOVE: u64 = 2;
const DMA_END: u64 = 4;
const NOT_READY_FROM: u64 = 2;
const NOT_READY_FOR: u64 = 6;

impl Board {
    pub fn new(config: &Config) -> Result<Self, ConfigError> {
        let n = config.bios.len();
        if n == 0 || n > 0x10000 || !n.is_multiple_of(0x800) {
            return Err(ConfigError::BadBios(n));
        }
        if !(64..=640).contains(&config.ram_kb) {
            return Err(ConfigError::BadRam(config.ram_kb));
        }
        Ok(Board {
            ram: vec![0; config.ram_kb as usize * 1024],
            rom: config.bios.clone(),
            rom_start: 0x10_0000 - n as u32,
            cga: cga::Cga::new(),
            pic: pic::Pic::new(),
            pit: pit::Pit::new(),
            dma: dma::Dma::new(),
            ppi: ppi::Ppi::new(config.switches()),
            fdc: fdc::Fdc::new(config.floppies.min(4) as usize),
            speaker: speaker::Speaker::new(),
            nmi_enabled: false,
            clocks: 0,
            refresh_line: false,
            refreshes: 0,
            signals: None,
            floppy_moved: false,
            refresh_request: false,
            dma_cycle: DmaCycle::Idle,
            cpu_now: TState::Ti,
            cpu_next: TState::Ti,
            ready_low: 0..0,
        })
    }

    /// Start or stop recording each clock's [`Signals`].
    pub fn record_signals(&mut self, on: bool) {
        self.signals = on.then(Vec::new);
    }

    /// The signals recorded since the last call.
    pub fn take_signals(&mut self) -> Vec<Signals> {
        self.signals
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    fn mem_peek(&self, addr: u32) -> u8 {
        let addr = addr & 0xF_FFFF;
        if (addr as usize) < self.ram.len() {
            self.ram[addr as usize]
        } else if (0xB8000..0xC0000).contains(&addr) {
            self.cga.memory[(addr as usize) & (cga::MEMORY - 1)]
        } else if addr >= self.rom_start {
            self.rom[(addr - self.rom_start) as usize]
        } else {
            0xFF
        }
    }

    fn timer_tick(&mut self) {
        self.pit.counters[2].set_gate(self.ppi.timer2_gate());
        self.pit.tick();
        self.pic.set_line(0, self.pit.counters[0].out());
        let refresh = self.pit.counters[1].out();
        if refresh && !self.refresh_line {
            self.refresh_request = true;
        }
        self.refresh_line = refresh;
    }

    /// Whether the CPU's status lines are passive on this clock, so the
    /// board may grant the bus to DMA.
    fn cpu_bus_free(&self) -> bool {
        matches!(
            self.cpu_now,
            TState::Ti | TState::T3 | TState::Tw | TState::T4
        ) && self.cpu_next != TState::T1
    }

    /// Move DMA on by one clock.
    fn dma_clock(&mut self) {
        let now = self.clocks;
        match self.dma_cycle {
            DmaCycle::Idle => {
                // Channel 0 has the highest priority.
                let channel = if self.refresh_request && self.dma.ready(0) {
                    Some(0)
                } else if self.fdc.drq() && self.dma.ready(2) {
                    Some(2)
                } else {
                    None
                };
                if let Some(channel) = channel {
                    self.dma_cycle = DmaCycle::Requested {
                        channel,
                        hrq: now + 1,
                    };
                }
            }
            DmaCycle::Requested { channel, hrq } => {
                if now >= hrq && self.cpu_bus_free() {
                    let hlda = now + 2;
                    self.dma_cycle = DmaCycle::Granted { channel, hlda };
                    let from = hlda + NOT_READY_FROM;
                    self.ready_low = from..from + NOT_READY_FOR;
                }
            }
            DmaCycle::Granted { channel, hlda } => {
                if now == hlda + DMA_MOVE {
                    if channel == 0 {
                        // A refresh is a memory read nobody keeps.
                        self.dma.transfer(0);
                        self.refreshes += 1;
                        self.refresh_request = false;
                    } else {
                        self.floppy_dma();
                    }
                }
                if now >= hlda + DMA_END {
                    self.dma_cycle = DmaCycle::Idle;
                }
            }
        }
    }

    /// The CPU's READY line on clock `n`.
    fn ready_on(&self, n: u64) -> bool {
        !self.ready_low.contains(&n)
    }

    /// Whether DMA owns the bus on clock `n`.
    fn dma_holds(&self, n: u64) -> bool {
        matches!(self.dma_cycle, DmaCycle::Granted { hlda, .. } if (hlda..=hlda + DMA_END).contains(&n))
    }

    /// A DMA transfer on channel 2 for the floppy controller.
    fn floppy_dma(&mut self) {
        self.floppy_moved = true;
        let kind = self.dma.channels[2].transfer_type();
        let (addr, tc) = self.dma.transfer(2);
        if tc {
            self.fdc.terminal_count();
        }
        match kind {
            // Write: from the device to memory.
            1 => {
                let v = self.fdc.dma_read();
                self.write(addr, v);
            }
            // Read: from memory to the device.
            2 => {
                let v = self.mem_peek(addr);
                self.fdc.dma_write(v);
            }
            // Verify: the device's byte goes nowhere.
            _ => {
                self.fdc.dma_read();
            }
        }
    }
}

impl Bus for Board {
    fn read(&mut self, addr: u32) -> u8 {
        self.mem_peek(addr)
    }

    fn write(&mut self, addr: u32, value: u8) {
        let addr = addr & 0xF_FFFF;
        if (addr as usize) < self.ram.len() {
            self.ram[addr as usize] = value;
        } else if (0xB8000..0xC0000).contains(&addr) {
            self.cga.memory[(addr as usize) & (cga::MEMORY - 1)] = value;
        }
    }

    fn peek(&self, addr: u32) -> u8 {
        self.mem_peek(addr)
    }

    fn io_read(&mut self, port: u16) -> u8 {
        match port & 0x3FF {
            0x000..=0x01F => self.dma.read((port & 0x0F) as u8),
            0x020..=0x03F => self.pic.read(port & 1 != 0),
            0x040..=0x05F => self.pit.read((port & 3) as u8),
            0x060..=0x07F => {
                let t2 = self.pit.counters[2].out();
                self.ppi.read((port & 3) as u8, t2)
            }
            0x3D0..=0x3DF => self.cga.read((port & 0x0F) as u8, self.clocks),
            0x3F0..=0x3F7 => self.fdc.read(port as u8),
            _ => 0xFF,
        }
    }

    fn io_write(&mut self, port: u16, value: u8) {
        match port & 0x3FF {
            0x000..=0x01F => self.dma.write((port & 0x0F) as u8, value),
            0x020..=0x03F => self.pic.write(port & 1 != 0, value),
            0x040..=0x05F => self.pit.write((port & 3) as u8, value),
            0x060..=0x07F => {
                self.ppi.write((port & 3) as u8, value, self.clocks);
                self.pic.set_line(1, self.ppi.irq());
            }
            0x080..=0x09F => self.dma.write_page((port & 3) as u8, value),
            0x0A0..=0x0BF => self.nmi_enabled = value & 0x80 != 0,
            0x3D0..=0x3DF => self.cga.write((port & 0x0F) as u8, value),
            0x3F0..=0x3F7 => self.fdc.write(port as u8, value),
            _ => {}
        }
    }

    fn intr(&self) -> bool {
        self.pic.int()
    }

    fn inta(&mut self, second: bool) -> u8 {
        if second {
            self.pic.vector()
        } else {
            self.pic.acknowledge();
            0xFF
        }
    }

    fn wait_states(&mut self, addr: u32, io: bool) -> u32 {
        // Asked during the clock the board will count next.
        if !io && (0xB8000..0xC0000).contains(&(addr & 0xF_FFFF)) {
            cga::Cga::wait_states(self.clocks + 1)
        } else {
            0
        }
    }

    fn ready(&mut self) -> bool {
        // This is asked during the clock the board will count next.
        self.ready_on(self.clocks + 1)
    }

    fn cpu_bus(&mut self, now: TState, next: TState) {
        self.cpu_now = now;
        self.cpu_next = next;
    }

    fn clock(&mut self) {
        self.clocks += 1;
        let refreshes = self.refreshes;
        self.floppy_moved = false;
        let pit_tick = self.clocks.is_multiple_of(4);
        if pit_tick {
            self.timer_tick();
        }
        self.ppi.clock(self.clocks);
        self.pic.set_line(1, self.ppi.irq());
        self.fdc.clock(self.clocks);
        self.dma_clock();
        self.pic.set_line(6, self.fdc.irq());
        let speaker = self.ppi.speaker_data() && self.pit.counters[2].out();
        self.speaker.clock(speaker);
        if self.signals.is_some() {
            let s = Signals {
                clock: self.clocks,
                irq_lines: self.pic.lines(),
                irr: self.pic.irr(),
                isr: self.pic.isr(),
                imr: self.pic.imr(),
                intr: self.pic.int(),
                pit: [0, 1, 2].map(|n| self.pit.counters[n].out()),
                pit_tick,
                refresh: self.refreshes != refreshes,
                floppy_dma: self.floppy_moved,
                dma_holds_bus: self.dma_holds(self.clocks),
                ready: self.ready_on(self.clocks),
                speaker,
                beam: cga::Cga::beam(self.clocks),
                outside_picture: self.cga.status(self.clocks) & 0x01 != 0,
                vertical_retrace: self.cga.status(self.clocks) & 0x08 != 0,
            };
            if let Some(v) = self.signals.as_mut() {
                v.push(s);
            }
        }
    }
}

/// What the rest of the PC was doing on one CPU clock, for the teaching
/// mode's whole-system timeline. Recorded only when asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signals {
    /// CPU clocks since power on.
    pub clock: u64,
    /// The interrupt controller's inputs (bit n is IRn), what it has
    /// waiting, in service and masked, and its INTR output.
    pub irq_lines: u8,
    pub irr: u8,
    pub isr: u8,
    pub imr: u8,
    pub intr: bool,
    /// The timer's three outputs: the clock tick, refresh and the speaker.
    pub pit: [bool; 3],
    /// The timer counted on this clock (every fourth).
    pub pit_tick: bool,
    /// DMA channel 0 made a refresh read on this clock.
    pub refresh: bool,
    /// DMA channel 2 moved a byte for the floppy controller on this clock.
    pub floppy_dma: bool,
    /// DMA owns the bus (HLDA high).
    pub dma_holds_bus: bool,
    /// The CPU's READY line; low while DMA has the bus.
    pub ready: bool,
    /// The speaker cone is pushed out.
    pub speaker: bool,
    /// The CGA beam's scan line and dot, and its status register bits:
    /// outside the picture and vertical retrace.
    pub beam: (u16, u16),
    pub outside_picture: bool,
    pub vertical_retrace: bool,
}

/// The whole PC.
#[derive(Clone)]
pub struct Pc {
    pub cpu: Cpu<Board>,
    config: Config,
}

impl Pc {
    /// Build the PC and hold it at reset, ready to run the BIOS.
    pub fn new(config: &Config) -> Result<Self, ConfigError> {
        Ok(Pc {
            cpu: Cpu::new(Board::new(config)?),
            config: config.clone(),
        })
    }

    /// Turn the power off and on again. The disks stay in their drives.
    pub fn power_cycle(&mut self) {
        let mut board = Board::new(&self.config).expect("the configuration was checked");
        for n in 0..4 {
            if let Some(disk) = self.cpu.bus.fdc.take_disk(n) {
                board.fdc.put_disk(n, disk);
            }
        }
        self.cpu = Cpu::new(board);
    }

    pub fn board(&self) -> &Board {
        &self.cpu.bus
    }

    /// Run one instruction (or one clock while halted).
    pub fn step(&mut self) -> StepResult {
        self.cpu.step()
    }

    /// Run until at least `clocks` more CPU clocks have passed.
    pub fn run_for(&mut self, clocks: u64) {
        let end = self.cpu.bus.clocks + clocks;
        while self.cpu.bus.clocks < end {
            self.cpu.step();
        }
    }

    /// A key was pressed or released (an XT scan code; add 80h for release).
    pub fn key(&mut self, scan_code: u8) {
        self.cpu.bus.ppi.key(scan_code);
    }

    /// Put a disk image in floppy drive `n` (0 is A:).
    pub fn insert_floppy(
        &mut self,
        n: usize,
        image: Vec<u8>,
        write_protected: bool,
    ) -> Result<(), fdc::DiskError> {
        self.cpu.bus.fdc.insert(n, image, write_protected)
    }

    /// Sectors written to the disk in floppy drive `n` since it went in.
    pub fn floppy_writes(&self, n: usize) -> u64 {
        self.cpu.bus.fdc.writes(n)
    }

    /// The disk in floppy drive `n`, and whether it has been written.
    pub fn floppy(&self, n: usize) -> Option<(&[u8], bool)> {
        self.cpu.bus.fdc.disk(n)
    }

    /// The speaker's sound since the last call, as samples from 0 to 1 at
    /// [`speaker::RATE`] a second; at most a second is kept.
    pub fn take_sound(&mut self) -> Vec<f32> {
        self.cpu.bus.speaker.take()
    }

    /// The text on the CGA screen.
    pub fn screen_text(&self) -> Vec<String> {
        self.cpu.bus.cga.text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny ROM: at reset, jump to code that writes "OK" to the screen
    /// and halts.
    fn rom() -> Vec<u8> {
        let mut r = vec![0xFF; 0x800];
        let code = [
            0xB8, 0x00, 0xB8, // mov ax,0b800h
            0x8E, 0xD8, // mov ds,ax
            0xC7, 0x06, 0x00, 0x00, b'O', 0x07, // mov word [0],074fh
            0xC7, 0x06, 0x02, 0x00, b'K', 0x07, // mov word [2],074bh
            0xF4, // hlt
        ];
        r[..code.len()].copy_from_slice(&code);
        // FFFF0h: jmp far FF80:0000.
        r[0x7F0..0x7F5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x80, 0xFF]);
        r
    }

    #[test]
    fn it_starts_at_the_reset_vector() {
        let mut pc = Pc::new(&Config::new(rom())).unwrap();
        pc.cpu.bus.cga.mode = 1;
        pc.run_for(1000);
        assert_eq!(pc.screen_text()[0], "OK");
        assert!(pc.cpu.is_halted());
    }

    #[test]
    fn signals_are_recorded_for_every_clock_while_asked() {
        let mut pc = Pc::new(&Config::new(rom())).unwrap();
        let b = &mut pc.cpu.bus;
        b.clock();
        assert!(b.take_signals().is_empty());
        b.record_signals(true);
        // Timer 0 in mode 2 with a count of 3: its output drops on the
        // timer's third count from loading, every 12 CPU clocks.
        b.pit.write(3, 0x34);
        b.pit.write(0, 3);
        b.pit.write(0, 0);
        for _ in 0..48 {
            b.clock();
        }
        let s = b.take_signals();
        assert_eq!(s.len(), 48);
        assert!(s.windows(2).all(|w| w[1].clock == w[0].clock + 1));
        assert_eq!(s.iter().filter(|x| x.pit_tick).count(), 12);
        assert!(s.iter().any(|x| !x.pit[0]) && s.iter().any(|x| x.pit[0]));
        assert!(s.iter().all(|x| x.beam == cga::Cga::beam(x.clock)));
        b.record_signals(false);
        b.clock();
        assert!(b.take_signals().is_empty());
    }

    #[test]
    fn timer_0_interrupts_through_the_pic() {
        let mut pc = Pc::new(&Config::new(rom())).unwrap();
        let b = &mut pc.cpu.bus;
        b.pic.write(false, 0x13);
        b.pic.write(true, 0x08);
        b.pic.write(true, 0x09);
        b.pic.write(true, 0xFE);
        b.pit.write(3, 0x36);
        b.pit.write(0, 100);
        b.pit.write(0, 0);
        let mut seen = false;
        for _ in 0..2000 {
            b.clock();
            seen |= b.intr();
        }
        assert!(seen);
        b.inta(false);
        assert_eq!(b.inta(true), 0x08);
    }

    #[test]
    fn timer_1_drives_refresh() {
        let mut pc = Pc::new(&Config::new(rom())).unwrap();
        let b = &mut pc.cpu.bus;
        b.dma.write(0x0B, 0x58);
        b.dma.write(0x01, 0xFF);
        b.dma.write(0x01, 0xFF);
        b.dma.write(0x0A, 0x00);
        b.pit.write(3, 0x54);
        b.pit.write(1, 18);
        // Each request is served a few clocks later, when DMA gets the bus.
        for _ in 0..4 * 18 * 10 + 12 {
            b.clock();
        }
        // Setting mode 2 raises OUT1, which counts as the first request.
        assert_eq!(b.refreshes, 11);
    }

    /// A ROM that starts refresh every 76 clocks (or leaves channel 0
    /// masked) and then counts in BX for ever.
    fn counting_rom(refresh: bool) -> Vec<u8> {
        let mut r = vec![0xFF; 0x800];
        let mask = if refresh { 0x00 } else { 0x04 };
        let code = [
            0xB0, 0x58, 0xE6, 0x0B, // channel 0: single, auto-init, read
            0xB0, 0xFF, 0xE6, 0x01, 0xE6, 0x01, // count FFFFh
            0xB0, mask, 0xE6, 0x0A, // mask channel 0 or not
            0xB0, 0x54, 0xE6, 0x43, // timer 1: mode 2
            0xB0, 0x13, 0xE6, 0x41, // count 19: not in step with the loop
            0x43, 0xEB, 0xFD, // l: inc bx; jmp l
        ];
        r[..code.len()].copy_from_slice(&code);
        r[0x7F0..0x7F5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x80, 0xFF]);
        r
    }

    #[test]
    fn refresh_takes_bus_clocks_from_the_cpu() {
        let run = |refresh: bool| {
            let mut pc = Pc::new(&Config::new(counting_rom(refresh))).unwrap();
            pc.run_for(1000);
            pc.cpu.bus.record_signals(true);
            pc.cpu.record_clocks(true);
            let start = pc.cpu.registers().bx;
            pc.run_for(76 * 200);
            let counted = pc.cpu.registers().bx.wrapping_sub(start);
            (counted, pc.cpu.take_clocks(), pc.cpu.bus.take_signals())
        };
        let (fast, _, _) = run(false);
        let (slow, clocks, signals) = run(true);
        assert_eq!(clocks.len(), signals.len());

        // About 200 refreshes, each holding READY low for six clocks.
        let refreshes = signals.iter().filter(|s| s.refresh).count();
        assert!((199..=202).contains(&refreshes), "{refreshes} refreshes");
        let low = signals.iter().filter(|s| !s.ready).count();
        assert_eq!(low, refreshes * 6);
        // The CPU waits only while READY is low, or on the clock after it
        // rises, and no wait comes from anything else.
        for (i, c) in clocks.iter().enumerate() {
            if c.t == rusty86_core::TState::Tw {
                assert!(!signals[i - 1].ready, "Tw at {i} with READY high");
            }
        }
        // The loop is always fetching, so nearly every refresh costs the
        // CPU several clocks: it counts noticeably less.
        let lost = 1.0 - slow as f64 / fast as f64;
        assert!((0.03..0.12).contains(&lost), "lost {lost:.3}");
    }

    #[test]
    fn cga_memory_accesses_wait_for_the_cards_character_cycle() {
        let mut r = vec![0xFF; 0x800];
        let code = [
            0xB8, 0x00, 0xB8, // mov ax,0b800h
            0x8E, 0xC0, // mov es,ax
            0xAA, 0xEB, 0xFD, // l: stosb; jmp l
        ];
        r[..code.len()].copy_from_slice(&code);
        r[0x7F0..0x7F5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x80, 0xFF]);
        let mut pc = Pc::new(&Config::new(r)).unwrap();
        pc.cpu.record_clocks(true);
        pc.run_for(2000);
        let clocks = pc.cpu.take_clocks();
        let mut checked = 0;
        let mut seen = std::collections::HashSet::new();
        for (j, c) in clocks.iter().enumerate() {
            if c.t != rusty86_core::TState::T2 || j + 1 >= clocks.len() {
                continue;
            }
            let tw = clocks[j + 2..]
                .iter()
                .take_while(|k| k.t == rusty86_core::TState::Tw)
                .count() as u32;
            if (0xB8000..0xC0000).contains(&c.addr) {
                // Record entry j is the board's clock j + 1.
                let want = cga::Cga::wait_states(j as u64 + 1);
                assert_eq!(tw, want, "write at clock {j}");
                seen.insert(want);
                checked += 1;
            } else {
                assert_eq!(tw, 0, "ROM fetch at clock {j}");
            }
        }
        assert!(checked > 50, "{checked} video writes");
        // A fixed loop lands on only a few places in the card's cycle.
        assert!(seen.len() >= 2, "waits seen: {seen:?}");
    }

    #[test]
    fn config_is_checked() {
        assert!(Pc::new(&Config::new(vec![0; 100])).is_err());
        let mut c = Config::new(rom());
        c.ram_kb = 1024;
        assert!(Pc::new(&c).is_err());
        assert_eq!(Config::new(rom()).switches(), 0x2D);
    }
}
