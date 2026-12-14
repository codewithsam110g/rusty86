# rusty86: proposed workflow toward silicon-accurate internals

Status: **proposal, not agreed.** Nothing here is built yet. Open decisions are in `docs/open-questions.md`.

## Goal (your words, 2026-12-13)

Real-silicon-like accurate internals, with two end goals:

1. **System:** a QEMU-like full PC environment that runs DOS (or equivalent) and its games.
2. **Teaching:** step through the internals one thing at a time (prefetch queue/pipelining, bus cycles,
   microcode, registers, flags) to see everything that is going on.

Both goals want the same thing underneath: a CPU core whose *every clock cycle* matches the real chip.
The system goal adds a PC around it; the teaching goal adds a way to watch it.

## Why this is feasible now: the reference material

- **SingleStepTests 8086 v2** (MIT, Daniel Balsom), MOO format: tests per opcode captured from a real Intel 80C86A
  through ArduinoX86. Each test has initial/final registers and memory **and a per-cycle trace**: T-state, bus status,
  address/data bus, ALE, BHE, queue operation and the queue byte read. Undefined flags are recorded as the silicon
  left them, with per-opcode masks in `metadata.json`. Formats: JSON and a binary "MOO" format with a Rust crate.
  v2 also has interrupt-during-instruction (`tin_cycle`), interrupted-REP and WAIT tests, and a separate set for
  undefined ModR/M forms. Not covered: wait states and DMA contention, which come from the PC platform later.
- **The 8086 microcode**, extracted from die photos and disassembled by Andrew Jenner (reenigne, 2020), explained in
  depth by Ken Shirriff's die-analysis articles (microcode engine, pipeline, prefetch queue, undocumented opcodes,
  instruction length). Browsable at nand2mario's 8086 Microcode Browser.
- **Intel 8086 Family User's Manual (1979)** / 8086 datasheet: bus timing diagrams, instruction timings, pins.
- **MartyPC** (MIT, Rust): a cycle-accurate IBM PC/XT emulator. It's an 8088 core, so useful as a design reference
  and for PC chipset behaviour, not as an 8086 oracle.
- **GLaBIOS** (GPLv3): an open PC/XT BIOS that supports 8086 boards and emulators. **FreeDOS** (GPL) for an open DOS.

## Architecture

One clock-stepped core. Everything coarser (bus cycle, micro-instruction, instruction, frame) is built on `tick()`.

```
rusty86 (workspace)
├── core/        CPU only, no I/O of its own
│   ├── biu/         bus interface unit: T1–T4, Tw, Ti, 6-byte prefetch queue, segment adder,
│   │                bus status S0–S2, QS0/QS1, ALE, BHE; prefetch, abort and flush rules
│   ├── eu/          execution unit: microcode sequencer, ALU, flags, registers, group decode
│   │   └── microcode/   one routine per microcode entry point, each step tagged with its ROM address
│   ├── decode/      instruction length + operand decode (shared by disassembler and the M1 executor)
│   ├── disasm/      ASM86-style text output
│   ├── bus.rs       trait the machine implements: per-cycle memory/IO transactions, INTA, READY, INTR/NMI pins
│   └── trace.rs     per-cycle events (bus pins, queue ops, micro-op, register writes); compiled out when unused
├── machine/     PC around the CPU: clock (14.318 MHz → 4.77 MHz CPU), memory map, ROM/RAM,
│                8259 PIC, 8253 PIT, 8255 PPI, 8237 DMA + DRAM refresh, keyboard, speaker,
│                MDA/CGA, NEC 765 floppy controller
├── dos/         .COM/raw loader + tiny DOS shim for program tests (not a real DOS)
├── cli/         `rusty86 run | debug | disasm | pc`
└── gui/         window: display, keyboard, audio, and the teaching views; later a WASM build
```

Key design rules:

- **Cycle-first.** The BIU and EU run as separate state machines that advance one clock per `tick()`, the way the
  silicon does, so queue fill/flush and bus contention come out right instead of being patched in.
- **Microcode-shaped EU.** Each instruction runs as the sequence of micro-instructions the real ROM uses, written
  as readable Rust and tagged with the ROM address. That gives exact timing and is exactly what the teaching view shows.
- **Trace is a first-class output**, not printf. The teaching UI, the debugger and the cycle conformance tests all read the same events.
- **Snapshots** of the whole machine state, for rewind in the teaching mode and save states in the system mode.
- **Your existing style stays:** per-family files in `decoder/` (mirrored in the EU), per-family instruction enums, conventional commits.

## Validation ladder

Each milestone has to pass its rung before the next starts.

| Rung | What | Gate |
|---|---|---|
| L0 | Unit tests per family: decode bytes → instruction and length, ALU/flag cases, effective-address modes | all pass |
| L1 | SingleStepTests 8086, final state (registers, memory, **undefined flags included**) | 100% of tested opcodes |
| L2 | SingleStepTests 8086, **per-cycle trace** (T-state, bus status, address/data, ALE, BHE, queue ops) | 100% exact |
| L3 | What the suite leaves out: wait states, INTR/NMI and INTA cycles, trap, HLT, WAIT/TEST, LOCK, interrupt after prefixes | hand-written cycle tests from the datasheet timing diagrams and the microcode analysis |
| L4 | Program tests: small nasm .COM programs run end to end (registers, memory, output) | all pass |
| L5 | System: GLaBIOS POST completes, FreeDOS boots to a prompt, scripted keyboard input, screen hashes in text mode | all pass in CI |
| L6 | Software list: chosen DOS programs and games replayed from recorded input with frame hashes | your list |
| L7 | Performance: emulated cycles per second in release mode, tracked per commit | no regressions past an agreed margin |

## Milestones

All milestones land in **one PR** from `feat/working-point` to `main` (your decision, 2026-12-13), ending with both apps. Each milestone is a run of commits with its gate results recorded, so the PR reviews in order.

- **M0 Groundwork.** Workspace + library split, fix the 6 known decoder bugs, clean-ups (typos, the two `Registers` types,
  clippy-clean names), `Result` errors instead of panics, CI (fmt, clippy `-D warnings`, tests), README, `docs/design.md`,
  decisions log, SingleStepTests download script and test harness.
- **M1 Instruction-level working point.** Every 8086 opcode decodes (documented, aliases, undefined), ASM86 disassembler,
  ALU/flags/addressing semantics, a simple instruction-at-a-time executor, interrupts at instruction level.
  Gates L0, L1, L4. CLI `run/debug/disasm` with the .COM loader and DOS shim. *This is the "working point" you first asked for.*
  The executor stays afterwards as a fast test oracle; all semantics are reused in M2.
- **M2 Cycle-accurate CPU.** BIU and microcode-sequenced EU as above, interrupts/trap/HLT/READY at cycle level. Gates L2, L3.
- **M3 Teaching mode v1.** Step by T-state, bus cycle, micro-instruction or instruction; views of the queue, BIU/EU state,
  current microcode line, registers/flags, ALU inputs/outputs and a bus-pin timeline; rewind.
- **M4 PC platform.** Clocking, memory map, PIC, PIT, PPI, DMA with DRAM refresh (it steals bus cycles, so it matters for
  timing), keyboard, speaker, MDA/CGA text. Gate: GLaBIOS POST (L5, part 1).
- **M5 DOS boot.** Floppy controller and disk images, optional XT hard disk, GUI window with display/keyboard/audio.
  Gate: FreeDOS (and your own DOS images) boot (L5).
- **M6 Games.** CGA graphics modes with cycle-exact video timing (retrace, snow), PC speaker audio, game port, save states.
  Gate: L6 software list.
- **M7 Teaching mode v2.** Whole-system views (PIC/PIT/DMA/video timing on one timeline), guided walkthroughs, WASM web build.
- **Later options:** 8088 variant (8-bit bus, 4-byte queue) so IBM PC/XT software and demos like 8088 MPH run at true XT
  timing; 8087 FPU; .EXE loader for the shim.

## How each milestone is worked

1. **Brief** in `docs/milestones/Mx.md`: scope, references, test gate, out of scope.
2. **Tests first:** wire the reference data or write the failing tests for the gate.
3. **Build** on a milestone branch in small conventional commits.
4. **Gate:** fmt, clippy, all test rungs so far, conformance numbers and the benchmark recorded in the PR.
5. **Skeptical self-audit** of the diff against the brief and references; findings fixed or logged.
6. **Decisions log** and open questions updated; gate results added to the single PR's description; you review and merge once at the end.
