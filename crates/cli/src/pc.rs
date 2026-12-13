//! `rusty86 pc`: power on the XT-class PC and show its screen.

use crate::{Options, parse_float, split_options};
use rusty86_machine::{CPU_HZ, Config, Pc, speaker};
use std::process::ExitCode;

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let (opts, rest) = split_options(
        args,
        &[
            "--bios",
            "--seconds",
            "--ram",
            "--floppies",
            "--floppy",
            "--wav",
        ],
    )?;
    if !rest.is_empty() {
        return Err(format!("unexpected argument {}", rest[0]));
    }
    let get = |name: &str, opts: &Options| {
        opts.iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    let bios_path = get("--bios", &opts).ok_or("--bios FILE is needed")?;
    let seconds = match get("--seconds", &opts) {
        Some(s) => parse_float("--seconds", &s)?,
        None => 5.0,
    };
    let bios = std::fs::read(&bios_path).map_err(|e| format!("{bios_path}: {e}"))?;
    let mut config = Config::new(bios);
    if let Some(r) = get("--ram", &opts) {
        config.ram_kb = r.parse().map_err(|_| format!("--ram {r}: give KB"))?;
    }
    if let Some(f) = get("--floppies", &opts) {
        config.floppies = match f.parse() {
            Ok(n @ 0..=4) => n,
            _ => return Err(format!("--floppies {f}: give 0 to 4")),
        };
    }
    let mut pc = Pc::new(&config).map_err(|e| e.to_string())?;
    if let Some(path) = get("--floppy", &opts) {
        let image = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
        pc.insert_floppy(0, image, true)
            .map_err(|e| format!("{path}: {e}"))?;
    }
    let total = (seconds * CPU_HZ) as u64;
    if let Some(path) = get("--wav", &opts) {
        // The speaker keeps at most a second, so collect it as the PC runs.
        let mut sound = Vec::new();
        let end = pc.board().clocks + total;
        while pc.board().clocks < end {
            pc.run_for((CPU_HZ as u64 / 10).min(end - pc.board().clocks));
            sound.extend(pc.take_sound());
        }
        std::fs::write(&path, speaker::wav(&sound)).map_err(|e| format!("{path}: {e}"))?;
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
