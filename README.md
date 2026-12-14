# rusty86

An Intel 8086 emulator in Rust that models the chip clock by clock: the bus
interface unit, the prefetch queue and the microcode-sequenced execution unit
run side by side, as they do on the silicon.

It is heading for two things:

- a PC that boots DOS and runs its programs and games, and
- a teaching mode that steps through the CPU's internals one clock, bus cycle,
  microcode line or instruction at a time.

## Status

- **CPU core.** Matches a real 8086 on every one of the 1,354,935
  [SingleStepTests](https://github.com/SingleStepTests/8086) cases, in final
  state and on every clock (bus states, bus status, addresses, queue
  operations), undefined opcodes and undefined flags included.
- **Disassembler.** NASM syntax, including the undocumented opcodes.
- **Command line.** Runs and steps through .COM programs on a small DOS
  stand-in. The debugger and teaching prompts keep a history, brought back
  with the up arrow.
- **Beyond the test set.** Wait states, INTR with its INTA cycles, NMI, the
  single-step trap, HLT, WAIT and interrupted REP strings have their own
  tests of what runs and where execution resumes. How many clocks an
  interrupt takes to be accepted is not yet checked against a real chip.
- **Teaching mode.** Steps forwards and back by clock, bus cycle, microcode
  line or instruction, in the terminal or in a window. It walks through a
  program on its own or the whole PC from power on; in the PC each clock also
  shows the interrupt controller, timer, DMA, speaker and CGA beam, and it can
  jump to the next interrupt or I/O cycle.
- **The PC.** An IBM XT-style board around the CPU: interrupt controller,
  timer, DMA controller, keyboard and switches, CGA card and floppy
  controller with disk images. Refresh and floppy DMA take the bus from the
  CPU with the XT's wait states, and CGA memory makes the CPU wait for the
  card's own memory cycle. With the open-source GLaBIOS it passes every
  power-on self test and boots from a floppy image, and FreeDOS 1.3 boots
  from its floppy to the `A:\>` prompt and runs commands there.
- **The PC in a window.** `rusty86-pc` shows the CGA text screen with its
  colours, blinking and cursor, and the 320x200 and 640x200 graphics modes
  with their palettes; it takes keys as the XT keyboard sends them, and
  runs in real time or at a multiple of it.
- **Sound and save states.** The speaker is turned into samples, which the
  window plays at real time and `rusty86 pc --wav OUT` writes to a file. The
  window can save the whole PC's state and go back to it, kept in memory.
- **Not yet:** save states in files, guided walkthroughs and a web build of the teaching mode.
  See
  [docs/workflow-proposal.md](docs/workflow-proposal.md) for the plan.

## Building

Rust 1.100 or later. The window (`rusty86-gui`) uses
[gpui](https://github.com/zed-industries/gpui); on Linux it needs the X11
and Wayland development libraries, and ALSA's for sound:

```sh
# Debian and Ubuntu
sudo apt-get install libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev \
    libwayland-dev libfreetype-dev libfontconfig-dev libasound2-dev
```

To build only the command-line tools, which need nothing beyond Rust:

```sh
cargo build --release -p rusty86-cli
```

## Using it

```sh
cargo build --release

# Run a .COM program. It runs at the speed of a 4.77 MHz PC by default.
target/release/rusty86 run program.com
target/release/rusty86 run --speed 4 program.com   # four times as fast
target/release/rusty86 run --speed 0 program.com   # as fast as possible

# Step through it: s [n], c, r, u [n], q.
target/release/rusty86 debug program.com

# Walk through it a clock, bus cycle, microcode line or instruction at a
# time, forwards and back.
target/release/rusty86 teach program.com
# The same for the whole PC from power on: n jumps to the next interrupt,
# io to the next I/O cycle.
target/release/rusty86 teach --bios roms/GLABIOS_0.4.2_8T.ROM

# Power on the PC with a BIOS ROM and print its screen after S seconds of
# emulated time.
scripts/fetch-glabios.sh
target/release/rusty86 pc --bios roms/GLABIOS_0.4.2_8T.ROM --seconds 10
target/release/rusty86 pc --bios roms/GLABIOS_0.4.2_8T.ROM --floppy disk.img
# The same, keeping the speaker's sound (the BIOS beeps after its tests).
target/release/rusty86 pc --bios roms/GLABIOS_0.4.2_8T.ROM --seconds 8 --wav beep.wav

# The PC in a window. Keys go to the PC; the buttons set the speed, pause,
# power cycle it, turn the sound off, and save and load its state. Sound
# plays at 1x. --writable saves what the PC writes back to the image.
target/release/rusty86-pc --bios roms/GLABIOS_0.4.2_8T.ROM --floppy disk.img
target/release/rusty86-pc --bios roms/GLABIOS_0.4.2_8T.ROM --floppy disk.img --writable --speed 2

# FreeDOS 1.3. It reads its floppy at the XT's speed, so give it a minute;
# --speed 0 is quicker. Its installer starts by itself: pick a language,
# then answer No to get to the A:\> prompt.
scripts/fetch-freedos.sh
target/release/rusty86-pc --bios roms/GLABIOS_0.4.2_8T.ROM --floppy disks/freedos-1.3-720k.img

# Disassemble.
target/release/rusty86 disasm program.com

# The teaching mode in a window. Right and Left step a clock, L, B and I a
# microcode line, bus cycle or instruction (with Shift to go back), Space
# plays at --rate clocks a second.
target/release/rusty86-gui program.com
target/release/rusty86-gui --rate 20 program.com
# The whole PC, with N for the next interrupt and O for the next I/O cycle.
target/release/rusty86-gui --bios roms/GLABIOS_0.4.2_8T.ROM
```

The DOS stand-in answers INT 20h and INT 21h functions 00h, 01h, 02h, 06h,
09h, 25h, 30h, 35h and 4Ch. It is for small test programs; real DOS boots on
the emulated PC instead.

No BIOS or DOS images are in this repository. `scripts/fetch-glabios.sh`
downloads a pinned release of [GLaBIOS](https://github.com/640-KB/GLaBIOS)
(GPLv3) into `roms/` and checks its hash. `scripts/fetch-freedos.sh`
downloads the official [FreeDOS](https://www.freedos.org) 1.3 floppy
edition, checks it against FreeDOS's published checksum and keeps the 720 KB
boot disk in `disks/`.

## Layout

| Crate | What it holds |
|---|---|
| `crates/core` (`rusty86-core`) | The CPU, the `Bus` trait it talks through, and the disassembler |
| `crates/dos` (`rusty86-dos`) | The .COM loader and DOS services |
| `crates/teach` (`rusty86-teach`) | Teaching mode: stepping and rewinding by clock, bus cycle, microcode line or instruction |
| `crates/machine` (`rusty86-machine`) | The PC: memory map, I/O map and the chips on the board |
| `crates/cli` (`rusty86-cli`) | The `rusty86` command |
| `crates/gui` (`rusty86-gui`) | The PC window and the teaching window, drawn with gpui |

[docs/design.md](docs/design.md) explains how the core works.

## Tests

```sh
scripts/fetch-singlesteptests.sh          # the minimal set, about 6,800 cases
cargo test --release

scripts/fetch-singlesteptests.sh --full   # all 1,354,935 cases
cargo test --release -p rusty86-core --test sst -- --ignored
```

With the GLaBIOS ROM fetched, tests follow its power-on self test and boot a
floppy holding `tests/programs/boot.asm`, which reads and writes the disk
through the BIOS; without the ROM those tests are skipped.

The program tests under `tests/programs` are assembled with
[NASM](https://nasm.us), so it needs to be installed; without it they are
skipped.

## Licence

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)), or
- MIT licence ([LICENSE-MIT](LICENSE-MIT)),

at your option. [NOTICE](NOTICE) lists the references the emulator is checked
against.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
licence, shall be dual licensed as above, without any additional terms or
conditions.
