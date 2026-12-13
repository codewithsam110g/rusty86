//! `rusty86 teach`: walk through a program, or the whole PC, clock by clock.

use rusty86_dos::{BufferConsole, Dos};
use rusty86_machine::{Config, Pc};
use rusty86_teach::{Machine, Session, Unit, text};
use std::io::{BufRead, Write};

const HELP: &str = "\
Enter or c  next clock        -c  previous clock
l           next microcode line   -l  back a line
b           next bus cycle    -b  back a bus cycle
i           next instruction  -i  back an instruction
n           next interrupt acknowledge (the CPU answering the PIC)
io          next I/O read or write
r           registers before and after the instruction
o           what the program has printed, or the PC's screen
q           quit
Columns: T-state, bus status (S0-S2), address and segment at T1, the 8288
command, what the EU took from the queue (F first byte, S later byte), the
queue, and the ROM address of the microcode line. Like the QS0/QS1 pins, the
queue op column shows a byte one clock after the EU took it.

In the PC each clock also shows the rest of the board: the PIC's waiting
(irr) and in-service (isr) bits and its INTR output, the timer's three
outputs (tick, refresh, speaker), DMA (R refresh read, F floppy byte), the
speaker, and the CGA beam's scan line and dot (v vertical retrace, o outside
the picture).";

/// Clocks shown either side of the one on show.
const CONTEXT: usize = 6;

/// Walk through a .COM program.
pub fn program(dos: Dos<BufferConsole>) -> Result<(), String> {
    repl(Session::new(dos), |d| {
        String::from_utf8_lossy(&d.console.output).into_owned()
    })
}

/// Walk through the PC from power on, with the BIOS at `bios`.
pub fn pc(args: &[String]) -> Result<(), String> {
    let [flag, path] = args else {
        return Err("teach --bios FILE".to_string());
    };
    if flag != "--bios" {
        return Err(format!("unexpected argument {flag}"));
    }
    let bios = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let pc = Pc::new(&Config::new(bios)).map_err(|e| e.to_string())?;
    repl(Session::new(pc), |p| p.screen_text().join("\n"))
}

fn repl<M: Machine>(mut s: Session<M>, output: impl Fn(&M) -> String) -> Result<(), String> {
    println!("Type h for help.\n");
    println!("{}", text::view(&s, CONTEXT));
    let mut input = std::io::stdin().lock();
    loop {
        print!(">> ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match input.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
        let cmd = line.trim();
        let (back, key) = match cmd.strip_prefix('-') {
            Some(k) => (true, k),
            None => (false, cmd),
        };
        let unit = match key {
            "" | "c" => Some(Unit::Clock),
            "l" => Some(Unit::Line),
            "b" => Some(Unit::BusCycle),
            "i" => Some(Unit::Instruction),
            "n" if !back => Some(Unit::Interrupt),
            "io" if !back => Some(Unit::Io),
            _ => None,
        };
        if let Some(unit) = unit {
            let moved = if back { s.back(unit) } else { s.forward(unit) };
            if !moved {
                println!(
                    "{}",
                    if back {
                        "That is as far back as the snapshots go."
                    } else if matches!(unit, Unit::Interrupt | Unit::Io) {
                        "None came within a million instructions."
                    } else {
                        "The program has ended."
                    }
                );
            }
            println!("{}", text::view(&s, CONTEXT));
            continue;
        }
        match key {
            "r" => {
                if let Some(e) = s.instruction() {
                    println!("Before:\n{}", text::registers(&e.before));
                    println!("After:\n{}", text::registers(&e.after));
                }
            }
            "o" => println!("{}", output(s.machine())),
            "h" | "help" | "?" => println!("{HELP}"),
            "q" | "quit" => break,
            _ => println!("Unknown command. Type h for help."),
        }
    }
    Ok(())
}
