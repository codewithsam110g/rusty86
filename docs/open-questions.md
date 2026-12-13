# Open questions: getting rusty86 to a working point

Answer inline (edit this file or reply in chat). Each question lists options; **Rec** is the option I'd pick and why.
Nothing beyond this file has been built yet.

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
