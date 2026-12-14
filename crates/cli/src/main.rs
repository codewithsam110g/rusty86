//! `rusty86`: run, step through and disassemble 8086 programs.

mod debug;
mod pace;
mod pc;
mod prompt;
mod teach;

use clap::{Parser, Subcommand};
use rusty86_core::disassemble;
use rusty86_dos::{BufferConsole, Console, Dos, Event};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// rusty86, a clock-accurate Intel 8086 emulator.
#[derive(Parser)]
#[command(
    name = "rusty86",
    version,
    about = "rusty86, a clock-accurate Intel 8086 emulator"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a .COM program with a minimal DOS.
    Run {
        /// A multiple of real time; 0 runs as fast as possible.
        #[arg(long, default_value_t = 1.0, value_parser = parse_float)]
        speed: f64,
        /// The CPU clock in MHz.
        #[arg(long, default_value_t = 4.772727, value_parser = parse_float)]
        mhz: f64,
        #[command(flatten)]
        program: Program,
    },
    /// Step through a .COM program.
    Debug {
        #[command(flatten)]
        program: Program,
    },
    /// Walk through a .COM program, or with --bios the whole PC from power
    /// on, one clock, bus cycle, microcode line or instruction at a time,
    /// forwards and back.
    ///
    /// A program's input is empty and its output is kept to show on
    /// request. In the PC each clock also shows what the interrupt
    /// controller, timer, DMA, speaker and CGA beam do.
    #[command(
        override_usage = "rusty86 teach <PROGRAM> [ARGS]...\n       rusty86 teach --bios <FILE>"
    )]
    Teach {
        /// The BIOS ROM to power the PC on with.
        #[arg(long, value_name = "FILE", conflicts_with = "command")]
        bios: Option<PathBuf>,
        #[command(flatten)]
        program: Option<Program>,
    },
    /// Power on an XT-class PC with an 8086, run it and print its screen.
    Pc(pc::Args),
    /// Disassemble a file in NASM syntax.
    Disasm {
        /// The address of the first byte: decimal, 0x.. or ..h. It defaults
        /// to 100h for .COM files and 0 otherwise.
        #[arg(long, value_parser = parse_number)]
        org: Option<u16>,
        file: PathBuf,
    },
}

/// A .COM program and its command line. Everything after the program is
/// its command line, options included.
#[derive(clap::Args)]
struct Program {
    /// The .COM program, then its command line.
    #[arg(
        required = true,
        trailing_var_arg = true,
        value_names = ["PROGRAM", "ARGS"]
    )]
    command: Vec<String>,
}

impl Program {
    fn program(&self) -> &Path {
        Path::new(&self.command[0])
    }

    fn args(&self) -> &[String] {
        &self.command[1..]
    }
}

fn parse_number(s: &str) -> Result<u16, String> {
    let (digits, radix) = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (h, 16)
    } else if let Some(h) = s.strip_suffix('h').or_else(|| s.strip_suffix('H')) {
        (h, 16)
    } else {
        (s, 10)
    };
    u16::from_str_radix(digits, radix).map_err(|e| format!("{s}: {e}"))
}

/// A number of 0 or more.
fn parse_float(v: &str) -> Result<f64, String> {
    match v.parse::<f64>() {
        Ok(x) if x >= 0.0 && x.is_finite() => Ok(x),
        _ => Err(format!("{v} is not a number of 0 or more")),
    }
}

/// Standard input and output.
pub struct StdConsole;

impl Console for StdConsole {
    fn write(&mut self, byte: u8) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(&[byte]);
        if byte == b'\n' {
            let _ = out.flush();
        }
    }

    fn read(&mut self) -> Option<u8> {
        let _ = std::io::stdout().flush();
        let mut b = [0];
        match std::io::stdin().read(&mut b) {
            Ok(1) => Some(b[0]),
            _ => None,
        }
    }
}

fn load_with<C: Console>(program: &Path, args: &[String], console: C) -> Result<Dos<C>, String> {
    let bytes = std::fs::read(program).map_err(|e| format!("{}: {e}", program.display()))?;
    let tail = if args.is_empty() {
        String::new()
    } else {
        format!(" {}", args.join(" "))
    };
    Dos::load_com(&bytes, tail.as_bytes(), console).map_err(|e| e.to_string())
}

fn load(p: &Program) -> Result<Dos<StdConsole>, String> {
    load_with(p.program(), p.args(), StdConsole)
}

/// Load with input and output kept in memory, so the session can rewind.
fn load_buffered(p: &Program) -> Result<Dos<BufferConsole>, String> {
    load_with(p.program(), p.args(), BufferConsole::default())
}

/// How a program ended, in words, for anything but a normal exit.
pub fn describe(e: Event) -> String {
    match e {
        Event::Exited(code) => format!("the program ended with exit code {code}"),
        Event::Halted => "the CPU halted with interrupts off".into(),
        Event::Unsupported { int, ah } => {
            format!("INT {int:02X}h function {ah:02X}h is not supported")
        }
        Event::Ran => "the program is still running".into(),
    }
}

/// Report how a program ended, and turn it into an exit code.
fn finish(e: Event) -> ExitCode {
    let _ = std::io::stdout().flush();
    match e {
        Event::Exited(code) => ExitCode::from(code),
        Event::Halted => {
            eprintln!("rusty86: {}", describe(e));
            ExitCode::from(1)
        }
        _ => {
            eprintln!("rusty86: {}", describe(e));
            ExitCode::from(2)
        }
    }
}

fn run(speed: f64, mhz: f64, program: &Program) -> Result<ExitCode, String> {
    let mut dos = load(program)?;
    let pace = pace::Pace::new(mhz * 1e6, speed);
    loop {
        for _ in 0..4096 {
            match dos.step() {
                Event::Ran => {}
                e => return Ok(finish(e)),
            }
        }
        pace.wait(dos.cpu.clocks());
    }
}

/// One line of disassembly: address, bytes, text.
pub fn listing_line(ip: u16, bytes: &[u8], text: &str) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!("{ip:04X}  {hex:<14}  {text}")
}

fn disasm(org: Option<u16>, file: &Path) -> Result<ExitCode, String> {
    let org = match org {
        Some(org) => org,
        None if file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("com")) =>
        {
            0x100
        }
        None => 0,
    };
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut out = std::io::stdout().lock();
    let mut at = 0;
    while at < bytes.len() {
        let ip = org.wrapping_add(at as u16);
        let i = disassemble(&bytes[at..], ip);
        match writeln!(out, "{}", listing_line(ip, &bytes[at..at + i.len], &i.text)) {
            Ok(()) => {}
            // The reader went away, as `head` does: stop quietly.
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => break,
            Err(e) => return Err(e.to_string()),
        }
        at += i.len;
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Run {
            speed,
            mhz,
            program,
        } => run(speed, mhz, &program),
        Command::Debug { program } => load(&program)
            .and_then(debug::repl)
            .map(|()| ExitCode::SUCCESS),
        Command::Teach {
            bios: Some(bios), ..
        } => teach::pc(&bios).map(|()| ExitCode::SUCCESS),
        Command::Teach {
            program: Some(program),
            ..
        } => load_buffered(&program)
            .and_then(teach::program)
            .map(|()| ExitCode::SUCCESS),
        Command::Teach { .. } => unreachable!("clap asks for a program or --bios"),
        Command::Pc(args) => pc::run(&args),
        Command::Disasm { org, file } => disasm(org, &file),
    };
    result.unwrap_or_else(|e| {
        eprintln!("rusty86: {e}");
        ExitCode::from(2)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_number("256"), Ok(256));
        assert_eq!(parse_number("0x100"), Ok(256));
        assert_eq!(parse_number("100h"), Ok(256));
        assert!(parse_number("10000h").is_err());
    }

    fn parse(a: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("rusty86").chain(a.iter().copied()))
    }

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn options_stop_at_the_program() {
        let Command::Run {
            speed,
            mhz,
            program,
        } = parse(&["run", "--speed", "2", "--mhz=8", "a.com", "--speed", "x"])
            .unwrap()
            .command
        else {
            panic!("not run");
        };
        assert_eq!((speed, mhz), (2.0, 8.0));
        assert_eq!(program.program(), Path::new("a.com"));
        assert_eq!(program.args(), strings(&["--speed", "x"]));
        assert!(parse(&["run", "--fast", "1", "a.com"]).is_err());
        assert!(parse(&["run", "--speed"]).is_err());
        assert!(parse(&["run", "--speed", "-1", "a.com"]).is_err());
    }

    #[test]
    fn teach_takes_a_program_or_a_bios() {
        assert!(parse(&["teach"]).is_err());
        assert!(parse(&["teach", "--bios", "b.rom", "a.com"]).is_err());
        assert!(parse(&["teach", "--bios", "b.rom"]).is_ok());
        assert!(parse(&["teach", "a.com", "x"]).is_ok());
    }
}
