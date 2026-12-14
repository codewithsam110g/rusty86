//! What the window shows, worked out without gpui so it can be tested.

use rusty86_core::Registers;
use rusty86_dos::{BufferConsole, Dos};
use rusty86_machine::{Pc, Signals};
use rusty86_teach::{Executed, Session, Unit, text};

/// One row of the clock table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    /// The clock on show.
    pub current: bool,
}

/// What is being walked through: a DOS program on its own, or the whole PC.
pub enum Walk {
    Program(Box<Session<Dos<BufferConsole>>>),
    Pc(Box<Session<Pc>>),
}

/// Runs `$e` with `$s` bound to whichever session the walk holds.
macro_rules! each {
    ($walk:expr, $s:ident => $e:expr) => {
        match $walk {
            Walk::Program($s) => $e,
            Walk::Pc($s) => $e,
        }
    };
}

/// A teaching session, plus the last thing to tell the user.
pub struct Model {
    pub walk: Walk,
    pub message: Option<&'static str>,
}

impl Model {
    pub fn new(dos: Dos<BufferConsole>) -> Self {
        Model {
            walk: Walk::Program(Box::new(Session::new(dos))),
            message: None,
        }
    }

    pub fn pc(pc: Pc) -> Self {
        Model {
            walk: Walk::Pc(Box::new(Session::new(pc))),
            message: None,
        }
    }

    /// Whether this is the whole PC, with the board's signals on each clock.
    pub fn is_pc(&self) -> bool {
        matches!(self.walk, Walk::Pc(_))
    }

    pub fn instruction(&self) -> Option<&Executed> {
        each!(&self.walk, s => s.instruction())
    }

    fn position(&self) -> Option<usize> {
        each!(&self.walk, s => s.clock().map(|(i, _)| i))
    }

    pub fn ended(&self) -> bool {
        each!(&self.walk, s => s.ended())
    }

    /// Step forwards or back. Returns whether anything moved.
    pub fn step(&mut self, unit: Unit, back: bool) -> bool {
        let moved = each!(&mut self.walk, s => if back { s.back(unit) } else { s.forward(unit) });
        self.message = match (moved, back) {
            (true, _) => None,
            (false, true) => Some("That is as far back as the snapshots go."),
            (false, false) if matches!(unit, Unit::Interrupt | Unit::Io) => {
                Some("None came within a million instructions.")
            }
            (false, false) => Some("The program has ended."),
        };
        moved
    }

    /// The instruction's heading, or a note that nothing has run.
    pub fn heading(&self) -> String {
        self.instruction()
            .map_or_else(|| "Nothing has run.".to_string(), text::heading)
    }

    /// The clock table's column headings.
    pub fn header(&self) -> String {
        let mut h = text::CLOCK_HEADER.to_string();
        if self.is_pc() {
            h = format!(
                "{h:<width$}{}",
                text::SIGNALS_HEADER,
                width = text::ROW_WIDTH
            );
        }
        h
    }

    /// The clock table: up to `context` clocks either side of the one on
    /// show, with a line for any left out above or below. In the PC each
    /// row goes on with the board's signals.
    pub fn rows(&self, context: usize) -> Vec<Row> {
        let Some(e) = self.instruction() else {
            return Vec::new();
        };
        let pos = self.position().unwrap_or(0);
        let from = pos.saturating_sub(context);
        let to = (pos + context + 1).min(e.clocks.len());
        let mut rows = Vec::new();
        if from > 0 {
            rows.push(Row {
                text: format!("({from} earlier clocks)"),
                current: false,
            });
        }
        for (i, c) in e.clocks.iter().enumerate().take(to).skip(from) {
            let mut text = text::clock_row(i, c);
            if let Some(g) = e.signals.get(i) {
                text = format!(
                    "{text:<width$}{}",
                    text::signals_columns(g),
                    width = text::ROW_WIDTH
                );
            }
            rows.push(Row {
                text,
                current: i == pos,
            });
        }
        if to < e.clocks.len() {
            rows.push(Row {
                text: format!("({} later clocks)", e.clocks.len() - to),
                current: false,
            });
        }
        rows
    }

    /// The board's signals on the clock on show, in the PC.
    pub fn signals(&self) -> Option<Signals> {
        let e = self.instruction()?;
        e.signals.get(self.position()?).copied()
    }

    /// Registers before and after the instruction.
    pub fn registers(&self) -> Option<(Registers, Registers)> {
        self.instruction().map(|e| (e.before, e.after))
    }

    /// What the program has printed so far, or the PC's screen.
    pub fn output(&self) -> String {
        match &self.walk {
            Walk::Program(s) => String::from_utf8_lossy(&s.machine().console.output).into_owned(),
            Walk::Pc(s) => {
                let mut lines = s.machine().screen_text();
                while lines.last().is_some_and(|l| l.is_empty()) {
                    lines.pop();
                }
                lines.join("\n")
            }
        }
    }

    /// The clock on show is the last of the last instruction.
    pub fn at_end(&self) -> bool {
        let last_clock = match (self.instruction(), self.position()) {
            (Some(e), Some(i)) => i + 1 == e.clocks.len(),
            _ => true,
        };
        self.ended() && last_clock
    }
}

/// The board's signals on one clock in words, a line each.
pub fn describe(s: &Signals) -> Vec<String> {
    let bits = |v: u8| -> String {
        let on: Vec<String> = (0..8)
            .filter(|n| v >> n & 1 != 0)
            .map(|n| format!("IR{n}"))
            .collect();
        if on.is_empty() {
            "none".to_string()
        } else {
            on.join(", ")
        }
    };
    let names = ["timer tick (IR0)", "refresh", "speaker"];
    let pit: Vec<String> = names
        .iter()
        .zip(s.pit)
        .map(|(n, o)| format!("{n} {}", if o { "high" } else { "low" }))
        .collect();
    let beam = if s.vertical_retrace {
        "in vertical retrace"
    } else if s.outside_picture {
        "outside the picture"
    } else {
        "drawing the picture"
    };
    vec![
        format!("Clock {} since power on", s.clock),
        format!(
            "Interrupt controller: waiting {}; in service {}; masked {}; INTR {}",
            bits(s.irr),
            bits(s.isr),
            bits(s.imr),
            if s.intr { "high" } else { "low" }
        ),
        format!("Timer outputs: {}", pit.join(", ")),
        format!(
            "DMA: {}",
            if s.refresh {
                "a refresh read on channel 0"
            } else if s.floppy_dma {
                "a floppy byte on channel 2"
            } else if s.dma_holds_bus {
                "holding the bus"
            } else {
                "idle"
            }
        ),
        format!(
            "CPU READY: {}",
            if s.ready {
                "high"
            } else {
                "low, so a bus cycle in T3 waits"
            }
        ),
        format!("Speaker: {}", if s.speaker { "out" } else { "in" }),
        format!("CGA beam: line {}, dot {}, {beam}", s.beam.0, s.beam.1),
    ]
}

/// The registers by name, in the order the window lays them out: four to
/// a row, then IP and the flags.
pub fn named(r: &Registers) -> [(&'static str, u16); 14] {
    [
        ("AX", r.ax),
        ("BX", r.bx),
        ("CX", r.cx),
        ("DX", r.dx),
        ("SP", r.sp),
        ("BP", r.bp),
        ("SI", r.si),
        ("DI", r.di),
        ("DS", r.ds),
        ("ES", r.es),
        ("SS", r.ss),
        ("CS", r.cs),
        ("IP", r.ip),
        ("FL", r.flags),
    ]
}

/// The flags as letters, `-` for each that is clear.
pub fn flags(r: &Registers) -> String {
    text::registers(r)
        .rsplit(' ')
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The names of the registers that differ between `a` and `b`.
pub fn changed(a: &Registers, b: &Registers) -> Vec<&'static str> {
    named(a)
        .iter()
        .zip(named(b))
        .filter(|((_, x), (_, y))| x != y)
        .map(|((n, _), _)| *n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// mov ah,9 / mov dx,msg / int 21h / mov ax,4c00h / int 21h / "hi$"
    const HELLO: &[u8] = &[
        0xB4, 0x09, 0xBA, 0x0D, 0x01, 0xCD, 0x21, 0xB8, 0x00, 0x4C, 0xCD, 0x21, 0x90, b'h', b'i',
        b'$',
    ];

    fn model() -> Model {
        Model::new(Dos::load_com(HELLO, b"", BufferConsole::default()).unwrap())
    }

    #[test]
    fn the_first_clock_of_the_first_instruction_is_on_show() {
        let m = model();
        assert!(
            m.heading().starts_with("#0  1000:0100  B409  mov ah,9"),
            "{}",
            m.heading()
        );
        let rows = m.rows(4);
        assert_eq!(rows.iter().filter(|r| r.current).count(), 1);
        assert!(rows[0].current);
        assert!(rows[0].text.starts_with("    0  "), "{}", rows[0].text);
    }

    #[test]
    fn long_instructions_are_cut_to_the_context() {
        let mut m = model();
        m.step(Unit::Instruction, false);
        m.step(Unit::Instruction, false); // int 21h
        let total = m.instruction().unwrap().clocks.len();
        assert!(total > 10);
        let rows = m.rows(2);
        assert_eq!(rows.len(), 4); // three clocks and "later clocks"
        assert_eq!(rows[3].text, format!("({} later clocks)", total - 3));
    }

    #[test]
    fn running_to_the_end_prints_and_stops() {
        let mut m = model();
        while m.step(Unit::Instruction, false) {}
        assert_eq!(m.output(), "hi");
        assert!(m.ended());
        assert_eq!(m.message, Some("The program has ended."));
        while m.step(Unit::Instruction, true) {}
        assert_eq!(m.message, Some("That is as far back as the snapshots go."));
        assert!(m.heading().starts_with("#0 "));
    }

    #[test]
    fn the_pc_shows_the_boards_signals_beside_each_clock() {
        // A ROM that only halts.
        let mut rom = vec![0xFF; 0x800];
        rom[0] = 0xF4;
        rom[0x7F0..0x7F5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x80, 0xFF]);
        let mut m = Model::pc(Pc::new(&rusty86_machine::Config::new(rom)).unwrap());
        assert!(m.is_pc());
        assert!(m.header().ends_with(text::SIGNALS_HEADER));
        let rows = m.rows(2);
        assert!(
            rows.iter()
                .filter(|r| !r.text.starts_with('('))
                .all(|r| r.text.contains("| "))
        );
        let s = m.signals().unwrap();
        let words = describe(&s);
        assert!(words[4].starts_with("CPU READY: "), "{}", words[4]);
        assert_eq!(words[0], format!("Clock {} since power on", s.clock));
        assert!(
            words[6].starts_with("CGA beam: line 0, dot "),
            "{}",
            words[6]
        );
        m.step(Unit::Instruction, false);
        assert_eq!(m.output(), "");
    }

    #[test]
    fn changed_names_the_registers_that_moved() {
        let mut m = model();
        let (before, after) = m.registers().unwrap();
        assert_eq!(changed(&before, &after), ["AX", "IP"]);
        m.step(Unit::Instruction, false);
        let (before, after) = m.registers().unwrap();
        assert_eq!(changed(&before, &after), ["DX", "IP"]);
        assert_eq!(flags(&after), "--I------");
    }
}
