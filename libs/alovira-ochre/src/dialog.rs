//! The window in which the user picks files, for [`Context::choose_files`].

use std::path::PathBuf;

use alovira_core::context::{FileChoice, FileDialog};
use alovira_core::{Icon, Ui, vec2};
use alovira_icons as icons;
use alovira_widgets::{Button, Column, DataGrid, GridCell, GridEvent, ResponseExt, Scroll, TextField, Widgets};

use crate::files::{self, has_ending, with_ending};
use crate::{Program, tr};

/// Name of the window. No program names one like this.
pub const NAME: &str = "\u{1}files";
pub const SIZE: (f32, f32) = (700.0, 440.0);

/// Where most files are.
const PLACES: [(&str, &str, Icon); 5] = [
    ("Home", "/home", Icon::Home),
    ("Desktop", "/home/Desktop", Icon::Display),
    ("Documents", "/home/Documents", Icon::Document),
    ("Pictures", "/home/Pictures", Icon::Photo),
    ("Downloads", "/home/Downloads", Icon::Download),
];

struct Entry {
    name: String,
    is_dir: bool,
    size: u64,
}

pub struct Picker {
    ask: FileDialog,
    /// The window that waits for the answer.
    pub from: String,
    folder: String,
    entries: Vec<Entry>,
    at: Option<GridCell>,
    marked: Vec<bool>,
    /// Name of the file to write.
    name: String,
    /// In the kinds of files; the one after them is every file.
    kind: usize,
    /// Asks before a file is replaced.
    replace: bool,
    new_folder: Option<String>,
    error: String,
    pub answer: Option<Vec<PathBuf>>,
}

impl Picker {
    pub fn new(ask: FileDialog, from: String) -> Self {
        let wanted = ask.folder.as_ref().map(|f| f.to_string_lossy().into_owned());
        let folder = wanted.filter(|f| std::fs::metadata(f).is_ok_and(|m| m.is_dir())).unwrap_or_else(|| "/home".into());
        let name = ask.file_name.clone();
        let mut new = Self {
            ask,
            from,
            folder: String::new(),
            entries: Vec::new(),
            at: None,
            marked: Vec::new(),
            name,
            kind: 0,
            replace: false,
            new_folder: None,
            error: String::new(),
            answer: None,
        };
        new.go(folder);
        new
    }

    /// What the program asks for the answer with.
    pub fn name(&self) -> &str {
        &self.ask.name
    }

    pub fn title(&self) -> String {
        if !self.ask.title.is_empty() {
            return self.ask.title.clone();
        }
        tr(match self.ask.choice {
            FileChoice::Folder => "Choose a folder",
            FileChoice::Save => "Save as",
            _ => "Open",
        })
        .into()
    }

    fn go(&mut self, folder: String) {
        match std::fs::read_dir(&folder) {
            Ok(all) => {
                let found = all.flatten().filter_map(|e| {
                    let m = e.metadata().ok()?;
                    Some(Entry { name: e.file_name().to_string_lossy().into_owned(), is_dir: m.is_dir(), size: m.len() })
                });
                self.entries = found.filter(|e| self.shows(e)).collect();
                self.entries.sort_by_key(|e| (!e.is_dir, e.name.to_lowercase()));
                self.folder = folder;
                self.error.clear();
            }
            Err(e) => self.error = format!("{folder}: {e}"),
        }
        self.at = None;
        self.marked = vec![false; self.entries.len()];
    }

    fn shows(&self, e: &Entry) -> bool {
        if e.name.starts_with('.') {
            return false;
        }
        e.is_dir || (self.ask.choice != FileChoice::Folder && self.ask.kinds.get(self.kind).is_none_or(|k| has_ending(&e.name, &k.1)))
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.folder.trim_end_matches('/'))
    }

    fn finish(&mut self) {
        let chosen = self.at.and_then(|c| self.entries.get(c.row));
        match self.ask.choice {
            FileChoice::Save => {
                let name = self.name.trim();
                if name.is_empty() || name.contains('/') {
                    self.error = tr("Give the file a name").into();
                    return;
                }
                let name = match self.ask.kinds.get(self.kind) {
                    Some((_, endings)) => with_ending(name, endings),
                    None => name.into(),
                };
                let path = self.path(&name);
                self.name = name;
                match std::fs::metadata(&path) {
                    Ok(m) if m.is_dir() => self.go(path),
                    Ok(_) => self.replace = true,
                    Err(_) => self.answer = Some(vec![path.into()]),
                }
            }
            FileChoice::Folder => {
                let path = chosen.map_or(self.folder.clone(), |e| self.path(&e.name));
                self.answer = Some(vec![path.into()]);
            }
            _ => {
                if self.marked.iter().any(|m| *m) {
                    let all = self.entries.iter().zip(&self.marked).filter(|(_, m)| **m);
                    self.answer = Some(all.map(|(e, _)| self.path(&e.name).into()).collect());
                } else if let Some(e) = chosen {
                    let (path, is_dir) = (self.path(&e.name), e.is_dir);
                    if is_dir { self.go(path) } else { self.answer = Some(vec![path.into()]) }
                }
            }
        }
    }

    fn places(&mut self, ui: &mut Ui) {
        for (name, path, icon) in PLACES {
            if std::fs::metadata(path).is_err() {
                continue;
            }
            let width = ui.available_width();
            if ui.add(Button::new(tr(name)).icon(icon).plain().selected(self.folder == path).width(width)).clicked {
                self.go(path.into());
            }
        }
        for disk in rt::fs::read_dir("/mnt").unwrap_or_default().iter().filter(|d| d.is_dir != 0) {
            let path = format!("/mnt/{}", disk.name());
            let width = ui.available_width();
            if ui.add(Button::new(disk.name()).icon(Icon::Drive).plain().selected(self.folder == path).width(width)).clicked {
                self.go(path);
            }
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        let many = self.ask.choice == FileChoice::Files;
        let columns = [Column::new(tr("Name")).fill(), Column::new(tr("Size")).width(90.0).at_end()];
        let mut at = self.at;
        let (entries, marked) = (&self.entries, &mut self.marked);
        let grid = DataGrid::new("files", &columns).selected(&mut at).empty(tr("There is nothing here")).height(ui.available_height());
        let grid = grid.draw(|ui, c| {
            let e = &entries[c.row];
            if c.column != 0 {
                return false;
            }
            ui.row(|ui| {
                if many && !e.is_dir {
                    ui.checkbox("", &mut marked[c.row]);
                }
                let side = ui.allocate(vec2(18.0, 18.0));
                let (icon, ink) = if e.is_dir { (icons::FOLDER_SOLID, ui.ctx.theme.accent) } else { (icon_of(&e.name), ui.surface.secondary()) };
                ui.painter().icon(side.center(), 16.0, icon, ink);
                ui.label(e.name.as_str());
            });
            true
        });
        let event = grid.show(ui, entries.len(), |c| {
            let e = &entries[c.row];
            match c.column {
                0 => e.name.as_str().into(),
                _ if e.is_dir => "".into(),
                _ => files::size(e.size).into(),
            }
        });
        if at != self.at {
            self.at = at;
            if let Some(e) = at.and_then(|c| self.entries.get(c.row)).filter(|e| !e.is_dir && self.ask.choice == FileChoice::Save) {
                self.name = e.name.clone();
            }
        }
        if let Some(GridEvent::Opened(row)) = event {
            let e = &self.entries[row];
            if e.is_dir {
                self.go(self.path(&e.name));
            } else {
                self.finish();
            }
        }
    }

    fn foot(&mut self, ui: &mut Ui) {
        if !self.ask.kinds.is_empty() {
            let mut names: Vec<&str> = self.ask.kinds.iter().map(|k| k.0.as_str()).collect();
            names.push(tr("All files"));
            let mut kind = self.kind;
            if ui.combo_sized(tr("Kind"), &mut kind, &names, 150.0) {
                self.kind = kind;
                self.go(self.folder.clone());
            }
        }
        ui.row_right(|ui| {
            let done = tr(match self.ask.choice {
                FileChoice::Save => "Save",
                FileChoice::Folder => "Choose",
                _ => "Open",
            });
            let ready = match self.ask.choice {
                FileChoice::Save => !self.name.trim().is_empty(),
                FileChoice::Folder => true,
                _ => self.at.is_some() || self.marked.contains(&true),
            };
            if ui.enabled(ready, |ui| ui.prominent_button(done)).clicked {
                self.finish();
            }
            if ui.button(tr("Cancel")).clicked {
                self.answer = Some(Vec::new());
            }
        });
    }

    fn questions(&mut self, ui: &mut Ui) {
        let text = format!("{} {}", self.name, tr("is there already. Its content would be lost."));
        if ui.alert(&mut self.replace, tr("Replace the file?"), &text, &[tr("Cancel"), tr("Replace")]) == Some(1) {
            self.answer = Some(vec![self.path(&self.name).into()]);
        }
        let mut open = self.new_folder.is_some();
        let mut made = false;
        if let Some(name) = &mut self.new_folder {
            ui.modal("folder", &mut open, 320.0, |ui| {
                ui.subheading(tr("New folder"));
                made = ui.add(TextField::new(tr("Name"), name).width(ui.available_width())).submitted(ui);
                made |= ui.row_right(|ui| ui.prominent_button(tr("Create")).clicked).inner;
            });
        }
        if made {
            let name = self.new_folder.take().unwrap_or_default();
            let path = self.path(name.trim());
            match std::fs::create_dir(&path) {
                Ok(()) => self.go(path),
                Err(e) => self.error = format!("{}: {e}", tr("Cannot make a folder")),
            }
        } else if !open {
            self.new_folder = None;
        }
    }
}

impl Program for Picker {
    fn ui(&mut self, ui: &mut Ui) {
        const FOOT: f32 = 56.0;
        const SIDE: f32 = 160.0;
        let all = ui.area();
        let (id, writes) = (ui.id(), self.ask.choice == FileChoice::Save);
        let side = alovira_core::rect(all.min.x, all.min.y, SIDE, all.height() - FOOT);
        ui.at(id.with("places"), side, |ui| {
            Scroll::vertical().id("places").show(ui, |ui| _ = ui.padded(10.0, |ui| self.places(ui)));
        });
        let main = alovira_core::rect(all.min.x + SIDE, all.min.y + 10.0, all.width() - SIDE - 12.0, all.height() - FOOT - 10.0);
        ui.at(id.with("list"), main, |ui| {
            let parts: Vec<String> = std::iter::once("/".into()).chain(self.folder.split('/').filter(|p| !p.is_empty()).map(String::from)).collect();
            ui.row(|ui| {
                if let Some(i) = ui.breadcrumbs(&parts) {
                    self.go(format!("/{}", parts[1..=i].join("/")));
                }
                if writes || self.ask.choice == FileChoice::Folder {
                    ui.row_right(|ui| {
                        if ui.add(Button::icon_only(icons::FOLDER_PLUS).clear().small()).tooltip(ui, tr("New folder")).clicked {
                            self.new_folder = Some(String::new());
                        }
                    });
                }
            });
            if writes && ui.add(TextField::new(tr("Name"), &mut self.name).width(ui.available_width())).submitted(ui) {
                self.finish();
            }
            if !self.error.is_empty() {
                ui.caption(self.error.as_str());
            }
            self.list(ui);
        });
        let foot = alovira_core::rect(all.min.x + 12.0, all.max.y - FOOT + 12.0, all.width() - 24.0, FOOT - 12.0);
        ui.at(id.with("foot"), foot, |ui| ui.row(|ui| self.foot(ui)));
        self.questions(ui);
        if self.answer.is_none() && ui.ctx.take_escape() {
            self.answer = Some(Vec::new());
        }
    }
}

fn icon_of(name: &str) -> Icon {
    match files::kind(name) {
        Some("image") => Icon::Photo,
        Some("audio") => Icon::Music,
        Some("web") => Icon::Globe,
        Some("archive") => icons::ARCHIVE,
        _ => Icon::Document,
    }
}
