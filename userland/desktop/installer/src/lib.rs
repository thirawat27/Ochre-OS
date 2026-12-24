//! Install Ochre-OS: choose a disk, agree that it is erased, and the installer partitions it
//! (GPT: EFI system partition + ext4 `/home`), copies the boot loader and the system to it and
//! formats `/home` (see `ops`). The installed disk starts through UEFI.
//!
//! Started by init instead of the desktop when the medium boots and no disk has a `/home`, and with
//! the "Install Ochre-OS" menu entry (`installer --boot`, as root). Closing the window continues to
//! the live desktop without touching any disk.
//!
//! From a terminal (as root, e.g. with `admin`): `installer --list` shows the disks and why one
//! cannot be used; `installer --install <disk> --yes` installs without asking, with `--text` a system
//! that has only the text mode. `desktop` adds the desktop to it later (see `command`).

pub mod command;
mod esp;
mod ops;
mod source;

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use alovira::abi::{self, ev};
use alovira::prelude::*;
use alovira::{AccessNode, Role};
use alovira::{Key, icons, kit, waker};

use esp::System;
use ops::Refusal;
use rt::Disk;

const PADDING: f32 = 24.0;
const FOOT: f32 = 64.0;
/// Nothing is written before this part of the work (see `ops::install`).
const WRITES_FROM: u32 = 5;

/// News from the thread that installs.
enum News {
    Step(String, u32),
    End(Result<(), String>),
}

enum Stage {
    Choose,
    /// The user is asked whether this disk may be erased.
    Agree(Disk),
    Work {
        disk: Disk,
        step: String,
        percent: u32,
        news: Receiver<News>,
    },
    Done(Disk),
}

/// What went wrong, and whether the disk may have been changed.
struct Failure {
    disk: String,
    text: String,
    changed: bool,
}

struct Installer {
    disks: Vec<Disk>,
    chosen: Option<usize>,
    system: System,
    stage: Stage,
    failure: Option<Failure>,
    /// The desktop comes after this program, and not the one below it.
    boot: bool,
    enter: Enter,
}

/// Tells a new press of Enter from one that is held: that must not go through the question whether
/// a disk may be erased.
#[derive(Default)]
struct Enter {
    held: bool,
    fresh: bool,
}

impl Enter {
    fn see(&mut self, e: &abi::Event) {
        if !matches!(e.code, abi::key::ENTER | abi::key::KP_ENTER) {
            return;
        }
        match e.kind {
            ev::KEY_DOWN => {
                self.fresh |= !self.held;
                self.held = true;
            }
            ev::KEY_UP => self.held = false,
            _ => {}
        }
    }
}

fn log(s: &str) {
    rt::log(&format!("installer: {s}"));
}

impl Installer {
    fn new(boot: bool) -> Self {
        let mut a = Self { disks: Vec::new(), chosen: None, system: System::Desktop, stage: Stage::Choose, failure: None, boot, enter: Enter::default() };
        a.look();
        a
    }

    /// Asks the system for its disks. The chosen one stays if it is still there.
    fn look(&mut self) {
        let before = self.chosen.and_then(|i| self.disks.get(i)).cloned();
        self.disks = rt::disks();
        for d in &self.disks {
            log(&format!("disk {} ({}): {}", d.name, ops::size(d.bytes()), state(d)));
        }
        let usable = |d: &Disk| ops::unusable(d).is_none();
        let same = |b: &Disk| self.disks.iter().position(|d| usable(d) && ops::is_same(b, std::slice::from_ref(d)));
        self.chosen = match &before {
            // Another disk must not take the place of the one that the user chose.
            Some(b) => same(b),
            None => self.disks.iter().position(usable),
        };
    }

    fn selected(&self) -> Option<&Disk> {
        self.chosen.and_then(|i| self.disks.get(i)).filter(|d| ops::unusable(d).is_none())
    }

    fn go(&mut self, ui: &mut Ui, stage: Stage) {
        self.stage = stage;
        self.enter.fresh = false;
        ui.ctx.set_focus(None);
        ui.ctx.request_repaint();
    }

    /// Moves the choice to the next disk that can be used.
    fn choose_next(&mut self, back: bool) {
        let usable = |i: &usize| ops::unusable(&self.disks[*i]).is_none();
        let n = self.disks.len();
        let next = match (self.chosen, back) {
            (Some(i), true) => (0..i.min(n)).rev().find(usable),
            (Some(i), false) => (i + 1..n).find(usable),
            (None, _) => (0..n).find(usable),
        };
        self.chosen = next.or(self.chosen);
    }

    fn start(&mut self, ui: &mut Ui, disk: Disk) {
        log(&format!("installing on {}", disk.name));
        self.failure = None;
        let (send, news) = channel();
        let (agreed, system) = (disk.clone(), self.system);
        let work = move || {
            let wake = waker();
            let mut progress = |step: &str, percent: u32| {
                log(&format!("{percent}% {step}"));
                _ = send.send(News::Step(step.to_owned(), percent));
                wake.wake();
            };
            let end = if ops::is_same(&agreed, &rt::disks()) {
                ops::install(&agreed.name, system, &mut progress)
            } else {
                Err("the disk is not the one that was chosen any more".to_owned())
            };
            match &end {
                Ok(()) => log(&format!("installed on {}", agreed.name)),
                Err(e) => log(&format!("failed: {e}")),
            }
            _ = send.send(News::End(end));
            wake.wake();
        };
        match std::thread::Builder::new().stack_size(2 << 20).spawn(work) {
            Ok(_) => self.go(ui, Stage::Work { disk, step: String::new(), percent: 0, news }),
            Err(e) => {
                log(&format!("failed: {e}"));
                self.failure = Some(Failure { disk: disk.name, text: e.to_string(), changed: false });
                self.go(ui, Stage::Choose);
            }
        }
    }

    /// Takes the news of the thread that installs.
    fn hear(&mut self, ui: &mut Ui) {
        let Stage::Work { disk, step, percent, news } = &mut self.stage else { return };
        let end = loop {
            match news.try_recv() {
                Ok(News::Step(s, p)) => (*step, *percent) = (s, p),
                Ok(News::End(end)) => break end,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => break Err("the installation stopped unexpectedly".to_owned()),
            }
        };
        let (disk, changed) = (disk.clone(), *percent >= WRITES_FROM);
        match end {
            Ok(()) => self.go(ui, Stage::Done(disk)),
            Err(text) => {
                self.failure = Some(Failure { disk: disk.name, text, changed });
                self.look();
                self.go(ui, Stage::Choose);
            }
        }
    }

    fn cancel(&mut self, ui: &mut Ui) {
        if let Stage::Agree(d) = &self.stage {
            log(&format!("cancelled; nothing was written to {}", d.name));
            self.go(ui, Stage::Choose);
        }
    }

    // ---- the screens

    fn choose(&mut self, ui: &mut Ui) {
        if self.boot {
            // The installed system starts in this language, too.
            let mut thai = usize::from(rt::config_get(abi::config::LANGUAGE) == 1);
            if ui.add(Segmented::new(&mut thai, &["English", "ไทย"]).fit()).changed {
                _ = rt::settings::set("language", thai as i64);
            }
        }
        ui.heading(tr("Choose the disk to install on"));
        ui.secondary(tr("The whole disk is used: a boot partition and /home. The installed disk starts with UEFI firmware."));
        if let Some(f) = &self.failure {
            let what = tr("Ochre-OS was not installed on {disk}").replace("{disk}", &f.disk);
            let then = if f.changed {
                tr("The disk has been changed and does not start. Install again, or choose another disk.")
            } else {
                tr("Nothing was written to the disk.")
            };
            Banner::error(what).text(format!("{}. {then}", sentence(tr(&f.text)))).show(ui);
        }
        if self.disks.is_empty() {
            let again = Banner::warning(tr("No disk found")).text(tr("Connect a disk of at least 386 MiB, then look again.")).action(tr("Look again")).show(ui);
            if again {
                self.look();
            }
            return;
        }
        let mut open = None;
        for (i, d) in self.disks.iter().enumerate() {
            let r = disk_row(ui, d, Some(self.chosen == Some(i)));
            if ops::unusable(d).is_none() {
                if r.clicked {
                    self.chosen = Some(i);
                    ui.ctx.request_repaint();
                }
                if r.double_clicked {
                    open = Some(d.clone());
                }
            }
        }
        if self.selected().is_none() {
            Banner::info(tr("None of these disks can be used")).text(tr("Connect another disk, then look again.")).show(ui);
        }
        ui.heading(tr("Choose what to install"));
        let mut text = usize::from(self.system == System::Text);
        if ui.add(Segmented::new(&mut text, &[tr("With the desktop"), tr("Text only")]).fit()).changed {
            self.choose_system([System::Desktop, System::Text][text]);
        }
        ui.secondary(self.about_system());
        if let Some(d) = open {
            self.go(ui, Stage::Agree(d));
        }
    }

    fn choose_system(&mut self, system: System) {
        self.system = system;
        log(&format!("system: {}", system.image()));
    }

    fn about_system(&self) -> &'static str {
        match self.system {
            System::Desktop => tr("The whole system, with windows and apps."),
            System::Text => tr("Only terminals and their tools, much smaller. The command 'admin desktop install' adds the desktop later."),
        }
    }

    fn page(&mut self, ui: &mut Ui) {
        match &self.stage {
            Stage::Choose => self.choose(ui),
            Stage::Agree(d) => {
                ui.heading(tr("Erase everything on {disk}?").replace("{disk}", &d.name));
                disk_row(ui, d, None);
                Banner::error(tr("All files on this disk will be lost"))
                    .icon(icons::WARNING)
                    .text(tr("Ochre-OS is then installed on it. This cannot be undone."))
                    .show(ui);
                ui.secondary(self.about_system());
                ui.secondary(tr("Other disks stay as they are."));
            }
            Stage::Work { disk, step, percent, .. } => {
                ui.heading(tr("Installing on {disk}").replace("{disk}", &disk.name));
                ui.add(Progress::new(tr("Installing"), *percent as f32 / 100.0).height(10.0));
                let step = step_text(step);
                ui.label(format!("{percent} %  ·  {step}"));
                ui.secondary(tr("Leave the computer on and the disk connected until this is done."));
            }
            Stage::Done(d) => {
                ui.heading(tr("Ochre-OS is installed on {disk}").replace("{disk}", &d.name));
                Banner::success(tr("The files were copied and checked")).text(tr("Remove the installation medium, then restart.")).show(ui);
            }
        }
    }

    fn foot(&mut self, ui: &mut Ui) {
        let leave = if self.boot { tr("Continue to desktop") } else { tr("Close") };
        match &self.stage {
            Stage::Choose => {
                let chosen = self.selected().cloned();
                let on = chosen.is_some();
                let cancel = ui.button(if self.boot { tr("Try without installing") } else { tr("Cancel") }).clicked;
                let next = ui.enabled(on, |ui| ui.add(Button::new(tr("Continue")).prominent().min_width(110.0))).clicked;
                if cancel {
                    self.leave(ui);
                } else if let Some(d) = chosen.filter(|_| next || self.pressed_enter(ui)) {
                    self.go(ui, Stage::Agree(d));
                }
            }
            Stage::Agree(d) => {
                let d = d.clone();
                let danger = ui.ctx.theme.danger;
                let label = tr("Erase {disk} and install").replace("{disk}", &d.name);
                let back = ui.button(tr("Back")).clicked;
                let yes = ui.add(Button::new(label).tinted(danger)).clicked;
                if back {
                    self.cancel(ui);
                } else if yes || self.pressed_enter(ui) {
                    self.start(ui, d);
                }
            }
            Stage::Work { .. } => {}
            Stage::Done(_) => {
                let close = ui.button(leave).clicked;
                let restart = ui.add(Button::new(tr("Restart")).icon(icons::REFRESH).prominent()).clicked;
                if close {
                    self.leave(ui);
                } else if restart || self.pressed_enter(ui) {
                    _ = rt::reboot();
                }
            }
        }
    }

    /// A new press of Enter that no button with the focus took.
    fn pressed_enter(&mut self, ui: &mut Ui) -> bool {
        ui.ctx.focus().is_none() && self.enter.fresh && ui.ctx.input.take_key(Key::Enter)
    }

    fn leave(&mut self, ui: &mut Ui) {
        if self.close_requested(ui.ctx) {
            ui.ctx.command(alovira::Command::Close);
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        match self.stage {
            Stage::Choose => {
                for (key, back) in [(Key::Up, true), (Key::Down, false)] {
                    if ui.ctx.input.take_key(key) {
                        self.choose_next(back);
                    }
                }
                for (key, system) in [(Key::Left, System::Desktop), (Key::Right, System::Text)] {
                    if ui.ctx.focus().is_none() && ui.ctx.input.take_key(key) {
                        self.choose_system(system);
                    }
                }
                if ui.ctx.input.take_shortcut('r') {
                    self.look();
                }
                if ui.ctx.take_escape() {
                    self.leave(ui);
                }
            }
            Stage::Agree(_) if ui.ctx.take_escape() => self.cancel(ui),
            _ => {}
        }
    }
}

impl Program for Installer {
    fn header(&mut self, ui: &mut Ui) {
        if matches!(self.stage, Stage::Choose) && ui.icon_button(icons::REFRESH).tooltip(ui, tr("Look for disks again")).clicked {
            self.look();
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui);
        self.keys(ui);
        let all = ui.area();
        let width = (all.width() - 2.0 * PADDING).min(kit::PAGE);
        let x = (all.center().x - 0.5 * width).round();
        let id = ui.id();
        let step = match self.stage {
            Stage::Choose => 0,
            Stage::Agree(_) => 1,
            Stage::Work { .. } => 2,
            Stage::Done(_) => 4,
        };
        let above = rect(all.min.x, all.min.y, all.width(), all.height() - FOOT);
        ui.at(id.with("page"), above, |ui| {
            Scroll::vertical().id(("page", step)).show(ui, |ui| {
                let side = x - all.min.x;
                ui.padded(Insets { left: side, top: PADDING, right: side, bottom: PADDING }, |ui| {
                    ui.spacing = 16.0;
                    ui.steps(&[tr("Disk"), tr("Erase"), tr("Install"), tr("Restart")], step);
                    self.page(ui);
                });
            });
        });
        ui.at(id.with("foot"), rect(x, all.max.y - FOOT, width, FOOT - 16.0), |ui| ui.row_right(|ui| self.foot(ui)));
    }

    fn system_event(&mut self, _: &mut Context, e: &abi::Event) -> bool {
        self.enter.see(e);
        false
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        match &self.stage {
            // A disk that is half written starts nothing.
            Stage::Work { .. } => return false,
            Stage::Done(_) => {}
            Stage::Agree(d) => {
                log(&format!("cancelled; nothing was written to {}", d.name));
                log("closed without installing");
            }
            Stage::Choose => log("closed without installing"),
        }
        true
    }
}

/// What the log and `--list` say about a disk.
fn state(d: &Disk) -> String {
    ops::unusable(d).map_or_else(|| "ready".into(), |why| why.to_string())
}

/// Why a disk cannot be used, in the language of the user.
fn why(r: Refusal) -> String {
    match r {
        Refusal::Running => tr("Cannot be used: it holds the running system").into(),
        Refusal::InUse => tr("Cannot be used: a volume on it is in use").into(),
        Refusal::TooSmall(_) => tr("Cannot be used: it has less than {size}").replace("{size}", &ops::size(gpt::min_disk_bytes())),
    }
}

/// A step of the work in the language of the user. Files keep their names.
fn step_text(step: &str) -> String {
    match step.strip_prefix("Copying ") {
        Some(file) => format!("{} {file}", tr("Copying")),
        None => tr(step).into(),
    }
}

/// The text with a large letter at the start, for errors that are the end of a line in the log.
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A disk with its name, what it is, its size and whether it can be used. `chosen` is `None` where
/// there is nothing to choose.
fn disk_row(ui: &mut Ui, d: &Disk, chosen: Option<bool>) -> Response {
    let refusal = ops::unusable(d);
    let on = chosen == Some(true);
    let kind = if d.has(abi::disk::REMOVABLE) { tr("Removable disk") } else { tr("Disk") };
    let name = if d.model.is_empty() { d.name.clone() } else { format!("{}  ·  {}", d.name, d.model) };
    let detail = match refusal {
        Some(r) => why(r),
        None if chosen.is_some() => format!("{kind}  ·  {}", tr("Can be used")),
        None => kind.into(),
    };
    let width = ui.available_width();
    let theme = &ui.ctx.theme;
    let (strong, body) = (TextStyle::new(theme.body_size + 1.0).weight(Weight::Semibold), theme.body());
    let (accent, warning) = (theme.accent, theme.warning);
    let size = ui.layout_text(&ops::size(d.bytes()), &strong, None);
    let left = if chosen.is_some() { 84.0 } else { 54.0 };
    let room = (width - left - 16.0).max(60.0);
    let title = ui.layout_text(&name, &strong, Some((room - size.size.x - 12.0).max(40.0)));
    let detail = ui.layout_text(&detail, &body, Some(room));
    let height = 24.0 + title.size.y + 2.0 + detail.size.y;
    let sense = if chosen.is_some() && refusal.is_none() { Sense::Click } else { Sense::Hover };
    let id = ui.id().with(("disk", &d.name));
    let r = ui.allocate_response(id, vec2(width, height), sense);
    let (a, s) = (r.rect, ui.surface);
    let corners = ui.ctx.theme.corners(12.0, a.size());
    let faint = if refusal.is_some() { 0.6 } else { 1.0 };
    let mut p = ui.painter();
    p.fill(a, corners, if on { accent.alpha(0.12) } else { s.fill() });
    if on {
        p.stroke(a, corners, 2.0, accent);
    } else if r.hovered && sense == Sense::Click {
        p.stroke(a, corners, 1.0, s.separator());
    }
    let mut x = a.min.x + 28.0;
    let y = a.center().y;
    if chosen.is_some() {
        let dot = Rect::from_center_size(vec2(x - 4.0, y), Vec2::splat(18.0));
        if refusal.is_none() {
            p.stroke(dot, Corners::Capsule, if on { 5.5 } else { 1.5 }, if on { accent } else { s.tertiary() });
        }
        x += 30.0;
    }
    let (icon, ink) = match refusal {
        Some(_) => (icons::WARNING, warning),
        None if d.has(abi::disk::REMOVABLE) => (icons::USB_DRIVE, s.text()),
        None => (icons::DRIVE, s.text()),
    };
    p.icon(vec2(x, y), 24.0, icon, ink);
    let at = vec2(a.min.x + left, a.min.y + 12.0);
    p.text(at, &title, s.text().fade(faint));
    p.text(vec2(a.max.x - 16.0 - size.size.x, at.y), &size, s.text().fade(faint));
    p.text(vec2(at.x, at.y + title.size.y + 2.0), &detail, s.secondary());
    ui.describe(|| {
        let role = if chosen.is_some() { Role::Radio } else { Role::Label };
        AccessNode::new(id, role, a, format!("{name}, {}", ops::size(d.bytes()))).selected(on)
    });
    r
}

/// Command-line use; returns the exit code.
fn cli(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--list") {
        for d in rt::disks() {
            println!("{}\t{}\t{}", d.name, ops::size(d.bytes()), state(&d));
        }
        return 0;
    }
    let Some(i) = args.iter().position(|a| a == "--install") else {
        println!("usage: installer [--list | --install <disk> [--text] --yes]");
        return 2;
    };
    let Some(name) = args.get(i + 1).filter(|a| !a.starts_with("--")) else {
        println!("installer: --install needs a disk name (see --list)");
        return 2;
    };
    if !args.iter().any(|a| a == "--yes") {
        println!("installer: this erases everything on {name}; add --yes to go on");
        return 2;
    }
    let mut progress = |step: &str, percent: u32| {
        println!("{percent:3}% {step}");
        log(&format!("{percent}% {step}"));
    };
    // A system without the desktop can only install itself.
    let text = args.iter().any(|a| a == "--text") || !rt::fs::exists("/sys/system");
    match ops::install(name, if text { System::Text } else { System::Desktop }, &mut progress) {
        Ok(()) => {
            println!("installer: installed on {name}");
            log(&format!("installed on {name}"));
            0
        }
        Err(e) => {
            println!("installer: {e}");
            log(&format!("failed: {e}"));
            1
        }
    }
}

/// The installer of a system without the desktop: only the command line.
pub fn text_main() {
    std::process::exit(cli(&rt::args()));
}

pub fn main() {
    let args = rt::args();
    if args.iter().any(|a| a.starts_with("--") && a != "--boot") {
        std::process::exit(cli(&args));
    }
    let boot = args.iter().any(|a| a == "--boot") && rt::install_mode();
    if boot {
        // No desktop runs yet: apply the language and theme here.
        rt::settings::apply_all();
    }
    let screen = rt::win::screen_info();
    let width = (screen.width as i32 - 80).clamp(420, 760);
    let height = (screen.height as i32 - abi::win::BAR_H - abi::win::TITLE_H - 60).clamp(400, 600);
    let program = Installer::new(boot);
    log("ready");
    App::new("Install Ochre-OS").size(width as f32, height as f32).run_program(program);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(kind: u16, code: u32) -> abi::Event {
        abi::Event { kind, code, ..Default::default() }
    }

    fn installer(flags: [&str; 4]) -> Installer {
        let disk = |(i, f): (usize, &str)| Disk { name: format!("sd{i}"), sectors: 1 << 21, flags: f.into(), model: String::new() };
        Installer {
            disks: flags.into_iter().enumerate().map(disk).collect(),
            chosen: None,
            system: System::Desktop,
            stage: Stage::Choose,
            failure: None,
            boot: false,
            enter: Enter::default(),
        }
    }

    #[test]
    fn a_held_enter_does_not_agree() {
        let mut e = Enter::default();
        e.see(&press(ev::KEY_DOWN, abi::key::ENTER));
        assert!(e.fresh);
        // The question opens, and the key repeats.
        e.fresh = false;
        e.see(&press(ev::KEY_DOWN, abi::key::ENTER));
        assert!(!e.fresh);
        e.see(&press(ev::KEY_UP, abi::key::ENTER));
        assert!(!e.fresh);
        e.see(&press(ev::KEY_DOWN, abi::key::ENTER));
        assert!(e.fresh);
    }

    #[test]
    fn keys_only_reach_disks_that_can_be_used() {
        let (free, busy) = ("", &*abi::disk::MOUNTED.to_string());
        let mut a = installer([busy, free, busy, free]);
        assert!(a.selected().is_none());
        a.choose_next(false);
        assert_eq!(a.chosen, Some(1));
        a.choose_next(false);
        assert_eq!(a.chosen, Some(3));
        a.choose_next(false);
        assert_eq!(a.chosen, Some(3));
        a.choose_next(true);
        a.choose_next(true);
        assert_eq!(a.chosen, Some(1));
        // One that is in use is never taken, however it was chosen.
        a.chosen = Some(0);
        assert!(a.selected().is_none());
    }
}
