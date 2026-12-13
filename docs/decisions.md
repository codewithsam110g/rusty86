# Decisions log

Decisions that shape rusty86, newest last. Each entry says what was decided, why, and who decided.
"Owner" means the project owner decided it; "proposed" means it was a recommendation the owner accepted.

## 2026-12-13: scope and goals (owner)

- **Goal:** real-silicon-accurate 8086 internals.
- **End products:**
  1. A full-system emulator, in the spirit of QEMU, that boots DOS (or an equivalent) and runs its games.
  2. A teaching mode that shows the internals (prefetch queue, bus unit, execution unit, microcode) one step at a time.
- **Workflow:** everything lands in **one pull request** from `feat/working-point` to `main`,
  with milestones M0 to M7 as ordered commits inside it.

## 2026-12-13: answers to the open questions

The questions and options are in [open-questions.md](open-questions.md). Final answers:

| # | Topic | Decision | By |
|---|-------|----------|----|
| Q1 | Role | Emulator, disassembler, full PC and teaching debugger. No assembler. | proposed |
| Q2 | Working point | Milestone M1 (every opcode at instruction level). | proposed |
| Q3 | Machine | A PC built around the CPU from M4. | proposed |
| Q4 | Reference | Intel 8086 Family User's Manual (1979) and the 8086 datasheet. | proposed |
| Q5 | Disassembly syntax | **NASM style.** | owner |
| Q6 | Opcode coverage | Every opcode, including undefined ones. | proposed |
| Q7 | Undefined flags | Match silicon. | proposed |
| Q8 | Timing | Cycle-accurate. | proposed |
| Q9 | Interrupts | Full: INTR, NMI, INTA cycles, trap, HLT, READY. | proposed |
| Q10 | Prefixes | Part of the decoded instruction; the cycle core reads them byte by byte like silicon. | proposed |
| Q11 | ESC / WAIT | ESC decoded and its memory operand read, then ignored; WAIT samples TEST (no coprocessor). | proposed |
| Q12 | Addressing | 20-bit wrap at 1 MiB; offsets wrap at 64 KiB inside a segment. | proposed |
| Q13 | I/O | An `IoBus` trait; reads from unmapped ports return `FFh`. | proposed |
| Q14 | Decode vs execute | Decoding is read-only; execution lives in its own module. | proposed |
| Q15 | Instruction types | Keep per-family enums with a shared ModR/M operand. | proposed |
| Q16 | Clean-ups | Typos, duplicate `Registers` type, CamelCase variants, `addr` by value, as separate commits. | proposed |
| Q17 | Errors | `Result<_, DecodeError>`, no panics on bad input. | proposed |
| Q18 | Crate layout | Library plus thin binaries. | proposed |
| Q19 | Dependencies | Keep bitflags, num_enum, clap, rustyline. Test-only crates are fine. New runtime crates are asked about first. | proposed |
| Q20 | CLI | `run`, `debug` (keeps `s`/`r`/`q`), `disasm`, `pc`; plus a GUI. | proposed |
| Q21 | Program formats | .COM and raw binary now; .EXE later. | proposed |
| Q22 | DOS shim | INT 20h; INT 21h 00h/01h/02h/09h/4Ch; minimal PSP. For program tests only. | proposed |
| Q23 | `out.txt` | Removed, replaced by a test. | proposed |
| Q24 | Conformance | SingleStepTests 8086 **v2**, final state and per-cycle traces. | proposed |
| Q25 | Local `asm/` folder | **Not committed.** Program tests use new sources written for the repo. | owner |
| Q26 | Unit tests | Per instruction family. | proposed |
| Q27 | CI | `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`. | proposed |
| Q28 / Q44 | Speed | **Real time by default, smooth, with a configurable speed multiplier.** | owner |
| Q29 | PRs | One single PR. | owner |
| Q30 | AI attribution | **Left out of commits.** | owner |
| Q31 | Docs | README, `docs/design.md`, this log, milestone briefs. | proposed |
| Q32 | Licence | **Dual Apache-2.0 and MIT.** | owner |
| Q33 | CPU variant | 8086 now; an 8088 variant (8-bit bus, 4-byte queue) later. | proposed |
| Q34 | Board | A generic XT-class board with an 8086 first; IBM 5160 with the 8088 later. | proposed |
| Q35 | Microcode | Hand-written Rust routines that follow the microcode, tagged with ROM line numbers. | proposed |
| Q36 | Microcode ROM | Not committed; only ROM addresses are referenced. | proposed |
| Q37 | References | MartyPC (MIT), reenigne's microcode disassembly and Ken Shirriff's articles may be studied and cited. | proposed |
| Q38 | Order | Instruction-level correctness first, then exact cycles. | proposed |
| Q39 | Firmware | No BIOS or DOS images in the repo. Download scripts fetch freely distributable ones; the user supplies the rest. | proposed |
| Q40 | GUI toolkit | **gpui (Zed); egui only if gpui doesn't work.** | owner |
| Q41 | Regression software | Chosen by the maintainer: an open, freely distributable set (see below). | owner delegated |
| Q42 | Video | MDA text first, then CGA as the main target. | proposed |
| Q43 | Hardware rig | None. SingleStepTests is the silicon reference. | proposed |
| Q45 | Workspace | Cargo workspace with crates `core`, `machine`, `dos`, `cli`, `gui`. | proposed |

## 2026-12-13: regression software set (Q41)

Only software whose licence allows redistribution and automated use is used, and none of it is committed;
`scripts/` fetches it at pinned versions.

- **GLaBIOS** (GPLv3): BIOS for the XT-class board; POST is the M4 gate.
- **FreeDOS** (GPL) boot floppy: DOS boot is the M5 gate.
- **Test programs written for this repo** (nasm sources under `tests/programs/`): CPU, DOS shim, video and timer checks.
- **Open-source DOS demos and games** with source available, picked at M6 and listed in `docs/milestones/M6.md`
  with their licences before any is used.

## 2026-12-13: conformance data

- SingleStepTests 8086 **v2** (MOO format) replaces v1, which its author marks deprecated. v2 adds
  interrupt-during-instruction tests (`tin_cycle`), interrupted REP tests and WAIT tests, so interrupt timing is
  checked against silicon too.
- The data is **not committed**. `scripts/fetch-singlesteptests.sh` sparse-clones it at a pinned commit
  (`26c3a7815e8837db75e066fb5ada4da5a003d625`). CI runs `v2_minimal` (17 MB, which the authors made for CI);
  `cargo test --release -- --ignored` runs the full `v2` set locally.
- Tests named in the suite's `revocation_list.txt` are skipped.

## 2026-12-13: the CPU core is rusty86's own code (Q46)

The owner chose to write the core from scratch. The MartyPC port described below was discarded before it
was committed, and no ported file or close translation of it goes into the repo.

The new core is designed from primary and reverse-engineering sources, and its timing is tuned against the
SingleStepTests 8086 v2 traces:

- Intel's *8086 Family User's Manual* (1979) and the 8086 datasheet: instruction semantics, bus cycles, pins.
- Ken Shirriff's 8086/8088 articles (righto.com): the 6-byte queue and its fetch policy, the loader's FC/SC
  timing and NXT/RNI, the bus state machine with its TS and T0 states before T1, SUSP, CORR and FLUSH.
- reenigne's 8086 microcode disassembly: which microcode lines an instruction runs, cited by ROM address only.
- MartyPC may be read and cited for observed behaviour, but its code and structure are not translated.

The entries below about MartyPC record what was tried first; they no longer describe the code.

## 2026-12-13: one core, not two

The CPU is written once, the way MartyPC does it: each instruction is straight-line Rust that calls `cycle()`
at the points where the silicon spends a clock, tagged with its microcode line. The bus unit (BIU) advances
T-states inside `cycle()`. Instruction-level correctness (L1) comes first with approximate cycle placement, then
the same code is tuned to match the per-cycle traces (L2). There is no separate "fast functional" executor to
keep in sync.

**Correction (2026-12-13):** an earlier version of this entry said the code was written for rusty86. That was
wrong. The CPU core in `crates/core/src/cpu/` (decoder, bus unit, prefetch queue, executor, microcode
routines) is **ported from MartyPC's `cpu_808x` (MIT licence, Copyright 2022-2026 Daniel Balsom)**: it is
MartyPC's code, closely translated to rusty86's types, not a rewrite. Every ported file keeps MartyPC's
copyright and MIT notice at the top, and `NOTICE` will repeat it. MIT allows this, provided the notice stays.

This goes further than Q37, which allowed MartyPC to be studied and cited. It needs the owner's decision:

| # | Topic | Options | Status |
|---|---|---|---|
| Q46 | Source of the CPU core | **(b) rusty86's own code.** The MartyPC port is discarded; it was never committed. | owner, 2026-12-13 |

rusty86's own changes on top of the port retune it from the 8088 to the 8086, checked against
SingleStepTests 8086 v2: a 16-bit bus and 6-byte queue, no fetch-delay cancel on a queue read, an EU request
preempting a prefetch address cycle at T0, suspend waiting for an in-flight prefetch address cycle, and
per-instruction clock changes (ALU r/m,imm write-back, LOOP/LOOPE/LOOPNE, INT, INT nn, far CALL). Each change
is marked in the code. MartyPC's microcode listing tables (reenigne's ROM listing) were not copied.

## 2026-12-13: commits

Conventional commit prefixes (`feat:`, `fix:`, `refactor:`, `test:`, `docs:`, `chore:`, `ci:`), no AI
attribution trailers. Branch history was rewritten once to remove earlier trailers.

## 2026-12-13: the window

The teaching window (`crates/gui`) uses gpui 0.3.0 from crates.io, following Q40. Three things it brings:

- It needs Rust 1.100 or later (`rust-version` is set on that crate only; the others build on older Rust).
- On Linux the `gpui_platform` crate must be asked for its `x11` and `wayland` features. Without them it
  starts headless and opens no window, with no error.
- On Linux it links against libxkbcommon, libxkbcommon-x11, libxcb, freetype and fontconfig, so their
  development packages are needed to build it. CI installs them; the README lists them.

It was checked under Xvfb with Mesa's software Vulkan driver: the window draws, the keys step, Play runs
and Q quits. It has not been tried on macOS, Windows or a Wayland desktop.

## 2026-12-13: the BIOS for the PC

The PC boots [GLaBIOS](https://github.com/640-KB/GLaBIOS) 0.4.2, the 8088 build (`GLABIOS_0.4.2_8T.ROM`),
as the regression set (Q41) planned, and following Q39: no ROM images are committed. It is GPLv3, so it is downloaded by
`scripts/fetch-glabios.sh` with a pinned hash and kept out of the repository, along with its assembly
listing. The PC is checked against its power-on self test, which tests the DMA controller, timer, interrupt
controller, memory and keyboard the way the hardware should behave. Getting through it found one bug: the
CPU's interrupt acknowledge asked the board for a vector on both INTA cycles, so the interrupt controller
took the request on the first and answered the second with IR7. `Bus::inta` now says which cycle it is.
