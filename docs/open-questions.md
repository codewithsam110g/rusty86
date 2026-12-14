# Open questions: getting rusty86 to a working point

Answer inline (edit this file or reply in chat). Each question lists options; **Rec** is the option I'd pick and why.
Nothing beyond this file and `docs/workflow-proposal.md` has been built yet.

## Update 2026-12-13: your goals, and what they change

You answered at the goal level: **real-silicon-accurate internals**, ending in (1) a QEMU-like full PC that runs DOS
and its games and (2) a teaching mode that steps through the pipeline and internals. The proposed workflow is in
`docs/workflow-proposal.md`.

### Picks that change (original questions below are kept for the record)

- **Q1 Role:** emulator + disassembler + full PC + teaching debugger. Still no assembler.
- **Q2 Working point:** becomes milestone M1 (instruction-level, every opcode, .COM programs). The end state is M6/M7.
- **Q3 Machine:** a PC around the CPU from M4 (PIC, PIT, PPI, DMA, keyboard, speaker, MDA/CGA, floppy).
- **Q6 Coverage:** every opcode including undefined ones, as the silicon behaves.
- **Q7 Undefined flags:** match real silicon (SingleStepTests records them). Masking is only a temporary step inside M1.
- **Q8 Timing:** cycle-accurate BIU and EU, with prefetch queue and bus status (M2).
- **Q9 Interrupts:** full, including INTR/NMI, INTA bus cycles, trap, HLT and READY/wait states.
- **Q10 Prefixes:** decoded as part of the instruction for the disassembler and M1; the cycle core reads them byte by byte from the queue as the chip does.
- **Q13 I/O:** real device models from M4; the FFh stub stays for bare-CPU tests.
- **Q20 CLI:** adds `pc` (boot a machine) and a GUI for the system and teaching modes.
- **Q22 DOS shim:** kept only for program tests; real DOS is booted from disk images.
- **Q24 Conformance:** SingleStepTests **8086** v1, final state and per-cycle traces, all opcodes it covers.
- **Q29 Workflow (decided by you, 2026-12-13):** all milestones go in **one single PR** from `feat/working-point` to `main`, ending with both the full DOS system and the teaching mode. One commit series per milestone so it reviews in order.
- **Q31 Docs:** README, design doc, decisions log and a short brief per milestone.

### New questions

33. **CPU variant.** (a) 8086 only; (b) 8086 now with an 8088 variant later (8-bit bus, 4-byte queue); (c) 8088 first.
    **Rec:** (b). The 8086 has its own cycle-traced test suite and is this project's identity; an 8088 variant later lets
    IBM PC/XT software and timing-sensitive demos run at true XT timing.
34. **Reference machine for the full system.** (a) generic XT-class board with an 8086 (GLaBIOS supports such boards, e.g. Juko NEST N3);
    (b) a specific 8086 machine such as the Amstrad PC1512, AT&T 6300/Olivetti M24 or IBM PS/2 Model 30;
    (c) IBM PC/XT 5160, which needs the 8088 variant.
    **Rec:** (a) first, (c) once the 8088 variant exists. Specific machines add non-standard video and chipsets.
35. **Microcode approach.** (a) hand-written Rust routines that follow the microcode step by step, each tagged with its ROM address;
    (b) an interpreter that runs the actual 21-bit microcode ROM words; (c) per-instruction cycle tables without microcode.
    **Rec:** (a). Same timing as (b), readable for the teaching view, and no ROM dump in the repo. (b) could be an extra later.
36. **Including the microcode listing.** The ROM contents are Intel's, extracted from die photos, with no licence stated.
    Should the repo only reference ROM addresses (and link the disassembly), or include the listing? **Rec:** reference only.
37. **Allowed references.** OK to use MartyPC (MIT) as a design reference for BIU and PC chipset behaviour, plus the reenigne
    disassembly and Ken Shirriff's articles? I'd write our own code and cite sources, not copy. **Rec:** yes.
38. **Functional step first.** (a) M1 instruction-level executor first, then the cycle core (runs .COM programs sooner, gives a
    test oracle, ALU/flags reused); (b) go straight to the cycle core. **Rec:** (a).
39. **BIOS and DOS images.** GLaBIOS is GPLv3 and FreeDOS is GPL; MS-DOS and IBM BIOS are copyrighted.
    (a) never bundle; download scripts for the open ones, and you supply others; (b) bundle the open ones.
    **Rec:** (a). It keeps rusty86's own licence free (see Q32).
40. **GUI technology.** (a) egui (native window + WASM later) for both the system screen and teaching views; (b) a terminal UI
    (ratatui) for teaching and a separate window for the system; (c) web-first. **Rec:** (a). This adds runtime crates
    (likely egui/eframe, a pixel renderer, cpal for audio); I'll list them for your yes when M3/M5 start.
41. **Software targets.** Which DOS programs and games matter to you? They become the L6 regression list. Any demos (e.g. 8088 MPH, Area 5150) as stretch goals?
42. **Video adapters.** (a) CGA first (most games), then MDA/Hercules; (b) MDA text first. **Rec:** MDA text for BIOS/DOS bring-up, then CGA as the main target.
43. **Real hardware.** Do you have an 8086/8088 and an ArduinoX86-style rig? Then gaps in the test suite (wait states, interrupts) could be checked
    against silicon instead of only datasheets. **Rec:** optional; datasheets and microcode analysis cover it otherwise.
44. **Performance target.** Cycle-accurate at 4.77 MHz is light work. What should the floor be: real time, or a multiple (e.g. 10× real time in release) so the teaching UI and fast-forward stay smooth? **Rec:** ≥10× real time for the bare CPU.
45. **Workspace layout.** (a) cargo workspace with core / machine / dos / cli / gui crates as in the proposal; (b) one crate with modules.
    **Rec:** (a), so the core can be used in the browser and by others without the GUI.

### Still open from the first round

Q4 (which manuals), Q5 (disassembly syntax), Q16 (OK to clean up existing names), Q19 (runtime crates; now also see Q40),
Q25 (your local `/asm` folder), Q30 (AI co-author trailer in commits), Q32 (licence).

## Where the repo stands today (main @ 3e3c0d1, 2025-09-10)

- **Builds** on stable Rust (1.97, edition 2024). 37 compiler warnings, ~40 clippy warnings (mostly
  SCREAMING_CASE enum variants and redundant field names). `cargo fmt --check` only flags missing trailing newlines.
- **Decoder only.** `decode()` recognises 97 of 256 first bytes: MOV (all forms), LEA/LDS/LES, Jcc, JCXZ,
  LOOP/LOOPZ/LOOPNZ, IN/OUT, RET/RETF (+imm16), INT/INT3/INTO/IRET, flag ops, PUSHF/POPF, SAHF/LAHF,
  BCD/ASCII adjust, CBW/CWD, XLAT, NOP/HLT/WAIT, LOCK, REP/REPNE, segment-override prefixes.
- **Nothing executes.** `Cpu::step()` decodes and prints `{:#?}`; registers never change except IP.
  `push`/`pop`/`write_*` and the 8-bit register setters exist but are unused.
- **Missing families (159 first bytes):** ADD/OR/ADC/SBB/AND/SUB/XOR/CMP (00–3D, 80–83), PUSH/POP seg (06/07/0E/0F/16/17/1E/1F),
  INC/DEC/PUSH/POP reg (40–5F), TEST/XCHG (84–87, 91–97, A8/A9), POP r/m (8F), CALL/JMP all forms (9A, E8–EB, FF),
  string ops MOVS/CMPS/STOS/LODS/SCAS (A4–AF), shifts/rotates (D0–D3), NOT/NEG/MUL/IMUL/DIV/IDIV/TEST (F6/F7),
  INC/DEC/CALL/JMP/PUSH r/m (FE/FF), ESC (D8–DF), plus the undocumented aliases (60–6F, C0/C1/C8/C9, D6, F1).
- **Bugs found while reading** (each confirmed with a tiny nasm program):
  1. `decode_jcxz` matches `0x9B` instead of `0xE3`, so every JCXZ panics.
  2. `decode_loop_set` never advances IP, so stepping a LOOP repeats it forever.
  3. `MOV sreg, r/m` (8C/8E) panics when the reg field is 4–7 (real 8086 aliases these to ES/CS/SS/DS).
  4. `MOV AL/AX, [moffs]` (A0–A3) resolves the address with DS at decode time, ignoring a segment-override prefix, and prints debug output.
  5. Memory is indexed without 20-bit wrap, so an access past 0xFFFFF panics instead of wrapping to 0.
  6. `load_com` sets IP from the physical address cast to u16; it only lands on 0x0100 because the default segment is 0x1000. No PSP is built.
- **Other notes:** ModR/M operand decoding is copy-pasted in four places (the 4978a28 commit message mentions bugs from exactly that);
  typos `decdode_reg` and `BX_DIS168`; two different types named `Registers` (cpu.rs and instruction.rs).
  No tests, no README, no CI, no licence. `out.txt` is a captured REPL session; `/asm` is gitignored (your local test sources?).

## A. What rusty86 is

1. **Role.** (a) emulator: decode + execute; (b) also a disassembler (text output); (c) also an assembler.
   **Rec:** (a) + (b). Execution is what "working" means, and a disassembler falls out of the decoder and is needed for a debugger view. Assembler out of scope.
2. **What "working point" means.** (a) every documented 8086 instruction decodes and executes correctly, proven by per-instruction tests;
   (b) (a) plus it runs real .COM programs with a few DOS services (print, read key, exit); (c) a PC that boots a BIOS / DOS.
   **Rec:** (b).
3. **Machine model.** (a) bare CPU + flat 1 MiB memory + port bus; (b) IBM PC/XT devices (BIOS, PIC, PIT, CGA text, keyboard).
   **Rec:** (a) now, with the port bus as a trait so PC devices can be added later.
4. **"ASM86-era material".** Which documents should be the reference: the Intel *8086 Family User's Manual* (1979), the *ASM86 Language Reference*, both, others?
   Do you have copies you want referenced or committed under `docs/`? **Rec:** User's Manual as the behaviour reference.
5. **Disassembly syntax.** (a) ASM86 style, uppercase, `MOV AX,WORD PTR [BX+SI+04H]`; (b) NASM style, `mov ax,[bx+si+0x4]`.
   **Rec:** (a), to match the ASM86 basis; output that NASM can reassemble could be a later flag.

## B. CPU behaviour

6. **Instruction coverage.** (a) documented only, unknown bytes are an error; (b) documented + the aliases real silicon executes
   (60–6F = Jcc, C0/C1/C8/C9 = RET forms, D6 SALC, F1 = LOCK, 0F = POP CS, 8C/8E reg 4–7, FE/FF and 8F unused sub-ops).
   **Rec:** (b). It's small extra work and the conformance tests below include them.
7. **Undefined flags** (after MUL/DIV/AAA/shifts etc.). (a) reproduce real 8086 values; (b) leave them unspecified and mask them in tests.
   **Rec:** (b) for the working point, (a) as a follow-up.
8. **Timing.** (a) none; (b) per-instruction cycle counts from the manual; (c) cycle-accurate bus and prefetch queue.
   **Rec:** (a), keep a place to add (b).
9. **Interrupts.** Implement IVT dispatch for INT n / INT3 / INTO, divide error (INT 0), single-step trap (TF → INT 1), IRET; no hardware IRQs?
   **Rec:** yes, exactly that.
10. **Prefixes.** Today REP/LOCK/segment overrides decode as standalone `Instruction`s. (a) keep that and carry prefix state in the CPU between steps;
    (b) fold prefixes into the decoded instruction (its length includes them).
    **Rec:** (b). It matches how the 8086 treats them (one instruction, interrupts can't land between prefix and opcode) and keeps `step()` = one instruction.
11. **8087 / ESC (D8–DF) and WAIT.** **Rec:** decode ESC, consume its ModR/M and displacement, do nothing; WAIT is a no-op. No FPU.
12. **Memory edges.** **Rec:** 20-bit physical wrap (A20 always off), word access at offset FFFFh wraps inside the segment, as on a real 8086.
13. **I/O ports.** **Rec:** an `IoBus` trait; the default bus returns FFh on reads and ignores writes, and the CLI can log port traffic.

## C. Code shape

14. **Decode vs execute.** Today `decode()` mutates IP. **Rec:** `decode()` reads bytes and returns an `Instruction` with its length, changing nothing;
    a new `src/core/executor/` (one file per family, mirroring `decoder/`) applies it and moves IP.
15. **Instruction model.** (a) keep one struct per encoding (like `MovRegToRM`, `MovImmToRM`), adding ~40 more;
    (b) keep the per-family enums and naming, but share one `ModRmOperand` (reg or memory + displacement + width) across families;
    (c) replace everything with a generic `Op` + `Operand` table.
    **Rec:** (b). It keeps your style and removes the copy-pasted ModR/M decoding.
16. **Clean-ups in existing code.** May I fix the typos (`decdode_reg`, `BX_DIS168`), rename one of the two `Registers` types,
    pass `addr: u32` by value, and rename SCREAMING_CASE variants to CamelCase so clippy is clean?
    **Rec:** yes to all, as separate `chore:`/`refactor:` commits, before new features.
17. **Errors.** Today unknown bytes hit `unimplemented!()` / `unwrap()`. **Rec:** `decode()` returns `Result<Instruction, DecodeError>`, the CPU stops with the error and address, no panics on any input.
18. **Library + binary.** **Rec:** add `src/lib.rs` (crate `rusty86`) with `main.rs` as a thin CLI, so tests and future tools use the library.
19. **Dependencies.** Keep bitflags, num_enum, clap, rustyline. OK to add dev-only crates for tests (serde, serde_json, flate2 to read the conformance suite)?
    **Rec:** yes, dev-dependencies only; no new runtime dependencies without asking.

## D. CLI and programs

20. **CLI.** (a) keep the REPL only; (b) `run <file>` to run until exit/HLT, `debug <file>` (REPL: step, regs, mem dump, disasm, breakpoints, continue), `disasm <file>`.
    **Rec:** (b), keeping the current `s`/`r`/`q` keys in `debug`.
21. **Program formats.** (a) .COM only; (b) .COM + raw binary at a given seg:off; (c) also .EXE (MZ with relocations).
    **Rec:** (b) now, (c) later.
22. **DOS shim.** Which services? **Rec:** INT 20h; INT 21h 00h, 01h, 02h, 09h, 4Ch; a minimal PSP (INT 20h at offset 0, command tail at 80h), load segment configurable.
    Anything else your test programs use?
23. **`out.txt`.** **Rec:** remove it and replace it with a test that checks the same decodes.

## E. Testing

24. **Conformance suite.** SingleStepTests (Daniel Balsom's per-opcode JSON tests captured from real 8088/8086 silicon) are the standard check.
    They're several GB. (a) commit a sampled subset; (b) a script downloads them and CI runs a fixed sample per opcode, full run on demand; (c) not used.
    **Rec:** (b). (8088 tests check the same architectural state; prefetch/bus differences don't matter without cycle timing.)
25. **Program tests.** Small .asm programs assembled with nasm, run end to end, checking registers/memory/stdout. (a) commit .asm and the built .com; (b) commit .asm only and need nasm to test.
    **Rec:** (a), with a check that rebuilds when nasm is present. What's in your local `/asm` folder, and should any of it be committed?
26. **Unit tests.** **Rec:** per family for both decoder (byte patterns → `Instruction`, lengths, every ModR/M mode) and executor (flags per case).
27. **CI and lint.** **Rec:** GitHub Actions running `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, plus the conformance sample.

## F. Performance

28. **"High-performance".** Is there a number in mind (e.g. N million instructions per second), or "no obviously slow design" for now?
    **Rec:** no hard target for the working point; add a benchmark so later changes can be measured.

## G. Workflow

29. **Branch and PRs.** (a) all work on `feat/working-point` (this branch) and one PR to main; (b) a PR per milestone (refactor, executor, CLI/DOS, conformance).
    **Rec:** (a), with one commit per milestone so it reviews in order.
30. **Commits.** Keep your conventional style (`feat:`, `fix:`, `chore:`, plus `refactor:`, `test:`, `docs:`).
    Your dartify repo had a rule against AI attribution in commits. Should commits here leave out the `Co-Authored-By: Claude` trailer too?
31. **Docs.** (a) README only (build, run, status table of supported opcodes); (b) README + `docs/design.md` + a decisions log, like dartify's docs-driven process.
    **Rec:** (b), kept short.
32. **Licence.** The repo is public with no licence. Add one (MIT, Apache-2.0, dual MIT/Apache)? Your call; I won't add one unless you say.

## Answered 2026-12-13

All questions are settled. The final answers, including the ones you changed (Q5 NASM syntax, Q28/Q44 real-time
speed with a multiplier, Q30 no AI attribution, Q32 dual Apache-2.0 and MIT, Q40 gpui first), are recorded in
[decisions.md](decisions.md).

