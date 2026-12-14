//! `rusty86 pc`: power on the XT-class PC and show its screen.

use crate::parse_float;
use rusty86_machine::{CPU_HZ, Config, Pc, speaker};
use std::path::PathBuf;
use std::process::ExitCode;

/// Power on an XT-class PC with an 8086 and the given BIOS ROM, run it for
/// a while of emulated time and print its screen.
#[derive(clap::Args)]
pub struct Args {
    /// The BIOS ROM.
    #[arg(long, value_name = "FILE")]
    bios: PathBuf,
    /// A disk image for drive A:, write-protected.
    #[arg(long, value_name = "IMAGE")]
    floppy: Option<PathBuf>,
    /// Seconds of emulated time to run.
    #[arg(long, default_value_t = 5.0, value_parser = parse_float)]
    seconds: f64,
    /// Memory in KB, 64 to 640.
    #[arg(long, value_name = "KB")]
    ram: Option<u32>,
    /// How many floppy drives the switches report, 0 to 4.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=4))]
    floppies: Option<u8>,
    /// Write the speaker's sound to this WAV file.
    #[arg(long, value_name = "OUT")]
    wav: Option<PathBuf>,
}

fn read(path: &PathBuf) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn run(args: &Args) -> Result<ExitCode, String> {
    let seconds = args.seconds;
    let mut config = Config::new(read(&args.bios)?);
    if let Some(r) = args.ram {
        config.ram_kb = r;
    }
    if let Some(f) = args.floppies {
        config.floppies = f;
    }
    let mut pc = Pc::new(&config).map_err(|e| e.to_string())?;
    if let Some(path) = &args.floppy {
        pc.insert_floppy(0, read(path)?, true)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let total = (seconds * CPU_HZ) as u64;
    if let Some(path) = &args.wav {
        // The speaker keeps at most a second, so collect it as the PC runs.
        let mut sound = Vec::new();
        let end = pc.board().clocks + total;
        while pc.board().clocks < end {
            pc.run_for((CPU_HZ as u64 / 10).min(end - pc.board().clocks));
            sound.extend(pc.take_sound());
        }
        std::fs::write(path, speaker::wav(&sound))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    } else {
        pc.run_for(total);
    }
    for line in pc.screen_text() {
        println!("{line}");
    }
    let r = pc.cpu.registers();
    eprintln!(
        "after {seconds} s: CS:IP {:04X}:{:04X}{}",
        r.cs,
        r.ip,
        if pc.cpu.is_halted() { ", halted" } else { "" }
    );
    Ok(ExitCode::SUCCESS)
}
