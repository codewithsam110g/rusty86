//! A line-by-line debugger: step, look at registers, disassemble ahead.

use crate::{StdConsole, describe, listing_line};
use rusty86_core::regs::{flag, phys};
use rusty86_core::{Bus, Registers, disassemble};
use rusty86_dos::{Dos, Event};
use std::io::{BufRead, Write};

const HELP: &str = "\
s [n]  step n instructions (default 1)
c      continue to the end
r      registers
u [n]  disassemble n instructions from CS:IP (default 8)
q      quit";

/// The instruction at `r.cs:r.ip` as a listing line, and its length.
fn instruction_at(dos: &Dos<StdConsole>, r: &Registers) -> (String, u16) {
    let mut bytes = [0u8; 6];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = dos.cpu.bus.peek(phys(r.cs, r.ip.wrapping_add(i as u16)));
    }
    let i = disassemble(&bytes, r.ip);
    let line = listing_line(r.ip, &bytes[..i.len], &i.text);
    (format!("{:04X}:{line}", r.cs), i.len as u16)
}

fn show_regs(r: &Registers) {
    println!(
        "AX={:04X} BX={:04X} CX={:04X} DX={:04X} SP={:04X} BP={:04X} SI={:04X} DI={:04X}",
        r.ax, r.bx, r.cx, r.dx, r.sp, r.bp, r.si, r.di
    );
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
    println!(
        "DS={:04X} ES={:04X} SS={:04X} CS={:04X} IP={:04X} {flags}",
        r.ds, r.es, r.ss, r.cs, r.ip
    );
}

fn count(arg: Option<&str>, default: u64) -> Option<u64> {
    arg.map_or(Some(default), |a| a.parse().ok())
}

pub fn repl(mut dos: Dos<StdConsole>) -> Result<(), String> {
    println!("Type h for help.");
    println!("{}", instruction_at(&dos, &dos.cpu.registers()).0);
    let mut ended = false;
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
        let mut words = line.split_whitespace();
        let cmd = words.next().unwrap_or("");
        match cmd {
            "s" | "step" | "c" | "continue" => {
                if ended {
                    println!("The program has ended.");
                    continue;
                }
                let n = if cmd.starts_with('c') {
                    Some(u64::MAX)
                } else {
                    count(words.next(), 1)
                };
                let Some(n) = n else {
                    println!("Not a number.");
                    continue;
                };
                let before = dos.cpu.clocks();
                let mut result = Event::Ran;
                for _ in 0..n {
                    result = dos.step();
                    if result != Event::Ran {
                        break;
                    }
                }
                let used = dos.cpu.clocks() - before;
                if result == Event::Ran {
                    let r = dos.cpu.registers();
                    println!("{}   ({used} clocks)", instruction_at(&dos, &r).0);
                } else {
                    ended = true;
                    println!("{} ({used} clocks)", describe(result));
                }
            }
            "r" | "regs" => show_regs(&dos.cpu.registers()),
            "u" => {
                let Some(n) = count(words.next(), 8) else {
                    println!("Not a number.");
                    continue;
                };
                let mut r = dos.cpu.registers();
                for _ in 0..n {
                    let (text, len) = instruction_at(&dos, &r);
                    println!("{text}");
                    r.ip = r.ip.wrapping_add(len);
                }
            }
            "h" | "help" | "?" => println!("{HELP}"),
            "q" | "quit" => break,
            "" => {}
            _ => println!("Unknown command. Type h for help."),
        }
    }
    Ok(())
}
