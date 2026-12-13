//! `rusty86-pc`: the emulated PC in a window.
//!
//! The PC runs in real time, or at a multiple of it, a frame's worth of
//! clocks at a time. The window shows the CGA screen and passes keys on as
//! the XT keyboard would send them.

use gpui::{
    App, Bounds, Context, Div, FocusHandle, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent,
    RenderImage, SharedString, Stateful, Task, Window, WindowBounds, WindowOptions, div, img,
    prelude::*, px, rgb, size,
};
use gpui_platform::application;
use rusty86_gui::{keys, picture, screen};
use rusty86_machine::cga::{FRAME_CLOCKS, GraphicsScreen, PALETTE};
use rusty86_machine::{CPU_HZ, Config, Pc};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

const USAGE: &str = "\
usage: rusty86-pc --bios FILE [--floppy IMAGE] [--writable] [--speed N]

Runs an XT-class PC with an 8086 in a window.
  --bios FILE      the BIOS ROM, such as GLaBIOS from scripts/fetch-glabios.sh
  --floppy IMAGE   a disk image for drive A: (160 KB to 2.88 MB)
  --writable       let the PC write to the disk; changes are saved to IMAGE
                   about once a second. Without it the disk is write-protected.
  --speed N        times real time (default 1); 0 runs as fast as it can

Keys go to the PC. The buttons along the top change the speed, pause and
power cycle it, and save the whole PC's state and go back to it.";

/// Wall time between runs of the PC.
const TICK: Duration = Duration::from_millis(4);
/// Wall time between redraws.
const REDRAW: Duration = Duration::from_millis(16);
/// Between redraws when the speed is unlimited, leaving more time to run.
const REDRAW_FLAT_OUT: Duration = Duration::from_millis(40);
/// At most this much emulated time in one frame, so a slow frame does not
/// make the next one longer still.
const MOST_PER_FRAME: f64 = 0.1;
/// How long a tick may run when the speed is unlimited.
const BUDGET: Duration = Duration::from_millis(20);

const MONO: &str = "DejaVu Sans Mono";
const CELL_HEIGHT: f32 = 18.0;
const FONT_SIZE: f32 = 15.0;

mod colours {
    pub const BACKGROUND: u32 = 0x1b1f24;
    pub const TEXT: u32 = 0xd6dde5;
    pub const DIM: u32 = 0x8a96a3;
    pub const BUTTON: u32 = 0x33404d;
    pub const BUTTON_HOVER: u32 = 0x435466;
    pub const SELECTED: u32 = 0x2f4a6b;
}

struct Disk {
    path: String,
    writable: bool,
    /// Writes already saved to the file.
    saved: u64,
}

struct PcWindow {
    pc: Pc,
    focus: FocusHandle,
    /// Times real time; 0 is as fast as it can go.
    speed: f64,
    paused: bool,
    disk: Option<Disk>,
    /// Shift, control and alt as last passed to the PC.
    modifiers: (bool, bool, bool),
    last: Instant,
    /// Emulated seconds over wall seconds, measured over about a second.
    achieved: f64,
    window_start: (Instant, u64),
    last_save: Instant,
    last_redraw: Instant,
    message: Option<String>,
    /// The last graphics screen drawn and its image, kept while the screen
    /// does not change.
    picture: Option<(GraphicsScreen, Arc<RenderImage>)>,
    /// The PC as it was when Save state was pressed: everything in it,
    /// the disks included.
    state: Option<Pc>,
    _ticker: Task<()>,
}

impl PcWindow {
    fn new(
        pc: Pc,
        speed: f64,
        disk: Option<Disk>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |w, cx| w.frame(cx)).is_err() {
                    break;
                }
            }
        });
        let now = Instant::now();
        PcWindow {
            window_start: (now, pc.board().clocks),
            pc,
            focus,
            speed,
            paused: false,
            disk,
            modifiers: (false, false, false),
            last: now,
            achieved: 0.0,
            last_save: now,
            last_redraw: now,
            message: None,
            picture: None,
            state: None,
            _ticker: ticker,
        }
    }

    fn frame(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        if !self.paused {
            if self.speed > 0.0 {
                let seconds = (elapsed * self.speed).min(MOST_PER_FRAME * self.speed.max(1.0));
                self.pc.run_for((seconds * CPU_HZ) as u64);
            } else {
                while now.elapsed() < BUDGET {
                    self.pc.run_for(FRAME_CLOCKS / 8);
                }
            }
        }
        let (start, clocks) = self.window_start;
        let wall = now.duration_since(start).as_secs_f64();
        if wall >= 1.0 {
            let ran = self.pc.board().clocks - clocks;
            self.achieved = ran as f64 / CPU_HZ / wall;
            self.window_start = (now, self.pc.board().clocks);
        }
        if now.duration_since(self.last_save) >= Duration::from_secs(1) {
            self.last_save = now;
            self.save();
        }
        let redraw = if self.speed > 0.0 {
            REDRAW
        } else {
            REDRAW_FLAT_OUT
        };
        if now.duration_since(self.last_redraw) >= redraw {
            self.last_redraw = now;
            cx.notify();
        }
    }

    /// Write the disk back to its file if the PC has written to it.
    fn save(&mut self) {
        let Some(disk) = &mut self.disk else { return };
        let writes = self.pc.floppy_writes(0);
        if !disk.writable || writes == disk.saved {
            return;
        }
        if let Some((data, _)) = self.pc.floppy(0) {
            match std::fs::write(&disk.path, data) {
                Ok(()) => disk.saved = writes,
                Err(e) => self.message = Some(format!("could not save {}: {e}", disk.path)),
            }
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if let Some(code) = keys::scan_code(&event.keystroke.key) {
            self.pc.key(code);
            cx.stop_propagation();
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<Self>) {
        if let Some(code) = keys::scan_code(&event.keystroke.key) {
            self.pc.key(code | 0x80);
            cx.stop_propagation();
        }
    }

    fn modifiers_changed(&mut self, event: &ModifiersChangedEvent) {
        let m = &event.modifiers;
        let now = (m.shift, m.control, m.alt);
        for code in keys::modifier_changes(self.modifiers, now) {
            self.pc.key(code);
        }
        self.modifiers = now;
    }

    fn button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        selected: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(if selected {
                colours::SELECTED
            } else {
                colours::BUTTON
            }))
            .hover(|s| s.bg(rgb(colours::BUTTON_HOVER)))
            .cursor_pointer()
            .child(label.into())
            .on_click(cx.listener(move |this, _, window, cx| {
                on(this, cx);
                // Keep the keys going to the PC after a click.
                window.focus(&this.focus, cx);
            }))
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = div().flex().flex_row().gap_2().items_center();
        for (id, label, speed) in [
            ("half", "½×", 0.5),
            ("one", "1×", 1.0),
            ("two", "2×", 2.0),
            ("four", "4×", 4.0),
            ("max", "Max", 0.0),
        ] {
            bar = bar.child(
                self.button(id, label, self.speed == speed, cx, move |w, cx| {
                    w.speed = speed;
                    cx.notify();
                }),
            );
        }
        bar.child(self.button(
            "pause",
            if self.paused { "Resume" } else { "Pause" },
            self.paused,
            cx,
            |w, cx| {
                w.paused = !w.paused;
                cx.notify();
            },
        ))
        .child(self.button("power", "Power cycle", false, cx, |w, cx| {
            w.save();
            w.pc.power_cycle();
            w.modifiers = (false, false, false);
            cx.notify();
        }))
        .child(self.button("save-state", "Save state", false, cx, |w, cx| {
            w.state = Some(w.pc.clone());
            let at = w.pc.board().clocks as f64 / CPU_HZ;
            w.message = Some(format!("State saved at {at:.1} s"));
            cx.notify();
        }))
        .child(self.button("load-state", "Load state", false, cx, |w, cx| {
            let Some(state) = &w.state else {
                w.message = Some("No state saved yet".to_string());
                cx.notify();
                return;
            };
            w.pc = state.clone();
            // Keys held now were not held then.
            w.modifiers = (false, false, false);
            w.window_start = (Instant::now(), w.pc.board().clocks);
            // A writable disk goes back too, and is saved as it now is.
            w.save();
            let at = w.pc.board().clocks as f64 / CPU_HZ;
            w.message = Some(format!("State loaded from {at:.1} s"));
            cx.notify();
        }))
    }

    fn status(&self) -> String {
        let disk = match &self.disk {
            Some(d) if d.writable => format!("A: {}", d.path),
            Some(d) => format!("A: {} (write-protected)", d.path),
            None => "A: empty".to_string(),
        };
        let speed = if self.paused {
            "paused".to_string()
        } else {
            format!("{:.2}× real time", self.achieved)
        };
        let seconds = self.pc.board().clocks as f64 / CPU_HZ;
        let mut s = format!("{disk}   {speed}   {seconds:.1} s since power on");
        if let Some(m) = &self.message {
            s.push_str("   ");
            s.push_str(m);
        }
        s
    }
}

impl PcWindow {
    /// The graphics screen's border colour and its image, made again only
    /// when the screen has changed. The old image is let go, so the window
    /// does not keep one for every frame.
    fn picture(&mut self, window: &mut Window) -> (u8, Arc<RenderImage>) {
        let g = self.pc.board().cga.graphics_screen();
        let border = if g.enabled { g.border } else { 0 };
        if let Some((last, image)) = &self.picture
            && *last == g
        {
            return (border, image.clone());
        }
        self.drop_picture(window);
        let (w, h, bytes) = picture::bgra(&g);
        let buffer = image::RgbaImage::from_raw(w as u32, h as u32, bytes)
            .expect("the picture is width x height x 4 bytes");
        let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        self.picture = Some((g, image.clone()));
        (border, image)
    }

    fn drop_picture(&mut self, window: &mut Window) {
        if let Some((_, image)) = self.picture.take() {
            window.drop_image(image).ok();
        }
    }
}

impl Render for PcWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.pc.board().clocks / FRAME_CLOCKS;
        let display = if self.pc.board().cga.graphics() {
            let (border, image) = self.picture(window);
            div()
                .bg(rgb(PALETTE[border as usize]))
                .p_2()
                .self_start()
                .child(
                    img(image)
                        .w(px(picture::WIDTH as f32))
                        .h(px(picture::HEIGHT as f32)),
                )
        } else {
            self.drop_picture(window);
            let cga = &self.pc.board().cga;
            let rows = screen::rows(&cga.text_screen(), frame);
            div()
                .bg(rgb(0))
                .p_2()
                .self_start()
                .font_family(MONO)
                .text_size(px(FONT_SIZE))
                .line_height(px(CELL_HEIGHT))
                .children(rows.into_iter().map(|runs| {
                    div().flex().flex_row().children(runs.into_iter().map(|r| {
                        div()
                            .bg(rgb(r.background))
                            .text_color(rgb(r.foreground))
                            .child(r.text)
                    }))
                }))
        };
        let status = self.status();
        div()
            .id("pc")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.key_down(e, cx)))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| this.key_up(e, cx)))
            .on_modifiers_changed(
                cx.listener(|this, e: &ModifiersChangedEvent, _, _| this.modifiers_changed(e)),
            )
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(rgb(colours::BACKGROUND))
            .text_color(rgb(colours::TEXT))
            .child(self.toolbar(cx))
            .child(display)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(colours::DIM))
                    .child(status),
            )
    }
}

struct Args {
    bios: String,
    floppy: Option<String>,
    writable: bool,
    speed: f64,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut bios = None;
    let mut floppy = None;
    let mut writable = false;
    let mut speed = 1.0;
    let mut i = 0;
    while let Some(a) = args.get(i) {
        if a == "--writable" {
            writable = true;
            i += 1;
            continue;
        }
        let (name, value) = match a.split_once('=') {
            Some((n, v)) => (n, v.to_string()),
            None => {
                i += 1;
                let v = args.get(i).ok_or_else(|| format!("{a} needs a value"))?;
                (a.as_str(), v.clone())
            }
        };
        match name {
            "--bios" => bios = Some(value),
            "--floppy" => floppy = Some(value),
            "--speed" => {
                speed = value
                    .parse::<f64>()
                    .ok()
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .ok_or_else(|| format!("--speed {value}: give a number, 0 or more"))?;
            }
            _ => return Err(format!("unknown option {name}")),
        }
        i += 1;
    }
    if writable && floppy.is_none() {
        return Err("--writable needs --floppy".into());
    }
    Ok(Args {
        bios: bios.ok_or("--bios FILE is needed")?,
        floppy,
        writable,
        speed,
    })
}

fn build(args: &Args) -> Result<(Pc, Option<Disk>), String> {
    let bios = std::fs::read(&args.bios).map_err(|e| format!("{}: {e}", args.bios))?;
    let mut pc = Pc::new(&Config::new(bios)).map_err(|e| e.to_string())?;
    let disk = match &args.floppy {
        Some(path) => {
            let image = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            pc.insert_floppy(0, image, !args.writable)
                .map_err(|e| format!("{path}: {e}"))?;
            Some(Disk {
                path: path.clone(),
                writable: args.writable,
                saved: 0,
            })
        }
        None => None,
    };
    Ok((pc, disk))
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
    let built = parse(&args).and_then(|a| build(&a).map(|(pc, disk)| (pc, disk, a.speed)));
    let (pc, disk, speed) = match built {
        Ok(x) => x,
        Err(e) => {
            eprintln!("rusty86-pc: {e}");
            return ExitCode::from(2);
        }
    };

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(920.0), px(560.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("rusty86 PC".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| PcWindow::new(pc, speed, disk, window, cx)),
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
    fn options() {
        let a = parse(&strings(&[
            "--bios",
            "b.rom",
            "--floppy=a.img",
            "--writable",
            "--speed",
            "2",
        ]))
        .unwrap();
        assert_eq!(
            (a.bios.as_str(), a.floppy.as_deref(), a.writable, a.speed),
            ("b.rom", Some("a.img"), true, 2.0)
        );
        assert_eq!(parse(&strings(&["--bios", "b"])).unwrap().speed, 1.0);
        assert!(parse(&strings(&["--floppy", "a.img"])).is_err());
        assert!(parse(&strings(&["--bios", "b", "--writable"])).is_err());
        assert!(parse(&strings(&["--bios", "b", "--speed", "-1"])).is_err());
    }
}
