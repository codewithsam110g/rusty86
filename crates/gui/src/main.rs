//! `rusty86-gui`: the teaching mode in a window.
//!
//! The window is a thin view of a [`rusty86_teach::Session`]: the clock
//! table of the instruction on show, the registers either side of it and
//! what the program has printed, with buttons and keys to step forwards and
//! back by clock, microcode line, bus cycle or instruction. With `--bios` it
//! walks through the whole PC instead, and each clock also shows what the
//! interrupt controller, timer, DMA, speaker and CGA beam are doing.

mod model;

use gpui::{
    App, Bounds, Context, Div, FocusHandle, Hsla, KeyBinding, SharedString, Stateful, Task, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use gpui_platform::application;
use model::{Model, changed, describe, flags, named};
use rusty86_dos::{BufferConsole, Dos};
use rusty86_machine::{Config, Pc};
use rusty86_teach::Unit;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "\
usage: rusty86-gui [--rate N] program.com [arguments]
       rusty86-gui [--rate N] --bios FILE

Opens the teaching window on a DOS .COM program, or on the whole PC from
power on with the given BIOS ROM.
  --rate N      clocks a second while playing (default 8)
  --bios FILE   walk through the PC rather than a program

In the window:
  Right, Left       next or previous clock
  L, Shift+L        next or previous microcode line
  B, Shift+B        next or previous bus cycle
  I, Shift+I        next or previous instruction
  N                 next interrupt acknowledge (the CPU answering the PIC)
  O                 next I/O read or write
  Space             play or pause
  Q                 quit";

/// Clocks shown either side of the one on show.
const CONTEXT: usize = 20;

/// What a column of the clock table means, shown under it.
const COLUMNS: &str = "T-state, bus status, address and segment at T1, the 8288 command, \
what the EU took from the queue (F first byte, S later byte, shown one clock late like the \
QS pins), the queue, and the microcode ROM line.";

/// The same, with the board's columns that follow in the PC.
const PC_COLUMNS: &str = "T-state, bus status, address and segment at T1, the 8288 command, \
the EU's queue op (shown one clock late like the QS pins), the queue and the microcode ROM \
line; then the PIC's waiting and in-service bits and INTR, the timer's three outputs, DMA \
(R refresh, F floppy), the speaker, and the CGA beam's line and dot (v retrace, o outside \
the picture).";

actions!(
    rusty86,
    [
        NextClock,
        PrevClock,
        NextLine,
        PrevLine,
        NextBus,
        PrevBus,
        NextInstruction,
        PrevInstruction,
        NextInterrupt,
        NextIo,
        TogglePlay,
        Quit
    ]
);

mod colours {
    pub const BACKGROUND: u32 = 0x1b1f24;
    pub const PANEL: u32 = 0x242a31;
    pub const TEXT: u32 = 0xd6dde5;
    pub const DIM: u32 = 0x8a96a3;
    pub const CURRENT: u32 = 0x2f4a6b;
    pub const BUTTON: u32 = 0x33404d;
    pub const BUTTON_HOVER: u32 = 0x435466;
    pub const CHANGED: u32 = 0xf0c674;
}

const MONO: &str = "DejaVu Sans Mono";

struct Teach {
    model: Model,
    focus: FocusHandle,
    /// Clocks a second while playing.
    rate: f64,
    /// The task that steps while playing; dropping it stops play.
    playing: Option<Task<()>>,
}

impl Teach {
    fn new(model: Model, rate: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Teach {
            model,
            focus,
            rate,
            playing: None,
        }
    }

    fn step(&mut self, unit: Unit, back: bool, cx: &mut Context<Self>) {
        self.playing = None;
        self.model.step(unit, back);
        cx.notify();
    }

    fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.playing.take().is_some() {
            cx.notify();
            return;
        }
        let period = Duration::from_secs_f64(1.0 / self.rate);
        self.playing = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(period).await;
                let go_on = this.update(cx, |t, cx| {
                    let moved = t.model.step(Unit::Clock, false);
                    if !moved {
                        t.playing = None;
                    }
                    cx.notify();
                    moved
                });
                if !matches!(go_on, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(colours::BUTTON))
            .hover(|s| s.bg(rgb(colours::BUTTON_HOVER)))
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| on(this, cx)))
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let units: [(Unit, &str, [&'static str; 2]); 4] = [
            (Unit::Clock, "clock", ["back-clock", "next-clock"]),
            (Unit::Line, "line", ["back-line", "next-line"]),
            (Unit::BusCycle, "bus cycle", ["back-bus", "next-bus"]),
            (
                Unit::Instruction,
                "instruction",
                ["back-instr", "next-instr"],
            ),
        ];
        let mut bar = div().flex().flex_wrap().gap_3().items_center();
        if self.model.is_pc() {
            bar = bar
                .child(self.button("next-int", "Next interrupt ▶", cx, |t, cx| {
                    t.step(Unit::Interrupt, false, cx)
                }))
                .child(self.button("next-io", "Next I/O ▶", cx, |t, cx| {
                    t.step(Unit::Io, false, cx)
                }));
        }
        for (unit, name, [back_id, next_id]) in units {
            bar = bar.child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(self.button(back_id, "◀", cx, move |t, cx| t.step(unit, true, cx)))
                    .child(div().text_color(rgb(colours::DIM)).child(name))
                    .child(self.button(next_id, "▶", cx, move |t, cx| t.step(unit, false, cx))),
            );
        }
        let play = if self.playing.is_some() {
            "Pause"
        } else {
            "Play"
        };
        bar.child(self.button("play", play, cx, |t, cx| t.toggle_play(cx)))
    }

    fn clock_table(&self) -> Div {
        let mut table = div()
            .flex()
            .flex_col()
            .font_family(MONO)
            .text_size(px(13.0))
            .whitespace_nowrap()
            .child(
                div()
                    .px_2()
                    .text_color(rgb(colours::DIM))
                    .child(self.model.header()),
            );
        for row in self.model.rows(CONTEXT) {
            let mut r = div().px_2().child(row.text);
            if row.current {
                r = r.bg(rgb(colours::CURRENT));
            }
            table = table.child(r);
        }
        table
    }

    fn registers(&self) -> Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .font_family(MONO)
            .text_size(px(13.0))
            .whitespace_nowrap();
        if let Some((before, after)) = self.model.registers() {
            let moved = changed(&before, &after);
            for (title, regs, mark) in [("Before", before, false), ("After", after, true)] {
                panel = panel.child(div().text_color(rgb(colours::DIM)).child(title));
                let cells: Vec<_> = named(&regs)
                    .iter()
                    .map(|&(name, value)| {
                        let shown = if name == "FL" {
                            flags(&regs)
                        } else {
                            format!("{value:04X}")
                        };
                        let colour = if mark && moved.contains(&name) {
                            colours::CHANGED
                        } else {
                            colours::TEXT
                        };
                        div()
                            .min_w(px(84.0))
                            .flex()
                            .gap_1()
                            .child(div().text_color(rgb(colours::DIM)).child(name))
                            .child(div().text_color(rgb(colour)).child(shown))
                    })
                    .collect();
                let mut cells = cells.into_iter();
                for _ in 0..4 {
                    panel = panel.child(div().flex().children(cells.by_ref().take(4)));
                }
            }
        }
        panel
    }

    fn output(&self) -> Div {
        let out = self.model.output();
        let shown: SharedString = if out.is_empty() {
            "(nothing yet)".into()
        } else {
            out.into()
        };
        let title = if self.model.is_pc() {
            "Screen"
        } else {
            "Program output"
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(rgb(colours::DIM)).child(title))
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(11.0))
                    .whitespace_nowrap()
                    .children(shown.lines().map(|l| SharedString::from(l.to_string()))),
            )
    }

    /// What the rest of the PC is doing on the clock on show.
    fn system(&self) -> Option<Div> {
        let s = self.model.signals()?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_color(rgb(colours::DIM))
                        .child("The rest of the PC"),
                )
                .children(
                    describe(&s)
                        .into_iter()
                        .map(|l| div().text_size(px(13.0)).child(l)),
                ),
        )
    }
}

fn panel() -> Div {
    div().p_3().rounded_md().bg(rgb(colours::PANEL))
}

impl Render for Teach {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status: Option<SharedString> = self
            .model
            .message
            .map(Into::into)
            .or_else(|| self.model.at_end().then(|| "The program has ended.".into()));
        div()
            .id("teach")
            .track_focus(&self.focus)
            .on_action(cx.listener(|t, _: &NextClock, _, cx| t.step(Unit::Clock, false, cx)))
            .on_action(cx.listener(|t, _: &PrevClock, _, cx| t.step(Unit::Clock, true, cx)))
            .on_action(cx.listener(|t, _: &NextLine, _, cx| t.step(Unit::Line, false, cx)))
            .on_action(cx.listener(|t, _: &PrevLine, _, cx| t.step(Unit::Line, true, cx)))
            .on_action(cx.listener(|t, _: &NextBus, _, cx| t.step(Unit::BusCycle, false, cx)))
            .on_action(cx.listener(|t, _: &PrevBus, _, cx| t.step(Unit::BusCycle, true, cx)))
            .on_action(
                cx.listener(|t, _: &NextInstruction, _, cx| t.step(Unit::Instruction, false, cx)),
            )
            .on_action(
                cx.listener(|t, _: &PrevInstruction, _, cx| t.step(Unit::Instruction, true, cx)),
            )
            .on_action(
                cx.listener(|t, _: &NextInterrupt, _, cx| t.step(Unit::Interrupt, false, cx)),
            )
            .on_action(cx.listener(|t, _: &NextIo, _, cx| t.step(Unit::Io, false, cx)))
            .on_action(cx.listener(|t, _: &TogglePlay, _, cx| t.toggle_play(cx)))
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(colours::BACKGROUND))
            .text_color(rgb(colours::TEXT))
            .text_size(px(14.0))
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(15.0))
                    .child(self.model.heading()),
            )
            .child(self.toolbar(cx))
            .children(status.map(|s| div().text_color(Hsla::from(rgb(colours::CHANGED))).child(s)))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .child(
                        panel()
                            .id("clocks")
                            .flex_1()
                            .overflow_scroll()
                            .child(self.clock_table()),
                    )
                    .child(
                        div()
                            .w(px(380.0))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(panel().child(self.registers()))
                            .children(self.system().map(|s| panel().child(s)))
                            .child(panel().child(self.output())),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(colours::DIM))
                    .child(if self.model.is_pc() {
                        PC_COLUMNS
                    } else {
                        COLUMNS
                    }),
            )
    }
}

struct Args {
    rate: f64,
    /// The BIOS, to walk through the PC rather than a program.
    bios: Option<String>,
    program: String,
    tail: String,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut rate = 8.0;
    let mut bios = None;
    let mut i = 0;
    while let Some(a) = args.get(i).filter(|a| a.starts_with("--")) {
        let (name, value) = match a.split_once('=') {
            Some((n, v)) => (n, v.to_string()),
            None => {
                i += 1;
                let v = args.get(i).ok_or_else(|| format!("{a} needs a value"))?;
                (a.as_str(), v.clone())
            }
        };
        match name {
            "--rate" => {
                rate = value
                    .parse::<f64>()
                    .ok()
                    .filter(|r| r.is_finite() && *r > 0.0)
                    .ok_or_else(|| format!("--rate {value}: give a number above 0"))?;
            }
            "--bios" => bios = Some(value),
            _ => return Err(format!("unknown option {name}")),
        }
        i += 1;
    }
    if bios.is_some() {
        if let Some(extra) = args.get(i) {
            return Err(format!(
                "unexpected argument {extra}: --bios walks through the PC"
            ));
        }
        return Ok(Args {
            rate,
            bios,
            program: String::new(),
            tail: String::new(),
        });
    }
    let (program, rest) = args[i..].split_first().ok_or("no program given")?;
    let tail = if rest.is_empty() {
        String::new()
    } else {
        format!(" {}", rest.join(" "))
    };
    Ok(Args {
        rate,
        bios: None,
        program: program.clone(),
        tail,
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return if args.is_empty() {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        };
    }
    let loaded = parse(&args).and_then(|a| {
        if let Some(path) = &a.bios {
            let bios = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            let pc = Pc::new(&Config::new(bios)).map_err(|e| e.to_string())?;
            return Ok((Model::pc(pc), a.rate, "the PC".to_string()));
        }
        let bytes = std::fs::read(&a.program).map_err(|e| format!("{}: {e}", a.program))?;
        let dos = Dos::load_com(&bytes, a.tail.as_bytes(), BufferConsole::default())
            .map_err(|e| e.to_string())?;
        Ok((Model::new(dos), a.rate, a.program))
    });
    let (model, rate, program) = match loaded {
        Ok(x) => x,
        Err(e) => {
            eprintln!("rusty86-gui: {e}");
            return ExitCode::from(2);
        }
    };

    application().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("right", NextClock, None),
            KeyBinding::new("left", PrevClock, None),
            KeyBinding::new("l", NextLine, None),
            KeyBinding::new("shift-l", PrevLine, None),
            KeyBinding::new("b", NextBus, None),
            KeyBinding::new("shift-b", PrevBus, None),
            KeyBinding::new("i", NextInstruction, None),
            KeyBinding::new("shift-i", PrevInstruction, None),
            KeyBinding::new("n", NextInterrupt, None),
            KeyBinding::new("o", NextIo, None),
            KeyBinding::new("space", TogglePlay, None),
            KeyBinding::new("q", Quit, None),
        ]);
        let bounds = Bounds::centered(None, size(px(1400.0), px(780.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(format!("rusty86 teach: {program}").into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Teach::new(model, rate, window, cx)),
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_come_before_the_program() {
        let a = parse(&strings(&["--rate", "20", "x.com", "a", "b"])).unwrap();
        assert_eq!(
            (a.rate, a.program.as_str(), a.tail.as_str()),
            (20.0, "x.com", " a b")
        );
        let a = parse(&strings(&["--rate=2.5", "x.com"])).unwrap();
        assert_eq!((a.rate, a.tail.as_str()), (2.5, ""));
        assert!(parse(&strings(&["--rate", "0", "x.com"])).is_err());
        assert!(parse(&strings(&["--speed", "2", "x.com"])).is_err());
        assert!(parse(&strings(&["--rate", "2"])).is_err());
    }

    #[test]
    fn bios_walks_the_pc_and_takes_no_program() {
        let a = parse(&strings(&["--bios", "glabios.rom"])).unwrap();
        assert_eq!(a.bios.as_deref(), Some("glabios.rom"));
        assert!(parse(&strings(&["--bios", "glabios.rom", "x.com"])).is_err());
    }
}
