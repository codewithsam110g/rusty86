//! Power on the PC with GLaBIOS, follow its power-on self test, and boot a
//! floppy.
//!
//! The ROM is not part of this repository; scripts/fetch-glabios.sh
//! downloads it. Without it these tests note that and pass, unless
//! RUSTY86_BIOS_REQUIRED=1. The boot sector is tests/programs/boot.asm,
//! assembled with NASM (skipped without it unless RUSTY86_NASM_REQUIRED is
//! set).

use rusty86_machine::{CPU_HZ, Config, Pc, speaker};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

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
fn post_passes_and_boot_fails_without_a_disk() {
    let Some(bios) = rom() else { return };
    let mut pc = Pc::new(&Config::new(bios)).unwrap();

    // Every self test passes: the checksum, DMA, timer, interrupt
    // controller, memory, keyboard and floppy controller.
    assert!(
        run_until(&mut pc, "RAM    [ 640 KB OK ]", 10),
        "{:#?}",
        pc.screen_text()
    );
    assert!(
        run_until(&mut pc, "FDD    [ 1 ]", 10),
        "{:#?}",
        pc.screen_text()
    );

    // With no disk the boot attempt fails, and the BIOS waits for a key,
    // which needs the timer and keyboard interrupts to see.
    assert!(
        run_until(&mut pc, "Disk Boot Fail", 20),
        "{:#?}",
        pc.screen_text()
    );
    assert!(!pc.screen_text().iter().any(|l| l.contains("POST Error")));
    let ticks = u16::from_le_bytes([pc.board().ram[0x46C], pc.board().ram[0x46D]]);
    assert!(ticks > 0, "the timer interrupt never ran");

    // A key starts the machine again from the top.
    press(&mut pc, 0x39);
    assert!(
        run_until_gone(&mut pc, "Disk Boot Fail", 10),
        "{:#?}",
        pc.screen_text()
    );
    assert!(
        run_until(&mut pc, "Disk Boot Fail", 30),
        "{:#?}",
        pc.screen_text()
    );
}

/// Run until no line of the screen holds `text`, for at most `seconds`.
fn run_until_gone(pc: &mut Pc, text: &str, seconds: u32) -> bool {
    for _ in 0..seconds * 10 {
        pc.run_for(CPU_HZ as u64 / 10);
        if !pc.screen_text().iter().any(|l| l.contains(text)) {
            return true;
        }
    }
    false
}

fn assemble(name: &str) -> Option<Vec<u8>> {
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../tests/programs/{name}.asm"));
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let out = std::env::temp_dir().join(format!(
        "rusty86-machine-{}-{n}-{name}.bin",
        std::process::id()
    ));
    match Command::new("nasm")
        .args(["-f", "bin", "-o"])
        .arg(&out)
        .arg(&src)
        .status()
    {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("nasm failed on {name}.asm: {s}"),
        Err(e) => {
            assert!(
                std::env::var_os("RUSTY86_NASM_REQUIRED").is_none(),
                "nasm is required but could not run: {e}"
            );
            eprintln!("skipping: nasm not found ({e})");
            return None;
        }
    }
    let bytes = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    Some(bytes)
}

/// A 360 KB disk: the boot sector, and text where it reads it.
fn boot_disk() -> Option<Vec<u8>> {
    let boot = assemble("boot")?;
    let mut disk = vec![0; 368_640];
    let at = |c: usize, h: usize, r: usize| ((c * 2 + h) * 9 + r - 1) * 512;
    disk[..512].copy_from_slice(&boot);
    let put = |disk: &mut Vec<u8>, at: usize, text: &[u8]| {
        disk[at..at + text.len()].copy_from_slice(text)
    };
    put(&mut disk, at(0, 0, 2), b"Sectors 2 to 9 read\r\n\0");
    put(
        &mut disk,
        at(1, 1, 9),
        b"Cylinder 1 head 1 sector 9 read\r\n\0",
    );
    Some(disk)
}

#[test]
fn a_floppy_boots_and_is_read_and_written() {
    let Some(bios) = rom() else { return };
    let Some(disk) = boot_disk() else { return };
    let mut pc = Pc::new(&Config::new(bios)).unwrap();
    pc.insert_floppy(0, disk.clone(), false).unwrap();

    assert!(
        run_until(&mut pc, "rusty86 boot sector", 30),
        "{:#?}",
        pc.screen_text()
    );
    assert!(
        run_until(&mut pc, "Write and read back match", 10),
        "{:#?}",
        pc.screen_text()
    );
    let screen = pc.screen_text();
    assert!(
        screen.iter().any(|l| l == "Sectors 2 to 9 read"),
        "{screen:#?}"
    );
    assert!(
        screen
            .iter()
            .any(|l| l == "Cylinder 1 head 1 sector 9 read"),
        "{screen:#?}"
    );

    // The boot sector is now also at cylinder 2, head 0, sector 1.
    let (image, changed) = pc.floppy(0).unwrap();
    assert!(changed);
    let at = 2 * 2 * 9 * 512;
    assert_eq!(&image[at..at + 512], &disk[..512]);
}

#[test]
fn a_write_protected_floppy_refuses_the_write() {
    let Some(bios) = rom() else { return };
    let Some(disk) = boot_disk() else { return };
    let mut pc = Pc::new(&Config::new(bios)).unwrap();
    pc.insert_floppy(0, disk, true).unwrap();

    // The BIOS reports status 03h, write protected.
    assert!(
        run_until(&mut pc, "Disk error 03", 40),
        "{:#?}",
        pc.screen_text()
    );
    assert!(!pc.floppy(0).unwrap().1);
}

/// Runs until the CGA is in a graphics mode whose colour register is
/// `colour`, then a little longer so the drawing finishes.
fn run_until_graphics(pc: &mut Pc, high: bool, colour: u8, seconds: u32) -> bool {
    for _ in 0..seconds * 20 {
        pc.run_for(CPU_HZ as u64 / 20);
        let cga = &pc.board().cga;
        if cga.graphics() && (cga.mode & 0x10 != 0) == high && cga.colour == colour {
            pc.run_for(CPU_HZ as u64 / 2);
            return true;
        }
    }
    false
}

#[test]
fn the_bios_draws_in_both_graphics_modes() {
    let Some(bios) = rom() else { return };
    let Some(boot) = assemble("graphics") else {
        return;
    };
    let mut disk = vec![0; 368_640];
    disk[..512].copy_from_slice(&boot);
    let mut pc = Pc::new(&Config::new(bios)).unwrap();
    pc.insert_floppy(0, disk, true).unwrap();

    let at =
        |g: &rusty86_machine::cga::GraphicsScreen, x: usize, y: usize| g.pixels[y * g.width + x];
    let cga = |pc: &Pc| pc.board().cga.graphics_screen();

    // 320x200 as the BIOS sets it up: palette 1, bright.
    assert!(
        run_until_graphics(&mut pc, false, 0x30, 30),
        "{:#?}",
        pc.screen_text()
    );
    let g = cga(&pc);
    assert_eq!((g.width, g.height, g.enabled), (320, 200, true));
    let bands: Vec<u8> = [10, 60, 110, 160].iter().map(|&y| at(&g, 100, y)).collect();
    assert_eq!(bands, [0, 11, 13, 15]);
    assert_eq!(at(&g, 20, 20), 15, "the diagonal drawn with INT 10h");
    assert_eq!(at(&g, 21, 20), 0);

    press(&mut pc, 0x39);
    assert!(run_until_graphics(&mut pc, true, 0x3F, 10));
    let g = cga(&pc);
    assert_eq!((g.width, g.height), (640, 200));
    let line: Vec<u8> = (0..8).map(|x| at(&g, x, 7)).collect();
    assert_eq!(line, [15, 15, 15, 15, 0, 0, 0, 0]);

    press(&mut pc, 0x39);
    // Blue background, and palette 1 chosen again through INT 10h. Setting
    // the background also sets the intensity from BL's bit 4, here clear.
    assert!(run_until_graphics(&mut pc, false, 0x21, 10));
    let g = cga(&pc);
    assert_eq!(g.border, 1);
    let bands: Vec<u8> = [10, 60, 110, 160].iter().map(|&y| at(&g, 100, y)).collect();
    assert_eq!(bands, [1, 3, 5, 7]);
}

#[test]
fn the_bios_beeps_an_a_after_its_self_tests() {
    let Some(bios) = rom() else { return };
    let mut pc = Pc::new(&Config::new(bios)).unwrap();
    let mut sound = Vec::new();
    // The beep comes about six and a half seconds after power on.
    for _ in 0..100 {
        pc.run_for(CPU_HZ as u64 / 10);
        sound.extend(pc.take_sound());
    }
    let first = sound.iter().position(|&s| s > 0.5);
    let last = sound.iter().rposition(|&s| s > 0.5);
    let (Some(first), Some(last)) = (first, last) else {
        panic!("no beep in ten seconds: {:#?}", pc.screen_text());
    };
    let beep = &sound[first..=last];
    let seconds = beep.len() as f64 / speaker::RATE as f64;
    let hz = speaker::crossings_hz(beep);
    // GLaBIOS's beep is A5, 880 Hz.
    assert!((hz - 880.0).abs() < 10.0, "{hz} Hz for {seconds} s");
    // A quarter of a second, timed by the BIOS from the timer.
    assert!((seconds - 0.25).abs() < 0.02, "{seconds} s");
}
