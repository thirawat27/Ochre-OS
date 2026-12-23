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

/// Where a volume is, what it is on, and its file system.
type Mount = (String, String, String);

fn mounts() -> Vec<Mount> {
    let one = |l: &str| {
        let mut f = l.split(' ');
        Some((f.next()?.to_owned(), f.next()?.to_owned(), f.next().unwrap_or("").to_owned()))
    };
    rt::fs::mounts().lines().filter_map(one).collect()
}

/// Size and model of a disk, and what is special about it.
fn describe(d: &rt::Disk) -> (String, String) {
    let all = [(abi::disk::BOOT, "system disk"), (abi::disk::REMOVABLE, "removable"), (abi::disk::MOUNTED, "in use")];
    let tags: Vec<&str> = all.into_iter().filter(|t| d.has(t.0)).map(|t| tr(t.1)).collect();
    let size = files::size(d.bytes());
    (if d.model.is_empty() { size } else { format!("{size} · {}", d.model) }, tags.join(", "))
}

/// What a check found out.
#[derive(Clone, Debug, PartialEq)]
struct Checked {
    fine: bool,
    text: String,
    /// Used and all bytes.
    space: Option<(u64, u64)>,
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
            Checked { fine: true, text: format!("{path}: {}; {used}", tr("no problems found")), space }
        }
        n => Checked { fine: false, text: format!("{path}: {n} {}", tr("problems; repair them in Repair & Recovery")), space },
    }
}

/// Looks for faults and changes nothing.
fn check(path: &str) -> Checked {
    match rt::disk_check(path, 0) {
        Ok(report) => judge(path, &report),
        Err(e) => Checked { fine: false, text: format!("{path}: {} ({})", tr("cannot be checked"), abi::err::name(e)), space: None },
    }
}

struct Disks {
    disks: Vec<rt::Disk>,
    mounts: Vec<Mount>,
    /// What is known by mount point, or nothing while the check runs.
    checked: HashMap<String, Option<Checked>>,
    news: (Sender<(String, Checked)>, Receiver<(String, Checked)>),
}

impl Disks {
    fn new() -> Self {
        let mut d = Self { disks: Vec::new(), mounts: Vec::new(), checked: HashMap::new(), news: channel() };
        d.look();
        d
    }

    /// Looks again what there is.
    fn look(&mut self) {
        (self.disks, self.mounts) = (rt::disks(), mounts());
        self.checked.retain(|p, _| self.mounts.iter().any(|m| m.0 == *p));
        log(&format!("{} disks, {} volumes", self.disks.len(), self.mounts.len()));
    }

    fn check(&mut self, path: &str) {
        self.checked.insert(path.into(), None);
        let (path, tell) = (path.to_owned(), self.news.0.clone());
        std::thread::spawn(move || {
            let c = check(&path);
            _ = tell.send((path, c));
            waker().wake();
        });
    }

    fn volume(&self, ui: &mut Ui, m: &Mount) -> bool {
        let mut wants = false;
        let known = self.checked.get(&m.0);
        ui.card(|ui| {
            ui.row(|ui| {
                let label = tr("Check");
                let style = ui.ctx.theme.body().weight(Weight::Semibold);
                let button = ui.layout_text(label, &style, None).size.x + 36.0;
                let room = (ui.available_width() - button - 10.0).max(60.0);
                ui.column(room, |ui| {
                    ui.spacing = 2.0;
                    ui.subheading(m.0.as_str());
                    ui.caption(format!("{} · {}", m.2, m.1));
                });
                wants = ui.enabled(known != Some(&None), |ui| ui.add(Button::new(label).small().id("check")).clicked);
            });
            match known {
                None => {}
                Some(None) => _ = ui.secondary(tr("Checking…")),
                Some(Some(c)) => {
                    if let Some((used, all)) = c.space {
                        ui.progress(used as f32 / all.max(1) as f32);
                    }
                    // The path stands above it.
                    let text = c.text.strip_prefix(&format!("{}: ", m.0)).unwrap_or(&c.text).trim_end_matches("; ");
                    let ink = if c.fine { ui.surface.secondary() } else { ui.ctx.theme.warning };
                    let style = ui.ctx.theme.body();
                    ui.text(text, &style, ink);
                }
            }
        });
        wants
    }
}

impl Program for Disks {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            if ui.add(Button::icon_only(icons::REFRESH).clear().small()).tooltip(ui, tr("Refresh")).clicked {
                self.look();
            }
            if ui.add(Button::icon_only(icons::WRENCH).clear().small()).tooltip(ui, tr("Repair & Recovery")).clicked {
                _ = rt::proc::spawn("recovery", &[]);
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
        for (path, c) in self.news.1.try_iter() {
            log(&c.text);
            self.checked.insert(path, Some(c));
        }
        let mut wants = None;
        kit::page(ui, "disks", tr("Disks"), |ui| {
            for d in &self.disks {
                let (detail, tags) = describe(d);
                ui.card(|ui| {
                    ui.row(|ui| {
                        let place = ui.allocate(Vec2::splat(36.0));
                        let ink = ui.surface.secondary();
                        ui.painter().icon(place.center(), 24.0, if d.has(abi::disk::REMOVABLE) { icons::USB_DRIVE } else { icons::DRIVE }, ink);
                        let room = ui.available_width();
                        ui.column(room, |ui| {
                            ui.spacing = 2.0;
                            ui.subheading(d.name.as_str());
                            ui.secondary(detail);
                            if !tags.is_empty() {
                                ui.caption(tags);
                            }
                        });
                    });
                });
            }
            if self.disks.is_empty() {
                ui.secondary(tr("No disks were found."));
            }
            ui.heading(tr("Volumes"));
            for m in &self.mounts {
                if ui.keyed(&m.0, |ui| self.volume(ui, m)).inner {
                    wants = Some(m.0.clone());
                }
            }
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
                rt::println!("{}\t{detail}\t{tags}", d.name);
            }
            for (m, src, fs) in mounts() {
                rt::println!("{m}\t{fs}\t{src}");
            }
            log("listed");
            Some(0)
        }
        "--check" => {
            let p = args.get(1).cloned().unwrap_or_default();
            if !mounts().iter().any(|m| m.0 == p) {
                rt::println!("disks: {p:?} is not a mounted volume");
                log(&format!("refused to check {p:?}: not a mounted volume"));
                return Some(1);
            }
            let c = check(&p);
            rt::println!("{}", c.text);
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
        assert_eq!((good.fine, good.space), (true, Some((40 << 10, 100 << 10))));
        assert!(good.text.starts_with("/home: no problems found; "));
        let bad = judge("/usb", "summary\tproblems=3\tclusters=1\tfree=9\tcluster_size=18446744073709551615");
        assert_eq!((bad.fine, bad.space), (false, Some((0, u64::MAX))));
        assert!(bad.text.starts_with("/usb: 3 "));
        assert_eq!(judge("/", "").space, None);
    }
}
