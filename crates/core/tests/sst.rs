//! Conformance tests against the SingleStepTests 8086 v2 suite.
//!
//! The suite was captured from a real Intel 8086 and records, for each test,
//! the registers, memory and prefetch queue before and after, plus the state
//! of the CPU's pins on every clock. Each test here sets the CPU up from the
//! initial state, runs it, and compares the registers, memory and the
//! clock-by-clock bus trace with what the chip did.
//!
//! The test data is not part of this repository. Fetch it with
//! `scripts/fetch-singlesteptests.sh`, which puts it in `tests/sst/8086` at the
//! root of the repository, or point `RUSTY86_SST_DIR` at a checkout of
//! <https://github.com/SingleStepTests/8086> (the directory holding
//! `metadata.json`).
//!
//! Each test also checks that the disassembler takes exactly the test's
//! bytes.
//!
//! * `cargo test -p rusty86-core --release --test sst` runs the minimal set
//!   (`v2_minimal/core`), which still covers every opcode and flag outcome.
//! * `cargo test -p rusty86-core --release --test sst -- --ignored` runs the
//!   full `v2/core` set (1,354,935 tests).
//!
//! Without the data the tests print a note and pass, unless
//! `RUSTY86_SST_REQUIRED=1` is set, as it is in CI.
//!
//! `RUSTY86_SST_FILTER=F6.6,A4` restricts a run to those files.
//! `RUSTY86_SST_UNDEFINED_FLAGS=1` also checks flags Intel documents as
//! undefined. Each test's bus trace is also compared clock by clock;
//! `RUSTY86_SST_CLOCKS=0` checks only the final state.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

use rusty86_core::{
    BusKind, Clock as CpuClock, Cpu, FlatMemory, QueueOp, Registers, SegReg, TState, disassemble,
};

// ---------------------------------------------------------------------------
// MOO file reader (format described in the SingleStepTests `moo` repository).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct Regs([Option<u16>; 14]);

const REG_NAMES: [&str; 14] = [
    "ax", "bx", "cx", "dx", "cs", "ss", "ds", "es", "sp", "bp", "si", "di", "ip", "flags",
];
const R_CS: usize = 4;
const R_IP: usize = 12;
const R_FLAGS: usize = 13;

#[derive(Clone, Debug, Default)]
struct State {
    regs: Regs,
    mask: Option<Regs>,
    ram: Vec<(u32, u8)>,
    queue: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MooCycle {
    pins0: u8,
    address: u32,
    segment: u8,
    mem_status: u8,
    io_status: u8,
    pins1: u8,
    data: u16,
    bus_status: u8,
    t_state: u8,
    queue_op: u8,
    queue_byte: u8,
}

#[derive(Clone, Debug, Default)]
struct Test {
    index: u32,
    name: String,
    bytes: Vec<u8>,
    init: State,
    fina: State,
    cycles: Vec<MooCycle>,
    hash: String,
}

struct MooFile {
    file_mask: Option<Regs>,
    tests: Vec<Test>,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Iterate the chunks in `b[start..end]`, yielding (id, payload).
fn chunks(b: &[u8], start: usize, end: usize) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut off = start;
    std::iter::from_fn(move || {
        if off + 8 > end {
            return None;
        }
        let id = &b[off..off + 4];
        let len = u32_at(b, off + 4) as usize;
        let payload = &b[off + 8..off + 8 + len];
        off += 8 + len;
        Some((id, payload))
    })
}

fn parse_regs(p: &[u8]) -> Regs {
    let mask = u16_at(p, 0);
    let mut o = 2;
    let mut r = Regs::default();
    for (i, slot) in r.0.iter_mut().enumerate() {
        if mask & (1 << i) != 0 {
            *slot = Some(u16_at(p, o));
            o += 2;
        }
    }
    r
}

fn parse_state(p: &[u8]) -> State {
    let mut s = State::default();
    for (id, c) in chunks(p, 0, p.len()) {
        match id {
            b"REGS" => s.regs = parse_regs(c),
            b"RMSK" => s.mask = Some(parse_regs(c)),
            b"RAM " => {
                let n = u32_at(c, 0) as usize;
                s.ram = (0..n)
                    .map(|i| (u32_at(c, 4 + 5 * i), c[8 + 5 * i]))
                    .collect();
            }
            b"QUEU" => {
                let n = u32_at(c, 0) as usize;
                s.queue = c[4..4 + n].to_vec();
            }
            _ => {}
        }
    }
    s
}

fn parse_test(p: &[u8]) -> Test {
    let mut t = Test {
        index: u32_at(p, 0),
        ..Default::default()
    };
    for (id, c) in chunks(p, 4, p.len()) {
        match id {
            b"NAME" => {
                let n = u32_at(c, 0) as usize;
                t.name = String::from_utf8_lossy(&c[4..4 + n]).into_owned();
            }
            b"BYTS" => {
                let n = u32_at(c, 0) as usize;
                t.bytes = c[4..4 + n].to_vec();
            }
            b"INIT" => t.init = parse_state(c),
            b"FINA" => t.fina = parse_state(c),
            b"CYCL" => {
                let n = u32_at(c, 0) as usize;
                t.cycles = (0..n)
                    .map(|i| {
                        let r = &c[4 + 15 * i..4 + 15 * (i + 1)];
                        MooCycle {
                            pins0: r[0],
                            address: u32_at(r, 1),
                            segment: r[5],
                            mem_status: r[6],
                            io_status: r[7],
                            pins1: r[8],
                            data: u16_at(r, 9),
                            bus_status: r[11],
                            t_state: r[12],
                            queue_op: r[13],
                            queue_byte: r[14],
                        }
                    })
                    .collect();
            }
            b"HASH" => {
                t.hash = c.iter().fold(String::new(), |mut s, b| {
                    let _ = write!(s, "{b:02x}");
                    s
                })
            }
            _ => {}
        }
    }
    t
}

fn read_moo(path: &Path) -> MooFile {
    let gz = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut b = Vec::new();
    flate2::read::GzDecoder::new(&gz[..])
        .read_to_end(&mut b)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(&b[0..4], b"MOO ", "{}: not a MOO file", path.display());
    let mut file = MooFile {
        file_mask: None,
        tests: Vec::new(),
    };
    for (id, c) in chunks(&b, 0, b.len()) {
        match id {
            b"RMSK" => file.file_mask = Some(parse_regs(c)),
            b"TEST" => file.tests.push(parse_test(c)),
            _ => {}
        }
    }
    file
}

// ---------------------------------------------------------------------------
// metadata.json: which flags each opcode leaves undefined.
// ---------------------------------------------------------------------------

/// Map from "F6" or "F6.6" to the mask of flags the instruction defines.
fn read_flag_masks(dir: &Path) -> HashMap<String, u16> {
    let text = fs::read_to_string(dir.join("metadata.json")).expect("metadata.json");
    let mut masks = HashMap::new();
    // The file is regular enough that a small scanner will do: find each
    // opcode key, then any "reg" sub-keys, and their "flags-mask" values.
    let opcodes = &text[text.find("\"opcodes\"").expect("opcodes key")..];
    let mut stack: Vec<String> = Vec::new();
    let mut pending_key: Option<String> = None;
    let mut chars = opcodes.char_indices().peekable();
    let mut depth = 0usize;
    while let Some((i, ch)) = chars.next() {
        match ch {
            '"' => {
                let start = i + 1;
                let mut end = start;
                for (j, c2) in chars.by_ref() {
                    if c2 == '"' {
                        end = j;
                        break;
                    }
                }
                let s = &opcodes[start..end];
                // A key is followed by a colon.
                let rest = opcodes[end + 1..].trim_start();
                if let Some(after) = rest.strip_prefix(':') {
                    pending_key = Some(s.to_string());
                    if s == "flags-mask" {
                        let num: String = after
                            .trim_start()
                            .chars()
                            .take_while(|c| c.is_ascii_digit())
                            .collect();
                        let key = stack
                            .iter()
                            .filter(|k| *k != "opcodes" && *k != "reg")
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(".");
                        masks.insert(key, num.parse::<u32>().expect("mask") as u16);
                    }
                }
            }
            '{' => {
                depth += 1;
                stack.push(pending_key.take().unwrap_or_default());
            }
            '}' => {
                stack.pop();
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    masks
}

fn read_revoked(dir: &Path) -> HashSet<String> {
    fs::read_to_string(dir.join("revocation_list.txt"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_lowercase)
        .collect()
}

// ---------------------------------------------------------------------------
// Running one test.
// ---------------------------------------------------------------------------

/// What we compare on each clock: the parts of a bus cycle that the CPU
/// drives and that the test captured.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Clock {
    t: &'static str,
    status: &'static str,
    ale: bool,
    address: Option<u32>,
    segment: Option<u8>,
    mrdc: bool,
    amwc: bool,
    mwtc: bool,
    iorc: bool,
    aiowc: bool,
    iowc: bool,
    queue_op: char,
    queue_byte: Option<u8>,
}

const T_NAMES: [&str; 6] = ["Ti", "T1", "T2", "T3", "T4", "Tw"];
const STATUS_NAMES: [&str; 8] = ["INTA", "IOR", "IOW", "HALT", "CODE", "MEMR", "MEMW", "PASV"];
const QUEUE_OPS: [char; 4] = ['-', 'F', 'E', 'S'];

fn make_clock(
    t: &'static str,
    status: &'static str,
    ale: bool,
    address: u32,
    segment: u8,
) -> Clock {
    // A T1 with a passive status is really an idle clock.
    let t = if t == "T1" && status == "PASV" {
        "Ti"
    } else {
        t
    };
    Clock {
        t,
        status,
        ale,
        address: (t == "T1" && ale).then_some(address),
        segment: (t != "Ti" && t != "T1").then_some(segment),
        mrdc: false,
        amwc: false,
        mwtc: false,
        iorc: false,
        aiowc: false,
        iowc: false,
        queue_op: '-',
        queue_byte: None,
    }
}

fn clock_from_moo(c: &MooCycle) -> Clock {
    let mut k = make_clock(
        T_NAMES[c.t_state as usize],
        STATUS_NAMES[(c.bus_status & 7) as usize],
        c.pins0 & 1 != 0,
        c.address,
        c.segment,
    );
    k.mwtc = c.mem_status & 1 != 0;
    k.amwc = c.mem_status & 2 != 0;
    k.mrdc = c.mem_status & 4 != 0;
    k.iowc = c.io_status & 1 != 0;
    k.aiowc = c.io_status & 2 != 0;
    k.iorc = c.io_status & 4 != 0;
    k.queue_op = QUEUE_OPS[c.queue_op as usize];
    k.queue_byte = matches!(k.queue_op, 'F' | 'S').then_some(c.queue_byte);
    k
}

fn clock_from_record(r: &CpuClock) -> Clock {
    let t = match r.t {
        TState::Ti | TState::T1 => "T1",
        TState::T2 => "T2",
        TState::T3 => "T3",
        TState::Tw => "Tw",
        TState::T4 => "T4",
    };
    let status = match r.status {
        BusKind::IntAck => "INTA",
        BusKind::IoRead => "IOR",
        BusKind::IoWrite => "IOW",
        BusKind::Halt => "HALT",
        BusKind::Code => "CODE",
        BusKind::MemRead => "MEMR",
        BusKind::MemWrite => "MEMW",
        BusKind::Passive => "PASV",
    };
    let segment = match r.seg {
        Some(SegReg::ES) => 0,
        Some(SegReg::SS) => 1,
        Some(SegReg::CS) | None => 2,
        Some(SegReg::DS) => 3,
    };
    let mut k = make_clock(t, status, r.ale, r.addr, segment);
    k.mrdc = r.mrdc;
    k.amwc = r.amwc;
    k.mwtc = r.mwtc;
    k.iorc = r.iorc;
    k.aiowc = r.aiowc;
    k.iowc = r.iowc;
    k.queue_op = match r.queue_op {
        QueueOp::Idle => '-',
        QueueOp::First => 'F',
        QueueOp::Flush => 'E',
        QueueOp::Subsequent => 'S',
    };
    k.queue_byte = matches!(k.queue_op, 'F' | 'S').then_some(r.queue_byte);
    k
}

fn fmt_clock(k: &Clock) -> String {
    format!(
        "{:<2} {:<4} {} {} {} {}{}{} {}{}{} {} {}",
        k.t,
        k.status,
        if k.ale { 'A' } else { ' ' },
        k.address.map_or("     ".into(), |a| format!("{a:05X}")),
        k.segment
            .map_or("  ".into(), |s| ["ES", "SS", "CS", "DS"][s as usize & 3]
                .to_string()),
        if k.mrdc { 'R' } else { '.' },
        if k.amwc { 'A' } else { '.' },
        if k.mwtc { 'W' } else { '.' },
        if k.iorc { 'r' } else { '.' },
        if k.aiowc { 'a' } else { '.' },
        if k.iowc { 'w' } else { '.' },
        k.queue_op,
        k.queue_byte.map_or("  ".into(), |b| format!("{b:02X}")),
    )
}

#[derive(Default)]
struct Options {
    undefined_flags: bool,
    /// Compare the clock-by-clock trace as well as the final state.
    clocks: bool,
    show: bool,
}

/// The opcode byte after any prefixes, and whether it is a string
/// instruction (whose CX the test generator keeps small).
fn opcode_of(bytes: &[u8]) -> u8 {
    bytes
        .iter()
        .copied()
        .find(|b| !matches!(b, 0x26 | 0x2E | 0x36 | 0x3E | 0xF0 | 0xF1 | 0xF2 | 0xF3))
        .unwrap_or(0x90)
}

fn run_test(
    t: &Test,
    file_mask: Option<&Regs>,
    flag_mask: u16,
    opts: &Options,
) -> Result<(), String> {
    let init = &t.init.regs.0;
    let get = |i: usize| init[i].unwrap_or(0);

    // The disassembler must take exactly the test's bytes.
    let d = disassemble(&t.bytes, get(R_IP));
    if d.len != t.bytes.len() {
        return Err(format!(
            "  disassembler: took {} of {} bytes (`{}`)\n",
            d.len,
            t.bytes.len(),
            d.text
        ));
    }

    let mut bus = FlatMemory::new();
    for &(addr, val) in &t.init.ram {
        bus.mem[addr as usize & 0xF_FFFF] = val;
    }
    let mut cpu = Cpu::new(bus);
    cpu.set_registers(Registers {
        ax: get(0),
        bx: get(1),
        cx: get(2),
        dx: get(3),
        cs: get(R_CS),
        ss: get(5),
        ds: get(6),
        es: get(7),
        sp: get(8),
        bp: get(9),
        si: get(10),
        di: get(11),
        ip: get(R_IP),
        flags: get(R_FLAGS),
    });
    cpu.preload_queue(&t.init.queue);

    let opcode = opcode_of(&t.bytes);
    let divide = matches!(opcode, 0xF6 | 0xF7)
        && t.bytes
            .get(t.bytes.iter().position(|b| *b == opcode).unwrap() + 1)
            .map(|m| (m >> 3) & 7)
            >= Some(6);

    cpu.record_clocks(true);
    cpu.step();
    cpu.run_to_next_instruction();

    let mut errors = String::new();

    // Registers.
    let regs = cpu.registers();
    let got = [
        regs.ax, regs.bx, regs.cx, regs.dx, regs.cs, regs.ss, regs.ds, regs.es, regs.sp, regs.bp,
        regs.si, regs.di, regs.ip, regs.flags,
    ];
    for i in 0..14 {
        let mut want = t.fina.regs.0[i].or(init[i]).unwrap_or(0);
        let mut have = got[i];
        let mut mask = 0xFFFFu16;
        if let Some(m) = file_mask.and_then(|m| m.0[i]) {
            mask &= m;
        }
        if let Some(m) = t.fina.mask.as_ref().and_then(|m| m.0[i]) {
            mask &= m;
        }
        if i == R_FLAGS {
            if !opts.undefined_flags {
                mask &= flag_mask;
            }
            // Bits 1 and 12-15 always read as set on the 8086.
            want |= 0xF002;
            have |= 0xF002;
        }
        if want & mask != have & mask {
            let _ = writeln!(
                errors,
                "  {}: want {:04X} got {:04X} (mask {:04X})",
                REG_NAMES[i], want, have, mask
            );
        }
    }

    // Memory. A divide error pushes the flags, which may hold undefined
    // bits, so skip that word.
    let flags_addr = (((regs.ss as u32) << 4) + regs.sp as u32 + 4) & 0xF_FFFF;
    for &(addr, val) in &t.fina.ram {
        if divide
            && !opts.undefined_flags
            && (addr == flags_addr || addr == (flags_addr + 1) & 0xF_FFFF)
        {
            continue;
        }
        let have = cpu.bus.mem[addr as usize & 0xF_FFFF];
        if have != val {
            let _ = writeln!(errors, "  mem {addr:05X}: want {val:02X} got {have:02X}");
        }
    }

    // Clocks: drop those before the instruction's first queue read.
    if !opts.clocks && !opts.show {
        return if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        };
    }
    let records = cpu.take_clocks();
    // With an empty queue the capture starts at the first code fetch's T1,
    // otherwise at the clock that shows the first byte taken.
    let start = if t.init.queue.is_empty() {
        records.iter().position(|r| r.t == TState::T1)
    } else {
        records.iter().position(|r| r.queue_op == QueueOp::First)
    }
    .unwrap_or(records.len());
    let have: Vec<Clock> = records[start..].iter().map(clock_from_record).collect();
    let want: Vec<Clock> = t.cycles.iter().map(clock_from_moo).collect();
    let show = opts.show;
    if (opts.clocks && have != want) || show {
        let first_bad = have
            .iter()
            .zip(&want)
            .position(|(a, b)| a != b)
            .unwrap_or(have.len().min(want.len()));
        let _ = writeln!(
            errors,
            "  clocks: want {} got {}, first difference at {}",
            want.len(),
            have.len(),
            first_bad
        );
        for n in 0..have.len().max(want.len()) {
            let w = want.get(n).map_or(String::new(), fmt_clock);
            let mut h = have.get(n).map_or(String::new(), fmt_clock);
            if let Some(r) = records.get(start + n) {
                let _ = write!(h, " q{:02X?}", &r.queue[..r.queue_len as usize]);
            }
            let mark = if want.get(n) != have.get(n) { '*' } else { ' ' };
            let _ = writeln!(errors, "   {mark}{n:3} {w:<36} | {h}");
        }
    }

    if show {
        eprintln!(
            "SHOW {} q{} {:02X?} `{}`\n{errors}",
            t.index,
            t.init.queue.len(),
            t.bytes,
            t.name
        );
        errors.clear();
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

// ---------------------------------------------------------------------------
// Driving a whole directory.
// ---------------------------------------------------------------------------

fn data_dir() -> Option<PathBuf> {
    let dir = match std::env::var_os("RUSTY86_SST_DIR") {
        Some(d) => PathBuf::from(d),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/sst/8086"),
    };
    if dir.join("metadata.json").exists() {
        Some(dir)
    } else if std::env::var("RUSTY86_SST_REQUIRED").is_ok_and(|v| v == "1") {
        panic!(
            "SingleStepTests data not found at {}; run scripts/fetch-singlesteptests.sh",
            dir.display()
        );
    } else {
        eprintln!(
            "note: SingleStepTests data not found at {}; skipping. Run scripts/fetch-singlesteptests.sh.",
            dir.display()
        );
        None
    }
}

/// "F6.6.MOO.gz" -> "F6.6"
fn file_key(path: &Path) -> String {
    let name = path.file_name().unwrap().to_string_lossy();
    name.trim_end_matches(".MOO.gz").to_string()
}

fn run_suite(subdir: &str) {
    let Some(dir) = data_dir() else { return };
    let suite = dir.join(subdir);
    let masks = read_flag_masks(&dir);
    let revoked = read_revoked(&dir);
    let opts = Options {
        undefined_flags: std::env::var("RUSTY86_SST_UNDEFINED_FLAGS").is_ok_and(|v| v == "1"),
        clocks: std::env::var("RUSTY86_SST_CLOCKS").map_or(true, |v| v != "0"),
        show: std::env::var("RUSTY86_SST_SHOW").is_ok_and(|v| v == "1"),
    };
    let filter: Option<Vec<String>> = std::env::var("RUSTY86_SST_FILTER")
        .ok()
        .filter(|f| !f.trim().is_empty())
        .map(|f| f.split(',').map(|s| s.trim().to_uppercase()).collect());

    let mut files: Vec<PathBuf> = fs::read_dir(&suite)
        .unwrap_or_else(|e| panic!("{}: {e}", suite.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".MOO.gz"))
        .filter(|p| filter.as_ref().is_none_or(|f| f.contains(&file_key(p))))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no test files in {}", suite.display());

    let work = Mutex::new(files.into_iter());
    let results = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let Some(path) = work.lock().unwrap().next() else {
                        break;
                    };
                    let key = file_key(&path);
                    let flag_mask = masks.get(&key).copied().unwrap_or(0xFFFF);
                    let moo = read_moo(&path);
                    let mut passed = 0usize;
                    let mut failed = 0usize;
                    let mut first_failure = None;
                    for t in &moo.tests {
                        if revoked.contains(&t.hash) {
                            continue;
                        }
                        match run_test(t, moo.file_mask.as_ref(), flag_mask, &opts) {
                            Ok(()) => passed += 1,
                            Err(e) => {
                                failed += 1;
                                if std::env::var("RUSTY86_SST_ALL").is_ok_and(|v| v == "1") {
                                    let ip = t.init.regs.0[R_IP].unwrap_or(0);
                                    let first =
                                        e.lines().find(|l| l.starts_with("  ")).unwrap_or("");
                                    let diff = e
                                        .lines()
                                        .find(|l| l.trim_start().starts_with('*'))
                                        .unwrap_or("");
                                    eprintln!(
                                        "ALL {key} {:3} ip{} q{} {:02X?} `{}` {} @@{}",
                                        t.index,
                                        ip & 1,
                                        t.init.queue.len(),
                                        t.bytes,
                                        t.name,
                                        first.trim(),
                                        diff
                                    );
                                }
                                if first_failure.is_none() {
                                    first_failure = Some(format!(
                                        "{key} test {} `{}` {:02X?} hash {}\n{e}",
                                        t.index, t.name, t.bytes, t.hash
                                    ));
                                }
                            }
                        }
                    }
                    results
                        .lock()
                        .unwrap()
                        .push((key, passed, failed, first_failure));
                }
            });
        }
    });

    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.0.cmp(&b.0));
    let total_pass: usize = results.iter().map(|r| r.1).sum();
    let total_fail: usize = results.iter().map(|r| r.2).sum();
    let failing: Vec<_> = results.iter().filter(|r| r.2 > 0).collect();
    for (key, passed, failed, first) in &failing {
        eprintln!("FAIL {key}: {failed} of {} failed", passed + failed);
        if let Some(f) = first {
            eprintln!("{f}");
        }
    }
    eprintln!(
        "{subdir}: {total_pass} passed, {total_fail} failed, {} of {} files failing",
        failing.len(),
        results.len()
    );
    assert_eq!(total_fail, 0, "{total_fail} SingleStepTests failed");
}

#[test]
fn sst_v2_minimal_core() {
    run_suite("v2_minimal/core");
}

#[test]
#[ignore = "full suite: about 640 000 tests; run with --ignored"]
fn sst_v2_core() {
    run_suite("v2/core");
}
