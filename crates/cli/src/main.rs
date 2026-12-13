//! `rusty86`: run, step through and disassemble 8086 programs.

mod debug;
mod pace;
mod pc;
mod teach;

use rusty86_core::disassemble;
use rusty86_dos::{BufferConsole, Console, Dos, Event};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
rusty86, a clock-accurate Intel 8086 emulator

Usage:
  rusty86 run [--speed X] [--mhz F] PROGRAM.COM [ARGS...]
      Run a .COM program with a minimal DOS. --speed is a multiple of
      real time (default 1; 0 runs as fast as possible). --mhz is the CPU
      clock (default 4.772727).
  rusty86 debug PROGRAM.COM [ARGS...]
      Step through a .COM program.
  rusty86 teach PROGRAM.COM [ARGS...]
      Walk through a .COM program one clock, bus cycle, microcode line or
      instruction at a time, forwards and back. Program input is empty and
      output is kept to show on request.
  rusty86 teach --bios FILE
      The same for the whole PC from power on, with what the interrupt
      controller, timer, DMA, speaker and CGA beam do on each clock.
  rusty86 pc --bios FILE [--floppy IMAGE] [--seconds S] [--ram KB] [--floppies N]
             [--wav OUT]
      Power on an XT-class PC with an 8086 and the given BIOS ROM, with a
      write-protected disk image in drive A:, run it for S seconds of
      emulated time (default 5) and print its screen. With --wav, the
      speaker's sound goes to OUT as a WAV file.
  rusty86 disasm [--org N] FILE
      Disassemble FILE in NASM syntax. N is decimal, 0x.. or ..h; it
      defaults to 100h for .COM files and 0 otherwise.
  rusty86 --version";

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

/// Options as (name, value) pairs.
type Options = Vec<(String, String)>;

/// Options before the first plain argument, then the rest as they are.
/// Each option takes one value, as `--name value` or `--name=value`.
fn split_options(args: &[String], known: &[&str]) -> Result<(Options, Vec<String>), String> {
    let mut opts = Vec::new();
    let mut i = 0;
    while i < args.len() && args[i].starts_with("--") {
        let (name, value) = match args[i].split_once('=') {
            Some((n, v)) => (n.to_string(), v.to_string()),
            None => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| format!("{} needs a value", args[i]))?;
                i += 1;
                (args[i - 1].clone(), v.clone())
            }
        };
        if !known.contains(&name.as_str()) {
            return Err(format!("unknown option {name}"));
        }
        opts.push((name, value));
        i += 1;
    }
    Ok((opts, args[i..].to_vec()))
}

fn parse_float(name: &str, v: &str) -> Result<f64, String> {
    match v.parse::<f64>() {
        Ok(x) if x >= 0.0 && x.is_finite() => Ok(x),
        _ => Err(format!("{name}: {v} is not a number of 0 or more")),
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

fn load_with<C: Console>(rest: &[String], console: C) -> Result<Dos<C>, String> {
    let (program, args) = rest.split_first().ok_or("no program given")?;
    let bytes = std::fs::read(program).map_err(|e| format!("{program}: {e}"))?;
    let tail = if args.is_empty() {
        String::new()
    } else {
        format!(" {}", args.join(" "))
    };
    Dos::load_com(&bytes, tail.as_bytes(), console).map_err(|e| e.to_string())
}

fn load(rest: &[String]) -> Result<Dos<StdConsole>, String> {
    load_with(rest, StdConsole)
}

/// Load with input and output kept in memory, so the session can rewind.
fn load_buffered(rest: &[String]) -> Result<Dos<BufferConsole>, String> {
    load_with(rest, BufferConsole::default())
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

fn run(args: &[String]) -> Result<ExitCode, String> {
    let (opts, rest) = split_options(args, &["--speed", "--mhz"])?;
    let mut speed = 1.0;
    let mut mhz = 4.772727;
    for (name, v) in &opts {
        match name.as_str() {
            "--speed" => speed = parse_float(name, v)?,
            _ => mhz = parse_float(name, v)?,
        }
    }
    let mut dos = load(&rest)?;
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

fn disasm(args: &[String]) -> Result<ExitCode, String> {
    let (opts, rest) = split_options(args, &["--org"])?;
    let [file] = rest.as_slice() else {
        return Err("disasm takes one file".into());
    };
    let org = match opts.last() {
        Some((_, v)) => parse_number(v)?,
        None if Path::new(file)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("com")) =>
        {
            0x100
        }
        None => 0,
    };
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("debug") => load(&args[1..])
            .and_then(debug::repl)
            .map(|()| ExitCode::SUCCESS),
        Some("teach") if args.get(1).is_some_and(|a| a == "--bios") => {
            teach::pc(&args[1..]).map(|()| ExitCode::SUCCESS)
        }
        Some("teach") => load_buffered(&args[1..])
            .and_then(teach::program)
            .map(|()| ExitCode::SUCCESS),
        Some("disasm") => disasm(&args[1..]),
        Some("pc") => pc::run(&args[1..]),
        Some("--version" | "-V") => {
            println!("rusty86 {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        Some("--help" | "-h" | "help") => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    result.unwrap_or_else(|e| {
        eprintln!("rusty86: {e}");
        ExitCode::from(2)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn options_stop_at_the_program() {
        let (opts, rest) = split_options(
            &strings(&["--speed", "2", "--mhz=8", "a.com", "--speed", "x"]),
            &["--speed", "--mhz"],
        )
        .unwrap();
        assert_eq!(
            opts,
            vec![
                ("--speed".to_string(), "2".to_string()),
                ("--mhz".to_string(), "8".to_string())
            ]
        );
        assert_eq!(rest, strings(&["a.com", "--speed", "x"]));
        assert!(split_options(&strings(&["--fast", "1"]), &["--speed"]).is_err());
        assert!(split_options(&strings(&["--speed"]), &["--speed"]).is_err());
    }
}
