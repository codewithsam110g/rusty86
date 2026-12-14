# How rusty86 works

This describes the code as it is. The plan for what comes next is in
[workflow-proposal.md](workflow-proposal.md), and the choices behind both are
in [decisions.md](decisions.md).

## One clock at a time

Everything that takes time on the chip goes through one function,
`Cpu::tick`, which spends one clock. A tick:

1. lets the instruction loader take the next instruction's first byte from
   the queue, if the execution unit has asked for it and nothing else uses
   the queue on this clock;
2. records the clock (pins, bus state, queue) if a trace is being kept;
3. moves the bus interface unit on by one clock;
4. calls `Bus::clock`, so devices outside the CPU keep the same time.

Instruction code never jumps ahead in time. It calls `tick` once for every
clock it spends, and each of those clocks also runs the bus unit. That is how
the two halves of the chip overlap without any special cases: an instruction
that waits for an operand byte simply ticks until the bus unit has fetched
it.

## The bus interface unit (`cpu/biu.rs`)

The bus unit runs the bus state machine and the 6-byte prefetch queue.

- A bus cycle is T1, T2, T3, optional Tw wait states, and T4. Before T1 the
  unit spends two clocks on the address, in the hidden states Ken Shirriff
  calls TS and T0. They can overlap T3 and T4 of the cycle before, so
  back-to-back cycles start every four clocks.
- Code is fetched a word at a time and pushed into the queue at T4; after a
  jump to an odd address the first fetch is a single byte. With 0 to 2 bytes
  queued a prefetch starts at once, with 3 or 4 it waits two clocks, and with
  5 or 6 it does not start.
- A request from the execution unit always wins. It takes over a prefetch
  whose address phase has started but not reached T1. A word at an odd
  address is split into two byte cycles.
- A jump empties the queue and restarts fetching at the new address. A
  suspend (the SUSP microcode operation) stops prefetching and drops a
  prefetch still in its address phase.

The exact clocks of all of this were settled against the SingleStepTests
traces, which record the bus state, the S0 to S2 status, the address and the
QS0/QS1 queue status pins on every clock of a real 8086.

## The execution unit (`cpu/eu.rs`, `cpu/ops.rs`)

`Cpu::step` runs one instruction. It takes the prefixes, one decode clock
each, then the opcode's decode clock, on which the loader also takes a
mod-reg-r/m byte, then the instruction's routine.

Each routine in `ops.rs` follows the routine of the same instruction in the
8086's microcode ROM, line by line. A line is one clock, and is tagged with
its ROM address, so a trace can show which line ran on which clock. The
helpers in `eu.rs` name the kinds of line:

- `line`: a plain line.
- `line_q`: a line that reads a byte from the queue, waiting until there is
  one.
- `line_bus`: a line that starts a bus cycle and holds until its data has
  moved.
- `line_nx`: a line marked NX, on which the loader may already take the next
  instruction's first byte.
- `rni`: the end of the routine. The instruction is over once the loader has
  the next first byte.
- `line_susp` and `line_corr`: the lines that stop prefetching and correct
  the instruction pointer before a jump.
- `pen`: the extra clock a taken jump, call or return costs in the
  microcode sequencer.

Multiply and divide run their microcode loops (CORD for division, the
shift-and-add loop for multiplication) on the same temporaries the ROM uses,
because the number of clocks depends on the operand values. The register
and flag results come from plain arithmetic; the loops decide the timing and
when a divide overflows.

The microcode ROM is not in this repository. Only its line addresses are
used.

## Interrupts

After each instruction, `step` takes an NMI or a maskable interrupt if one
is waiting, and otherwise a single-step trap if TF was set when the
instruction started. An NMI edge is latched until it is taken; INTR is a
level and needs IF. MOV and POP to a segment register hold interrupts off
until after the next instruction, and prefixes are part of the instruction
they precede. An interrupt runs the microcode's interrupt routine: two INTA
bus cycles for a hardware interrupt, then the flags, CS and IP pushed and the
vector loaded.

Repeated string instructions and WAIT check for a waiting interrupt inside
their loops, as their microcode does. They then back IP up (to the prefix
before the opcode, or to the WAIT) so they carry on after the interrupt
returns. HLT stops prefetching and runs a halt bus cycle; the CPU then idles
until an NMI or an enabled INTR arrives.

## What the CPU is plugged into (`bus.rs`)

The `Bus` trait is the whole outside world: memory and I/O reads and writes,
wait states, the READY line, the INTR, NMI and TEST pins, the vector byte for
INTA, and a clock callback that is told the BIU's T-state first. Reads and writes happen at the clock where data moves on the
real bus. `FlatMemory` is 1 MiB of RAM and nothing else, for tests and bare
programs. The PC (`crates/machine`) is another implementation of `Bus`.

INTA is two bus cycles, and `Bus::inta` is called for each. An 8259 takes the
request into service on the first and puts the vector on the bus in the
second; the CPU reads only the second.

## The PC (`crates/machine`)

`Board` is the XT's main board and implements `Bus`. Memory is RAM from 0 up
to the configured size (640 KB by default), the CGA card's 16 KB at B8000h
(mirrored up to BFFFFh), and the BIOS ROM ending at FFFFFh; anything else
reads FFh. I/O ports follow the XT: 00h–0Fh the 8237 DMA controller,
20h–21h the 8259 interrupt controller, 40h–43h the 8253 timer, 60h–63h the
8255 that holds the keyboard data and the switches, 80h–83h the DMA page
registers, A0h the NMI mask and 3D0h–3DFh the CGA card. Each repeats across
its decoded block as on the real board.

`Bus::clock` runs once per CPU clock and drives the rest of the board. The
timer counts at a quarter of the CPU clock (1.193 MHz). Its channel 0 goes to
IR0, channel 1 asks the DMA controller for a memory refresh on each rising
edge, and channel 2's gate and output go through the 8255 to the speaker. The
keyboard answers a reset (its clock line held low, then released) with AAh,
raises IR1 when a scan code is ready, and is cleared through port B. The CGA
status port works out the display enable and vertical retrace bits from the
clock count: 912 dots a line, 262 lines, three dots per CPU clock.

The floppy controller (`fdc.rs`) is a µPD765 behind the XT adapter's
digital output register, with up to four drives holding raw images of the
standard sizes (160 KB to 2.88 MB). It runs SPECIFY, SENSE DRIVE STATUS,
RECALIBRATE, SEEK, SENSE INTERRUPT STATUS, READ and WRITE DATA (deleted
data and READ TRACK as plain reads), READ ID and FORMAT TRACK, moving data
through DMA channel 2 and stopping on its terminal count. Time is the
drive's: a step takes what SPECIFY set, the disk turns at 300 rpm with its
sectors evenly spaced, and a byte passes every 32 µs, so a byte the DMA does
not take in time is an overrun. A drive with its motor off or no disk sends
no index pulses, so a command on it never ends and the BIOS's timeout
handles it, as on the real machine.

DMA takes the bus from the CPU as the XT's wait-state logic does. A request
on channel 0 (refresh) or 2 (floppy) raises HRQ a clock later. The board
grants HLDA only while the CPU's status lines are passive: an idle bus, or
T3 or T4 with no cycle starting next. HLDA follows one and a half clocks
later (two here, in whole clocks), the 8237 moves the byte two clocks after
that, and READY to the CPU is low for six clocks from then, so any bus cycle
that reaches T3 in that time waits in Tw. Refresh every 72 clocks then costs
a busy CPU about four clocks in a hundred. The timings come from logic
analyser traces of a 5160 published on the MartyPC blog ("Exploring DMA on
the IBM PC", May 2023); the 5150, which grants HLDA only on an idle bus, and
LOCK holding DMA off are not modelled.

The CGA card makes the CPU wait for its own memory cycle. It holds READY low
from the read or write command until its 16-dot character cycle comes round,
so each access to B8000h–BFFFFh waits 3 to 8 clocks, 5.8 on average, by
where in that cycle its T2 lands (the table is in `Cga::wait_states`, from
the same blog's "Exploring CGA Wait States", May 2023). The snow that CPU
accesses leave on the screen in 80-column text mode is not drawn.
`Pc` wraps a `Cpu<Board>` with a way to run for a number of clocks, press
keys and read the text screen.

## The disassembler (`disasm.rs`)

`disassemble(bytes, ip)` decodes one instruction into NASM syntax and its
length. It covers every opcode the CPU runs, with names for the
undocumented ones (`salc`, `pop cs`, `setmo`, the aliases of RET and Jcc).
Every SingleStepTests case checks that the disassembler takes exactly the
bytes of its instruction, and the text was checked by assembling it back with
NASM.

## The DOS stand-in (`crates/dos`)

`Dos::load_com` builds a program segment prefix and loads a .COM program
after it at segment 1000h. The CPU runs everything, INT instructions
included. Each service vector points at a three-byte stub in high memory
holding `retf 2`. When the CPU is about to run a stub, `Dos::step` does the
service in Rust, between two instructions, and the stub then returns with the
flags the service set. The program's clocks are all counted by the CPU.

## Teaching mode (`crates/teach`, `crates/gui`)

The CPU records every clock of an instruction when asked (`record_clocks`).
A `Session` runs one instruction at a time, keeps its clocks and shows them
one by one. Stepping by microcode line moves to the next clock whose `mc`
differs; by bus cycle, to the next T1. Going back within an instruction moves
along the recorded clocks; going back further restores a snapshot (the CPU
and its bus are `Clone`) taken every 256 instructions and runs forward again,
which gives the same clocks because nothing in the machine is random.

`rusty86 teach` prints the session as text. `rusty86-gui` draws the same
thing in a gpui window: the clock table around the clock on show, the
registers before and after the instruction with the changed ones marked, and
the program's output. All it keeps beyond the session is whether it is
playing.

With the whole PC (`--bios`), the board records a `Signals` for every CPU
clock while asked (`Board::record_signals`): the PIC's inputs, waiting,
in-service and mask bits and INTR, the timer's outputs and whether it
counted, a refresh or floppy DMA transfer, DMA holding the bus and the
CPU's READY line, the speaker, and the CGA beam's
position and status bits. The session keeps them beside the CPU's clocks, one
for each, so the bus cycles and the rest of the board read as one timeline:
an IRQ 0 from the timer raising INTR, the two INTA cycles, the PIC moving the
request to in service, a refresh read taking its turn. Two more steps search
forward through as many as a million instructions: the next interrupt
acknowledge and the next I/O cycle. Going back by either is the same as going
back an instruction. The window adds a panel that says the board's state on
the clock on show in words, and shows the PC's screen as text.

## Tests

| Test | What it checks |
|---|---|
| `crates/core/tests/sst.rs` | SingleStepTests 8086 v2: final registers and memory, and every clock of the trace. The minimal set runs by default; the full set with `--ignored`. |
| `crates/core/tests/sequence.rs` | A program of many instructions, so the hand-over from one instruction to the next is tested too. |
| `crates/core/tests/interrupts.rs` | Wait states, INTR, NMI, the trap, HLT, WAIT and interrupted REP strings. |
| `crates/dos/tests/programs.rs` | The NASM programs in `tests/programs`, run to the end, with their output and exit codes. |
| `crates/machine/tests/glabios.rs` | GLaBIOS's power-on self tests, its graphics, its beep and a floppy boot. |
| `crates/machine/tests/freedos.rs` | FreeDOS 1.3 boots from its floppy to `A:\>`, and VER and DIR run there. |
| Unit tests | The disassembler, the DOS services, both command lines and the sound shaping. |

## The PC window (`crates/gui`, `rusty86-pc`)

The window runs the PC every few milliseconds for the emulated time that
has passed, times the speed multiplier (capped at a tenth of a second a
tick, so a stall does not snowball), and redraws about 60 times a second.
At the unlimited speed it runs for most of each tick and redraws less often.
`screen.rs` turns the CGA's text screen into runs of characters that share
colours, with attribute bit 7 blinking the character or brightening the
background as the mode register says, and the cursor blinking at the 6845's
rate; both blink phases come from the emulated frame count. `keys.rs` maps
keys to scan code set 1, and shift, control and alt, which the window
reports as a set, to their own make and break codes. A writable disk is
saved back to its file about once a second after the PC writes to it.

In a graphics mode the card's picture comes from `Cga::graphics_screen`,
which walks the 6845's character rows as the card does: two bytes for each
character address, with the scan line's lowest bit picking the upper 8 KB.
640x200 shows black and the colour register's colour; 320x200 shows the
background colour for 0 and one of three palettes (green, red and brown;
cyan, magenta and white; or cyan, red and white with the mode register's
black-and-white bit), with the colour register's bit 4 for intensity.
`picture.rs` scales it to 640x400 by whole pixels and the window draws it as
one image inside a border of the background colour, made again only when
the screen changes and letting go of the old one so the window does not keep
an image for every frame. Composite colour (the artefact colours of 640x200
on a TV) is not drawn.

Save state keeps a copy of the whole `Pc` (it is `Clone`: CPU, board,
memory and disks), and Load state puts it back, so a writable disk goes back
too and is saved to its file as it then is. States are not written to files
yet; that needs a file format for every part's state.

The speaker (`crates/machine/src/speaker.rs`) is timer 2's output, let
through by port B's speaker data bit. Every CPU clock adds to the current
sample, and a sample at 48 kHz is the share of its clocks with the cone
pushed out, from 0 to 1. At most a second is kept for whoever takes them.

The window (`sound.rs`) takes them after each run and, at 1x, plays them
through the computer's default sound output with cpal. They are resampled
to the sound card's rate by straight-line steps between samples, centred
on zero and passed through a high pass at about 20 Hz, as the capacitor in
front of a real speaker would, so a cone left pushed out is silence rather
than a held offset. At most about 0.12 s waits for the card; past that the
oldest is dropped so sound keeps up with the picture, and when the queue
runs dry the output fades to silence rather than stopping with a click.
At other speeds, and when paused or turned off, the samples are let go.
Without a sound output the window says so in its status line and runs
silent.
