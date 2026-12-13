//! Power on the PC with GLaBIOS and follow its power-on self test to the
//! boot attempt.
//!
//! The ROM is not part of this repository; scripts/fetch-glabios.sh
//! downloads it. Without it these tests note that and pass, unless
//! RUSTY86_BIOS_REQUIRED=1.

use rusty86_machine::{CPU_HZ, Config, Pc};
use std::path::{Path, PathBuf};

const ROM: &str = "GLABIOS_0.4.2_8T.ROM";

fn rom() -> Option<Vec<u8>> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../roms")
        .join(ROM);
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(_) if std::env::var("RUSTY86_BIOS_REQUIRED").is_ok_and(|v| v == "1") => {
            panic!("{} not found; run scripts/fetch-glabios.sh", path.display())
        }
        Err(_) => {
            eprintln!(
                "note: {} not found; skipping. Run scripts/fetch-glabios.sh.",
                path.display()
            );
            None
        }
    }
}

/// Run in steps of a tenth of a second until a line of the screen holds
/// `text`, for at most `seconds`.
fn run_until(pc: &mut Pc, text: &str, seconds: u32) -> bool {
    for _ in 0..seconds * 10 {
        pc.run_for(CPU_HZ as u64 / 10);
        if pc.screen_text().iter().any(|l| l.contains(text)) {
            return true;
        }
    }
    false
}

fn press(pc: &mut Pc, scan_code: u8) {
    pc.key(scan_code);
    pc.run_for(CPU_HZ as u64 / 20);
    pc.key(scan_code | 0x80);
}

#[test]
fn post_passes_and_the_boot_attempt_follows_a_key() {
    let Some(bios) = rom() else { return };
    let mut pc = Pc::new(&Config::new(bios)).unwrap();

    // Every test before the floppy controller passes: the checksum, DMA,
    // timer, interrupt controller, memory and keyboard.
    assert!(
        run_until(&mut pc, "RAM    [ 640 KB OK ]", 10),
        "{:#?}",
        pc.screen_text()
    );
    assert!(
        run_until(&mut pc, "Video  [ CGA ]", 5),
        "{:#?}",
        pc.screen_text()
    );

    // There is no floppy controller yet, so POST reports it and waits for a
    // key, which the timer and keyboard interrupts must both work to see.
    assert!(
        run_until(&mut pc, "Press the Any Key", 20),
        "{:#?}",
        pc.screen_text()
    );
    let screen = pc.screen_text();
    assert!(screen.iter().any(|l| l == "FDC"), "{screen:#?}");
    let ticks = u16::from_le_bytes([pc.board().ram[0x46C], pc.board().ram[0x46D]]);
    assert!(ticks > 0, "the timer interrupt never ran");

    press(&mut pc, 0x39);
    assert!(
        run_until(&mut pc, "Disk Boot Fail", 20),
        "{:#?}",
        pc.screen_text()
    );
}
