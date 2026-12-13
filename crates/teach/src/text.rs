//! Plain-text views of a session, for the terminal.

use crate::{Executed, Machine, Session};
use rusty86_core::{BusKind, Clock, QueueOp, Registers, TState, regs::flag};
use rusty86_machine::Signals;

/// Column headings for [`clock_row`].
pub const CLOCK_HEADER: &str = "clock  T   status  addr   seg  cmd   queue op  queue          line";

fn t_name(t: TState) -> &'static str {
    match t {
        TState::Ti => "Ti",
        TState::T1 => "T1",
        TState::T2 => "T2",
        TState::T3 => "T3",
        TState::Tw => "Tw",
        TState::T4 => "T4",
    }
}

fn status_name(s: BusKind) -> &'static str {
    match s {
        BusKind::IntAck => "inta",
        BusKind::IoRead => "ior",
        BusKind::IoWrite => "iow",
        BusKind::Halt => "halt",
        BusKind::Code => "code",
        BusKind::MemRead => "memr",
        BusKind::MemWrite => "memw",
        BusKind::Passive => "-",
    }
}

/// One clock as a table row: T-state, bus status, address (at T1),
/// segment, the 8288 command asserted, what the EU did to the queue, the
/// queue contents and the microcode line.
pub fn clock_row(n: usize, c: &Clock) -> String {
    let addr = if c.ale {
        format!("{:05X}", c.addr)
    } else {
        String::new()
    };
    let seg = if c.ale {
        c.seg.map_or("--".to_string(), |s| format!("{s:?}"))
    } else {
        String::new()
    };
    let cmd = [
        (c.mrdc, "MRDC"),
        (c.amwc, "AMWC"),
        (c.mwtc, "MWTC"),
        (c.iorc, "IORC"),
        (c.aiowc, "AIOW"),
        (c.iowc, "IOWC"),
        (c.inta, "INTA"),
    ]
    .iter()
    .find(|(on, _)| *on)
    .map_or("", |(_, name)| name);
    let qop = match c.queue_op {
        QueueOp::Idle => String::new(),
        QueueOp::First => format!("F {:02X}", c.queue_byte),
        QueueOp::Subsequent => format!("S {:02X}", c.queue_byte),
        QueueOp::Flush => "flush".to_string(),
    };
    let queue: String = (0..6)
        .map(|i| {
            if i < c.queue_len as usize {
                format!("{:02X}", c.queue[i])
            } else {
                "..".to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let line = if c.mc == 0 {
        String::new()
    } else {
        format!("{:03X}", c.mc)
    };
    format!(
        "{n:>5}  {:<3} {:<7} {addr:<6} {seg:<4} {cmd:<5} {qop:<9} {queue}  {line}",
        t_name(c.t),
        status_name(c.status)
    )
}

/// Column headings for [`signals_columns`], which follow the clock's own
/// columns in the PC.
pub const SIGNALS_HEADER: &str = "| irr isr int  pit dma rdy spk  beam";

/// The rest of the PC on one clock: the interrupt controller's waiting and
/// in-service bits and its INTR output, the timer's three outputs (1 high),
/// DMA (R a refresh read, F a floppy byte, H holding the bus), READY (w
/// while low, so the CPU waits), the speaker, and the CGA beam's
/// line and dot (with v in vertical retrace and o outside the picture).
pub fn signals_columns(s: &Signals) -> String {
    let pit: String = s.pit.iter().map(|&o| if o { '1' } else { '0' }).collect();
    let dma = if s.refresh {
        "R"
    } else if s.floppy_dma {
        "F"
    } else if s.dma_holds_bus {
        "H"
    } else {
        "."
    };
    let beam_mark = if s.vertical_retrace {
        "v"
    } else if s.outside_picture {
        "o"
    } else {
        " "
    };
    format!(
        "| {:02X}  {:02X}  {:<3}  {pit} {dma:<3} {:<3} {:<3}  {:>3}:{:<3} {beam_mark}",
        s.irr,
        s.isr,
        if s.intr { "INT" } else { "" },
        if s.ready { "." } else { "w" },
        if s.speaker { "*" } else { "." },
        s.beam.0,
        s.beam.1,
    )
}

/// The width of a clock row with every column full.
pub const ROW_WIDTH: usize = 72;

/// The registers on two lines.
pub fn registers(r: &Registers) -> String {
    let flags: String = [
        (flag::OF, 'O'),
        (flag::DF, 'D'),
        (flag::IF, 'I'),
        (flag::TF, 'T'),
        (flag::SF, 'S'),
        (flag::ZF, 'Z'),
        (flag::AF, 'A'),
        (flag::PF, 'P'),
        (flag::CF, 'C'),
    ]
    .iter()
    .map(|&(f, c)| if r.flag(f) { c } else { '-' })
    .collect();
    format!(
        "AX={:04X} BX={:04X} CX={:04X} DX={:04X} SP={:04X} BP={:04X} SI={:04X} DI={:04X}\n\
         DS={:04X} ES={:04X} SS={:04X} CS={:04X} IP={:04X} {flags}",
        r.ax, r.bx, r.cx, r.dx, r.sp, r.bp, r.si, r.di, r.ds, r.es, r.ss, r.cs, r.ip
    )
}

/// The instruction's heading line.
pub fn heading(e: &Executed) -> String {
    let hex: String = e.bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "#{}  {:04X}:{:04X}  {hex}  {}  ({} clocks)",
        e.index,
        e.cs,
        e.ip,
        e.text,
        e.clocks.len()
    )
}

/// The view of a session: the instruction, and its clocks around the one
/// on show (`context` either side), marked with `>`.
pub fn view<M: Machine>(s: &Session<M>, context: usize) -> String {
    let Some(e) = s.instruction() else {
        return "Nothing has run.".to_string();
    };
    let pos = s.clock().map_or(0, |(i, _)| i);
    let mut out = heading(e);
    out.push('\n');
    let system = !e.signals.is_empty();
    out.push_str("   ");
    out.push_str(CLOCK_HEADER);
    if system {
        // Line the system columns up after the widest clock row.
        out.push_str(&" ".repeat(ROW_WIDTH.saturating_sub(CLOCK_HEADER.len())));
        out.push_str(SIGNALS_HEADER);
    }
    out.push('\n');
    let from = pos.saturating_sub(context);
    let to = (pos + context + 1).min(e.clocks.len());
    if from > 0 {
        out.push_str(&format!("   ({from} earlier clocks)\n"));
    }
    for (i, c) in e.clocks.iter().enumerate().take(to).skip(from) {
        let mark = if i == pos { " > " } else { "   " };
        out.push_str(mark);
        let row = clock_row(i, c);
        out.push_str(&row);
        if let Some(g) = e.signals.get(i) {
            out.push_str(&" ".repeat(ROW_WIDTH.saturating_sub(row.len())));
            out.push_str(&signals_columns(g));
        }
        out.push('\n');
    }
    if to < e.clocks.len() {
        out.push_str(&format!("   ({} later clocks)\n", e.clocks.len() - to));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Unit;
    use rusty86_core::{Cpu, FlatMemory};

    #[test]
    fn view_marks_the_clock_on_show() {
        let mut mem = FlatMemory::new();
        mem.load(0x100, &[0xB8, 0x34, 0x12, 0x90]); // mov ax,1234h
        let mut cpu = Cpu::new(mem);
        cpu.set_registers(Registers {
            ip: 0x100,
            ..Registers::default()
        });
        let mut s = Session::new(cpu);
        s.forward(Unit::Clock);
        let v = view(&s, 3);
        assert!(v.starts_with("#0  0000:0100  B83412  mov ax,0x1234"), "{v}");
        assert_eq!(v.lines().filter(|l| l.starts_with(" > ")).count(), 1);
        assert!(v.lines().nth(3).unwrap().starts_with(" >     1  "), "{v}");
        assert!(v.contains("code"));
    }
}
