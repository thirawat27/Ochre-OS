//! The desktop: the bar at the bottom of the screen, the sheets that unfold from it, the
//! notifications, the lock screen and what lies behind the windows. `docs/DESIGN.md` tells how it
//! is meant to look.

mod apps;
mod ask;
mod bar;
mod clips;
mod clockwork;
mod ground;
mod lock;
mod menu;
mod now;
mod seam;
mod start;
mod state;
mod toast;
mod windows;

use std::collections::HashMap;

use abi::{Event, config, ev, win};
use alovira::prelude::*;
use alovira::{close_window, handle_of, redraw, sound};

use crate::state::State;

/// Looks for what no event tells: the time, the network and new programs.
const TICK: u32 = 1;
const TICK_MS: u64 = 2000;

/// The desktop greets when the machine has started, not when it was started again itself.
const START_MS: u64 = 120_000;

/// The parts that are windows of their own, by their names.
const BAR: &str = "bar";
const TIP: &str = "tip";
const START: &str = "start";
const NOW: &str = "now";
const CLIPS: &str = "clips";
const WINDOWS: &str = "windows";
const MENU: &str = "menu";
const LOCK: &str = "lock";
const ASK: &str = "ask";

struct Desktop {
    state: State,
    ground: ground::Ground,
    bar: bar::Bar,
    start: start::Start,
    now: now::Now,
    clips: clips::Clips,
    menu: menu::Menu,
    toasts: toast::Toasts,
    windows: windows::Windows,
    lock: lock::Lock,
    ask: ask::Ask,
    clockwork: clockwork::Clockwork,
    /// When a window closed because of a click elsewhere, in seconds since the start.
    left: HashMap<String, f64>,
}

pub fn main() {
    // With words after it, it is the command of the same name (`desktop status`).
    if std::env::args().len() > 1 {
        return installer::command::main();
    }
    rt::settings::apply_all();
    let state = State::new();
    let desktop = Desktop {
        ground: ground::Ground::new(),
        bar: bar::Bar::default(),
        start: start::Start::default(),
        now: now::Now::new(),
        clips: clips::Clips::default(),
        menu: menu::Menu::default(),
        toasts: toast::Toasts::default(),
        windows: windows::Windows::default(),
        lock: lock::Lock::default(),
        ask: ask::Ask::default(),
        clockwork: clockwork::Clockwork::default(),
        left: HashMap::new(),
        state,
    };
    App::new("Desktop").frameless().transparent().flags(win::DESKTOP | win::NO_TASKBAR).run_program(desktop);
}

/// A part of the desktop that has no frame, in pixels of the screen.
fn part(title: &str, place: abi::Rect, flags: u32) -> App {
    App::new(title).size(place.w as f32, place.h as f32).position(place.x, place.y).frameless().transparent().flags(win::GLASS | win::NO_TASKBAR | flags)
}

/// Height of the bar as the settings want it.
fn bar_height() -> i32 {
    win::bar_height(rt::config_get(config::BAR_SIZE))
}

fn bar_is_at_top() -> bool {
    rt::config_get(config::BAR_TOP) == 1
}

/// What the bar leaves of the screen.
fn room() -> abi::Rect {
    let s = rt::win::screen_info();
    let bar = bar_height();
    abi::Rect::new(0, if bar_is_at_top() { bar } else { 0 }, s.width as i32, s.height as i32 - bar)
}

/// Where the bar begins.
fn bar_top() -> i32 {
    if bar_is_at_top() { 0 } else { room().bottom() }
}

/// The side of the screen where a sheet is.
enum Side {
    Left,
    Right,
}

/// Between a sheet and the bar and the edge of the screen.
const AWAY: i32 = 10;

/// Opens a sheet next to the bar.
fn open_sheet(name: &str, title: &str, side: Side, size: (i32, i32), flags: u32) {
    let room = room();
    let (w, h) = (size.0.min(room.w - 2 * AWAY), size.1.min(room.h - 2 * AWAY));
    let x = match side {
        Side::Left => AWAY,
        Side::Right => room.w - w - AWAY,
    };
    let y = if bar_is_at_top() { room.y + AWAY } else { room.bottom() - h - AWAY };
    part(title, abi::Rect::new(x, y, w, h), win::TOPMOST | flags).open(name);
}

fn open_bar() {
    part("Bar", abi::Rect::new(0, bar_top(), room().w, bar_height()), win::DOCK | win::NO_FOCUS).open(BAR);
}

/// Everything has its place by the size of the screen and of the bar.
fn place_again() {
    [BAR, TIP, START, NOW, CLIPS, WINDOWS, MENU].into_iter().for_each(close_window);
    open_bar();
}

impl Desktop {
    /// Opens or closes a sheet.
    fn toggle(&mut self, name: &str) {
        if handle_of(name).is_some() {
            close_window(name);
            return;
        }
        match name {
            START => {
                let size = self.start.open(&self.state);
                open_sheet(START, tr("Apps"), Side::Left, size, win::POPUP);
            }
            NOW => {
                let size = self.now.open(&self.state);
                open_sheet(NOW, tr("Now"), Side::Right, size, win::POPUP);
            }
            CLIPS => {
                self.state.count_windows();
                let target = self.state.windows.iter().find(|w| w.focused != 0).or(self.state.windows.first().filter(|w| w.minimized == 0)).map(|w| w.id);
                let size = self.clips.open(target);
                open_sheet(CLIPS, tr("Clipboard"), Side::Right, size, win::POPUP);
            }
            _ => {}
        }
    }

    /// The same for a click on what opens it. The press has closed the sheet already, so the click
    /// must not open it again.
    fn toggle_by_click(&mut self, name: &str) {
        if self.left.remove(name).is_none_or(|t| rt::time::uptime_ns() as f64 * 1e-9 - t > 0.6) {
            self.toggle(name);
        }
    }

    fn tick(&mut self) {
        self.ask.check();
        let news = self.state.look_around();
        if news.minute {
            self.clockwork.minute();
        }
        if news.minute || news.status {
            [BAR, "", NOW, LOCK].into_iter().for_each(redraw);
        }
        if news.apps {
            [BAR, START].into_iter().for_each(redraw);
        }
        if self.ground.look() {
            redraw("");
        }
    }
}

impl Program for Desktop {
    fn setup(&mut self, _ctx: &mut Context) {
        open_bar();
        self.clockwork.minute();
        rt::win::timer_set(TICK, TICK_MS);
        if rt::config_get(config::STARTUP_SOUND) != 0 && rt::time::uptime_ms() < START_MS {
            sound::play("startup");
        }
        // Not again when the desktop itself had to be started again.
        if rt::time::uptime_ms() < START_MS {
            for path in self.state.startup() {
                apps::launch(&path, &[]);
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        // All of the desktop is dark whatever the programs are, unless the settings say otherwise.
        ui.ctx.theme.dark |= rt::config_get(config::BAR_FOLLOWS) == 0;
        let name = ui.ctx.window().to_owned();
        let wanted = match name.as_str() {
            "" => self.ground.ui(ui, &self.state),
            BAR => self.bar.ui(ui, &mut self.state),
            TIP => self.bar.tip(ui),
            START => self.start.ui(ui, &mut self.state),
            NOW => self.now.ui(ui, &mut self.state),
            CLIPS => self.clips.ui(ui),
            WINDOWS => self.windows.ui(ui, &self.state),
            MENU => self.menu.ui(ui),
            LOCK => self.lock.ui(ui, &self.state),
            ASK => self.ask.ui(ui),
            _ => self.toasts.ui(ui, &name),
        };
        for w in wanted {
            self.fulfil(w);
        }
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        let name = ctx.window();
        if matches!(name, "" | BAR | LOCK | ASK) {
            return false;
        }
        self.left.insert(name.into(), rt::time::uptime_ns() as f64 * 1e-9);
        true
    }

    fn system_event(&mut self, ctx: &mut Context, e: &Event) -> bool {
        match e.kind {
            ev::START_MENU if e.code == 2 => self.toggle_by_click(CLIPS),
            ev::START_MENU => self.toggle(if e.code == 1 { NOW } else { START }),
            ev::TIMER if e.code == TICK => self.tick(),
            ev::WINDOWS_CHANGED => {
                self.state.count_windows();
                [BAR, WINDOWS].into_iter().for_each(redraw);
            }
            ev::APPS_CHANGED => self.tick(),
            ev::SETTINGS_CHANGED => {
                self.state.read_apps();
                self.state.look_around();
                match e.code as usize {
                    config::WALLPAPER | config::GROUND | config::PICTURE_DIM => {
                        self.ground.look_at_picture();
                        clockwork::take_accent();
                    }
                    config::DARK_TIMES | config::SLIDES => self.clockwork.minute(),
                    config::ACCENT_FOLLOWS => clockwork::take_accent(),
                    config::BAR_SIZE | config::BAR_TOP => place_again(),
                    config::CLIP_HISTORY => self.clips.setting_changed(),
                    _ => {}
                }
            }
            ev::NOTIFICATIONS_CHANGED => {
                self.state.notes = rt::win::notifications();
                if let Some(n) = self.state.notes.iter().find(|n| n.id == e.code) {
                    sound::play("notify");
                    self.toasts.show(n.clone());
                }
                [BAR, NOW].into_iter().for_each(redraw);
            }
            ev::WINDOW_MENU => {
                self.state.count_windows();
                self.menu.of_window(&self.state, e.code, (e.x, e.y));
            }
            ev::SWITCHER => {
                self.state.count_windows();
                self.windows.step(&self.state, e.code);
            }
            ev::PERMISSION => self.ask.change(e.code),
            ev::FOCUS if ctx.window() == ASK => {
                self.ask.wait();
                return false;
            }
            ev::CLIPBOARD_CHANGED => {
                self.clips.copied(e.code != 0, self.state.program_of(e.x as u32).as_deref());
                redraw(CLIPS);
            }
            ev::LOCKED => {
                if e.code == 1 {
                    self.clips.locked();
                }
                self.lock.change(e.code, e.x != 0);
            }
            ev::RESIZE if e.window != 0 && ctx.window().is_empty() => {
                place_again();
                return false;
            }
            ev::MOUSE_DOWN if e.code == abi::button::MIDDLE && ctx.window() == BAR => self.bar.middle_click(),
            _ => return false,
        }
        true
    }
}

/// What a part of the desktop wants from the rest of it.
#[derive(Clone, Debug, PartialEq)]
enum Want {
    /// Opens or closes a sheet, after a click.
    Toggle(&'static str),
    /// Starts a program with arguments, by its path or its name.
    Launch(String, Vec<String>),
    /// Opens a file with the program for it.
    OpenFile(String),
    /// Opens a menu at a place on the screen.
    Menu((i32, i32), Vec<menu::Line>),
    /// Something of [`abi::wm`] for a window.
    Window(usize, u32),
    /// Keeps a program in the bar, or not any more.
    Pin(String, bool),
    /// Copies or moves files that were dropped.
    Put(files::work::Work),
    /// Makes a folder on the desktop.
    NewFolder,
    Close(&'static str),
    /// Copies a text, and pastes it in a window.
    Paste(String, Option<u32>),
}

impl Desktop {
    fn fulfil(&mut self, w: Want) {
        match w {
            Want::Toggle(name) => self.toggle_by_click(name),
            Want::Launch(path, args) => apps::launch(&path, &args),
            Want::OpenFile(path) => {
                if !alovira::files::open(&path) {
                    _ = rt::win::notify(tr("Cannot open the file"), &path, "");
                }
            }
            Want::Menu(at, lines) => self.menu.open(at, lines),
            Want::Window(op, id) => _ = rt::win::wm_config(op, id as usize),
            Want::Pin(name, on) => {
                self.state.pin(&name, on);
                [BAR, START].into_iter().for_each(redraw);
            }
            Want::NewFolder => {
                self.ground.new_folder();
                redraw("");
            }
            Want::Put(work) => ground::put(work),
            Want::Close(name) => close_window(name),
            Want::Paste(text, window) => {
                rt::win::clip_set(&text);
                if let Some(id) = window {
                    _ = rt::win::wm_config(abi::wm::ACTIVATE, id as usize);
                    _ = rt::win::wm_config(abi::wm::PASTE, id as usize);
                }
            }
        }
    }
}
