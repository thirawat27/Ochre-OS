//! The windows of a program, and the loop that draws them.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use abi::win::TITLE_H;
use abi::{config, ev, win};
use alovira_core::context::{Command, Repaint, Viewport, Waker};
use alovira_core::input::Event;
use alovira_core::paint::Op;
use alovira_core::{Color, Context, NewWindow, Surface, TextEngine, Theme, Ui, vec2};
use rt::win::RawWindow;

use crate::dialog::{self, Picker};
use crate::drag::Drags;
use crate::events::{Translator, frames, shape_of};
use crate::field::FieldMenu;
use crate::lang::{self, tr};
use crate::painter::{Painter, Target};
use crate::{Program, frame, pictures, theme_of};

/// Time between two frames while something moves.
const FRAME_NS: u64 = 16_000_000;
/// After so long without a frame, the memory for painting goes back. Less than a cursor takes to blink.
const REST_MS: u64 = 300;

/// The timer that wakes the loop for another thread.
const WAKE_TIMER: u32 = 0x414c_4f56;
static WOKEN: AtomicBool = AtomicBool::new(false);

/// What lies behind the content of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ground {
    /// The background of the theme.
    Solid,
    /// What is behind the window, softened and tinted.
    Frosted,
    /// Nothing.
    None,
}

impl Ground {
    /// On a plain ground, controls lie flat: glass has nothing to bend there, and its wide shadow
    /// only makes them look swollen.
    fn theme(self, mut t: Theme) -> Theme {
        if self == Self::Solid {
            for m in [&mut t.regular, &mut t.clear] {
                (m.shadow, m.shadow_radius, m.shadow_offset) = (0.10, 3.0, 1.0);
            }
            // Menus and dialogs are flat as well, and only keep the shadow that lifts them.
            for m in [&mut t.regular, &mut t.clear, &mut t.thick] {
                (m.inner_glow, m.inner_shadow, m.light_spill, m.tint_follow) = (0.0, 0.0, 0.0, 0.0);
                // The line around them is what tells where they are: a dark one on light, a light one on dark.
                if t.dark {
                    (m.rim, m.rim_base, m.dark_range) = (0.45, 1.0, (0.17, 0.52));
                } else {
                    (m.rim, m.dark_edge) = (0.0, 0.7);
                }
            }
        }
        t
    }

    fn color(self, theme: &Theme) -> Color {
        let tint = if theme.dark { Color::hex(0x1b1b20) } else { Color::hex(0xf5f5f8) };
        match self {
            Self::None => Color::TRANSPARENT,
            Self::Solid => {
                if theme.dark {
                    Color::hex(0x1d1c1b)
                } else {
                    Color::hex(0xf4f3f1)
                }
            }
            _ if theme.reduce_transparency => tint,
            _ => tint.alpha(0.72),
        }
    }
}

#[derive(Clone, Debug)]
struct Options {
    title: String,
    size: (f32, f32),
    place: (i32, i32),
    flags: u32,
    ground: Ground,
}

/// A program with a window.
#[derive(Clone, Debug)]
#[must_use = "a window only opens with `run`"]
pub struct App(Options);

impl App {
    /// A window with this title, in English: it shows in the language of the system if `/sys/lang`
    /// knows it.
    pub fn new(title: impl Into<String>) -> Self {
        Self(Options { title: title.into(), size: (640.0, 440.0), place: (-1, -1), flags: win::RESIZABLE | win::CENTER, ground: Ground::Solid })
    }

    /// Size of what is below the title bar, in points.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.0.size = (width, height);
        self
    }

    /// Where the window opens, in pixels.
    pub fn position(mut self, x: i32, y: i32) -> Self {
        self.0.place = (x, y);
        self.0.flags &= !win::CENTER;
        self
    }

    /// The user cannot change the size.
    pub fn fixed_size(mut self) -> Self {
        self.0.flags &= !win::RESIZABLE;
        self
    }

    /// Without a title bar.
    pub fn frameless(mut self) -> Self {
        self.0.flags = (self.0.flags | win::BORDERLESS) & !win::RESIZABLE;
        self
    }

    /// What lies behind the window shines through, softened by the system.
    pub fn frosted(mut self) -> Self {
        self.0.flags |= win::GLASS;
        self.0.ground = Ground::Frosted;
        self
    }

    /// What lies behind the window is seen where the program draws nothing.
    pub fn transparent(mut self) -> Self {
        self.0.ground = Ground::None;
        self
    }

    /// Other flags of the window server ([`abi::win`]).
    pub fn flags(mut self, flags: u32) -> Self {
        self.0.flags |= flags;
        self
    }

    /// Shows the window until it is closed.
    pub fn run(self, ui: impl FnMut(&mut Ui)) {
        self.run_program(ui);
    }

    /// Opens it as another window of the program that runs already, after this frame. The program
    /// tells its windows apart by their names ([`Context::window`]). A window with this name that
    /// is open already comes to the front.
    pub fn open(self, name: impl Into<String>) {
        ask(Wish::Open(name.into(), Box::new(self.0)));
    }

    /// Shows the window of a [`Program`] until it is closed.
    pub fn run_program(self, program: impl Program) {
        Host::new(program, self.0).run();
    }
}

/// Opens the page of Help about this program. Not again while the key is held.
pub fn open_help() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = rt::time::uptime_ns();
    let last = LAST.swap(now, Ordering::Relaxed);
    let file = rt::app::program_file(0).unwrap_or_default();
    let name = file.rsplit('/').next().unwrap_or_default();
    let name = name.split('.').next().unwrap_or_default();
    if name != "manual" && (last == 0 || now - last > 1_000_000_000) {
        _ = rt::proc::spawn("/sys/apps/manual", &[name]);
    }
}

/// Wakes the loop from another thread, so that it draws a frame.
pub fn waker() -> Waker {
    Waker::new(|| {
        if !WOKEN.swap(true, Ordering::AcqRel) {
            rt::win::timer_set(WAKE_TIMER, 1);
        }
    })
}

/// Number of the system for a window of the program ([`abi::WinInfo::id`]), by its name. The first
/// one has none.
pub fn handle(ctx: &Context) -> u32 {
    SHOWN.with_borrow(|s| s.iter().find(|(name, _)| name == ctx.window()).map_or(0, |s| s.1))
}

/// [`handle`] of the window with this name, if it is open.
pub fn handle_of(name: &str) -> Option<u32> {
    SHOWN.with_borrow(|s| s.iter().find(|s| s.0 == name).map(|s| s.1))
}

/// Closes the window with this name after this frame.
pub fn close_window(name: impl Into<String>) {
    ask(Wish::Close(name.into()));
}

/// Draws the window with this name again, because something in it has changed.
pub fn redraw(name: impl Into<String>) {
    ask(Wish::Redraw(name.into()));
}

/// Something that a window asks for another one.
enum Wish {
    Open(String, Box<Options>),
    Close(String),
    Redraw(String),
}

fn ask(w: Wish) {
    WISHES.with_borrow_mut(|all| all.push(w));
}

thread_local! {
    static SHOWN: std::cell::RefCell<Vec<(String, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
    static WISHES: std::cell::RefCell<Vec<Wish>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Shown {
    raw: RawWindow,
    ctx: Context,
    painter: Painter,
    translator: Translator,
    events: Vec<Event>,
    field_menu: FieldMenu,
    drags: Drags,
    /// Of what is below the title bar, in pixels.
    size: (i32, i32),
    title: String,
    /// The title before it was translated, unless the program chose another one since.
    english: Option<String>,
    /// Name of the icon in the title bar.
    icon: String,
    /// Where the title bar holds something of the program.
    taken: Vec<[i32; 2]>,
    ground: Ground,
    flags: u32,
    focused: bool,
    held: bool,
    cursor: u32,
    needed: bool,
    wake_at: Option<u64>,
    /// When the last frame began.
    began: u64,
    /// The time that the interface lives in, in seconds.
    clock: f64,
    /// Whether the last frame was one of an animation.
    moving: bool,
}

impl Shown {
    fn open(o: &Options, name: &str, text: TextEngine) -> Result<Self, isize> {
        let scale = scale();
        let side = |v: f32| (v * scale).round().max(1.0) as u32;
        let (mut ground, mut flags) = (o.ground, o.flags);
        if ground == Ground::Solid && rt::config_get(config::WINDOW_GLASS) == 1 {
            (ground, flags) = (Ground::Frosted, flags | win::GLASS);
        }
        let raw = rt::win::create(tr(&o.title), o.place.0, o.place.1, side(o.size.0), side(o.size.1), flags)?;
        let mut ctx = Context::new(text);
        ctx.set_window(name);
        ctx.theme = ground.theme(fonts::theme(&mut ctx.text));
        SHOWN.with_borrow_mut(|s| s.push((name.into(), raw.id)));
        let size = if o.flags & (win::DESKTOP | win::LOCK | win::ASK) != 0 {
            let s = rt::win::screen_info();
            (s.width as i32, s.height as i32)
        } else {
            (raw.width as i32, raw.height as i32)
        };
        Ok(Self {
            size,
            raw,
            ctx,
            painter: Painter::new(ground != Ground::Solid),
            translator: Translator::default(),
            events: Vec::new(),
            field_menu: FieldMenu::default(),
            drags: Drags::default(),
            title: tr(&o.title).to_owned(),
            english: Some(o.title.clone()),
            icon: own_icon(),
            taken: Vec::new(),
            ground,
            flags,
            focused: o.flags & win::NO_FOCUS == 0,
            held: false,
            cursor: abi::cursor::ARROW,
            needed: true,
            wake_at: None,
            began: 0,
            clock: 0.0,
            moving: false,
        })
    }

    fn is_framed(&self) -> bool {
        self.flags & (win::BORDERLESS | win::DESKTOP) == 0
    }

    fn take(&mut self, e: &abi::Event, scale: f32) {
        self.needed = true;
        match e.kind {
            ev::RESIZE => self.size = (e.x, e.y),
            ev::FOCUS => self.focused = true,
            ev::BLUR => (self.focused, self.held) = (false, false),
            ev::MOUSE_DOWN => self.held = true,
            ev::MOUSE_UP | ev::DRAG_END => self.held = false,
            ev::WHEEL | ev::HWHEEL => self.translator.faster = rt::config_get(config::SCROLL_SPEED) - 100,
            _ => {}
        }
        let mut e = *e;
        if self.is_framed() {
            // The title bar is a part of the picture.
            e.y += TITLE_H;
        }
        let events = &mut self.events;
        let at = vec2(e.x as f32, e.y as f32) / scale;
        let id = self.raw.id;
        let is_drag = self.drags.event(&mut self.ctx, events, &e, at, || rt::win::drag_take(id));
        // Which keys are held counts also then.
        if is_drag && !matches!(e.kind, ev::DRAG_OVER | ev::DROP) {
            return;
        }
        if self.translator.translate(&e, scale, |e| events.push(e)) {
            events.push(Event::Paste(rt::win::clip_get()));
        }
    }

    /// Draws a frame. Returns what the window has to do.
    fn frame(&mut self, program: &mut impl Program, scale: f32) -> Vec<Command> {
        let now = rt::time::uptime_ns();
        self.clock += passed(now.saturating_sub(self.began), self.moving);
        (self.needed, self.wake_at, self.began) = (false, None, now);
        let bar = if self.is_framed() { TITLE_H } else { 0 };
        let (width, height) = (self.size.0.max(1), self.size.1.max(1) + bar);
        let view = Viewport { size: vec2(width as f32, height as f32) / scale, pixels_per_point: scale };
        let icon = if bar > 0 { pictures::program_icon(&mut self.ctx, &self.icon, 18.0) } else { None };
        let shell = frame::Bar {
            title: &self.title,
            icon,
            flags: self.flags,
            focused: self.focused,
            height: bar as f32 / scale,
            left: rt::config_get(config::BUTTONS_LEFT) == 1,
            color: None,
        };
        let shell = frame::Bar { color: program.bar_color(&self.ctx.theme), ..shell };
        let ground = self.ground;
        self.ctx.clear = ground.color(&self.ctx.theme);
        let held = self.ctx.input.modifiers;
        let mut parts = frames(self.events.drain(..), held.command || held.alt);
        let last = parts.pop().unwrap_or_default();
        let (menu, drags, chosen) = (&mut self.field_menu, &mut self.drags, &mut self.events);
        let mut describe = |ctx: &mut Context| {
            menu.begin(ctx);
            drags.begin(ctx);
            alovira_widgets::run(ctx, |ui| {
                let mut all = |ui: &mut Ui| {
                    if bar == 0 {
                        program.ui(ui);
                    } else {
                        shell.show(ui, |ui| program.header(ui));
                        shell.content(ui, |ui| program.ui(ui));
                        shell.outline(ui);
                    }
                };
                if ground == Ground::Solid {
                    all(ui);
                } else {
                    // Glass on glass would muddy both, and widgets with glass of their own take
                    // much longer to draw.
                    let dark = ui.ctx.theme.content().darkness;
                    ui.on_surface(Surface::glass(dark), all);
                }
                chosen.extend(menu.show(ui));
            });
            drags.look(ctx);
        };
        // Only the last of them is drawn.
        let mut commands = Vec::new();
        for events in parts {
            commands.append(&mut self.ctx.run(view, self.clock, events, &mut describe).commands);
        }
        let out = self.ctx.run(view, self.clock, last, describe);
        commands.extend(out.commands.iter().cloned());
        self.field_menu.end(&mut self.ctx, out.access.as_deref().unwrap_or_default());
        if let Some((kind, data)) = self.drags.end(&mut self.ctx, out.access.as_deref(), &mut self.events) {
            self.drags.started(rt::win::drag_start(self.raw.id, kind, &data).is_ok());
        }
        if let Some(effect) = self.drags.answer() {
            rt::win::drag_answer(self.raw.id, effect);
        }
        self.needed |= !self.events.is_empty() || self.drags.is_busy();
        if bar > 0 {
            let taken = shell.taken(&self.ctx, width, scale);
            if taken != self.taken {
                rt::win::set_header(self.raw.id, &taken);
                self.taken = taken;
            }
        }
        commands.retain(|c| !self.painter.apply(c));
        // SAFETY: the system shares `cap` bytes from `buf` with this program until the window is
        // destroyed, and nothing else in the program holds on to them.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.raw.buf, self.raw.cap / 8) };
        let mut target = Target { pixels, stride: self.raw.stride as usize };
        for a in self.painter.render(view, &out, &mut self.ctx.text, &mut target) {
            rt::win::present(self.raw.id, abi::Rect::new(a.x0, a.y0, a.width() as i32, a.height() as i32));
        }
        self.moving = matches!(out.repaint, Repaint::Now);
        match out.repaint {
            Repaint::Now => self.needed = true,
            Repaint::After(wait) => self.wake_at = Some(now + wait.as_nanos() as u64),
            Repaint::Wait => {}
        }
        self.needed |= self.painter.hand_measurements(&mut self.ctx);
        let cursor = shape_of(out.cursor);
        if cursor != self.cursor {
            self.cursor = cursor;
            rt::win::set_cursor(self.raw.id, cursor);
        }
        if fonts::miss_some(&out.draws.draws) {
            fonts::load_rest(&mut self.ctx.text);
            self.needed = true;
        }
        commands
    }

    /// When it draws next, if it wants to.
    fn next(&self) -> Option<u64> {
        if self.needed { Some(self.began + FRAME_NS) } else { self.wake_at }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        pictures::forget(self.ctx.window());
        SHOWN.with_borrow_mut(|s| s.retain(|s| s.1 != self.raw.id));
        rt::win::destroy(self.raw.id);
    }
}

/// The seconds that the clock of the interface moves on after some nanoseconds.
///
/// Alovira takes everything above a tenth of a second for a pause and then moves on by a sixtieth
/// only. Where drawing takes that long, animations would take ten times as long as they should.
fn passed(ns: u64, moving: bool) -> f64 {
    let real = ns as f64 * 1e-9;
    if moving { real.min(0.099) } else { real }
}

/// Name of the program that runs.
fn own_name() -> String {
    let own = rt::proc::getpid();
    rt::proc::ps().iter().find(|p| p.pid == own).map_or("app".into(), |p| p.name().to_owned())
}

/// What gives the icon for the title bar.
fn own_icon() -> String {
    rt::app::program_file(0).filter(|p| archive::app::stem(p).is_some()).unwrap_or_else(own_name)
}

/// Pixels per point.
fn scale() -> f32 {
    1.0
}

struct Host<P> {
    program: P,
    windows: Vec<Shown>,
    /// The user picks files in a window of its own.
    picker: Option<Picker>,
    scale: f32,
}

impl<P: Program> Host<P> {
    fn new(mut program: P, o: Options) -> Self {
        let mut first = Shown::open(&o, "", fonts::engine()).unwrap_or_else(|e| {
            rt::println!("alovira: cannot open a window: {}", abi::err::name(e));
            std::process::exit(1)
        });
        program.setup(&mut first.ctx);
        Self { program, windows: vec![first], picker: None, scale: scale() }
    }

    fn run(&mut self) {
        while !self.windows.is_empty() {
            let now = rt::time::uptime_ns();
            let next = self.windows.iter().filter_map(Shown::next).min();
            let mut wait = next.map(|t| Duration::from_nanos(t.saturating_sub(now)).as_micros().div_ceil(1000) as u64);
            if alovira_soft::holds_memory() && wait.is_none_or(|w| w > REST_MS) {
                match rt::win::event_wait(Some(REST_MS)) {
                    Some(e) => {
                        self.event(&e);
                        wait = Some(0);
                    }
                    None => {
                        alovira_soft::rest();
                        continue;
                    }
                }
            }
            // Everything that is there already belongs to the same frame.
            while let Some(e) = rt::win::event_wait(wait) {
                self.event(&e);
                wait = Some(0);
            }
            self.grant();
            let now = rt::time::uptime_ns();
            for i in 0..self.windows.len() {
                if self.windows.get(i).is_some_and(|w| w.next().is_some_and(|t| t <= now)) {
                    let w = &mut self.windows[i];
                    let commands = match &mut self.picker {
                        Some(p) if w.ctx.window() == dialog::NAME => w.frame(p, self.scale),
                        _ => w.frame(&mut self.program, self.scale),
                    };
                    self.obey(i, commands);
                }
            }
            if let Some(files) = self.picker.as_mut().and_then(|p| p.answer.take()) {
                self.picked(files);
            }
            self.grant();
            self.windows.retain(|w| w.size.0 >= 0);
        }
    }

    fn event(&mut self, e: &abi::Event) {
        if e.kind == ev::TIMER && e.code == WAKE_TIMER {
            rt::win::timer_set(WAKE_TIMER, 0);
            WOKEN.store(false, Ordering::Release);
            self.windows.iter_mut().for_each(|w| w.needed = true);
            return;
        }
        if e.kind == ev::SETTINGS_CHANGED {
            lang::reload();
            for w in &mut self.windows {
                w.ctx.theme = w.ground.theme(fonts::theme(&mut w.ctx.text));
                w.needed = true;
                if let Some(title) = w.english.as_deref().map(tr).filter(|t| *t != w.title) {
                    rt::win::set_title(w.raw.id, title);
                    w.title = title.to_owned();
                }
            }
        }
        // What belongs to no window is for the first one.
        let i = match e.window {
            0 => 0,
            id => match self.windows.iter().position(|w| w.raw.id == id) {
                Some(i) => i,
                None => return,
            },
        };
        let Some(w) = self.windows.get_mut(i) else { return };
        w.needed = true;
        if e.kind == ev::RESIZE && w.flags & win::DESKTOP != 0 && (e.x > w.raw.stride as i32 || (e.x as usize * e.y as usize) > w.raw.cap / 8) {
            // The screen became larger than the buffer.
            rt::win::destroy(w.raw.id);
            match rt::win::create(&w.title, 0, 0, 1, 1, w.flags) {
                Ok(raw) => w.raw = raw,
                Err(e) => rt::println!("alovira: cannot open the desktop again: {}", abi::err::name(e)),
            }
            let id = w.raw.id;
            SHOWN.with_borrow_mut(|s| s.iter_mut().filter(|s| s.0.is_empty()).for_each(|s| s.1 = id));
            w.painter.forget();
        }
        if w.ctx.window() == dialog::NAME {
            if e.kind == ev::CLOSE {
                self.picked(Vec::new());
            } else {
                w.take(e, self.scale);
            }
            return;
        }
        if self.program.system_event(&mut w.ctx, e) {
            return;
        }
        if e.kind == ev::KEY_DOWN && e.code == abi::key::F1 && e.mods == 0 && w.flags & win::BORDERLESS == 0 {
            open_help();
            return;
        }
        if e.kind == ev::CLOSE {
            if self.program.close_requested(&mut w.ctx) {
                self.close(i);
            }
            return;
        }
        w.take(e, self.scale);
    }

    /// Closes a window after this turn. The others go with the first one.
    fn close(&mut self, i: usize) {
        let all = i == 0;
        for (n, w) in self.windows.iter_mut().enumerate() {
            if all || n == i {
                w.size.0 = -1;
                (w.needed, w.wake_at) = (false, None);
            }
        }
    }

    /// Lets the user pick files. There is one window for that at a time.
    fn pick(&mut self, i: usize, ask: alovira_core::context::FileDialog) {
        let from = self.windows[i].ctx.window().to_owned();
        if self.picker.is_some() {
            self.windows[i].ctx.give_files(ask.name, Vec::new());
            return;
        }
        let picker = Picker::new(ask, from);
        let flags = win::CENTER | win::DIALOG | win::TOPMOST | win::RESIZABLE;
        self.show(dialog::NAME, &Options { title: picker.title(), size: dialog::SIZE, place: (-1, -1), flags, ground: Ground::Solid });
        self.picker = Some(picker);
        if !self.windows.iter().any(|w| w.ctx.window() == dialog::NAME) {
            // It could not open, and nobody will answer.
            self.picked(Vec::new());
        }
    }

    /// Gives the window that asked the files, or none.
    fn picked(&mut self, files: Vec<std::path::PathBuf>) {
        let Some(picker) = self.picker.take() else { return };
        for i in 0..self.windows.len() {
            let w = &mut self.windows[i];
            if w.ctx.window() == picker.from {
                w.ctx.give_files(picker.name(), files.clone());
                w.needed = true;
            } else if w.ctx.window() == dialog::NAME {
                self.close(i);
            }
        }
    }

    fn obey(&mut self, i: usize, commands: Vec<Command>) {
        let id = self.windows[i].raw.id as usize;
        for c in commands {
            match c {
                Command::Copy(text) => rt::win::clip_set(&text),
                Command::Paste => {
                    let w = &mut self.windows[i];
                    w.events.push(Event::Paste(rt::win::clip_get()));
                    w.needed = true;
                }
                Command::ChooseFiles(ask) => self.pick(i, ask),
                Command::Notify { title, body } => _ = rt::win::notify(&title, &body, ""),
                Command::OpenUrl(url) => _ = rt::proc::spawn("browser", &[&url]),
                Command::Close => self.close(i),
                Command::HideWindow | Command::Minimize => _ = rt::win::wm_config(abi::wm::MINIMIZE, id),
                Command::ShowWindow => _ = rt::win::wm_config(abi::wm::ACTIVATE, id),
                Command::ToggleMaximized => _ = rt::win::wm_config(abi::wm::TOGGLE_MAXIMIZED, id),
                Command::DragWindow => _ = rt::win::wm_config(abi::wm::DRAG, id),
                Command::SetTitle(title) => {
                    let w = &mut self.windows[i];
                    if w.title != title {
                        rt::win::set_title(w.raw.id, &title);
                        w.title = title;
                        w.english = None;
                        w.needed = true;
                    }
                }
                Command::OpenWindow(new) => self.open(new),
                Command::CloseWindow(name) => {
                    if let Some(i) = self.windows.iter().position(|w| w.ctx.window() == name) {
                        self.close(i);
                    }
                }
                _ => {}
            }
        }
    }

    fn open(&mut self, new: NewWindow) {
        if let Some(w) = self.windows.iter().find(|w| w.ctx.window() == new.name && w.size.0 >= 0) {
            rt::win::wm_config(abi::wm::ACTIVATE, w.raw.id as usize);
            return;
        }
        let mut flags = win::CENTER;
        for (on, flag) in [(new.resizable && !new.frameless, win::RESIZABLE), (new.on_top, win::TOPMOST), (new.frameless, win::BORDERLESS)] {
            flags |= if on { flag } else { 0 };
        }
        self.show(&new.name, &Options { title: new.title, size: (new.size.x, new.size.y), place: (-1, -1), flags, ground: Ground::Solid });
    }

    fn show(&mut self, name: &str, o: &Options) {
        let Some(first) = self.windows.first() else { return };
        match Shown::open(o, name, first.ctx.text.same_fonts()) {
            Ok(w) => self.windows.push(w),
            Err(e) => rt::println!("alovira: cannot open \"{name}\": {}", abi::err::name(e)),
        }
    }

    /// Does what windows have asked for other ones.
    fn grant(&mut self) {
        for wish in WISHES.take() {
            let at = |name: &str| self.windows.iter().position(|w| w.ctx.window() == name && w.size.0 >= 0);
            match wish {
                Wish::Open(name, o) => match at(&name) {
                    Some(i) => _ = rt::win::wm_config(abi::wm::ACTIVATE, self.windows[i].raw.id as usize),
                    None => {
                        // One that is being closed goes first.
                        self.windows.retain(|w| w.size.0 >= 0);
                        self.show(&name, &o);
                    }
                },
                Wish::Close(name) => {
                    if let Some(i) = at(&name) {
                        self.close(i);
                    }
                }
                Wish::Redraw(name) => {
                    if let Some(i) = at(&name) {
                        self.windows[i].needed = true;
                    }
                }
            }
        }
    }
}

mod fonts {
    //! The fonts of the system. Those with Chinese, Japanese and Korean letters are large, so
    //! they are only read when they are needed.

    use super::*;
    use alovira_core::paint::Draw;

    pub fn engine() -> TextEngine {
        let names = ["NotoSans-Regular", "NotoSans-Bold", "NotoSansThai-Regular", "NotoSansThai-Bold", "NotoSansMono-Regular"];
        TextEngine::from_fonts(names.iter().filter_map(|n| of_system(&format!("/sys/fonts/{n}.ttf"))))
    }

    /// A font file of the system. The memory that it lies in is the same for all programs.
    fn of_system(path: &str) -> Option<Vec<u8>> {
        #[cfg(target_os = "ochre")]
        if let Ok(file) = rt::shm::file(path)
            && file.len() >= LARGE
        {
            // SAFETY: the engine takes only a `Vec`, and never writes to it. The heap of a program
            // maps every block of this size for itself and gives it back with `MUNMAP` for its
            // address and size (`libs/system/std-ochre/sys/alloc/ochre.rs`), which is right for a
            // mapped file as well.
            return Some(unsafe { Vec::from_raw_parts(file.as_ptr().cast_mut(), file.len(), file.len()) });
        }
        std::fs::read(path).ok()
    }

    /// More than what the heap of a program cuts from larger pieces.
    #[cfg(target_os = "ochre")]
    const LARGE: usize = 16 << 10;

    /// The theme for the settings, with the font of the user if there is one.
    pub fn theme(text: &mut TextEngine) -> Theme {
        let mut t = theme_of(rt::config_get);
        if rt::config_get(config::FONT) == 2
            && let Ok(file) = std::fs::read(crate::OWN_FONT)
            && let Some(name) = text.add_font(file).into_iter().next()
        {
            t.font = Some(name);
        }
        t
    }

    static LOADED: AtomicBool = AtomicBool::new(false);

    pub fn miss_some(draws: &[Draw]) -> bool {
        let far = |c: char| matches!(c as u32, 0x1100..=0x11ff | 0x2e80..=0xd7ff | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xffef | 0x20000..=0x3ffff);
        !LOADED.load(Ordering::Relaxed) && draws.iter().any(|d| matches!(&d.op, Op::Text { layout, .. } if layout.text().chars().any(far)))
    }

    pub fn load_rest(text: &mut TextEngine) {
        LOADED.store(true, Ordering::Relaxed);
        if let Some(file) = of_system("/sys/fonts/NotoSansCJK-Regular.otf") {
            text.add_font(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::passed;

    #[test]
    fn slow_frames_do_not_slow_down_animations() {
        assert_eq!(passed(16_000_000, true), 0.016);
        // Not more than what Alovira does not take for a pause.
        assert!((0.09..0.1).contains(&passed(400_000_000, true)));
        // A real pause stays one.
        assert_eq!(passed(5_000_000_000, false), 5.0);
    }
}
