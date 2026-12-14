//! The bus interface unit: the bus state machine and the prefetch queue.
//!
//! A bus cycle is T1-T4 (plus Tw wait states). Before T1 the BIU spends two
//! clocks on the address, in states Shirriff names TS and T0; nothing shows on
//! the pins during them. TS and T0 of one cycle can overlap T3 and T4 of the
//! one before, so back-to-back cycles start every four clocks.
//!
//! The BIU fetches code a word at a time into a 6-byte queue whenever the EU
//! does not need the bus: with 0-2 bytes queued it fetches at once, with 3-4 it
//! waits two clocks first, and with 5-6 it does not fetch. An EU request
//! always wins over a prefetch, and takes over a prefetch whose address phase
//! has started but has not reached T1.

use super::Cpu;
use crate::bus::Bus;
use crate::regs::{SegReg, phys};

/// T-state of the visible bus cycle on a clock. `Ti` is an idle bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TState {
    #[default]
    Ti,
    T1,
    T2,
    T3,
    Tw,
    T4,
}

/// Bus cycle type, as encoded on S0-S2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BusKind {
    IntAck,
    IoRead,
    IoWrite,
    Halt,
    Code,
    MemRead,
    MemWrite,
    #[default]
    Passive,
}

/// The two hidden address states before T1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Ts,
    T0,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Cycle {
    pub kind: BusKind,
    pub seg: Option<SegReg>,
    pub addr: u32,
    pub bhe: bool,
    pub word: bool,
    pub data: u16,
    /// For a code fetch: the result goes nowhere (the queue was flushed).
    pub discard: bool,
    /// Owned by the EU (as opposed to a prefetch).
    pub eu: bool,
    /// For an EU word at an odd address: the address of the high byte,
    /// which the BIU fetches in a second cycle straight after this one.
    pub split_hi: Option<u32>,
}

/// The 6-byte prefetch queue.
#[derive(Debug, Clone, Default)]
pub(super) struct Queue {
    buf: [u8; 6],
    head: usize,
    len: usize,
}

impl Queue {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn push(&mut self, b: u8) {
        debug_assert!(self.len < 6, "queue overflow");
        self.buf[(self.head + self.len) % 6] = b;
        self.len += 1;
    }

    pub fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let b = self.buf[self.head];
        self.head = (self.head + 1) % 6;
        self.len -= 1;
        Some(b)
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.head = 0;
    }

    pub fn bytes(&self) -> Vec<u8> {
        (0..self.len)
            .map(|i| self.buf[(self.head + i) % 6])
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Biu {
    pub queue: Queue,
    /// Offset in CS of the next byte to prefetch.
    pub pc: u16,
    /// Offset in CS that the next prefetch cycle will put on the bus.
    /// Runs ahead of `pc` while a fetch is in flight.
    pub fetch_pc: u16,
    /// T-state on the current clock.
    pub t: TState,
    /// The cycle in T1-T4 (kept through T4 for the trace).
    pub cycle: Option<Cycle>,
    pub addr_latch: u32,
    /// The next cycle, in its address phase.
    pub next: Option<(Cycle, Phase)>,
    /// A bus cycle the EU wants and the BIU has not started yet.
    pub eu_request: Option<Cycle>,
    /// Set when the EU's cycle has moved its data.
    pub eu_done: bool,
    pub eu_data: u16,
    /// The first half of a split word has moved; the second is under way.
    pub split_pending: bool,
    /// Prefetching is stopped (SUSP) until the next FLUSH.
    pub suspended: bool,
    /// Clocks left before a prefetch may start, when the queue holds 3-4 bytes.
    pub fetch_delay: u8,
    pub waits: u32,
    /// The kind of the last cycle to finish.
    pub last_kind: Option<BusKind>,
}

impl Biu {
    /// Empty the queue and fetch from `pc` next.
    pub fn flush_to(&mut self, pc: u16) {
        self.queue.clear();
        self.pc = pc;
        self.fetch_pc = pc;
        self.suspended = false;
        self.fetch_delay = 0;
        if let Some(c) = self.cycle.as_mut()
            && c.kind == BusKind::Code
        {
            c.discard = true;
        }
        if let Some((c, _)) = self.next
            && c.kind == BusKind::Code
        {
            self.next = None;
        }
    }

    /// Drop a prefetch that is still in its address phase.
    pub fn cancel_prefetch(&mut self) {
        if let Some((c, _)) = self.next
            && c.kind == BusKind::Code
        {
            let n = if c.word { 2 } else { 1 };
            self.fetch_pc = self.fetch_pc.wrapping_sub(n);
            self.next = None;
        }
    }

    /// Bytes queued plus bytes on their way.
    fn queue_fill(&self) -> usize {
        let mut n = self.queue.len();
        for c in [self.cycle.as_ref(), self.next.as_ref().map(|(c, _)| c)]
            .into_iter()
            .flatten()
        {
            if c.kind == BusKind::Code && !c.discard {
                n += if c.word { 2 } else { 1 };
            }
        }
        n
    }

    fn code_cycle(&mut self, cs: u16) -> Cycle {
        let odd = self.fetch_pc & 1 != 0;
        let addr = phys(cs, self.fetch_pc);
        self.fetch_pc = self.fetch_pc.wrapping_add(if odd { 1 } else { 2 });
        Cycle {
            kind: BusKind::Code,
            seg: Some(SegReg::CS),
            addr,
            bhe: true,
            word: !odd,
            data: 0,
            discard: false,
            eu: false,
            split_hi: None,
        }
    }
}

impl<B: Bus> Cpu<B> {
    /// Move the BIU from this clock to the next.
    pub(super) fn biu_clock(&mut self) {
        let t = self.biu.t;

        // Data moves at the end of T3, unless the system asks for wait states.
        let mut next_t = match t {
            TState::Ti => TState::Ti,
            TState::T1 => TState::T2,
            TState::T2 => {
                if let Some(c) = self.biu.cycle {
                    let io = matches!(c.kind, BusKind::IoRead | BusKind::IoWrite);
                    self.biu.waits = self.bus.wait_states(c.addr, io);
                }
                TState::T3
            }
            TState::T3 | TState::Tw => {
                if self.biu.waits > 0 {
                    self.biu.waits -= 1;
                    TState::Tw
                } else if !self.bus.ready() {
                    TState::Tw
                } else {
                    self.biu_transfer();
                    TState::T4
                }
            }
            TState::T4 => TState::Ti,
        };
        // Fetched code reaches the queue during T4.
        if t == TState::T4 {
            self.biu.last_kind = self.biu.cycle.map(|c| c.kind);
            if let Some(c) = self.biu.cycle.take()
                && c.kind == BusKind::Code
                && !c.discard
            {
                self.biu.queue.push(c.data as u8);
                self.biu.pc = self.biu.pc.wrapping_add(1);
                if c.word {
                    self.biu.queue.push((c.data >> 8) as u8);
                    self.biu.pc = self.biu.pc.wrapping_add(1);
                }
            }
        }

        // The address phase moves on; T0 turns into T1 once the bus is free.
        // A prefetch whose address phase is under way when the EU asks for
        // the bus runs through T0 and is then dropped for the EU's cycle.
        if let Some((c, phase)) = self.biu.next {
            match phase {
                Phase::Ts => self.biu.next = Some((c, Phase::T0)),
                Phase::T0 => {
                    if !c.eu
                        && let Some(req) = self.biu.eu_request.take()
                    {
                        if c.kind == BusKind::Code {
                            let n = if c.word { 2 } else { 1 };
                            self.biu.fetch_pc = self.biu.fetch_pc.wrapping_sub(n);
                        }
                        self.biu.next = Some((req, Phase::Ts));
                    } else if next_t == TState::Ti {
                        self.biu.next = None;
                        self.biu.cycle = Some(c);
                        self.biu.addr_latch = c.addr;
                        next_t = TState::T1;
                    }
                }
            }
        }

        // The second half of a split word follows back to back.
        if self.biu.next.is_none()
            && next_t == TState::T3
            && let Some(c) = self.biu.cycle
            && c.eu
            && let Some(hi) = c.split_hi
        {
            self.biu.next = Some((
                Cycle {
                    addr: hi,
                    bhe: hi & 1 != 0,
                    data: c.data >> 8,
                    split_hi: None,
                    ..c
                },
                Phase::Ts,
            ));
        }

        // TS can overlap T3 of the cycle before, or come on an idle clock,
        // but not on T4. A prefetch that did not start back to back with a
        // prefetch before it waits one more clock.
        let can_start =
            self.biu.next.is_none() && matches!(next_t, TState::Ti | TState::T3 | TState::Tw);
        let code_ok = !(t == TState::T4 && self.biu.last_kind == Some(BusKind::Code));
        if can_start {
            if let Some(req) = self.biu.eu_request.take() {
                self.biu.next = Some((req, Phase::Ts));
            } else if !self.biu.suspended && !self.eu.halted && code_ok {
                let fill = self.biu.queue_fill();
                if fill <= 4 {
                    self.biu.next = Some((self.biu.code_cycle(self.regs.cs), Phase::Ts));
                }
            }
        }

        self.biu.t = next_t;
    }

    /// Move the data of the cycle in T3.
    fn biu_transfer(&mut self) {
        let Some(mut c) = self.biu.cycle else {
            return;
        };
        match c.kind {
            BusKind::Code => {
                let lo = self.bus.read(c.addr) as u16;
                c.data = if c.word {
                    lo | (self.bus.read((c.addr + 1) & 0xF_FFFF) as u16) << 8
                } else {
                    lo
                };
            }
            BusKind::MemRead => {
                let lo = self.bus.read(c.addr) as u16;
                c.data = if c.word {
                    lo | (self.bus.read((c.addr + 1) & 0xF_FFFF) as u16) << 8
                } else {
                    lo
                };
            }
            BusKind::MemWrite => {
                self.bus.write(c.addr, c.data as u8);
                if c.word {
                    self.bus.write((c.addr + 1) & 0xF_FFFF, (c.data >> 8) as u8);
                }
            }
            BusKind::IoRead => {
                let port = c.addr as u16;
                let lo = self.bus.io_read(port) as u16;
                c.data = if c.word {
                    lo | (self.bus.io_read(port.wrapping_add(1)) as u16) << 8
                } else {
                    lo
                };
            }
            BusKind::IoWrite => {
                let port = c.addr as u16;
                self.bus.io_write(port, c.data as u8);
                if c.word {
                    self.bus.io_write(port.wrapping_add(1), (c.data >> 8) as u8);
                }
            }
            BusKind::IntAck => {
                // The EU marks the second cycle in the data it asks with.
                c.data = self.bus.inta(c.data != 0) as u16;
            }
            BusKind::Halt | BusKind::Passive => {}
        }
        if c.eu {
            if c.split_hi.is_some() {
                // The low byte is done; the high byte's cycle is under way.
                self.biu.eu_data = c.data & 0xFF;
                self.biu.split_pending = true;
            } else if self.biu.split_pending {
                self.biu.split_pending = false;
                self.biu.eu_done = true;
                self.biu.eu_data |= (c.data & 0xFF) << 8;
            } else {
                self.biu.eu_done = true;
                self.biu.eu_data = c.data;
            }
        }
        self.biu.cycle = Some(c);
    }

    /// Start a bus cycle for the EU. A word whose low byte is at an odd
    /// address goes as two byte cycles; `hi` is the high byte's address.
    pub(super) fn bus_request(
        &mut self,
        kind: BusKind,
        seg: Option<SegReg>,
        addr: u32,
        hi: Option<u32>,
        data: u16,
    ) {
        let split = hi.is_some() && addr & 1 != 0;
        let word = hi.is_some() && !split;
        let bhe = word || addr & 1 != 0;
        self.biu.eu_request = Some(Cycle {
            kind,
            seg,
            addr,
            bhe,
            word,
            data,
            discard: false,
            eu: true,
            split_hi: if split { hi } else { None },
        });
        self.biu.eu_done = false;
        self.biu.split_pending = false;
    }

    /// Whether the EU's cycle (both halves of a split word) is in T3 now
    /// with its data about to move, or has moved.
    pub(super) fn bus_last_t3(&self) -> bool {
        self.biu
            .cycle
            .as_ref()
            .is_some_and(|c| c.eu && c.split_hi.is_none())
            && self.biu.eu_request.is_none()
            && matches!(self.biu.t, TState::T3 | TState::Tw)
    }
}
