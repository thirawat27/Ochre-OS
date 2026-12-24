//! The places at the side: folders of the user, the trash, and disks with their free space.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::prelude::*;
use alovira::{Icon, files, icons, kit};
use rt::fs;

use crate::names::is_in;
use crate::trash;
use crate::view::Carried;

/// Folders of the user that are shown when they are there.
const FOLDERS: [(&str, &str, Icon); 6] = [
    ("/home/Desktop", "Desktop", icons::DISPLAY),
    ("/home/Documents", "Documents", icons::DOCUMENTS),
    ("/home/Pictures", "Pictures", icons::PHOTO),
    ("/home/Music", "Music", icons::MUSIC),
    ("/home/Downloads", "Downloads", icons::DOWNLOAD),
    ("/home/apps", "Apps", icons::APPS),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: String,
    pub name: String,
    pub icon: Icon,
    /// It is a disk of its own, whose space can be measured.
    pub disk: bool,
    /// The first of the second group.
    pub starts: bool,
}

/// Where the disks are in the folders, the longest path first.
pub fn mounts() -> Vec<String> {
    let mut all: Vec<String> = fs::mounts()
        .lines()
        .filter_map(|l| l.split(' ').next())
        .filter(|m| m.starts_with('/') && !matches!(*m, "/proc" | "/dev" | "/boot"))
        .map(str::to_owned)
        .collect();
    all.sort_by_key(|m| std::cmp::Reverse(m.len()));
    all
}

fn mount_of<'a>(path: &str, mounts: &'a [String]) -> &'a str {
    mounts.iter().find(|m| is_in(path, m)).map_or("/", String::as_str)
}

/// Whether moving between two paths is only a new name.
pub fn same_disk(a: &str, b: &str) -> bool {
    let all = mounts();
    mount_of(a, &all) == mount_of(b, &all)
}

/// What a folder is called.
pub fn title(path: &str) -> &str {
    match path {
        "/" => tr("Computer"),
        "/home" => tr("Home"),
        "/sys" => tr("System"),
        "/tmp" => tr("Temporary"),
        "/usb" => tr("USB stick"),
        trash::FOLDER => tr("Trash"),
        p => FOLDERS.iter().find(|f| f.0 == p).map_or_else(|| crate::names::name_of(p), |f| tr(f.1)),
    }
}

/// The names on the way to a folder, each with its path.
pub fn way(path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut p = path;
    loop {
        out.push((title(p).to_owned(), p.to_owned()));
        if matches!(p, "/" | "/home" | trash::FOLDER) {
            break;
        }
        p = crate::names::parent(p);
    }
    out.reverse();
    out
}

type Space = Result<(u64, u64), ()>;

pub struct Side {
    pub places: Vec<Place>,
    /// Free and all bytes of the disks that were measured, or nothing while that runs.
    spaces: HashMap<String, Option<Space>>,
    news: (Sender<(String, Space)>, Receiver<(String, Space)>),
}

/// Reads how much is free. The first time takes a moment on a FAT disk.
fn measure(mount: &str) -> Space {
    rt::fs::space(mount).map(|s| (s.free, s.total)).map_err(drop)
}

impl Side {
    pub fn new() -> Self {
        let mut s = Self { places: Vec::new(), spaces: HashMap::new(), news: channel() };
        s.look();
        s
    }

    /// Looks again what there is: a stick may have come or gone.
    pub fn look(&mut self) {
        let place = |path: &str, icon, disk, starts| Place { path: path.into(), name: title(path).into(), icon, disk, starts };
        let mounts = mounts();
        let is_there = |p: &str| fs::stat(p).is_ok_and(|s| s.is_dir != 0);
        let mut all = vec![place("/home", icons::HOME, mounts.iter().any(|m| m == "/home"), false)];
        all.extend(FOLDERS.iter().filter(|f| is_there(f.0)).map(|f| place(f.0, f.2, false, false)));
        all.push(place(trash::FOLDER, icons::TRASH, false, false));
        let mut others: Vec<&String> = mounts.iter().filter(|m| !matches!(m.as_str(), "/" | "/home" | "/sys" | "/tmp")).collect();
        others.sort();
        let first = all.len();
        all.extend(others.into_iter().map(|m| place(m, icons::USB_DRIVE, true, false)));
        all.push(place("/sys", icons::DRIVE, false, false));
        if is_there("/tmp") {
            all.push(place("/tmp", icons::CLOCK, false, false));
        }
        all[first].starts = true;
        self.spaces.retain(|m, _| all.iter().any(|p| p.path == *m));
        self.places = all;
        self.ask();
    }

    /// Measures the disks again. Until that is done, what was known before stays.
    fn ask(&mut self) {
        for p in self.places.iter().filter(|p| p.disk) {
            self.spaces.entry(p.path.clone()).or_default();
            let (mount, tell) = (p.path.clone(), self.news.0.clone());
            std::thread::spawn(move || {
                let space = measure(&mount);
                _ = tell.send((mount, space));
                alovira::waker().wake();
            });
        }
    }

    pub fn hear(&mut self) {
        for (mount, space) in self.news.1.try_iter() {
            self.spaces.insert(mount, Some(space));
        }
    }

    fn note(&self, p: &Place) -> Option<String> {
        Some(match self.spaces.get(&p.path)? {
            None => tr("Measuring…").into(),
            Some(Ok((free, _))) => format!("{} {}", files::size(*free), tr("free")),
            // It is in memory, or cannot be asked.
            Some(Err(())) => return None,
        })
    }

    /// The place that a folder belongs to.
    fn at(&self, path: &str) -> Option<usize> {
        let near = self.places.iter().enumerate().filter(|(_, p)| is_in(path, &p.path));
        near.max_by_key(|(_, p)| p.path.len()).map(|(i, _)| i)
    }

    /// The column. Returns where to go, and what was dropped where.
    pub fn show(&mut self, ui: &mut Ui, path: &str) -> (Option<String>, Option<(Vec<String>, String)>) {
        let (mut go, mut drop) = (None, None);
        let now = self.at(path);
        ui.spacing = 2.0;
        for (i, p) in self.places.iter().enumerate() {
            if p.starts {
                ui.space(10.0);
            }
            let note = self.note(p);
            let height = if note.is_some() { 46.0 } else { 34.0 };
            let id = ui.id().with(("place", &p.path));
            let line = ui.allocate(vec2(ui.available_width(), height));
            let r = ui.interact(id, line, Sense::Click);
            ui.focusable(&r);
            if r.clicked {
                go = Some(p.path.clone());
            }
            let takes = ui.ctx.is_dragged_over::<Carried>(line) && ui.ctx.dragged::<Carried>().is_some_and(|c| !c.0.iter().any(|f| is_in(&p.path, f)));
            if takes && let Some(c) = ui.ctx.take_drop::<Carried>(line) {
                drop = Some((c.0, p.path.clone()));
            }
            let accent = ui.ctx.theme.accent;
            let on = now == Some(i);
            let fill = if takes {
                accent.alpha(0.34)
            } else if on {
                accent.alpha(0.18)
            } else if r.hovered {
                ui.surface.fill()
            } else {
                Color::TRANSPARENT
            };
            let corners = ui.ctx.theme.corners(8.0, line.size());
            ui.painter().fill(line, corners, fill);
            let y = line.min.y + 17.0;
            let ink = if on { accent } else { ui.surface.secondary() };
            ui.painter().icon(vec2(line.min.x + 19.0, y), 18.0, p.icon, ink);
            let style = ui.ctx.theme.body().max_lines(1).weight(if on { Weight::Semibold } else { Weight::Regular });
            let name = ui.layout_text(&p.name, &style, Some(line.width() - 46.0));
            let ink = ui.surface.text();
            ui.painter().text(vec2(line.min.x + 38.0, (y - 0.5 * name.size.y).round()), &name, ink);
            if let Some(note) = note {
                let style = ui.ctx.theme.caption().max_lines(1);
                let note = ui.layout_text(&note, &style, Some(line.width() - 42.0));
                let ink = ui.surface.secondary();
                ui.painter().text(vec2(line.min.x + 38.0, line.max.y - note.size.y - 5.0), &note, ink);
            }
            ui.focus_ring(id, line, 8.0);
            ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::ListItem, line, p.name.as_str()).selected(on));
        }
        (go, drop)
    }

    /// The places as a menu, in a window that is too narrow for the column.
    pub fn menu(&mut self, ui: &mut Ui) -> Option<String> {
        if !kit::is_narrow(ui) {
            return None;
        }
        let mut go = None;
        MenuButton::icon_only(icons::SIDEBAR).name(tr("Places")).menu_width(220.0).show(ui, |ui| {
            for p in &self.places {
                if p.starts {
                    ui.separator();
                }
                if ui.add(MenuItem::new(p.name.as_str()).icon(p.icon)).clicked {
                    go = Some(p.path.clone());
                }
            }
        });
        go
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_begins_at_a_place() {
        let names = |p: &str| way(p).into_iter().map(|w| w.1).collect::<Vec<_>>();
        assert_eq!(names("/home/a/b"), ["/home", "/home/a", "/home/a/b"]);
        assert_eq!(names("/usb/x"), ["/", "/usb", "/usb/x"]);
        assert_eq!(names("/"), ["/"]);
        assert_eq!(names(trash::FOLDER), [trash::FOLDER]);
    }

    #[test]
    fn the_nearest_disk_counts() {
        let all: Vec<String> = ["/home/usb", "/home", "/"].map(String::from).into();
        assert_eq!(["/home/usb/x", "/home/usbx", "/sys"].map(|p| mount_of(p, &all)), ["/home/usb", "/home", "/"]);
    }
}
