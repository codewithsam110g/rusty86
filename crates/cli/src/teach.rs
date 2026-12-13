//! `rusty86 teach`: walk through a program clock by clock.

use rusty86_dos::{BufferConsole, Dos};
use rusty86_teach::{Session, Unit, text};
use std::io::{BufRead, Write};

const HELP: &str = "\
Enter or c  next clock        -c  previous clock
l           next microcode line   -l  back a line
b           next bus cycle    -b  back a bus cycle
i           next instruction  -i  back an instruction
r           registers before and after the instruction
o           what the program has printed
q           quit
Columns: T-state, bus status (S0-S2), address and segment at T1, the 8288
command, what the EU took from the queue (F first byte, S later byte), the
queue, and the ROM address of the microcode line. Like the QS0/QS1 pins, the
queue op column shows a byte one clock after the EU took it.";

/// Clocks shown either side of the one on show.
const CONTEXT: usize = 6;

pub fn repl(dos: Dos<BufferConsole>) -> Result<(), String> {
    let mut s = Session::new(dos);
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
            _ => None,
        };
        if let Some(unit) = unit {
            let moved = if back { s.back(unit) } else { s.forward(unit) };
            if !moved {
                println!(
                    "{}",
                    if back {
                        "That is as far back as the snapshots go."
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
            "o" => println!("{}", String::from_utf8_lossy(&s.machine().console.output)),
            "h" | "help" | "?" => println!("{HELP}"),
            "q" | "quit" => break,
            _ => println!("Unknown command. Type h for help."),
        }
    }
    Ok(())
}
