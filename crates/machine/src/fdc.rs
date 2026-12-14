//! The NEC µPD765 floppy disk controller on the XT's diskette adapter, at
//! ports 3F2h (digital output register), 3F4h (main status) and 3F5h (data),
//! with up to four drives holding raw sector images.
//!
//! Timing follows the drive: 300 revolutions a minute, a byte every 32 µs at
//! 250 kbit/s, sectors evenly spaced round the track, and the step rate the
//! last SPECIFY set. A drive whose motor is off, or that has no disk, never
//! sends an index pulse, so a read on it waits until the BIOS gives up, as on
//! the real machine.

use crate::CPU_HZ;

/// CPU clocks for one byte at 250 kbit/s.
const BYTE_CLOCKS: u64 = (CPU_HZ / 31_250.0) as u64;
/// CPU clocks for one revolution at 300 rpm.
const REV_CLOCKS: u64 = (CPU_HZ / 5.0) as u64;
/// CPU clocks from leaving reset to the interrupt that reports it.
const RESET_CLOCKS: u64 = 100;
/// CPU clocks for each byte the CPU writes or reads in the command and
/// result phases before the controller is ready again.
const PHASE_CLOCKS: u64 = 60;

const SECTOR: usize = 512;

mod msr {
    pub const RQM: u8 = 0x80;
    pub const DIO: u8 = 0x40;
    pub const NDM: u8 = 0x20;
    pub const CB: u8 = 0x10;
}

mod dor {
    pub const RESET: u8 = 0x04;
    pub const DMA_IRQ: u8 = 0x08;
}

/// The layout of a disk image, worked out from its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub cylinders: u8,
    pub heads: u8,
    pub sectors: u8,
}

impl Geometry {
    /// The standard PC formats, 160 KB to 2.88 MB.
    pub fn from_size(bytes: usize) -> Option<Geometry> {
        let (cylinders, heads, sectors) = match bytes {
            163_840 => (40, 1, 8),
            184_320 => (40, 1, 9),
            327_680 => (40, 2, 8),
            368_640 => (40, 2, 9),
            737_280 => (80, 2, 9),
            1_228_800 => (80, 2, 15),
            1_474_560 => (80, 2, 18),
            2_949_120 => (80, 2, 36),
            _ => return None,
        };
        Some(Geometry {
            cylinders,
            heads,
            sectors,
        })
    }

    fn offset(&self, c: u8, h: u8, r: u8) -> usize {
        ((c as usize * self.heads as usize + h as usize) * self.sectors as usize + (r as usize - 1))
            * SECTOR
    }
}

#[derive(Debug)]
pub enum DiskError {
    /// The image is not one of the standard sizes.
    UnknownSize(usize),
    /// There is no such drive.
    NoDrive(usize),
}

impl std::fmt::Display for DiskError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            DiskError::UnknownSize(n) => write!(
                f,
                "a floppy image must be a standard size (160 KB to 2.88 MB); this one is {n} bytes"
            ),
            DiskError::NoDrive(n) => write!(f, "there is no floppy drive {n}"),
        }
    }
}

impl std::error::Error for DiskError {}

#[derive(Debug, Clone)]
pub(crate) struct Disk {
    data: Vec<u8>,
    geometry: Geometry,
    write_protected: bool,
    /// Written since it was inserted.
    changed: bool,
    /// Sectors written since it was inserted.
    writes: u64,
}

#[derive(Debug, Clone, Default)]
struct Drive {
    connected: bool,
    disk: Option<Disk>,
    /// The cylinder the head is over.
    cylinder: u8,
    /// A seek or recalibrate under way: the cylinder it is going to, the
    /// clock it gets there and whether it is a recalibrate.
    seek: Option<(u8, u64, bool)>,
    /// Status of a finished seek, waiting for SENSE INTERRUPT STATUS.
    seek_status: Option<u8>,
    /// The head the seek command named, for its status.
    seek_head: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Command,
    Execution,
    Result,
}

/// What a command does once all its bytes are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Read,
    Write,
    ReadId,
    Format,
}

/// A data transfer under way.
#[derive(Debug, Clone)]
struct Transfer {
    op: Op,
    unit: usize,
    head: u8,
    /// Multi-track: carry on to head 1 at the end of the track.
    multi_track: bool,
    c: u8,
    h: u8,
    r: u8,
    n: u8,
    eot: u8,
    /// Filler byte for a format.
    filler: u8,
    /// Bytes of the current sector (or format IDs) moved so far.
    index: usize,
    buffer: Vec<u8>,
    /// The clock the next byte is due.
    next: u64,
    /// The byte the controller holds for the DMA (reads) or a request for
    /// one (writes) is outstanding.
    waiting: bool,
    /// Terminal count arrived: stop after this sector.
    tc: bool,
    /// Sectors formatted so far.
    formatted: u8,
    sectors_to_format: u8,
}

#[derive(Debug, Clone)]
pub struct Fdc {
    drives: [Drive; 4],
    dor: u8,
    phase: Phase,
    command: Vec<u8>,
    result: Vec<u8>,
    result_index: usize,
    /// The INT line before the DOR's enable.
    interrupt: bool,
    /// Statuses from leaving reset, one for each drive, for SENSE INTERRUPT
    /// STATUS.
    reset_status: Vec<u8>,
    /// Leaving reset: the clock the interrupt comes.
    reset_at: Option<u64>,
    /// The controller is ready for the next command or result byte from
    /// this clock.
    ready_at: u64,
    /// Step rate time and non-DMA mode, from SPECIFY.
    step_rate: u8,
    non_dma: bool,
    transfer: Option<Transfer>,
    /// The byte for (or from) the CPU in non-DMA mode, or for the DMA.
    data: u8,
    drq: bool,
    now: u64,
}

impl Fdc {
    /// A controller with `drives` drives connected (0 to 4).
    pub fn new(drives: usize) -> Self {
        let mut d: [Drive; 4] = Default::default();
        for (i, drive) in d.iter_mut().enumerate() {
            drive.connected = i < drives;
        }
        Fdc {
            drives: d,
            dor: 0,
            phase: Phase::Command,
            command: Vec::new(),
            result: Vec::new(),
            result_index: 0,
            interrupt: false,
            reset_status: Vec::new(),
            reset_at: None,
            ready_at: 0,
            step_rate: 0,
            non_dma: false,
            transfer: None,
            data: 0,
            drq: false,
            now: 0,
        }
    }

    /// Put a disk in drive `n`.
    pub fn insert(
        &mut self,
        n: usize,
        data: Vec<u8>,
        write_protected: bool,
    ) -> Result<(), DiskError> {
        let geometry = Geometry::from_size(data.len()).ok_or(DiskError::UnknownSize(data.len()))?;
        let drive = self
            .drives
            .get_mut(n)
            .filter(|d| d.connected)
            .ok_or(DiskError::NoDrive(n))?;
        drive.disk = Some(Disk {
            data,
            geometry,
            write_protected,
            changed: false,
            writes: 0,
        });
        Ok(())
    }

    /// Move a disk between controllers (across a power cycle) as it is.
    pub(crate) fn take_disk(&mut self, n: usize) -> Option<Disk> {
        self.drives.get_mut(n)?.disk.take()
    }

    pub(crate) fn put_disk(&mut self, n: usize, disk: Disk) {
        if let Some(d) = self.drives.get_mut(n) {
            d.disk = Some(disk);
        }
    }

    /// Take the disk out of drive `n`, returning its contents.
    pub fn eject(&mut self, n: usize) -> Option<Vec<u8>> {
        self.drives.get_mut(n)?.disk.take().map(|d| d.data)
    }

    /// Sectors written to the disk in drive `n` since it went in, to tell
    /// when to save it.
    pub fn writes(&self, n: usize) -> u64 {
        self.drives
            .get(n)
            .and_then(|d| d.disk.as_ref())
            .map_or(0, |d| d.writes)
    }

    /// The contents of the disk in drive `n`, and whether it has been
    /// written since it went in.
    pub fn disk(&self, n: usize) -> Option<(&[u8], bool)> {
        let d = self.drives.get(n)?.disk.as_ref()?;
        Some((&d.data, d.changed))
    }

    /// The IRQ 6 line.
    pub fn irq(&self) -> bool {
        self.interrupt && self.dor & dor::DMA_IRQ != 0
    }

    /// The DRQ 2 line.
    pub fn drq(&self) -> bool {
        self.drq && !self.non_dma && self.dor & dor::DMA_IRQ != 0
    }

    fn in_reset(&self) -> bool {
        self.dor & dor::RESET == 0
    }

    fn motor_on(&self, unit: usize) -> bool {
        self.dor & (0x10 << unit) != 0
    }

    /// Port 3F2h, 3F4h or 3F5h (by the low three bits).
    pub fn write(&mut self, port: u8, value: u8) {
        match port & 7 {
            2 => {
                let was_reset = self.in_reset();
                self.dor = value;
                if self.in_reset() {
                    self.reset();
                } else if was_reset {
                    self.reset_at = Some(self.now + RESET_CLOCKS);
                }
            }
            5 => self.write_data(value),
            _ => {}
        }
    }

    pub fn read(&mut self, port: u8) -> u8 {
        match port & 7 {
            4 => self.status(),
            5 => self.read_data(),
            _ => 0xFF,
        }
    }

    fn reset(&mut self) {
        self.phase = Phase::Command;
        self.command.clear();
        self.result.clear();
        self.transfer = None;
        self.interrupt = false;
        self.reset_status.clear();
        self.reset_at = None;
        self.drq = false;
        self.non_dma = false;
        for d in &mut self.drives {
            d.seek = None;
            d.seek_status = None;
        }
    }

    /// The main status register, port 3F4h.
    pub fn status(&self) -> u8 {
        let mut s = 0;
        for (i, d) in self.drives.iter().enumerate() {
            if d.seek.is_some() {
                s |= 1 << i;
            }
        }
        if self.in_reset() {
            return s;
        }
        let ready = self.now >= self.ready_at;
        match self.phase {
            Phase::Command => {
                if !self.command.is_empty() {
                    s |= msr::CB;
                }
                if ready {
                    s |= msr::RQM;
                }
            }
            Phase::Execution => {
                s |= msr::CB;
                if self.non_dma {
                    s |= msr::NDM;
                    if let Some(t) = &self.transfer
                        && t.waiting
                    {
                        s |= msr::RQM;
                        if t.op == Op::Read || t.op == Op::ReadId {
                            s |= msr::DIO;
                        }
                    }
                }
            }
            Phase::Result => {
                s |= msr::CB | msr::DIO;
                if ready {
                    s |= msr::RQM;
                }
            }
        }
        s
    }

    fn write_data(&mut self, value: u8) {
        if self.in_reset() {
            return;
        }
        match self.phase {
            Phase::Command => {
                self.command.push(value);
                self.ready_at = self.now + PHASE_CLOCKS;
                if self.command.len() == command_length(self.command[0]) {
                    self.start_command();
                }
            }
            Phase::Execution => {
                if self.non_dma {
                    self.dma_write(value);
                }
            }
            Phase::Result => {}
        }
    }

    fn read_data(&mut self) -> u8 {
        match self.phase {
            Phase::Result => {
                let v = self.result.get(self.result_index).copied().unwrap_or(0xFF);
                self.interrupt = false;
                self.result_index += 1;
                self.ready_at = self.now + PHASE_CLOCKS;
                if self.result_index >= self.result.len() {
                    self.phase = Phase::Command;
                    self.result.clear();
                }
                v
            }
            Phase::Execution if self.non_dma => {
                self.interrupt = false;
                self.dma_read()
            }
            _ => 0xFF,
        }
    }

    fn finish(&mut self, result: Vec<u8>, interrupt: bool) {
        self.command.clear();
        self.transfer = None;
        self.drq = false;
        if result.is_empty() {
            self.phase = Phase::Command;
        } else {
            self.phase = Phase::Result;
            self.result = result;
            self.result_index = 0;
        }
        if interrupt {
            self.interrupt = true;
        }
    }

    fn start_command(&mut self) {
        let cmd = self.command.clone();
        let unit = (cmd.get(1).copied().unwrap_or(0) & 3) as usize;
        let head = (cmd.get(1).copied().unwrap_or(0) >> 2) & 1;
        match cmd[0] & 0x1F {
            // SPECIFY.
            0x03 => {
                self.step_rate = cmd[1] >> 4;
                self.non_dma = cmd[2] & 1 != 0;
                self.finish(Vec::new(), false);
            }
            // SENSE DRIVE STATUS.
            0x04 => {
                let d = &self.drives[unit];
                let mut st3 = unit as u8 | head << 2 | 0x20;
                if d.cylinder == 0 && d.connected {
                    st3 |= 0x10;
                }
                if let Some(disk) = &d.disk {
                    if disk.geometry.heads == 2 {
                        st3 |= 0x08;
                    }
                    if disk.write_protected {
                        st3 |= 0x40;
                    }
                }
                self.finish(vec![st3], false);
            }
            // RECALIBRATE and SEEK.
            0x07 | 0x0F => {
                let recalibrate = cmd[0] & 0x1F == 0x07;
                let target = if recalibrate { 0 } else { cmd[2] };
                let d = &mut self.drives[unit];
                let steps = d.cylinder.abs_diff(target) as u64;
                let ms = (16 - self.step_rate as u64) * 2;
                let clocks = steps * ms * (CPU_HZ as u64 / 1000) + 1;
                d.seek = Some((target, self.now + clocks, recalibrate));
                d.seek_status = None;
                d.seek_head = head;
                self.finish(Vec::new(), false);
            }
            // SENSE INTERRUPT STATUS.
            0x08 => {
                self.interrupt = false;
                if !self.reset_status.is_empty() {
                    let st0 = self.reset_status.remove(0);
                    let pcn = self.drives[(st0 & 3) as usize].cylinder;
                    self.finish(vec![st0, pcn], false);
                } else if let Some(n) = self.drives.iter().position(|d| d.seek_status.is_some()) {
                    let st0 = self.drives[n].seek_status.take().unwrap();
                    let pcn = self.drives[n].cylinder;
                    self.finish(vec![st0, pcn], false);
                } else {
                    self.finish(vec![0x80], false);
                }
            }
            // READ DATA, READ DELETED DATA, WRITE DATA, WRITE DELETED DATA,
            // READ TRACK.
            0x02 | 0x05 | 0x06 | 0x09 | 0x0C => {
                let op = match cmd[0] & 0x1F {
                    0x05 | 0x09 => Op::Write,
                    _ => Op::Read,
                };
                let r = if cmd[0] & 0x1F == 0x02 { 1 } else { cmd[4] };
                self.begin(Transfer {
                    op,
                    unit,
                    head,
                    multi_track: cmd[0] & 0x80 != 0 && cmd[0] & 0x1F != 0x02,
                    c: cmd[2],
                    h: cmd[3],
                    r,
                    n: cmd[5],
                    eot: cmd[6],
                    filler: 0,
                    index: 0,
                    buffer: Vec::new(),
                    next: 0,
                    waiting: false,
                    tc: false,
                    formatted: 0,
                    sectors_to_format: 0,
                });
            }
            // READ ID.
            0x0A => {
                self.begin(Transfer {
                    op: Op::ReadId,
                    unit,
                    head,
                    multi_track: false,
                    c: 0,
                    h: 0,
                    r: 0,
                    n: 0,
                    eot: 0,
                    filler: 0,
                    index: 0,
                    buffer: Vec::new(),
                    next: 0,
                    waiting: false,
                    tc: false,
                    formatted: 0,
                    sectors_to_format: 0,
                });
            }
            // FORMAT TRACK.
            0x0D => {
                self.begin(Transfer {
                    op: Op::Format,
                    unit,
                    head,
                    multi_track: false,
                    c: 0,
                    h: 0,
                    r: 0,
                    n: cmd[2],
                    eot: 0,
                    filler: cmd[5],
                    index: 0,
                    buffer: Vec::new(),
                    next: 0,
                    waiting: false,
                    tc: false,
                    formatted: 0,
                    sectors_to_format: cmd[3],
                });
            }
            // Anything else is invalid.
            _ => self.finish(vec![0x80], false),
        }
    }

    /// The disk under the head of `unit`, if it is spinning.
    fn spinning(&self, unit: usize) -> Option<&Disk> {
        if !self.motor_on(unit) {
            return None;
        }
        self.drives[unit].disk.as_ref()
    }

    /// Clocks from now until sector `r` (counting from 1) of a track of
    /// `sectors` comes under the head.
    fn until_sector(&self, r: u8, sectors: u8) -> u64 {
        let slot = REV_CLOCKS / sectors.max(1) as u64;
        let start = (r.max(1) as u64 - 1) % sectors.max(1) as u64 * slot;
        let pos = self.now % REV_CLOCKS;
        (start + REV_CLOCKS - pos) % REV_CLOCKS
    }

    fn begin(&mut self, mut t: Transfer) {
        self.phase = Phase::Execution;
        self.drq = false;
        // With no disk or the motor off there are no index pulses and the
        // command never ends; the BIOS times out and resets the controller.
        let Some(disk) = self.spinning(t.unit) else {
            t.next = u64::MAX;
            self.transfer = Some(t);
            return;
        };
        let sectors = disk.geometry.sectors;
        t.next = self.now
            + match t.op {
                Op::Read | Op::Write => self.until_sector(t.r, sectors),
                Op::ReadId => {
                    let slot = REV_CLOCKS / sectors.max(1) as u64;
                    slot - self.now % slot
                }
                Op::Format => self.until_sector(1, sectors),
            };
        self.transfer = Some(t);
    }

    /// Terminal count from the DMA controller.
    pub fn terminal_count(&mut self) {
        if let Some(t) = &mut self.transfer {
            t.tc = true;
        }
    }

    /// The DMA controller takes the byte the controller has read.
    pub fn dma_read(&mut self) -> u8 {
        self.drq = false;
        if let Some(t) = &mut self.transfer
            && t.waiting
        {
            t.waiting = false;
            let v = self.data;
            self.after_byte();
            return v;
        }
        self.data
    }

    /// The DMA controller gives the controller a byte to write.
    pub fn dma_write(&mut self, value: u8) {
        self.drq = false;
        if let Some(t) = &mut self.transfer
            && t.waiting
        {
            t.waiting = false;
            t.buffer.push(value);
            self.after_byte();
        }
    }

    /// One CPU clock.
    pub fn clock(&mut self, now: u64) {
        self.now = now;
        if let Some(at) = self.reset_at
            && now >= at
        {
            self.reset_at = None;
            // The ready lines of all four drives are seen to change.
            self.reset_status = (0..4).map(|n| 0xC0 | n).collect();
            self.interrupt = true;
        }
        for (i, d) in self.drives.iter_mut().enumerate() {
            if let Some((target, at, recalibrate)) = d.seek
                && now >= at
            {
                d.seek = None;
                let mut st0 = 0x20 | d.seek_head << 2 | i as u8;
                if d.connected {
                    d.cylinder = target;
                } else if recalibrate {
                    // A drive that isn't there never shows track 0.
                    st0 |= 0x40 | 0x10;
                }
                d.seek_status = Some(st0);
                self.interrupt = true;
            }
        }
        if let Some(t) = &self.transfer
            && now >= t.next
        {
            self.step_transfer();
        }
    }

    fn st0(t: &Transfer) -> u8 {
        t.head << 2 | t.unit as u8
    }

    /// The sector address after the last one transferred.
    fn next_address(t: &Transfer) -> (u8, u8, u8) {
        if t.r < t.eot {
            (t.c, t.h, t.r + 1)
        } else if t.multi_track && t.head == 0 {
            (t.c, t.h ^ 1, 1)
        } else {
            (
                t.c.wrapping_add(1),
                if t.multi_track { t.h ^ 1 } else { t.h },
                1,
            )
        }
    }

    fn end_transfer(&mut self, st0: u8, st1: u8, st2: u8) {
        let t = self.transfer.as_ref().unwrap();
        let (c, h, r) = if st0 & 0xC0 == 0 {
            Self::next_address(t)
        } else {
            (t.c, t.h, t.r)
        };
        let result = vec![st0 | Self::st0(t), st1, st2, c, h, r, t.n];
        self.finish(result, true);
    }

    fn step_transfer(&mut self) {
        let Some(t) = self.transfer.as_mut() else {
            return;
        };
        let unit = t.unit;
        let Some(disk) = self.drives[unit]
            .disk
            .as_ref()
            .filter(|_| self.dor & (0x10 << unit) != 0)
        else {
            // The disk went or the motor stopped: no more index pulses.
            t.next = u64::MAX;
            return;
        };
        let geometry = disk.geometry;
        let cylinder = self.drives[unit].cylinder;
        // A byte the DMA did not take (or bring) in time is an overrun.
        if t.waiting {
            self.end_transfer(0x40, 0x10, 0);
            return;
        }
        match t.op {
            Op::ReadId => {
                // The ID of the sector arriving under the head.
                let slot = REV_CLOCKS / geometry.sectors as u64;
                let r = ((self.now % REV_CLOCKS) / slot) as u8 % geometry.sectors + 1;
                let t = self.transfer.as_mut().unwrap();
                let result = if t.head >= geometry.heads {
                    // No such side: no address mark is ever found.
                    vec![0x40 | Self::st0(t), 0x01, 0, cylinder, t.head, 1, 2]
                } else {
                    vec![Self::st0(t), 0, 0, cylinder, t.head, r, 2]
                };
                self.finish(result, true);
            }
            Op::Read | Op::Write => self.step_data(geometry, cylinder),
            Op::Format => self.step_format(),
        }
    }

    fn sector_exists(t: &Transfer, g: Geometry, cylinder: u8) -> bool {
        t.c == cylinder
            && t.h == t.head
            && t.head < g.heads
            && t.n == 2
            && cylinder < g.cylinders
            && (1..=g.sectors).contains(&t.r)
    }

    fn step_data(&mut self, g: Geometry, cylinder: u8) {
        let now = self.now;
        let t = self.transfer.as_mut().unwrap();
        if t.index == 0 && t.buffer.is_empty() {
            // At the start of a sector: find it.
            if !Self::sector_exists(t, g, cylinder) {
                let st2 = if t.c != cylinder {
                    if t.c == 0xFF { 0x02 } else { 0x10 }
                } else {
                    0
                };
                // The 765 looks for two index pulses before giving up.
                self.end_transfer(0x40, 0x04, st2);
                return;
            }
            if t.op == Op::Write && self.drives[t.unit].disk.as_ref().unwrap().write_protected {
                self.end_transfer(0x40, 0x02, 0);
                return;
            }
            if t.op == Op::Read {
                let disk = self.drives[t.unit].disk.as_ref().unwrap();
                let at = g.offset(cylinder, t.head, t.r);
                t.buffer = disk.data[at..at + SECTOR].to_vec();
            }
        }
        if t.tc {
            // Terminal count came part way through the sector: the
            // controller finishes it without asking for more (a write pads
            // it with zeros) and stops.
            match t.op {
                Op::Read => t.index = SECTOR,
                _ => t.buffer.resize(SECTOR, 0),
            }
            self.after_byte();
            return;
        }
        match t.op {
            Op::Read => {
                self.data = t.buffer[t.index];
                t.index += 1;
            }
            Op::Write => {
                // Ask for the next byte; it lands in the buffer when the
                // DMA brings it.
            }
            _ => unreachable!(),
        }
        t.waiting = true;
        t.next = now + BYTE_CLOCKS;
        self.drq = true;
        if self.non_dma {
            self.interrupt = true;
        }
    }

    /// Called after a byte has moved; ends the sector or the command.
    fn after_byte(&mut self) {
        let Some(t) = self.transfer.as_mut() else {
            return;
        };
        let done = match t.op {
            Op::Read => t.index >= SECTOR,
            Op::Write => t.buffer.len() >= SECTOR,
            Op::Format => t.buffer.len() >= 4,
            Op::ReadId => false,
        };
        if !done {
            return;
        }
        let unit = t.unit;
        let cylinder = self.drives[unit].cylinder;
        let disk = self.drives[unit].disk.as_mut().unwrap();
        let g = disk.geometry;
        match t.op {
            Op::Write => {
                let at = g.offset(cylinder, t.head, t.r);
                disk.data[at..at + SECTOR].copy_from_slice(&t.buffer);
                disk.changed = true;
                disk.writes += 1;
            }
            Op::Format => {
                let (c, h, r, n) = (t.buffer[0], t.buffer[1], t.buffer[2], t.buffer[3]);
                if c == cylinder
                    && h == t.head
                    && n == 2
                    && (1..=g.sectors).contains(&r)
                    && h < g.heads
                {
                    let at = g.offset(cylinder, t.head, r);
                    disk.data[at..at + SECTOR].fill(t.filler);
                    disk.changed = true;
                    disk.writes += 1;
                }
                t.c = c;
                t.h = h;
                t.r = r;
                t.formatted += 1;
                t.buffer.clear();
                if t.formatted >= t.sectors_to_format || t.tc {
                    // The rest of the revolution to the index hole.
                    t.next = self.now + REV_CLOCKS / 2;
                    t.index = usize::MAX;
                } else {
                    t.next = self.now + REV_CLOCKS / g.sectors.max(1) as u64;
                }
                return;
            }
            _ => {}
        }
        // The sector is done.
        let last = t.tc || (t.r >= t.eot && !(t.multi_track && t.head == 0));
        if t.tc || last {
            if t.tc {
                self.end_transfer(0, 0, 0);
            } else {
                // Past the last sector with no terminal count.
                self.end_transfer(0x40, 0x80, 0);
            }
            return;
        }
        if t.r >= t.eot {
            // Multi-track: on to head 1.
            t.head = 1;
            t.h ^= 1;
            t.r = 1;
        } else {
            t.r += 1;
        }
        t.index = 0;
        t.buffer.clear();
        let (r, sectors) = (t.r, g.sectors);
        let wait = self.until_sector(r, sectors);
        self.transfer.as_mut().unwrap().next = self.now + wait;
    }

    fn step_format(&mut self) {
        let now = self.now;
        let write_protected = self.drives[self.transfer.as_ref().unwrap().unit]
            .disk
            .as_ref()
            .unwrap()
            .write_protected;
        let t = self.transfer.as_mut().unwrap();
        if t.index == usize::MAX {
            // Back at the index hole: done.
            self.end_transfer(0, 0, 0);
            return;
        }
        if write_protected {
            self.end_transfer(0x40, 0x02, 0);
            return;
        }
        t.waiting = true;
        t.next = now + BYTE_CLOCKS;
        self.drq = true;
    }
}

/// Bytes in each command, the first included.
fn command_length(first: u8) -> usize {
    match first & 0x1F {
        0x02 | 0x05 | 0x06 | 0x09 | 0x0C | 0x11 | 0x19 | 0x1D => 9,
        0x03 => 3,
        0x04 | 0x07 | 0x0A => 2,
        0x08 => 1,
        0x0D => 6,
        0x0F => 3,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run clocks until the controller wants a byte or `limit` passes.
    fn run(f: &mut Fdc, now: &mut u64, limit: u64, until: impl Fn(&Fdc) -> bool) {
        let end = *now + limit;
        while *now < end && !until(f) {
            *now += 1;
            f.clock(*now);
        }
    }

    fn out(f: &mut Fdc, now: &mut u64, bytes: &[u8]) {
        for &b in bytes {
            run(f, now, 1000, |f| f.status() & 0xC0 == 0x80);
            f.write(5, b);
        }
    }

    fn results(f: &mut Fdc, now: &mut u64) -> Vec<u8> {
        let mut r = Vec::new();
        loop {
            run(f, now, 1000, |f| f.status() & 0x80 != 0);
            if f.read(4) & 0xC0 != 0xC0 {
                return r;
            }
            r.push(f.read(5));
        }
    }

    fn powered(drives: usize) -> (Fdc, u64) {
        let mut f = Fdc::new(drives);
        let mut now = 0;
        f.write(2, 0x00);
        f.write(2, 0x1C); // out of reset, DMA and IRQ on, motor A on
        run(&mut f, &mut now, 1000, |f| f.irq());
        assert!(f.irq());
        for n in 0..4 {
            out(&mut f, &mut now, &[0x08]);
            assert_eq!(results(&mut f, &mut now), vec![0xC0 | n, 0]);
        }
        assert!(!f.irq());
        (f, now)
    }

    #[test]
    fn standard_sizes_give_their_geometry() {
        assert_eq!(
            Geometry::from_size(368_640),
            Some(Geometry {
                cylinders: 40,
                heads: 2,
                sectors: 9
            })
        );
        assert_eq!(Geometry::from_size(1_474_560).unwrap().sectors, 18);
        assert_eq!(Geometry::from_size(1000), None);
    }

    #[test]
    fn leaving_reset_interrupts_and_reports_every_drive() {
        let (mut f, mut now) = powered(1);
        // Nothing more to report.
        out(&mut f, &mut now, &[0x08]);
        assert_eq!(results(&mut f, &mut now), vec![0x80]);
        // An unknown command is invalid.
        out(&mut f, &mut now, &[0x1F]);
        assert_eq!(results(&mut f, &mut now), vec![0x80]);
    }

    #[test]
    fn a_seek_takes_its_steps_then_interrupts() {
        let (mut f, mut now) = powered(1);
        out(&mut f, &mut now, &[0x03, 0xCF, 0x02]); // SPECIFY: 8 ms steps
        out(&mut f, &mut now, &[0x0F, 0x04, 10]); // SEEK drive 0, head 1, cylinder 10
        assert_eq!(f.read(4) & 1, 1, "drive 0 busy");
        let start = now;
        run(&mut f, &mut now, 1_000_000, |f| f.irq());
        let ms = (now - start) as f64 / CPU_HZ * 1000.0;
        assert!((79.0..81.0).contains(&ms), "{ms} ms");
        out(&mut f, &mut now, &[0x08]);
        assert_eq!(results(&mut f, &mut now), vec![0x24, 10]);
        out(&mut f, &mut now, &[0x07, 0x00]); // RECALIBRATE
        run(&mut f, &mut now, 1_000_000, |f| f.irq());
        out(&mut f, &mut now, &[0x08]);
        assert_eq!(results(&mut f, &mut now), vec![0x20, 0]);
        // A drive that is not there never finds track 0.
        out(&mut f, &mut now, &[0x07, 0x01]);
        run(&mut f, &mut now, 1_000_000, |f| f.irq());
        out(&mut f, &mut now, &[0x08]);
        assert_eq!(results(&mut f, &mut now), vec![0x71, 0]);
    }

    #[test]
    fn read_data_hands_each_byte_to_the_dma_and_stops_at_terminal_count() {
        let (mut f, mut now) = powered(1);
        let mut disk = vec![0; 368_640];
        for (i, b) in disk[512..1536].iter_mut().enumerate() {
            *b = i as u8;
        }
        f.insert(0, disk, false).unwrap();
        // READ DATA, MFM, drive 0: C0 H0 R2 N2, EOT 9.
        out(&mut f, &mut now, &[0x46, 0x00, 0, 0, 2, 2, 9, 0x2A, 0xFF]);
        let mut got = Vec::new();
        while got.len() < 1024 {
            run(&mut f, &mut now, 300_000, |f| f.drq());
            assert!(f.drq(), "no byte after {}", got.len());
            if got.len() == 1023 {
                f.terminal_count();
            }
            got.push(f.dma_read());
        }
        assert!(got.iter().enumerate().all(|(i, &b)| b == i as u8));
        run(&mut f, &mut now, 1000, |f| f.irq());
        assert_eq!(results(&mut f, &mut now), vec![0x00, 0, 0, 0, 0, 4, 2]);
    }

    #[test]
    fn a_missing_sector_is_reported() {
        let (mut f, mut now) = powered(1);
        f.insert(0, vec![0; 368_640], false).unwrap();
        out(&mut f, &mut now, &[0x46, 0x00, 0, 0, 10, 2, 10, 0x2A, 0xFF]);
        run(&mut f, &mut now, 1_000_000, |f| f.irq());
        assert_eq!(
            results(&mut f, &mut now),
            vec![0x40, 0x04, 0x00, 0, 0, 10, 2]
        );
    }
}
