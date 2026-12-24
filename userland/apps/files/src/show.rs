//! What the window shows around the files: the way to the folder, the search, the preview, menus
//! and questions.

use alovira::input::Event;
use alovira::prelude::*;
use alovira::{Icon, Key, apps, files, icons, kit, popup, program_icon};

use crate::drops;
use crate::folder::Entry;
use crate::look::{LARGE, Looks, Seen, fit};
use crate::names::{self, count, kind, name_of, why};
use crate::view::Shown;
use crate::work::{Answer, Work};
use crate::{Act, Ask, Main, SORTS, find, side};

/// Width of the preview at the side, and of a window that has room for it.
const PREVIEW: f32 = 260.0;
const ROOM: f32 = 640.0;

impl Main {
    pub fn header(&mut self, ui: &mut Ui) {
        let narrow = kit::is_narrow(ui);
        let (in_trash, tab) = (self.tab().is_trash(), self.tab());
        let steps = [
            (icons::ARROW_LEFT, "Back (Alt+Left)", Act::Back, !tab.back.is_empty(), true),
            (icons::ARROW_RIGHT, "Forward (Alt+Right)", Act::Forward, !tab.forward.is_empty(), !narrow),
            (icons::ARROW_UP, "Up (Backspace)", Act::Up, tab.path != "/", true),
        ];
        for (icon, name, act, on, _) in steps.into_iter().filter(|s| s.4) {
            if ui.enabled(on, |ui| ui.add(Button::icon_only(icon).clear().small()).tooltip(ui, tr(name)).clicked) {
                self.later.push(act);
            }
        }
        if !narrow {
            let height = ui.ctx.theme.control_height;
            let all = ui.area();
            let from = ui.cursor().x + 4.0;
            let place = rect(from, all.center().y - 0.5 * height, (all.max.x - from - 128.0).max(40.0), height);
            self.path_bar(ui, place);
        }
        ui.row_right(|ui| {
            let small = |icon| Button::icon_only(icon).clear().small();
            if !in_trash && ui.add(small(icons::SEARCH)).tooltip(ui, tr("Find (Ctrl+F)")).clicked {
                self.later.push(Act::Find);
            }
            let (icon, name) = if self.grid { (icons::LIST, "Show as list (Ctrl+1)") } else { (icons::GRID, "Show as icons (Ctrl+2)") };
            if ui.add(small(icon).id("view")).tooltip(ui, tr(name)).clicked {
                self.later.push(Act::Grid(!self.grid));
            }
            self.more(ui);
        });
    }

    /// The menu with everything that is not about chosen files.
    fn more(&mut self, ui: &mut Ui) {
        let (in_trash, sort) = (self.tab().is_trash(), self.sort);
        let mut act = None;
        MenuButton::icon_only(icons::MORE).name(tr("More")).menu_width(250.0).show(ui, |ui| {
            let mut item = |ui: &mut Ui, icon: Icon, name: &str, keys: &str, a: Act| {
                if ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked {
                    act = Some(a);
                }
            };
            if in_trash {
                item(ui, icons::TRASH, "Empty trash…", "", Act::EmptyTrash);
            } else {
                item(ui, icons::FOLDER_PLUS, "New folder", "Ctrl+Shift+N", Act::NewFolder);
            }
            item(ui, icons::PLUS, "New tab", "Ctrl+T", Act::NewTab);
            item(ui, icons::UNDO, "Undo", "Ctrl+Z", Act::Undo);
            ui.separator();
            for (name, column) in SORTS {
                let on = sort.column == column;
                let label = format!("{} {}", tr("Sort by"), tr(name).to_lowercase());
                if ui.add(MenuItem::new(label).checked(on)).clicked {
                    let descending = if on { !sort.descending } else { matches!(column, crate::folder::TIME | crate::folder::SIZE) };
                    act = Some(Act::Sort(Sort { column, descending }));
                }
            }
            ui.separator();
            for (name, keys, on, a) in [("Hidden files", "Ctrl+H", self.hidden, Act::Hidden), ("Preview at the side", "", self.preview, Act::Preview)] {
                if ui.add(MenuItem::new(tr(name)).shortcut(keys).checked(on)).clicked {
                    act = Some(a);
                }
            }
        });
        if let Some(a) = act {
            self.later.push(a);
            ui.ctx.request_repaint();
        }
    }

    /// The names on the way to the folder, or a field for its path or for the search.
    fn path_bar(&mut self, ui: &mut Ui, place: Rect) {
        let id = ui.id().with("path");
        ui.at(id, place, |ui| {
            if self.typing.is_some() {
                self.path_field(ui, place.width());
            } else if self.tab().find.is_some() {
                self.search_field(ui, place.width());
            } else {
                let way = side::way(&self.tab().path);
                let names: Vec<&str> = way.iter().map(|w| w.0.as_str()).collect();
                let style = ui.ctx.theme.body().weight(Weight::Medium);
                let wide: f32 = names.iter().map(|n| ui.layout_text(n, &style, None).size.x + 24.0).sum();
                // Below the names, so it only gets the clicks next to them and on the last one.
                let r = ui.interact(id.with("type"), rect(place.min.x, place.min.y, wide.min(place.width()), place.height()), Sense::Click);
                let r = r.tooltip(ui, tr("Type a path (Ctrl+L)"));
                if let Some(i) = ui.breadcrumbs(&names) {
                    self.later.push(Act::Go(way[i].1.clone()));
                    ui.ctx.request_repaint();
                } else if r.clicked {
                    self.later.push(Act::TypePath);
                }
            }
        });
    }

    fn path_field(&mut self, ui: &mut Ui, width: f32) {
        let Some((text, age)) = &mut self.typing else { return };
        if ui.ctx.input.take_key(Key::Escape) {
            self.typing = None;
            self.tab().view.focus = true;
            return;
        }
        let held = ui.ctx.input.modifiers;
        if *age == 1 {
            // All of it is selected, so that another path can be typed at once.
            let time = ui.ctx.time();
            ui.ctx.input.apply(&Event::Key(Key::Char('a')), time);
            (ui.ctx.input.modifiers.command, ui.ctx.input.modifiers.shift) = (true, false);
        }
        let r = ui.add(TextField::new(tr("Path"), text).icon(icons::FOLDER).width(width).max_length(1000));
        ui.ctx.input.modifiers = held;
        if *age < 2 {
            if *age == 0 {
                ui.ctx.set_focus(Some(r.id));
            }
            *age += u8::from(!ui.ctx.is_hidden());
            ui.ctx.request_repaint();
            return;
        }
        if r.submitted(ui) {
            let path = names::tidy(&text.clone(), &self.tab().path.clone());
            self.typing = None;
            self.show_path(&path);
            ui.ctx.request_repaint();
        } else if ui.ctx.focus() != Some(r.id) {
            self.typing = None;
        }
    }

    fn search_field(&mut self, ui: &mut Ui, width: f32) {
        let now = ui.ctx.time();
        let folder = side::title(&self.tab().path).to_owned();
        let tab = self.tab();
        let Some(f) = &mut tab.find else { return };
        let hint = format!("{} {folder}", tr("Find in"));
        // The field takes Escape for itself, and only gives up the focus.
        let (escape, before) = (ui.ctx.input.key(Key::Escape), ui.ctx.focus());
        let r = ui.add(TextField::new(hint, &mut f.text).search().name("find").width(width).max_length(200));
        if escape && before == Some(r.id) && ui.ctx.focus().is_none() {
            self.stop_search(true);
            ui.ctx.request_repaint();
            return;
        }
        if std::mem::take(&mut f.focus) {
            ui.ctx.set_focus(Some(r.id));
            ui.ctx.request_repaint();
        }
        if r.changed {
            f.typed = now;
            ui.ctx.request_repaint();
        }
        let has_focus = ui.ctx.focus() == Some(r.id);
        // On to what was found.
        if (r.submitted(ui) || (has_focus && ui.ctx.input.take_key(Key::Down))) && !tab.entries.is_empty() {
            tab.choice.only(&tab.entries, 0);
            (tab.view.focus, tab.view.reveal) = (true, true);
            ui.ctx.request_repaint();
        }
    }

    /// Everything next to the side column.
    pub fn content(&mut self, ui: &mut Ui) {
        let mut all = ui.area();
        if kit::is_narrow(ui) {
            let height = ui.ctx.theme.control_height;
            self.path_bar(ui, rect(all.min.x + 14.0, all.min.y + 4.0, all.width() - 28.0, height));
            all.min.y += height + 8.0;
        }
        if self.tabs.len() > 1 {
            all.min.y += self.tab_row(ui, all);
        }
        if self.tab().find.is_some() {
            all.min.y += self.search_row(ui, all);
        }
        for i in (0..self.jobs.len()).rev() {
            let job = &mut self.jobs[i];
            if job.asks.is_some() {
                continue;
            }
            if job.is_long() {
                all.max.y -= 52.0;
                let id = ui.id().with(("job", job.id));
                ui.at(id, rect(all.min.x, all.max.y, all.width(), 52.0), |ui| job.show(ui));
            } else {
                ui.ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if self.preview && all.width() >= ROOM {
            all.max.x -= PREVIEW;
            let place = rect(all.max.x, all.min.y, PREVIEW, all.height());
            let edge = ui.surface.separator();
            ui.painter().fill(rect(place.min.x, place.min.y, 1.0, place.height()), Corners::Sharp, edge);
            ui.at(ui.id().with("preview"), place, |ui| ui.clipped(place, |ui| self.preview_side(ui)));
        }
        let id = ui.id().with("files");
        ui.at(id, all, |ui| ui.clipped(all, |ui| self.files(ui)));
    }

    /// The tabs. Returns how high they are.
    fn tab_row(&mut self, ui: &mut Ui, all: Rect) -> f32 {
        let height = ui.ctx.theme.control_height;
        let place = rect(all.min.x + 10.0, all.min.y + 4.0, all.width() - 20.0, height);
        let (mut to, mut away, mut drop) = (None, None, None);
        ui.at(ui.id().with("tabs"), place, |ui| {
            Scroll::horizontal().id("tabs").width(place.width()).height(height).fade_sides(12.0, 12.0).show(ui, |ui| {
                ui.spacing = 4.0;
                for (i, t) in self.tabs.iter().enumerate() {
                    ui.keyed(t.id, |ui| {
                        let r = ui.add(Chip::new(side::title(&t.path)).selected(i == self.now).removable());
                        if r.changed {
                            away = Some(i);
                        } else if r.clicked {
                            to = Some(i);
                        }
                        drop = drop.take().or_else(|| drops::take(ui.ctx, r.rect, &t.path));
                    });
                }
            });
        });
        if let Some(i) = away {
            self.close_tab(i);
        } else if let Some(i) = to {
            self.now = i;
            self.tab().view.focus = true;
        }
        if let Some(work) = drop {
            self.start(work);
        }
        height + 8.0
    }

    /// What is looked for, and how it goes. Returns how high that is.
    fn search_row(&mut self, ui: &mut Ui, all: Rect) -> f32 {
        let height = ui.ctx.theme.control_height;
        let place = rect(all.min.x + 14.0, all.min.y + 4.0, all.width() - 24.0, height);
        let n = self.tab().entries.len();
        let mut closes = !self.is_busy(ui.ctx) && self.tab().view.rename.is_none() && self.tab().choice.marked.is_empty() && ui.ctx.take_escape();
        ui.at(ui.id().with("search"), place, |ui| {
            ui.row(|ui| {
                let Some(f) = &mut self.tab().find else { return };
                ui.checkbox(tr("Also in the text of files"), &mut f.contents);
                let words = match &mut f.run {
                    Some(run) if run.runs => {
                        if ui.add(Button::icon_only(icons::STOP).plain().small()).tooltip(ui, tr("Stop")).clicked {
                            // Dropping it ends the thread, and what was found stays.
                            f.run = None;
                        }
                        format!("{}: {n}", tr("Searching"))
                    }
                    _ if f.of.0.is_empty() => String::new(),
                    _ if n >= find::MOST => format!("{} {n}", tr("The first")),
                    _ => format!("{}: {n}", tr("Found")),
                };
                let caption = ui.ctx.theme.caption().max_lines(1);
                let ink = ui.surface.secondary();
                if ui.available_width() > 90.0 {
                    ui.text(&words, &caption, ink);
                }
                ui.row_right(|ui| closes |= ui.add(Button::icon_only(icons::CLOSE).plain().small()).tooltip(ui, tr("Close (Esc)")).clicked);
            });
        });
        if closes {
            self.stop_search(true);
            ui.ctx.request_repaint();
        }
        height + 8.0
    }

    /// The files, or why there are none.
    fn files(&mut self, ui: &mut Ui) {
        let has_keys = !self.is_busy(ui.ctx) && self.typing.is_none();
        let (grid, sort) = (self.grid, self.sort);
        let tab = &mut self.tabs[self.now];
        let folder = tab.path.clone();
        let searches = tab.find.as_ref().is_some_and(|f| !f.of.0.is_empty());
        let in_trash = tab.is_trash();
        let found_in = |e: &Entry| if e.note.is_empty() { find::place(&e.path, &folder) } else { e.note.clone() };
        let origin = |e: &Entry| e.note.clone();
        let last: Option<(&str, &dyn Fn(&Entry) -> String)> = if searches {
            Some((tr("Found in"), &found_in))
        } else if in_trash {
            Some((tr("From"), &origin))
        } else {
            None
        };
        let mut view = std::mem::take(&mut tab.view);
        let shown = Shown {
            entries: &tab.entries,
            key: (tab.id, &tab.path),
            folder: tab.find.is_none().then_some(tab.path.as_str()),
            grid,
            sort,
            cut: &self.cut,
            last,
            time: tr(if in_trash { "Deleted" } else { "Changed" }),
            has_keys,
        };
        let did = view.show(ui, &shown, &mut tab.choice, &mut self.looks);
        tab.view = view;

        if tab.entries.is_empty() && !tab.fresh {
            let all = ui.area();
            let place = rect(all.min.x, all.min.y + 30.0, all.width(), (all.height() - 30.0).max(0.0));
            let runs = tab.find.as_ref().and_then(|f| f.run.as_ref()).is_some_and(|r| r.runs);
            let (wrong, wants) = (tab.wrong, tab.find.as_ref().map(|f| !f.of.0.is_empty()));
            let act = ui
                .at(ui.id().with("nothing"), place, |ui| match (wrong, wants) {
                    (Some(e), _) => {
                        kit::empty(ui, icons::WARNING, tr("Cannot open this folder"), why(e), Some(tr("Go to Home"))).then(|| Act::Go("/home".into()))
                    }
                    _ if runs => None,
                    (_, Some(true)) => {
                        kit::empty(ui, icons::SEARCH, tr("Nothing found"), tr("Try fewer letters, or look in a folder further up."), None);
                        None
                    }
                    (_, Some(false)) => None,
                    _ if in_trash => {
                        kit::empty(ui, icons::TRASH, tr("The trash is empty"), tr("What you delete stays here until you empty it."), None);
                        None
                    }
                    _ => kit::empty(ui, icons::FOLDER_OPEN, tr("This folder is empty"), tr("Drag files here, or make something new."), Some(tr("New folder")))
                        .then_some(Act::NewFolder),
                })
                .inner;
            if let Some(a) = act {
                self.later.push(a);
                ui.ctx.request_repaint();
            }
        }
        for d in did {
            self.did(ui, d);
        }
        self.shelf(ui);
    }

    /// What can be done with the chosen files.
    fn shelf(&mut self, ui: &mut Ui) {
        let tab = &self.tabs[self.now];
        let (n, in_trash) = (tab.choice.marked.len(), tab.is_trash());
        let bytes: u64 = tab.choice.of(&tab.entries).iter().map(|e| e.size).sum();
        let room = ui.area().width() > 520.0;
        let frames = ui.ctx.dragged::<alovira::drag::Files>().is_some();
        let mut act = None;
        kit::shelf(ui, n > 0 && !frames, |ui| {
            let words = if n == 1 || !room { n.to_string() } else { format!("{} · {}", count(n), files::size(bytes)) };
            if n > 1 {
                ui.space(6.0);
                ui.secondary(words);
            }
            let all: &[(Icon, &str, Act)] = if in_trash {
                &[(icons::UNDO, "Put back", Act::PutBack), (icons::TRASH, "Delete for good", Act::Delete), (icons::INFO, "Properties", Act::Properties)]
            } else {
                &[
                    (icons::FOLDER_OPEN, "Open", Act::Open),
                    (icons::CUT, "Cut (Ctrl+X)", Act::Cut),
                    (icons::COPY, "Copy (Ctrl+C)", Act::Copy),
                    (icons::PENCIL, "Rename (F2)", Act::Rename),
                    (icons::INFO, "Properties", Act::Properties),
                    (icons::TRASH, "Move to Trash (Del)", Act::Trash),
                ]
            };
            for (i, (icon, name, a)) in all.iter().enumerate() {
                if *a == Act::Rename && n != 1 {
                    continue;
                }
                let clicked = if i == 0 && room {
                    ui.add(Button::new(tr(name)).icon(*icon).plain().small()).clicked
                } else {
                    ui.add(Button::icon_only(*icon).plain().small()).tooltip(ui, tr(name)).clicked
                };
                if clicked {
                    act = Some(a.clone());
                }
            }
        });
        if let Some(a) = act {
            self.later.push(a);
            ui.ctx.request_repaint();
        }
    }

    fn preview_side(&mut self, ui: &mut Ui) {
        let tab = &self.tabs[self.now];
        let all = tab.choice.of(&tab.entries);
        let looks = &mut self.looks;
        ui.padded(16.0, |ui| {
            ui.spacing = 8.0;
            match all.as_slice() {
                [e] => {
                    let place = ui.allocate(vec2(ui.available_width(), 220.0));
                    draw_large(ui, e, place, looks);
                    let style = ui.ctx.theme.body().weight(Weight::Semibold).max_lines(4);
                    let ink = ui.surface.text();
                    ui.text(&e.name, &style, ink);
                    let mut lines = vec![kind(&e.name, e.is_dir)];
                    if !e.is_dir {
                        lines.push(files::size(e.size));
                    }
                    if let Some(Seen::Picture(_, _, (w, h))) = seen(ui.ctx, e, looks) {
                        lines.push(format!("{w} × {h}"));
                    }
                    lines.push(names::full_time(e.time, &ui.ctx.theme.words.calendar));
                    lines.into_iter().for_each(|l| _ = ui.secondary(l));
                }
                some => {
                    let shown = if some.is_empty() { tab.entries.iter().collect::<Vec<_>>() } else { some.to_vec() };
                    let place = ui.allocate(vec2(ui.available_width(), 140.0));
                    let ink = ui.surface.tertiary();
                    ui.painter().icon(place.center(), 56.0, if some.is_empty() { icons::FOLDER } else { icons::DOCUMENTS }, ink);
                    let title = if some.is_empty() { side::title(&tab.path).to_owned() } else { count(some.len()) };
                    ui.subheading(title);
                    if some.is_empty() {
                        ui.secondary(count(shown.len()));
                    }
                    ui.secondary(files::size(shown.iter().map(|e| e.size).sum()));
                }
            }
        });
    }

    /// The menu for files, or for the folder.
    pub fn menu(&mut self, ui: &mut Ui) {
        let (at, on_files) = self.menu;
        let id = Self::menu_id();
        let chosen = if on_files { self.tab().chosen() } else { Vec::new() };
        let (in_trash, searches) = (self.tab().is_trash(), self.tab().find.is_some());
        let others = self.others.clone();
        let act = popup(ui, id, rect(at.x, at.y, 1.0, 1.0), 240.0, |ui| {
            let mut groups = if on_files { items_for(&chosen, &others, in_trash, searches) } else { items_of_folder(in_trash, searches) };
            groups.retain(|g| !g.is_empty());
            // An item is 38 points high and a line between groups about 4.
            let tall = groups.iter().map(|g| 38.0 * g.len() as f32 + 4.0).sum::<f32>();
            let room = ui.ctx.screen().height() - 40.0;
            if tall <= room {
                return show_items(ui, groups);
            }
            // A low window scrolls the menu, and what ends it comes into sight at once.
            if groups.len() > 2 {
                let last = groups.remove(groups.len() - 1);
                groups.insert(1, last);
            }
            Scroll::vertical().id("items").height(room).show(ui, |ui| show_items(ui, groups))
        });
        if let Some(a) = act.flatten() {
            self.later.push(a);
            self.tab().view.focus = true;
            ui.ctx.request_repaint();
        }
    }

    pub fn dialogs(&mut self, ui: &mut Ui) {
        self.questions(ui);
        if let Some(d) = &mut self.details {
            d.show(ui);
            if !d.open {
                self.details = None;
                self.refresh();
                self.tab().view.focus = true;
                ui.ctx.request_repaint();
            }
        }
        self.conflict(ui);
        self.look(ui);
    }

    fn questions(&mut self, ui: &mut Ui) {
        let Some(asks) = self.asks.take() else { return };
        let (mut open, cancel) = (true, tr("Cancel"));
        let answer = match &asks {
            Ask::Trouble(title, text) => ui.alert(&mut open, title, text, &[tr("OK")]),
            Ask::Delete { paths, trashed } => {
                let what = match (paths.as_slice(), trashed) {
                    ([one], false) => name_of(one).to_owned(),
                    _ => count(paths.len()),
                };
                let title = format!("{} {what}?", tr("Delete for good:"));
                ui.alert(&mut open, &title, tr("This cannot be undone."), &[cancel, tr("Delete")])
            }
            Ask::Empty => ui.alert(&mut open, tr("Empty the trash?"), tr("Everything in it is deleted for good."), &[cancel, tr("Empty trash")]),
        };
        match (answer, asks) {
            (Some(1), Ask::Delete { paths, trashed }) => self.start(if trashed { Work::Drop(paths) } else { Work::Delete(paths) }),
            (Some(1), Ask::Empty) => self.start(Work::EmptyTrash),
            (None, asks) if open => {
                self.asks = Some(asks);
                return;
            }
            _ => {}
        }
        self.tab().view.focus = true;
        ui.ctx.request_repaint();
    }

    /// Something has the same name already.
    fn conflict(&mut self, ui: &mut Ui) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.asks.is_some()) else { return };
        let Some(q) = job.asks.clone() else { return };
        let mut open = true;
        let answer = ui.modal(("conflict", job.id, &q.folder, &q.name), &mut open, 380.0, |ui| {
            ui.spacing = 10.0;
            ui.subheading(format!("{}: {}", tr("Already there"), q.name));
            let text = if q.merges { "Both are folders. Files of one can go into the other." } else { "What is replaced goes to the trash." };
            ui.secondary(tr(text));
            if !q.merges {
                let names = ui.ctx.theme.words.calendar;
                for (name, (size, time)) in [("There now", q.old), ("New", q.new)] {
                    ui.caption(format!("{}: {} · {}", tr(name), files::size(size), names::full_time(time, &names)));
                }
            }
            ui.caption(format!("{}: {}", tr("In"), q.folder));
            if q.more {
                ui.checkbox(tr("Do the same with all others"), &mut job.for_all);
            }
            ui.space(4.0);
            let width = ui.available_width();
            let half = 0.5 * (width - 8.0);
            let mut answer = None;
            ui.spacing = 8.0;
            let rows = [
                [("Stop", Answer::Stop), ("Skip", Answer::Skip)],
                [("Keep both", Answer::KeepBoth), (if q.merges { "Merge" } else { "Replace" }, Answer::Replace)],
            ];
            for row in rows {
                ui.row(|ui| {
                    for (name, a) in row {
                        let b = Button::new(tr(name)).width(half);
                        if ui.add(if a == Answer::KeepBoth { b.prominent() } else { b }).clicked {
                            answer = Some(a);
                        }
                    }
                });
            }
            answer
        });
        let answer = answer.flatten().or((!open).then_some(Answer::Stop));
        if let Some(a) = answer {
            job.reply(a);
            ui.ctx.request_repaint();
        }
    }

    /// The chosen file as large as the window allows. The arrow keys go to the others.
    fn look(&mut self, ui: &mut Ui) {
        if !self.large {
            return;
        }
        let looks = &mut self.looks;
        let tab = &mut self.tabs[self.now];
        let Some(e) =
            tab.choice.at.and_then(|i| tab.entries.get(i)).filter(|e| tab.choice.has(e)).or_else(|| tab.choice.of(&tab.entries).first().copied()).cloned()
        else {
            self.large = false;
            return;
        };
        let screen = ui.ctx.screen().size();
        let (mut open, mut wants) = (true, None);
        let width = (screen.x - 40.0).min(680.0);
        let by = i32::from(ui.ctx.input.take_key(Key::Right) || ui.ctx.input.take_key(Key::Down))
            - i32::from(ui.ctx.input.take_key(Key::Left) || ui.ctx.input.take_key(Key::Up));
        let closes = ui.ctx.input.take_key(Key::Space);
        ui.modal("look", &mut open, width, |ui| {
            ui.spacing = 10.0;
            let place = ui.allocate(vec2(ui.available_width(), (screen.y - 230.0).clamp(120.0, 460.0)));
            draw_large(ui, &e, place, looks);
            let style = ui.ctx.theme.body().weight(Weight::Semibold).max_lines(1);
            let ink = ui.surface.text();
            ui.text(&e.name, &style, ink);
            ui.row(|ui| {
                ui.caption(if e.is_dir { kind(&e.name, true) } else { format!("{} · {}", kind(&e.name, false), files::size(e.size)) });
                ui.row_right(|ui| {
                    if e.trashed.is_none() && ui.button(tr("Open")).clicked {
                        wants = Some(Act::Open);
                    }
                    if ui.prominent_button(tr("Done")).clicked {
                        wants = Some(Act::Look);
                    }
                });
            });
        });
        if by != 0 && !tab.entries.is_empty() {
            let now = tab.choice.at.unwrap_or(0) as i64 + i64::from(by);
            tab.choice.only(&tab.entries, now.clamp(0, tab.entries.len() as i64 - 1) as usize);
            tab.view.reveal = true;
            ui.ctx.request_repaint();
        }
        if !open || closes || wants.is_some() {
            self.large = false;
            self.tab().view.focus = true;
            self.later.extend(wants.filter(|w| *w == Act::Open));
            ui.ctx.request_repaint();
        }
    }
}

fn seen(ctx: &mut Context, e: &Entry, looks: &mut Looks) -> Option<Seen> {
    if e.is_dir || !matches!(files::kind(&e.name), Some("image" | "text" | "web") | None) { Some(Seen::Nothing) } else { looks.get(ctx, e, LARGE) }
}

/// A picture, the beginning of a text, or a large icon.
fn draw_large(ui: &mut Ui, e: &Entry, place: Rect, looks: &mut Looks) {
    match seen(ui.ctx, e, looks) {
        Some(Seen::Picture(id, size, _)) => ui.painter().image(fit(size, place), 6.0, id),
        Some(Seen::Text(text)) => {
            let fill = ui.surface.fill();
            let corners = ui.ctx.theme.corners(8.0, place.size());
            ui.painter().fill(place, corners, fill);
            let inner = place.shrink(10.0);
            let size = if place.width() > 400.0 { 12.5 } else { 10.5 };
            let words = ui.layout_text(&text, &TextStyle::new(size).monospace(), Some(inner.width()));
            let ink = ui.surface.text();
            ui.clipped(inner, |ui| ui.painter().text(inner.min, &words, ink));
        }
        // Not known yet. An icon would only flash.
        None => {}
        Some(Seen::Nothing) => {
            let name = if e.is_dir { "folder" } else { files::icon_of(&e.path) };
            if let Some(i) = program_icon(ui.ctx, name, 96.0) {
                ui.painter().image(Rect::from_center_size(place.center(), Vec2::splat(96.0)), 0.0, i);
            }
        }
    }
}

fn show_items(ui: &mut Ui, groups: Vec<Vec<Item>>) -> Option<Act> {
    let mut act = None;
    for (i, group) in groups.into_iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        for (icon, name, keys, a) in group {
            let item = MenuItem::new(name).icon(icon).shortcut(keys);
            let item = if matches!(a, Act::Trash | Act::Delete | Act::EmptyTrash) { item.destructive() } else { item };
            if ui.add(item).clicked {
                act = Some(a);
            }
        }
    }
    act
}

type Item = (Icon, String, &'static str, Act);

fn item(icon: Icon, name: &str, keys: &'static str, act: Act) -> Item {
    (icon, tr(name).into(), keys, act)
}

/// The programs besides the usual one that open a single chosen file: those of the system by name,
/// and then the apps of the user by path.
pub fn others_for(chosen: &[Entry]) -> Vec<String> {
    let [e] = chosen else { return Vec::new() };
    if e.is_dir {
        return Vec::new();
    }
    let own = files::program_for(&e.path);
    let all = files::kind(&e.name).and_then(|k| files::KINDS.iter().find(|x| x.0 == k)).map_or(&["notepad"][..], |k| k.1);
    let here = all.iter().filter(|p| Some(**p) != own && apps::is_installed(p)).map(|p| (*p).to_owned());
    // Without a program of the system, the first of the apps is the usual one.
    let skip = usize::from(!own.is_some_and(apps::is_installed));
    here.chain(apps::openers_of(&e.path).into_iter().skip(skip)).collect()
}

fn items_for(chosen: &[Entry], others: &[String], in_trash: bool, searches: bool) -> Vec<Vec<Item>> {
    if in_trash {
        return vec![
            vec![item(icons::UNDO, "Put back", "", Act::PutBack), item(icons::EYE, "Look inside", "Space", Act::Look)],
            vec![item(icons::INFO, "Properties", "Alt+Enter", Act::Properties), item(icons::TRASH, "Delete for good", "Del", Act::Delete)],
        ];
    }
    let one = if let [one] = chosen { Some(one) } else { None };
    let files = !chosen.iter().any(|e| e.is_dir);
    let mut first = vec![item(icons::FOLDER_OPEN, "Open", "Enter", Act::Open)];
    for p in others {
        let title = if p.starts_with('/') { apps::name_at(p) } else { apps::title_of(p).to_string() };
        first.push((icons::APPS, format!("{} {title}", tr("Open with")), "", Act::OpenWith(p.clone())));
    }
    if chosen.iter().all(|e| e.is_dir) {
        first.push(item(icons::PLUS, "Open in new tab", "Ctrl+Enter", Act::OpenTab));
    }
    if one.is_some() && searches {
        first.push(item(icons::FOLDER, "Show in its folder", "", Act::ShowFolder));
    }
    let mut change = vec![
        item(icons::CUT, "Cut", "Ctrl+X", Act::Cut),
        item(icons::COPY, "Copy", "Ctrl+C", Act::Copy),
        item(icons::COPY, "Duplicate", "Ctrl+D", Act::Duplicate),
    ];
    if one.is_some() {
        change.push(item(icons::PENCIL, "Rename", "F2", Act::Rename));
    }
    let mut tools = vec![item(icons::ARCHIVE, "Make an archive…", "", Act::Pack)];
    if files && chosen.len() == 2 {
        tools.push(item(icons::SPLIT, "Compare", "", Act::Compare));
    }
    if one.is_some_and(|e| e.is_dir) {
        tools.push(item(icons::PIE_CHART, "What takes the space", "", Act::Space));
        tools.push(item(icons::TERMINAL, "Open in Terminal", "", Act::Terminal));
    }
    tools.push(item(icons::DOCUMENT, "Copy path", "Ctrl+Shift+C", Act::CopyPath));
    vec![first, change, tools, vec![item(icons::INFO, "Properties", "Alt+Enter", Act::Properties), item(icons::TRASH, "Move to Trash", "Del", Act::Trash)]]
}

fn items_of_folder(in_trash: bool, searches: bool) -> Vec<Vec<Item>> {
    if in_trash {
        return vec![vec![item(icons::REFRESH, "Refresh", "F5", Act::Refresh), item(icons::TRASH, "Empty trash…", "", Act::EmptyTrash)]];
    }
    let mut out = Vec::new();
    if !searches {
        out.push(vec![
            item(icons::FOLDER_PLUS, "New folder", "Ctrl+Shift+N", Act::NewFolder),
            item(icons::DOCUMENT_TEXT, "New text file", "", Act::NewText),
            item(icons::PASTE, "Paste", "Ctrl+V", Act::Paste),
        ]);
    }
    out.push(vec![item(icons::CHECK, "Select all", "Ctrl+A", Act::SelectAll), item(icons::REFRESH, "Refresh", "F5", Act::Refresh)]);
    out.push(vec![
        item(icons::TERMINAL, "Open in Terminal", "", Act::Terminal),
        item(icons::PIE_CHART, "What takes the space", "", Act::Space),
        item(icons::INFO, "Properties", "Alt+Enter", Act::Properties),
    ]);
    out
}
