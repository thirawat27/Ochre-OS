//! Repair & Recovery: what the automatic disk check did at startup, disk check and repair of /home
//! and /usb, system file verification against /sys/manifest.txt, resetting settings, restoring the
//! standard home folders, clearing temporary files and the crash reports in /home/logs.
//!
//! Started by init instead of the desktop when the system boots with the "recovery" menu entry
//! (`recovery --boot`); then it can restart normally or continue to the desktop (exit code 0). It
//! needs neither the desktop nor settings nor a home folder. `recovery <page>` opens a page
//! directly (startup, disk, system, reset, crashes). `recovery --crash-test` crashes on purpose
//! (to test crash reports).

mod ops;

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use alovira::prelude::*;
use alovira::{abi, files, icons, kit, waker};

use ops::{FileState, VolumeReport};

const STARTUP: usize = 0;
const DISK: usize = 1;
const SYSTEM: usize = 2;
const RESET: usize = 3;
const CRASHES: usize = 4;
/// The pages: their names as arguments, icons and titles.
const PAGES: [(&str, Icon, &str); 5] = [
    ("startup", icons::LIFEBUOY, "Startup repair"),
    ("disk", icons::DRIVE, "Check disk"),
    ("system", icons::SHIELD_CHECK, "System files"),
    ("reset", icons::ROTATE_LEFT, "Reset & clean up"),
    ("crashes", icons::WARNING, "Crash reports"),
];

/// Height of a row in a list of findings, and how many are seen at once.
const ROW: f32 = 30.0;
const ROWS: usize = 9;
/// What is shown of a crash report. The kernel writes a few kilobytes.
const MOST_REPORT: usize = 64 << 10;

/// What a thread of work brings back.
enum News {
    Part(f32),
    Disk(VolumeReport),
    System(ops::SysCheck),
    /// A line for the page "Reset & clean up", and whether it is good.
    Said(String, bool),
}

/// Work that runs now.
struct Work {
    page: usize,
    text: &'static str,
    part: Option<f32>,
    /// It changes a disk, so the program stays until it is done.
    writes: bool,
    news: Receiver<News>,
}

/// A question that comes before something is changed.
#[derive(Clone, PartialEq)]
enum Ask {
    Repair(String),
    Settings,
    Crashes,
    /// Back to the state after the installation.
    Everything,
}

struct Recovery {
    boot: bool,
    page: usize,
    startup: Vec<VolumeReport>,
    volumes: Vec<ops::Volume>,
    volume: usize,
    save_lost: bool,
    disk: Option<VolumeReport>,
    system: Option<ops::SysCheck>,
    temp: (usize, u64),
    /// For a reset of the whole system.
    password: String,
    said: Option<(String, bool)>,
    crashes: Vec<ops::CrashReport>,
    crash: usize,
    crash_text: String,
    work: Option<Work>,
    /// The last question, which is still seen while it goes away.
    ask: Option<Ask>,
    asking: bool,
}

impl Recovery {
    fn new(boot: bool, page: usize) -> Self {
        let mut a = Self {
            boot,
            page,
            startup: Vec::new(),
            volumes: ops::disk_volumes(),
            volume: 0,
            save_lost: true,
            disk: None,
            system: None,
            temp: (0, 0),
            password: String::new(),
            said: None,
            crashes: Vec::new(),
            crash: 0,
            crash_text: String::new(),
            work: None,
            ask: None,
            asking: false,
        };
        a.enter();
        a
    }

    /// Reads what the page shows.
    fn enter(&mut self) {
        match self.page {
            STARTUP => self.startup = ops::parse_reports(&rt::fs::read_to_string(ops::STARTUP_REPORT).unwrap_or_default()),
            RESET => self.temp = ops::temp_usage(),
            CRASHES => {
                self.crashes = ops::crash_reports();
                self.crash = 0;
                self.read_crash();
            }
            _ => {}
        }
    }

    fn read_crash(&mut self) {
        let text = self.crashes.get(self.crash).and_then(|r| rt::fs::read(&r.path).ok()).unwrap_or_default();
        self.crash_text = String::from_utf8_lossy(&text[..text.len().min(MOST_REPORT)]).replace('\r', "");
    }

    /// Runs work in a thread. There is only one at a time.
    fn run(&mut self, text: &'static str, writes: bool, work: impl FnOnce(&dyn Fn(f32)) -> News + Send + 'static) {
        if self.work.is_some() {
            return;
        }
        let (send, news) = channel();
        let job = move || {
            let wake = waker();
            let end = work(&|part| {
                _ = send.send(News::Part(part));
                wake.wake();
            });
            _ = send.send(end);
            wake.wake();
        };
        match std::thread::Builder::new().stack_size(1 << 20).spawn(job) {
            Ok(_) => self.work = Some(Work { page: self.page, text, part: None, writes, news }),
            Err(e) => self.said = Some((e.to_string(), false)),
        }
    }

    fn hear(&mut self) {
        while let Some(w) = &mut self.work {
            match w.news.try_recv() {
                Ok(News::Part(p)) => {
                    w.part = Some(p);
                    continue;
                }
                Ok(News::Disk(r)) => self.disk = Some(r),
                Ok(News::System(r)) => self.system = Some(r),
                Ok(News::Said(text, good)) => {
                    self.said = Some((text, good));
                    self.temp = ops::temp_usage();
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.work = None;
        }
    }

    fn check(&mut self, repair: bool) {
        let Some(mount) = self.volumes.get(self.volume).filter(|v| v.checkable()).map(|v| v.mount.clone()) else { return };
        let save_lost = self.save_lost;
        self.disk = None;
        self.run(if repair { "Repairing the disk…" } else { "Checking the disk…" }, repair, move |_| {
            News::Disk(ops::check_volume(&mount, repair, save_lost))
        });
    }

    fn question(&mut self, ask: Ask) {
        self.ask = Some(ask);
        self.asking = true;
    }

    fn questions(&mut self, ui: &mut Ui) {
        let Some(ask) = self.ask.clone() else { return };
        let (title, text, yes) = match &ask {
            Ask::Repair(mount) => (format!("{} {mount}?", tr("Repair the disk")), tr("Close open files on it first."), tr("Repair")),
            Ask::Settings => (
                tr("Reset settings").into(),
                tr("All settings except the language go back to their defaults. A backup of the old ones is kept."),
                tr("Reset settings"),
            ),
            Ask::Crashes => (tr("Crash reports").into(), tr("Delete all crash reports?"), tr("Delete all")),
            Ask::Everything => (
                tr("Delete everything and start again?").into(),
                tr("Every file, app, account and setting in /home is deleted for good. This cannot be undone. The computer restarts now."),
                tr("Delete everything"),
            ),
        };
        if ui.alert(&mut self.asking, &title, text, &[tr("Cancel"), yes]) != Some(1) {
            return;
        }
        match ask {
            Ask::Repair(_) => self.check(true),
            Ask::Settings => {
                self.said = Some(match ops::reset_settings() {
                    Ok(b) if b.is_empty() => (tr("Settings reset to their defaults.").into(), true),
                    Ok(b) => (format!("{} {} {b}", tr("Settings reset to their defaults."), tr("Backup:")), true),
                    Err(e) => (format!("{}: {}", tr("Cannot reset the settings"), reason(e)), false),
                });
            }
            Ask::Crashes => {
                ops::delete_crash_reports();
                self.enter();
            }
            Ask::Everything => {
                let asked = rt::user::reset_system(&std::mem::take(&mut self.password));
                // Only a refusal comes back from the restart.
                let e = asked.err().unwrap_or_else(rt::reboot);
                let why = match -e {
                    abi::err::EACCES => tr("the password is wrong").into(),
                    abi::err::EPERM => tr("only an administrator can do this, and /home has to be an ext4 disk").into(),
                    _ => reason(e),
                };
                self.said = Some((format!("{}: {why}", tr("Cannot reset the system")), false));
            }
        }
    }

    /// The work of this page, if there is some.
    fn busy(&self, ui: &mut Ui) -> bool {
        let Some(w) = self.work.as_ref().filter(|w| w.page == self.page) else { return false };
        ui.card(|ui| {
            ui.row(|ui| {
                ui.spinner();
                ui.label(tr(w.text));
            });
            if let Some(p) = w.part {
                ui.progress(p);
            }
            if w.writes {
                ui.caption(tr("Leave the computer on until this is done."));
            }
        });
        true
    }

    // ---- the pages

    fn startup_page(&mut self, ui: &mut Ui) {
        if self.boot {
            ui.card(|ui| {
                ui.strong(tr("Ochre started in recovery mode"));
                ui.secondary(tr("The desktop was not started. Repair what you need, then restart."));
                ui.space(4.0);
                ui.flow(2, |ui, i| match i {
                    0 => {
                        if ui.add(Button::new(tr("Restart normally")).icon(icons::REFRESH).prominent()).clicked && !self.writes() {
                            _ = rt::reboot();
                        }
                    }
                    _ => {
                        if ui.button(tr("Continue to desktop")).clicked && !self.writes() {
                            ui.ctx.command(alovira::Command::Close);
                        }
                    }
                });
            });
        } else {
            ui.secondary(tr("To start in recovery mode, choose \"recovery\" in the boot menu."));
        }
        ui.section(tr("Automatic disk check at startup"), |ui| {
            let ext4 = self.volumes.iter().any(|v| v.mount == "/home" && v.kind == "ext4");
            ui.label(tr(startup_note(&self.startup, ext4)));
            for (i, v) in self.startup.iter().enumerate() {
                ui.separator();
                let bad = v.error.is_some() || v.fixed() < v.problems();
                line(ui, if bad { Mood::Bad } else { Mood::Good }, &v.mount, &volume_summary(v));
                findings(ui, ("startup", i), &v.issues);
            }
        });
    }

    fn disk_page(&mut self, ui: &mut Ui) {
        if self.volumes.is_empty() {
            Banner::info(tr("No disk to check")).text(tr("Connect a disk (/home or a USB drive).")).show(ui);
            if ui.add(Button::new(tr("Look again")).icon(icons::REFRESH)).clicked {
                self.volumes = ops::disk_volumes();
            }
            return;
        }
        let free = self.work.is_none();
        ui.card(|ui| {
            let names: Vec<&str> = self.volumes.iter().map(|v| v.mount.as_str()).collect();
            let before = self.volume;
            ui.enabled(free, |ui| {
                if names.len() > 3 {
                    ui.combo(tr("Disk"), &mut self.volume, &names);
                } else {
                    ui.segmented(&mut self.volume, &names);
                }
            });
            if before != self.volume {
                // A result belongs to the disk that was checked.
                self.disk = None;
            }
            let v = &self.volumes[self.volume.min(self.volumes.len() - 1)];
            let mut about = format!("{}  ·  {}", v.source, v.kind);
            if v.kind == "ext4" {
                about = format!("{about}  ·  {}", tr("lost files are moved to lost+found"));
            } else if !v.checkable() {
                about = format!("{about}  ·  {}", tr("checking is available for FAT, exFAT and ext4 disks only"));
            }
            ui.secondary(about);
            let (can, mount) = (free && v.checkable(), v.mount.clone());
            if v.kind.starts_with("fat") {
                ui.enabled(free, |ui| ui.checkbox(tr("Save lost data in FOUND.000"), &mut self.save_lost));
            }
            // The one that changes nothing is the suggested one.
            let mut clicked = None;
            ui.enabled(can, |ui| {
                ui.row(|ui| {
                    if ui.add(Button::new(tr("Check")).icon(icons::SEARCH).prominent()).clicked {
                        clicked = Some(false);
                    }
                    if ui.add(Button::new(tr("Repair")).icon(icons::WRENCH)).clicked {
                        clicked = Some(true);
                    }
                });
            });
            match clicked {
                Some(false) => self.check(false),
                Some(true) => self.question(Ask::Repair(mount)),
                None => {}
            }
        });
        if self.busy(ui) {
            return;
        }
        ui.section(tr("Result"), |ui| {
            let Some(r) = &self.disk else {
                ui.secondary(tr("Check finds problems without changing anything. Repair fixes them."));
                return;
            };
            let (text, bad) = disk_verdict(r);
            let mut about = String::new();
            if r.error.is_none() {
                let lost = if r.field("fs") == "ext4" { "moved to lost+found" } else { "lost clusters" };
                let free = files::size(r.num("free").saturating_mul(r.num("cluster_size")));
                about = format!(
                    "{} {}  ·  {} {}  ·  {free} {}  ·  {} {}",
                    r.num("files"),
                    tr("files"),
                    r.num("dirs"),
                    tr("folders"),
                    tr("free"),
                    r.num("lost"),
                    tr(lost)
                );
            }
            line(ui, if bad { Mood::Bad } else { Mood::Good }, &text, &about);
            findings(ui, "disk", &r.issues);
        });
    }

    fn system_page(&mut self, ui: &mut Ui) {
        ui.secondary(tr("Compares every system file with the SHA-256 checksums in /sys/manifest.txt."));
        let button = Button::new(tr("Verify system files")).icon(icons::SEARCH).prominent();
        if ui.enabled(self.work.is_none(), |ui| ui.row(|ui| ui.add(button)).inner).clicked {
            self.system = None;
            self.run("Verifying system files…", false, |part| News::System(ops::verify_system(part)));
        }
        if !self.busy(ui) {
            ui.section(tr("Result"), |ui| match &self.system {
                None => _ = ui.secondary(tr("Not verified yet.")),
                Some(s) if s.no_manifest => line(ui, Mood::Bad, tr("The manifest /sys/manifest.txt is missing."), ""),
                Some(s) => {
                    let bad = s.problems.iter().filter(|p| p.0 != FileState::Unexpected).count();
                    let text = if bad > 0 { format!("{bad} {}", tr("system files are damaged or missing")) } else { tr("All system files are intact").into() };
                    let about = format!(
                        "{} {} ({})  ·  {} {}  ·  {} ms  ·  {}",
                        s.checked,
                        tr("files checked"),
                        files::size(s.bytes),
                        s.ok,
                        tr("intact"),
                        s.ms,
                        s.system
                    );
                    line(ui, if bad > 0 { Mood::Bad } else { Mood::Good }, &text, &about);
                    rows(ui, "system", s.problems.len(), |i| {
                        let (state, path) = &s.problems[i];
                        let (mood, word) = match state {
                            FileState::Modified => (Mood::Bad, "Changed"),
                            FileState::Missing => (Mood::Bad, "Missing"),
                            FileState::Unexpected => (Mood::Note, "Not in manifest"),
                        };
                        (mood, path.clone(), tr(word))
                    });
                }
            });
        }
        ui.section(tr("How to fix damaged system files"), |ui| {
            ui.secondary(tr(
                "System files live in the read-only boot image, so they cannot be repaired here. Rebuild the image (ochre build) or write it to the boot disk again. Your files in /home are not affected. If only your settings cause problems, use Reset & clean up.",
            ));
        });
    }

    fn reset_page(&mut self, ui: &mut Ui) {
        if let Some((text, good)) = &self.said {
            let b = if *good { Banner::success(text.as_str()) } else { Banner::error(text.as_str()) };
            b.show(ui);
        }
        self.busy(ui);
        let free = self.work.is_none();
        let act = |ui: &mut Ui, title: &str, text: &str, button: &str| {
            ui.section(title, |ui| {
                ui.secondary(text);
                ui.enabled(free, |ui| ui.row(|ui| ui.button(button)).inner).clicked
            })
            .inner
        };
        let backup = tr("Everything in Settings except the language goes back to its default. A backup is saved as /home/settings.ini.bak.");
        if act(ui, tr("Reset settings"), backup, tr("Reset settings…")) {
            self.question(Ask::Settings);
        }
        let folders = tr("Creates Documents, Pictures, Music and apps in /home if they are missing.");
        if act(ui, tr("Restore the standard folders"), folders, tr("Restore folders")) {
            self.said = Some(match ops::restore_folders() {
                Ok(v) if v.is_empty() => (tr("All standard folders are present.").into(), true),
                Ok(v) => (format!("{} {}", tr("Created:"), v.join(", ")), true),
                Err(e) => (format!("{}: {}", tr("Cannot restore the folders"), reason(e)), false),
            });
        }
        let temp = format!("{} /tmp: {} ({})", tr("Removes the contents of"), self.temp.0, files::size(self.temp.1));
        if act(ui, tr("Clear temporary files"), &temp, tr("Clear")) {
            self.said = None;
            self.run("Removing temporary files…", false, |_| {
                let (n, bytes, failed) = ops::clear_temp();
                let mut s = format!("{} {n} ({})", tr("Removed temporary items:"), files::size(bytes));
                if failed > 0 {
                    s.push_str(&format!(", {failed} {}", tr("could not be removed")));
                }
                News::Said(s, failed == 0)
            });
        }
        let mut everything = false;
        ui.section(tr("Reset Ochre OS"), |ui| {
            ui.secondary(tr(
                "Makes the system as if it had just been installed: all files, apps, accounts and settings in /home are deleted. Only the language stays. Copy what you want to keep to another disk before.",
            ));
            ui.enabled(free, |ui| {
                if rt::user::uid() != rt::user::ROOT {
                    let r = ui.add(TextField::new(tr("Your password (empty if you have none)"), &mut self.password).password().max_length(abi::user::MAX_PASSWORD));
                    everything = r.submitted(ui);
                }
                everything |= ui.row(|ui| ui.add(Button::new(tr("Delete everything and restart…")).icon(icons::WARNING))).inner.clicked;
            });
        });
        if everything {
            self.question(Ask::Everything);
        }
    }

    fn crashes_page(&mut self, ui: &mut Ui) {
        if self.crashes.is_empty() {
            Banner::success(tr("No app has crashed.")).text(tr("When an app crashes, a report is saved in /home/logs.")).show(ui);
            return;
        }
        ui.secondary(format!("{}: {} ({})", tr("Crash reports"), self.crashes.len(), tr("the newest 20 are kept")));
        let names: Vec<String> = self.crashes.iter().map(|r| format!("{}  ·  {}", r.when, r.app)).collect();
        let before = self.crash;
        ui.card(|ui| {
            let list: Vec<(Icon, &str)> = names.iter().map(|n| (icons::DOCUMENT_ALERT, n.as_str())).collect();
            let height = (list.len() as f32 * (ui.ctx.theme.control_height + 4.0)).min(190.0);
            Scroll::vertical().id("crashes").height(height).show(ui, |ui| ui.nav_list(&mut self.crash, &list));
        });
        if before != self.crash {
            self.read_crash();
        }
        let Some(r) = self.crashes.get(self.crash) else { return };
        let path = r.path.clone();
        ui.section(r.app.as_str(), |ui| {
            if !r.reason.is_empty() {
                ui.label(r.reason.as_str());
            }
            let width = ui.available_width();
            ui.add(TextField::new(tr("Crash report"), &mut self.crash_text).rows(9).width(width).read_only());
            ui.caption(path.as_str());
        });
        let mut delete = false;
        ui.flow(3, |ui, i| match i {
            0 => {
                if ui.button(tr("Open with Notepad")).clicked && rt::proc::spawn("notepad", &[&path]).is_err() {
                    ui.toast(tr("Notepad cannot be started"));
                }
            }
            1 => {
                if ui.button(tr("Copy")).clicked {
                    ui.ctx.copy_text(self.crash_text.as_str());
                    ui.toast(tr("Copied"));
                }
            }
            _ => delete = ui.button(tr("Delete all")).clicked,
        });
        if delete {
            self.question(Ask::Crashes);
        }
    }

    /// Whether a disk is being changed.
    fn writes(&self) -> bool {
        self.work.as_ref().is_some_and(|w| w.writes)
    }

    fn rows() -> [(Icon, &'static str); 5] {
        PAGES.map(|(_, icon, title)| (icon, tr(title)))
    }
}

impl Program for Recovery {
    fn header(&mut self, ui: &mut Ui) {
        let before = self.page;
        kit::sections_menu(ui, &mut self.page, &Self::rows());
        if before != self.page {
            self.said = None;
            self.enter();
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear();
        let mut page = self.page;
        for i in 0..PAGES.len() {
            if !self.asking && ui.ctx.input.take_shortcut(char::from(b'1' + i as u8)) {
                page = i;
            }
        }
        kit::sections(ui, &mut page, &Self::rows(), |ui, _| {
            let (key, _, title) = PAGES[self.page];
            kit::page(ui, key, tr(title), |ui| match self.page {
                STARTUP => self.startup_page(ui),
                DISK => self.disk_page(ui),
                SYSTEM => self.system_page(ui),
                RESET => self.reset_page(ui),
                _ => self.crashes_page(ui),
            });
        });
        if page != self.page {
            self.page = page;
            self.said = None;
            self.enter();
            ui.ctx.request_repaint();
        }
        self.questions(ui);
    }

    fn close_requested(&mut self, _: &mut Context) -> bool {
        // A repair that stops halfway leaves the disk worse than it was.
        !self.writes()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Good,
    Bad,
    Note,
}

impl Mood {
    fn look(self, ui: &Ui) -> (Icon, Color) {
        match self {
            Mood::Good => (icons::CIRCLE_CHECK, ui.ctx.theme.success),
            Mood::Bad => (icons::WARNING, ui.ctx.theme.warning),
            Mood::Note => (icons::INFO, ui.ctx.theme.info),
        }
    }
}

/// A result: an icon, what it is, and more about it below.
fn line(ui: &mut Ui, mood: Mood, title: &str, about: &str) {
    let (icon, color) = mood.look(ui);
    let r = ui.padded(Insets { left: 30.0, ..Insets::default() }, |ui| {
        ui.spacing = 2.0;
        ui.strong(title);
        if !about.is_empty() {
            ui.secondary(about);
        }
    });
    ui.painter().icon(vec2(r.rect.min.x + 10.0, r.rect.min.y + 9.0), 19.0, icon, color);
}

/// A list of its own that scrolls: there can be thousands of findings.
fn rows(ui: &mut Ui, key: impl std::hash::Hash, count: usize, row: impl Fn(usize) -> (Mood, String, &'static str)) {
    if count == 0 {
        return;
    }
    ui.column(ui.available_width(), |ui| {
        ui.spacing = 0.0;
        Scroll::vertical().id(key).height(count.min(ROWS) as f32 * ROW).show_rows(ui, ROW, count, |ui, seen| {
            for i in seen {
                let (mood, text, word) = row(i);
                let (icon, color) = mood.look(ui);
                let width = ui.available_width();
                let id = ui.id().with(("row", i));
                let r = ui.allocate_response(id, vec2(width, ROW), Sense::Hover);
                let (a, s, body) = (r.rect, ui.surface, ui.ctx.theme.body());
                let word = ui.layout_text(word, &ui.ctx.theme.caption(), None);
                let room = (width - 30.0 - word.size.x - 20.0).max(40.0);
                let words = ui.layout_text(&text, &body.max_lines(1), Some(room));
                let mut p = ui.painter();
                p.icon(vec2(a.min.x + 10.0, a.center().y), 16.0, icon, color);
                p.text(vec2(a.min.x + 30.0, a.center().y - 0.5 * words.size.y), &words, s.text());
                p.text(vec2(a.max.x - word.size.x - 8.0, a.center().y - 0.5 * word.size.y), &word, s.secondary());
                r.tooltip(ui, &text);
            }
        });
    });
}

fn findings(ui: &mut Ui, key: impl std::hash::Hash, issues: &[ops::Issue]) {
    rows(ui, key, issues.len(), |i| {
        let i = &issues[i];
        let text = format!("{}: {} ({})", tr(ops::kind_label(&i.kind)), i.path, i.detail);
        if i.fixed { (Mood::Good, text, tr("Repaired")) } else { (Mood::Bad, text, tr("Found")) }
    });
}

/// What the page of the start says about the disks.
fn startup_note(all: &[VolumeReport], home_is_ext4: bool) -> &'static str {
    let any = |reasons: &[&str]| all.iter().any(|v| reasons.contains(&v.reason.as_str()));
    if all.is_empty() && home_is_ext4 {
        "/home is ext4: it is checked at startup when it was not shut down cleanly or had errors. It was fine this time."
    } else if all.is_empty() {
        "No disk was checked at startup (no /home disk)."
    } else if any(&["errors", "checksum", "mount-failed"]) {
        "Errors were found on a disk; it was checked and repaired before use."
    } else if any(&["unclean", "journal"]) {
        "A disk was not shut down cleanly (power loss or crash) and was checked and repaired."
    } else {
        "The disks were shut down cleanly."
    }
}

/// One line for a volume that was checked at the start.
fn volume_summary(v: &VolumeReport) -> String {
    if let Some(e) = &v.error {
        return format!("{} ({e})", tr("The check failed"));
    }
    let why = tr(match v.reason.as_str() {
        "unclean" => "not shut down cleanly",
        "errors" => "errors were recorded",
        "journal" => "after journal recovery",
        "checksum" => "checksum errors",
        "mount-failed" => "could not be mounted",
        "user" => "checked by you",
        _ => "routine check",
    });
    let what = if v.problems() == 0 {
        tr("no problems").into()
    } else if v.repaired() {
        format!("{} {}, {} {}", v.problems(), tr("problems"), v.fixed(), tr("repaired"))
    } else {
        format!("{} {}", v.problems(), tr("problems found"))
    };
    format!("{}  ·  {why}  ·  {what}", v.source)
}

/// What a check found, and whether something is still wrong.
fn disk_verdict(r: &VolumeReport) -> (String, bool) {
    if let Some(e) = &r.error {
        return (format!("{}: {e}", tr("The check failed")), true);
    }
    let (n, left) = (r.problems(), r.problems() - r.fixed());
    if n == 0 {
        (tr("No problems found").into(), false)
    } else if !r.repaired() {
        (format!("{n} {} — {}", tr("problems found"), tr("press Repair to fix them")), true)
    } else if left == 0 {
        (format!("{n} {}", tr("problems found and repaired")), false)
    } else {
        (format!("{n} {}, {left} {}", tr("problems"), tr("could not be repaired")), true)
    }
}

/// Why something in /home did not work.
fn reason(e: isize) -> String {
    if rt::fs::stat("/home").is_err() { tr("there is no home folder. Check the disk first.").into() } else { abi::err::name(e).into() }
}

fn page_of(name: &str) -> usize {
    PAGES.iter().position(|p| p.0 == name).unwrap_or(STARTUP)
}

pub fn main() {
    let args = rt::args();
    if args.iter().any(|a| a == "--crash-test") {
        rt::log("recovery: crashing on purpose (--crash-test)");
        // SAFETY: not safe at all, on purpose: the kernel stops the program with a page fault and
        // writes a crash report.
        unsafe { std::ptr::write_volatile(8 as *mut u32, 1) };
    }
    let boot = args.iter().any(|a| a == "--boot") && rt::recovery_mode();
    if boot {
        ops::apply_needed();
    }
    // Without the desktop it takes nearly the full screen.
    let most = if boot { (1100, 720) } else { (980, 640) };
    let s = rt::win::screen_info();
    let width = (s.width as i32 - 80).clamp(420, most.0);
    let height = (s.height as i32 - abi::win::BAR_H - abi::win::TITLE_H - 60).clamp(400, most.1);
    let page = args.iter().find(|a| !a.starts_with("--")).map_or(STARTUP, |a| page_of(a));
    let program = Recovery::new(boot, page);
    rt::log("recovery: ready");
    App::new("Repair & Recovery").size(width as f32, height as f32).run_program(program);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(lines: &str) -> VolumeReport {
        ops::parse_reports(&format!("volume\t/home\tvda2\tunclean\n{lines}")).remove(0)
    }

    #[test]
    fn verdicts_tell_what_is_left() {
        let found = "summary\tmode=check\nissue\tjournal\t0\t/\tx";
        let fixed = "summary\tmode=repair\nissue\tjournal\t1\t/\tx";
        let left = "summary\tmode=repair\nissue\tjournal\t1\t/\tx\nissue\txattr\t0\t/\tx";
        assert_eq!(
            [report(""), report(found), report(fixed), report(left), report("error\tEIO")].map(|r| disk_verdict(&r).1),
            [false, true, false, true, true]
        );
    }

    #[test]
    fn arguments_choose_the_page() {
        assert_eq!(["disk", "system", "reset", "crashes", "startup", "?"].map(page_of), [DISK, SYSTEM, RESET, CRASHES, STARTUP, STARTUP]);
    }
}
