//! Boot FreeDOS 1.3 from its floppy, with GLaBIOS, to a DOS prompt, and run
//! DOS commands there.
//!
//! Neither the ROM nor the disk is part of this repository:
//! scripts/fetch-glabios.sh and scripts/fetch-freedos.sh download them.
//! Without them this test notes that and passes, unless
//! RUSTY86_BIOS_REQUIRED=1 and RUSTY86_FREEDOS_REQUIRED=1 say they must be
//! there.

use rusty86_machine::{CPU_HZ, Config, Pc};
use std::path::{Path, PathBuf};

fn file(dir: &str, name: &str, needed: &str, script: &str) -> Option<Vec<u8>> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(dir)
        .join(name);
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(_) if std::env::var(needed).is_ok_and(|v| v == "1") => {
            panic!("{} not found; run {script}", path.display())
        }
        Err(_) => {
            eprintln!(
                "note: {} not found; skipping. Run {script}.",
                path.display()
            );
            None
        }
    }
}

/// Run in steps of a tenth of a second until the screen holds `text` at
/// least `times` times, for at most `seconds` of emulated time.
fn run_until(pc: &mut Pc, text: &str, times: usize, seconds: u32) {
    for _ in 0..seconds * 10 {
        pc.run_for(CPU_HZ as u64 / 10);
        let seen: usize = pc
            .screen_text()
            .iter()
            .map(|l| l.matches(text).count())
            .sum();
        if seen >= times {
            return;
        }
    }
    panic!(
        "no {text:?} after {seconds} s; the screen:\n{}",
        pc.screen_text().join("\n")
    );
}

fn press(pc: &mut Pc, scan_code: u8) {
    pc.key(scan_code);
    pc.run_for(CPU_HZ as u64 / 20);
    pc.key(scan_code | 0x80);
    pc.run_for(CPU_HZ as u64 / 20);
}

/// Type `text` as the XT keyboard would send it: lower case letters, digits,
/// a few marks, and `\n` for Enter.
fn type_text(pc: &mut Pc, text: &str) {
    const ROWS: [(&str, u8); 4] = [
        ("1234567890", 0x02),
        ("qwertyuiop", 0x10),
        ("asdfghjkl", 0x1E),
        ("zxcvbnm", 0x2C),
    ];
    for c in text.chars() {
        let code = match c {
            '\n' => 0x1C,
            ' ' => 0x39,
            '\\' => 0x2B,
            '.' => 0x34,
            '/' => 0x35,
            _ => ROWS
                .iter()
                .find_map(|(row, first)| row.find(c).map(|i| first + i as u8))
                .unwrap_or_else(|| panic!("no key for {c:?}")),
        };
        press(pc, code);
    }
}

#[test]
fn freedos_boots_to_a_prompt_and_runs_commands() {
    let Some(bios) = file(
        "roms",
        "GLABIOS_0.4.2_8T.ROM",
        "RUSTY86_BIOS_REQUIRED",
        "scripts/fetch-glabios.sh",
    ) else {
        return;
    };
    let Some(disk) = file(
        "disks",
        "freedos-1.3-720k.img",
        "RUSTY86_FREEDOS_REQUIRED",
        "scripts/fetch-freedos.sh",
    ) else {
        return;
    };
    let mut pc = Pc::new(&Config::new(bios)).unwrap();
    pc.insert_floppy(0, disk, true).unwrap();

    // The BIOS reads the boot sector and the FreeDOS kernel loads.
    run_until(&mut pc, "FreeDOS kernel", 1, 40);
    // F5 while it starts skips FDCONFIG.SYS and AUTOEXEC, and so the
    // installer, which would otherwise run. The kernel then asks where the
    // shell is.
    press(&mut pc, 0x3F);
    run_until(&mut pc, "Enter the full shell command line", 1, 40);
    type_text(&mut pc, "freedos\\bin\\command.com\n");
    run_until(&mut pc, "A:\\>", 1, 40);

    type_text(&mut pc, "ver\n");
    run_until(&mut pc, "FreeCom version 0.85a", 2, 20);
    type_text(&mut pc, "dir\n");
    run_until(&mut pc, "KERNEL   SYS", 1, 60);
    run_until(&mut pc, "bytes free", 1, 20);
}
