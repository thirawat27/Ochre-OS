//! Disks: every disk that the system found, and every volume that is mounted, with a check that
//! changes nothing. Repairs are in Repair & Recovery.
//!
//! From a terminal: `disks --list`, `disks --check MOUNTPOINT`.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use abi::ev;
use alovira::prelude::*;
use alovira::{files, icons, kit, waker};

fn log(s: &str) {
    rt::log(&format!("disks: {s}"));
}

/// A volume that is mounted.
#[derive(Clone, Debug, PartialEq)]
struct Mount {
    path: String,
    /// The disk and the number of its part, or what is in memory.
    source: String,
    /// The name that the user gave it.
    label: String,
    /// The file system.
    kind: String,
}

impl Mount {
    /// Reads "<path> <source> '<label>' <kind>". Only volumes of disks have a label.
    fn read(line: &str) -> Option<Self> {
        let (path, rest) = line.split_once(' ')?;
        let (from, kind) = rest.rsplit_once(' ')?;
        let (source, label) = from.split_once(' ').unwrap_or((from, ""));
        Some(Self { path: path.into(), source: source.into(), label: label.trim_matches('\'').trim().into(), kind: kind.into() })
    }

    /// Whether it lies on this disk: "sda" has "sda" and "sdap1", but not "sdab".
    fn is_on(&self, disk: &str) -> bool {
        let rest = self.source.strip_prefix(disk);
        rest.is_some_and(|r| r.is_empty() || r.strip_prefix('p').is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit())))
    }

    /// Nothing of it is on a disk, so there is nothing to check.
    fn is_memory(&self) -> bool {
        matches!(self.kind.as_str(), "ramfs" | "initrd" | "proc" | "devfs")
    }

    fn title(&self) -> String {
        match self.path.as_str() {
            "/home" => tr("Your files").into(),
            "/sys" => tr("System").into(),
            "/tmp" => tr("Temporary").into(),
            _ if !self.label.is_empty() => self.label.clone(),
            p => p.into(),
        }
    }
}

fn mounts() -> Vec<Mount> {
    rt::fs::mounts().lines().filter_map(Mount::read).collect()
}

/// The special things about a disk, in words.
fn tags(d: &rt::Disk) -> Vec<&'static str> {
    let all = [(abi::disk::BOOT, "system disk"), (abi::disk::REMOVABLE, "removable"), (abi::disk::MOUNTED, "in use")];
    all.into_iter().filter(|t| d.has(t.0)).map(|t| tr(t.1)).collect()
}

/// Size and model of a disk, and what is special about it.
fn describe(d: &rt::Disk) -> (String, String) {
    let size = files::size(d.bytes());
    (if d.model.is_empty() { size } else { format!("{size} · {}", d.model) }, tags(d).join(", "))
}

/// What a check found out.
#[derive(Clone, Debug, PartialEq)]
struct Checked {
    fine: bool,
    text: String,
}

/// Reads the `summary` line of a report, whose fields are `key=value` (see `abi::disk_check`).
fn judge(path: &str, report: &str) -> Checked {
    let line = report.lines().find(|l| l.starts_with("summary")).unwrap_or_default();
    let field = |k: &str| line.split('\t').find_map(|f| f.strip_prefix(k)?.strip_prefix('=')?.parse::<u64>().ok());
    let space = match (field("clusters"), field("free"), field("cluster_size")) {
        (Some(all), Some(free), Some(size)) => Some((all.saturating_sub(free).saturating_mul(size), all.saturating_mul(size))),
        _ => None,
    };
    match field("problems").unwrap_or(0) {
        0 => {
            let used = space.map_or(String::new(), |s| format!("{} {} {}", files::size(s.0), tr("used of"), files::size(s.1)));
            Checked { fine: true, text: format!("{path}: {}; {used}", tr("no problems found")) }
        }
        n => Checked { fine: false, text: format!("{path}: {n} {}", tr("problems; repair them in Repair & Recovery")) },
    }
}

/// Looks for faults and changes nothing.
fn check(path: &str) -> Checked {
    match rt::disk_check(path, 0) {
        Ok(report) => judge(path, &report),
        Err(e) => Checked { fine: false, text: format!("{path}: {} ({})", tr("cannot be checked"), abi::err::name(e)) },
    }
}

enum News {
    Checked(String, Checked),
    /// How much is free, and how large it is.
    Space(String, Option<(u64, u64)>),
}

struct Disks {
    disks: Vec<rt::Disk>,
    mounts: Vec<Mount>,
    /// What is known by mount point, or nothing while the check runs.
    checked: HashMap<String, Option<Checked>>,
    spaces: HashMap<String, (u64, u64)>,
    news: (Sender<News>, Receiver<News>),
}

impl Disks {
    fn new() -> Self {
        let mut d = Self { disks: Vec::new(), mounts: Vec::new(), checked: HashMap::new(), spaces: HashMap::new(), news: channel() };
        d.look();
        d
    }

    /// Looks again what there is.
    fn look(&mut self) {
        (self.disks, self.mounts) = (rt::disks(), mounts());
        self.checked.retain(|p, _| self.mounts.iter().any(|m| m.path == *p));
        self.spaces.retain(|p, _| self.mounts.iter().any(|m| m.path == *p));
        log(&format!("{} disks, {} volumes", self.disks.len(), self.mounts.len()));
        // Counting what is free on a FAT disk takes a moment.
        let paths: Vec<String> = self.mounts.iter().filter(|m| !m.is_memory()).map(|m| m.path.clone()).collect();
        let tell = self.news.0.clone();
        std::thread::spawn(move || {
            for p in paths {
                let space = rt::fs::space(&p).ok().map(|s| (s.free, s.total));
                _ = tell.send(News::Space(p, space));
                waker().wake();
            }
        });
    }

    fn check(&mut self, path: &str) {
        self.checked.insert(path.into(), None);
        let (path, tell) = (path.to_owned(), self.news.0.clone());
        std::thread::spawn(move || {
            let c = check(&path);
            _ = tell.send(News::Checked(path, c));
            waker().wake();
        });
    }

    /// One disk with what is on it. Returns the volume that shall be checked.
    fn disk(&self, ui: &mut Ui, d: &rt::Disk) -> Option<String> {
        let mut wants = None;
        kit::card(ui, |ui| {
            ui.spacing = 10.0;
            let stick = d.has(abi::disk::REMOVABLE);
            let title = if d.model.is_empty() { d.name.as_str() } else { d.model.as_str() };
            let mut detail = vec![files::size(d.bytes())];
            if !d.model.is_empty() {
                detail.push(d.name.clone());
            }
            detail.extend(tags(d).into_iter().map(str::to_owned));
            ui.row(|ui| {
                ui.spacing = 12.0;
                let place = ui.allocate(Vec2::splat(40.0));
                kit::badge(ui, place.center(), 40.0, if stick { icons::USB_DRIVE } else { icons::DRIVE }, if stick { kit::CLAY } else { kit::LAGOON });
                let room = ui.available_width();
                ui.column(room, |ui| {
                    ui.spacing = 2.0;
                    ui.subheading(title);
                    ui.secondary(detail.join("  ·  "));
                });
            });
            let mut empty = true;
            for m in self.mounts.iter().filter(|m| m.is_on(&d.name)) {
                empty = false;
                ui.separator();
                if ui.keyed(&m.path, |ui| self.volume(ui, m)).inner {
                    wants = Some(m.path.clone());
                }
            }
            if empty {
                ui.caption(tr("Nothing on this disk is open here."));
            }
        });
        wants
    }

    fn volume(&self, ui: &mut Ui, m: &Mount) -> bool {
        let mut wants = false;
        let known = self.checked.get(&m.path);
        ui.spacing = 6.0;
        ui.row(|ui| {
            let label = tr("Check");
            let style = ui.ctx.theme.body().weight(Weight::Semibold);
            let button = ui.layout_text(label, &style, None).size.x + 36.0;
            let room = (ui.available_width() - button - 10.0).max(60.0);
            ui.column(room, |ui| {
                ui.spacing = 1.0;
                ui.strong(m.title());
                ui.caption(format!("{}  ·  {}", m.path, m.kind));
            });
            ui.row_right(|ui| {
                wants = ui.enabled(known != Some(&None), |ui| ui.add(Button::new(label).small().id("check")).clicked);
            });
        });
        if let Some((free, all)) = self.spaces.get(&m.path) {
            let share = all.saturating_sub(*free) as f32 / (*all).max(1) as f32;
            let r = ui.allocate(vec2(ui.available_width(), 8.0));
            // Nearly full is worth a look.
            let ink = if share > 0.9 { ui.ctx.theme.warning } else { ui.ctx.theme.accent };
            let track = ui.surface.fill();
            kit::meter(ui, r, share, track, ink);
            ui.caption(tr("{free} free of {all}").replace("{free}", &files::size(*free)).replace("{all}", &files::size(*all)));
        }
        match known {
            None => {}
            Some(None) => _ = ui.secondary(tr("Checking…")),
            Some(Some(c)) => {
                // The path stands above it.
                let text = c.text.strip_prefix(&format!("{}: ", m.path)).unwrap_or(&c.text).split(';').next().unwrap_or_default();
                let (icon, ink) = if c.fine { (icons::CIRCLE_CHECK, ui.ctx.theme.success) } else { (icons::WARNING, ui.ctx.theme.warning) };
                ui.row(|ui| {
                    let place = ui.allocate(Vec2::splat(18.0));
                    ui.painter().icon(place.center(), 16.0, icon, ink);
                    ui.label(text);
                });
                if !c.fine && ui.add(Button::new(tr("Repair & Recovery")).icon(icons::WRENCH).small()).clicked {
                    repair();
                }
            }
        }
        ui.spacing = 10.0;
        wants
    }
}

fn repair() {
    _ = rt::proc::spawn("recovery", &[]);
}

impl Program for Disks {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            if ui.add(Button::icon_only(icons::REFRESH).clear().small()).tooltip(ui, tr("Refresh")).clicked {
                self.look();
            }
            if ui.add(Button::icon_only(icons::WRENCH).clear().small()).tooltip(ui, tr("Repair & Recovery")).clicked {
                repair();
            }
        });
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        // A stick came or went, or F5.
        if e.kind == ev::APPS_CHANGED || (e.kind == ev::KEY_DOWN && e.code == abi::key::f(5) && ctx.has_keyboard()) {
            self.look();
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        for news in self.news.1.try_iter() {
            match news {
                News::Checked(path, c) => {
                    log(&c.text);
                    self.checked.insert(path, Some(c));
                }
                News::Space(path, Some(space)) => _ = self.spaces.insert(path, space),
                News::Space(path, None) => _ = self.spaces.remove(&path),
            }
        }
        let mut wants = None;
        kit::page(ui, "disks", tr("Disks"), |ui| {
            if self.disks.is_empty() {
                ui.secondary(tr("No disks were found."));
            }
            for d in &self.disks {
                if let Some(path) = ui.keyed(&d.name, |ui| self.disk(ui, d)).inner {
                    wants = Some(path);
                }
            }
            // A volume whose disk is not in the list is still there.
            for m in self.mounts.iter().filter(|m| !m.is_memory() && !self.disks.iter().any(|d| m.is_on(&d.name))) {
                if ui.keyed(("other", &m.path), |ui| kit::card(ui, |ui| self.volume(ui, m))).inner {
                    wants = Some(m.path.clone());
                }
            }
            let others: Vec<&Mount> = self.mounts.iter().filter(|m| m.is_memory()).collect();
            if others.is_empty() {
                return;
            }
            ui.spacing = 8.0;
            kit::headline(ui, tr("In memory"));
            kit::card(ui, |ui| {
                if others.iter().any(|m| m.path == "/home") {
                    Banner::warning(tr("Your files are only in memory")).text(tr("They are gone when the computer is turned off.")).show(ui);
                }
                let rows: Vec<(String, String)> = others.iter().map(|m| (m.title(), format!("{}  ·  {}", m.path, m.kind))).collect();
                kit::facts(ui, &rows);
            });
        });
        if let Some(path) = wants {
            self.check(&path);
            ui.ctx.request_repaint();
        }
    }
}

/// The commands for a terminal. Returns the exit code.
fn command(args: &[String]) -> Option<i32> {
    match args.first()?.as_str() {
        "--list" => {
            for d in rt::disks() {
                let (detail, tags) = describe(&d);
                println!("{}\t{detail}\t{tags}", d.name);
            }
            for m in mounts() {
                println!("{}\t{}\t{}", m.path, m.kind, m.source);
            }
            log("listed");
            Some(0)
        }
        "--check" => {
            let p = args.get(1).cloned().unwrap_or_default();
            if !mounts().iter().any(|m| m.path == p) {
                println!("disks: {p:?} is not a mounted volume");
                log(&format!("refused to check {p:?}: not a mounted volume"));
                return Some(1);
            }
            let c = check(&p);
            println!("{}", c.text);
            log(&c.text);
            Some(i32::from(!c.fine))
        }
        _ => None,
    }
}

pub fn main() {
    if let Some(code) = command(&rt::args()) {
        std::process::exit(code);
    }
    App::new("Disks").size(620.0, 560.0).run_program(Disks::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_read_as_far_as_it_makes_sense() {
        let good = judge("/home", "x\nsummary\tproblems=0\tclusters=100\tfree=60\tcluster_size=1024");
        assert!(good.fine && good.text.starts_with("/home: no problems found; 40.0 KB"), "{}", good.text);
        let bad = judge("/usb", "summary\tproblems=3\tclusters=1\tfree=9\tcluster_size=18446744073709551615");
        assert!(!bad.fine && bad.text.starts_with("/usb: 3 "));
        assert_eq!(judge("/", "").text, "/: no problems found; ");
    }

    #[test]
    fn a_volume_is_found_on_its_disk() {
        let m = Mount::read("/usb sdap1 'MY STICK' fat32").unwrap();
        assert_eq!((m.source.as_str(), m.label.as_str(), m.kind.as_str(), m.title().as_str()), ("sdap1", "MY STICK", "fat32", "MY STICK"));
        assert!(m.is_on("sda") && !m.is_on("sd") && !m.is_on("sdb"));
        let whole = Mount::read("/usb sda '' exfat").unwrap();
        assert!(whole.is_on("sda") && whole.title() == "/usb");
        let system = Mount::read("/sys initrd initrd").unwrap();
        assert_eq!((system.source.as_str(), system.label.as_str(), system.kind.as_str()), ("initrd", "", "initrd"));
        assert_eq!(Mount::read("nothing"), None);
    }
}
