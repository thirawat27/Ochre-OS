//! The programs that start with the computer. The desktop reads them from a file with one name in a
//! line; `#` before a name turns it off. The Task Manager writes the same file.

use alovira::prelude::*;
use alovira::{icons, is_thai, program_icon, programs};

const FILE: &str = "/home/.desktop/startup";
/// The desktop does not start more.
const MOST: usize = 32;
/// What the desktop does not offer either, and what makes no sense at the start.
const NEVER: [&str; 15] =
    ["desktop", "selftest", "shot", "sudo", "chmod", "chown", "id", "whoami", "passwd", "pkg", "installer", "hello", "opener", "taskmgr", "recovery"];

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub on: bool,
}

fn is_name(n: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    !n.is_empty() && n.len() <= 64 && n.bytes().all(plain) && !n.starts_with('.')
}

pub fn parse(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for line in text.lines().map(str::trim) {
        let name = line.trim_start_matches('#').trim();
        if is_name(name) && all.len() < MOST && all.iter().all(|e| e.name != name) {
            all.push(Entry { name: name.into(), on: !line.starts_with('#') });
        }
    }
    all
}

fn text(all: &[Entry]) -> String {
    all.iter().map(|e| format!("{}{}\n", if e.on { "" } else { "#" }, e.name)).collect()
}

pub fn read() -> Vec<Entry> {
    std::fs::read_to_string(FILE).map(|t| parse(&t)).unwrap_or_default()
}

pub fn write(all: &[Entry]) -> std::io::Result<()> {
    crate::account::write(FILE, &text(all))
}

/// Programs to choose from, by name, with their titles.
fn installed() -> Vec<(String, String)> {
    let files = |dir: &str| rt::fs::read_dir(dir).unwrap_or_default().iter().filter(|d| d.is_dir == 0).map(|d| d.name().to_owned()).collect::<Vec<_>>();
    let system = files("/sys/apps").into_iter().filter_map(|n| programs::title(&n, is_thai()).map(|t| (n.clone(), t.to_owned())));
    let mut all: Vec<(String, String)> = system.collect();
    for file in files("/home/apps") {
        let name = file.strip_suffix(".oapp").unwrap_or(&file);
        if is_name(name) && all.iter().all(|a| a.0 != name) {
            all.push((name.into(), name.into()));
        }
    }
    all.retain(|a| !NEVER.contains(&a.0.as_str()));
    all.sort_by_key(|a| a.1.to_lowercase());
    all
}

#[derive(Default)]
pub struct Page {
    /// Read again whenever the page opens: the Task Manager changes it too.
    list: Option<Vec<Entry>>,
    installed: Vec<(String, String)>,
    adding: bool,
    pub wrong: Option<String>,
}

impl Page {
    /// Something else is shown now.
    pub fn leave(&mut self) {
        self.list = None;
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let old = self.list.get_or_insert_with(read).clone();
        let mut new = old.clone();
        ui.secondary(tr("These programs open by themselves after the computer has started."));
        if new.is_empty() {
            ui.card(|ui| _ = ui.secondary(tr("Nothing starts by itself")));
        } else {
            ui.card(|ui| {
                let mut gone = None;
                for (i, e) in new.iter_mut().enumerate() {
                    let title = programs::title(&e.name, is_thai()).unwrap_or(&e.name).to_owned();
                    ui.keyed(e.name.clone(), |ui| {
                        ui.setting(title.as_str(), |ui| {
                            if let Some(icon) = program_icon(ui.ctx, &e.name, 24.0) {
                                let place = ui.allocate(Vec2::splat(24.0));
                                ui.painter().image(place, 0.0, icon);
                            }
                            ui.add(Toggle::new(title.as_str(), &mut e.on).hide_label());
                            if ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("Remove from the list")).clicked {
                                gone = Some(i);
                            }
                        });
                    });
                }
                if let Some(i) = gone {
                    new.remove(i);
                }
            });
        }
        if ui.enabled(new.len() < MOST, |ui| ui.add(Button::new(tr("Add a program")).icon(icons::PLUS)).clicked) {
            self.installed = installed();
            self.installed.retain(|a| new.iter().all(|e| e.name != a.0));
            self.adding = true;
        }
        ui.caption(tr("The Task Manager shows the same list."));
        let items: Vec<PaletteItem> = self.installed.iter().map(|a| PaletteItem::new(a.1.as_str()).icon(icons::PLUS).keywords(a.0.as_str())).collect();
        if let Some(i) = CommandPalette::new(tr("Find a program")).empty(tr("No program found")).show(ui, &mut self.adding, &items) {
            new.push(Entry { name: self.installed[i].0.clone(), on: true });
        }
        if new != old {
            match write(&new) {
                Ok(()) => {
                    rt::println!("settings: {} programs start with the computer", new.iter().filter(|e| e.on).count());
                    self.list = Some(new);
                }
                Err(e) => self.wrong = Some(format!("{}: {e}", tr("Cannot keep the list"))),
            }
            ui.ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_read_as_it_was_written() {
        let all = [Entry { name: "files".into(), on: true }, Entry { name: "my-app.2".into(), on: false }];
        assert_eq!(text(&all), "files\n#my-app.2\n");
        assert_eq!(parse(&text(&all)), all);
    }

    #[test]
    fn only_names_of_programs_count() {
        let all = parse("files\n\n../evil\n/sys/apps/x\nfiles\n# clock \na b\n.hidden\n");
        assert_eq!(all, [Entry { name: "files".into(), on: true }, Entry { name: "clock".into(), on: false }]);
        assert_eq!(parse(&(0..100).map(|i| format!("p{i}\n")).collect::<String>()).len(), MOST);
    }
}
