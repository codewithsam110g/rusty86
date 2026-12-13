//! What the window shows, worked out without gpui so it can be tested.

use rusty86_core::Registers;
use rusty86_dos::{BufferConsole, Dos};
use rusty86_teach::{Session, Unit, text};

/// One row of the clock table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    /// The clock on show.
    pub current: bool,
}

/// A teaching session over a DOS program, plus the last thing to tell the
/// user.
pub struct Model {
    pub session: Session<Dos<BufferConsole>>,
    pub message: Option<&'static str>,
}

impl Model {
    pub fn new(dos: Dos<BufferConsole>) -> Self {
        Model {
            session: Session::new(dos),
            message: None,
        }
    }

    /// Step forwards or back. Returns whether anything moved.
    pub fn step(&mut self, unit: Unit, back: bool) -> bool {
        let moved = if back {
            self.session.back(unit)
        } else {
            self.session.forward(unit)
        };
        self.message = match (moved, back) {
            (true, _) => None,
            (false, true) => Some("That is as far back as the snapshots go."),
            (false, false) => Some("The program has ended."),
        };
        moved
    }

    /// The instruction's heading, or a note that nothing has run.
    pub fn heading(&self) -> String {
        self.session
            .instruction()
            .map_or_else(|| "Nothing has run.".to_string(), text::heading)
    }

    /// The clock table: up to `context` clocks either side of the one on
    /// show, with a line for any left out above or below.
    pub fn rows(&self, context: usize) -> Vec<Row> {
        let Some(e) = self.session.instruction() else {
            return Vec::new();
        };
        let pos = self.session.clock().map_or(0, |(i, _)| i);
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
            rows.push(Row {
                text: text::clock_row(i, c),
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

    /// Registers before and after the instruction.
    pub fn registers(&self) -> Option<(Registers, Registers)> {
        self.session.instruction().map(|e| (e.before, e.after))
    }

    /// What the program has printed so far.
    pub fn output(&self) -> String {
        String::from_utf8_lossy(&self.session.machine().console.output).into_owned()
    }

    /// The clock on show is the last of the last instruction.
    pub fn at_end(&self) -> bool {
        let last_clock = match (self.session.instruction(), self.session.clock()) {
            (Some(e), Some((i, _))) => i + 1 == e.clocks.len(),
            _ => true,
        };
        self.session.ended() && last_clock
    }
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
        let total = m.session.instruction().unwrap().clocks.len();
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
        assert!(m.session.ended());
        assert_eq!(m.message, Some("The program has ended."));
        while m.step(Unit::Instruction, true) {}
        assert_eq!(m.message, Some("That is as far back as the snapshots go."));
        assert!(m.heading().starts_with("#0 "));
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
