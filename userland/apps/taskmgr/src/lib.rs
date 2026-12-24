//! Task Manager: what runs and what it needs, how busy the machine is, what is in it, and which
//! programs start with it. `taskmgr performance|system|startup` opens a page.

mod pages;
mod sample;

use std::rc::Rc;

use alovira::prelude::*;
use alovira::{Key, apps, files, icons, kit, program_icon, startup};

use sample::{Row, Stats};

const TICK: u32 = 1;
const TICK_MS: u64 = 1000;

const PROGRAMS: usize = 0;
const PERFORMANCE: usize = 1;
const SYSTEM: usize = 2;
const STARTUP: usize = 3;
const PAGES: [(&str, Icon, &str); 4] = [
    ("programs", icons::APPS, "Programs"),
    ("performance", icons::LINE_CHART, "Performance"),
    ("system", icons::INFO, "System"),
    ("startup", icons::POWER, "Startup"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum By {
    Name,
    Cpu,
    Memory,
    Threads,
    Core,
    Pid,
}

struct Manager {
    page: usize,
    stats: Stats,
    /// The first numbers come sooner than the next ones.
    quick: bool,
    search: String,
    /// The search field gets the keyboard.
    finding: bool,
    field: Option<Id>,
    by: By,
    descending: bool,
    chosen: Option<u32>,
    /// A program of the system that shall end, if the user agrees.
    asks: Option<(u32, String)>,
    /// What went wrong: a title and a text.
    wrong: Option<(String, String)>,
    startup: Vec<startup::Entry>,
    /// All programs, while one is being chosen for the start.
    installed: Vec<(String, String)>,
    adding: bool,
}

/// What a program is called on the screen.
fn title(name: &str) -> Rc<str> {
    match name {
        "desktop" => tr("Desktop").into(),
        _ => apps::title_of(name),
    }
}

/// Without these the user cannot go on as before.
fn is_system(r: &Row) -> bool {
    matches!(r.name.as_str(), "desktop" | "recovery" | "installer")
}

fn sort(rows: &mut [Row], by: By, descending: bool) {
    rows.sort_by(|a, b| {
        let o = match by {
            By::Name => title(&a.name).to_lowercase().cmp(&title(&b.name).to_lowercase()),
            By::Cpu => a.cpu.total_cmp(&b.cpu),
            By::Memory => a.memory.cmp(&b.memory),
            By::Threads => a.threads.cmp(&b.threads),
            By::Core => a.core.cmp(&b.core),
            By::Pid => a.pid.cmp(&b.pid),
        };
        // The same order in every second for those that are equal.
        if descending { o.reverse() } else { o }.then(a.pid.cmp(&b.pid))
    });
}

fn fits(r: &Row, words: &[String]) -> bool {
    let all = format!("{} {} {}", r.name, title(&r.name), r.pid).to_lowercase();
    words.iter().all(|w| all.contains(w.as_str()))
}

impl Program for Manager {
    fn setup(&mut self, _ctx: &mut Context) {
        rt::win::timer_set(TICK, TICK_MS / 4);
    }

    fn system_event(&mut self, _ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == abi::ev::TIMER && e.code == TICK {
            if std::mem::take(&mut self.quick) {
                rt::win::timer_set(TICK, TICK_MS);
            }
            self.stats.update();
            return true;
        }
        false
    }

    fn header(&mut self, ui: &mut Ui) {
        kit::sections_menu(ui, &mut self.page, &rows());
        ui.row_right(|ui| match self.page {
            PROGRAMS if !kit::is_narrow(ui) => self.field(ui, 220.0),
            SYSTEM if ui.add(Button::icon_only(icons::COPY).clear().small()).tooltip(ui, tr("Copy everything")).clicked => {
                let text = pages::facts()
                    .iter()
                    .map(|(name, all)| format!("{name}\n{}\n", all.iter().map(|f| format!("  {}: {}\n", f.0, f.1)).collect::<String>()))
                    .collect::<String>();
                ui.ctx.copy_text(text);
                ui.toast_with(icons::CHECK, tr("Copied"));
            }
            STARTUP if ui.add(Button::icon_only(icons::PLUS).clear().small()).tooltip(ui, tr("Add a program")).clicked => self.add(),
            _ => {}
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let mut page = self.page;
        kit::sections(ui, &mut page, &rows(), |ui, now| match now {
            PROGRAMS => self.programs(ui),
            PERFORMANCE => pages::performance(ui, &self.stats),
            SYSTEM => pages::system(ui),
            _ => self.starts(ui),
        });
        self.page = page;
        self.questions(ui);
    }
}

fn rows() -> [(Icon, &'static str); 4] {
    PAGES.map(|p| (p.1, tr(p.2)))
}

impl Manager {
    fn new(page: usize) -> Self {
        Self {
            page,
            stats: Stats::new(),
            quick: true,
            search: String::new(),
            finding: false,
            field: None,
            by: By::Cpu,
            descending: true,
            chosen: None,
            asks: None,
            wrong: None,
            startup: startup::read(),
            installed: Vec::new(),
            adding: false,
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        for (i, c) in ('1'..='4').enumerate() {
            if ui.ctx.input.take_shortcut(c) {
                self.page = i;
            }
        }
        if ui.ctx.input.take_shortcut('f') {
            self.page = PROGRAMS;
            self.finding = true;
            ui.ctx.request_repaint();
        }
        if self.page == STARTUP && ui.ctx.input.take_shortcut('n') {
            self.add();
        }
    }

    fn field(&mut self, ui: &mut Ui, width: f32) {
        let r = ui.add(TextField::new(tr("Find a program"), &mut self.search).search().width(width));
        self.field = Some(r.id);
        if std::mem::take(&mut self.finding) {
            ui.ctx.set_focus(Some(r.id));
        }
    }

    // ---- programs --------------------------------------------------------------------

    fn programs(&mut self, ui: &mut Ui) {
        let words: Vec<String> = self.search.split_whitespace().map(str::to_lowercase).collect();
        let mut rows: Vec<Row> = self.stats.rows.iter().filter(|r| fits(r, &words)).cloned().collect();
        sort(&mut rows, self.by, self.descending);
        let mut clicked = false;
        ui.padded(12.0, |ui| {
            if kit::is_narrow(ui) {
                let width = ui.available_width();
                self.field(ui, width);
            }
            let m = rt::sysinfo();
            let used = m.total_mem.saturating_sub(m.free_mem);
            let cpu = sample::last(&self.stats.cpu);
            // Nothing is known in the first moment.
            let percent = if cpu.is_finite() { format!("{cpu:.0}%") } else { "–".into() };
            kit::stats(
                ui,
                &[
                    kit::Stat {
                        icon: icons::GAUGE,
                        name: tr("Processor"),
                        value: &percent,
                        detail: &format!("{} {}", m.ncpu, tr("cores")),
                        share: Some(cpu / 100.0),
                    },
                    kit::Stat {
                        icon: icons::MEMORY,
                        name: tr("Memory"),
                        value: &files::size(used),
                        detail: &format!("{} {}", tr("of"), files::size(m.total_mem)),
                        share: Some(used as f32 / m.total_mem.max(1) as f32),
                    },
                    kit::Stat { icon: icons::APPS, name: tr("Programs"), value: &self.stats.rows.len().to_string(), detail: "", share: None },
                ],
            );
            clicked = self.table(ui, &rows);
        });
        let chosen = rows.iter().find(|r| Some(r.pid) == self.chosen).cloned();
        if chosen.is_none() {
            self.chosen = None;
        }
        // The keys of the search field are its own.
        let writes = self.field.is_some() && ui.ctx.focus() == self.field;
        if let Some(r) = chosen.as_ref().filter(|_| ui.ctx.has_keyboard() && !writes) {
            if ui.ctx.input.take_key(Key::Delete) {
                self.end(r);
            } else if ui.ctx.take_escape() {
                self.chosen = None;
            }
        }
        let mut menu = Response::idle(ui.id().with("programs"), ui.area());
        menu.pointer = ui.ctx.input.pointer;
        menu.secondary_clicked = clicked;
        menu.context_menu(ui, |ui| {
            let Some(r) = &chosen else { return };
            self.actions(ui, r, true);
        });
        kit::shelf(ui, chosen.is_some(), |ui| {
            if let Some(r) = &chosen {
                self.actions(ui, r, false);
            }
        });
    }

    /// Returns whether a program was clicked with the other button.
    fn table(&mut self, ui: &mut Ui, rows: &[Row]) -> bool {
        let width = ui.available_width();
        let mut all = vec![(By::Name, Column::new(tr("Name")).fill().sortable().width(130.0))];
        // The title needs room for the arrow next to it, in every language.
        let style = ui.ctx.theme.body().weight(Weight::Semibold);
        let mut number = |title: &'static str, w: f32| {
            let words = ui.layout_text(tr(title), &style, None).size.x;
            Column::new(tr(title)).at_end().largest_first().width(w.max(words + 44.0))
        };
        all.push((By::Cpu, number("Processor", 104.0)));
        all.push((By::Memory, number("Memory", 104.0)));
        if width > 520.0 {
            all.push((By::Threads, number("Threads", 88.0)));
        }
        if width > 600.0 {
            all.push((By::Core, number("Core", 76.0)));
            all.push((By::Pid, number("Number", 84.0)));
        }
        let (keys, columns): (Vec<By>, Vec<Column>) = all.into_iter().unzip();
        let sort = keys.iter().position(|k| *k == self.by).map(|column| alovira::Sort { column, descending: self.descending });
        let mut at = rows.iter().position(|r| Some(r.pid) == self.chosen).map(|row| GridCell { row, column: 0 });
        // The bar for what is chosen lies below the table, not on it.
        let height = ui.available_height() - if at.is_some() { 64.0 } else { 0.0 };
        let mut over = None;
        let grid = DataGrid::new(tr("Programs"), &columns).sort(sort).selected(&mut at).height(height).empty(tr("No program found")).keys(|i| rows[i].pid);
        let event = grid
            .draw(|ui, c| {
                let (place, r) = (ui.area(), &rows[c.row]);
                if ui.ctx.input.pointer.is_some_and(|p| ui.clip().contains(p) && p.y >= place.min.y && p.y < place.max.y) {
                    over = Some(c.row);
                }
                if keys[c.column] == By::Cpu && r.cpu >= 1.0 {
                    let accent = ui.ctx.theme.accent.alpha(0.08 + 0.3 * (r.cpu / 50.0).min(1.0));
                    let corners = ui.ctx.theme.corners(6.0, place.size());
                    ui.painter().fill(place.expand2(vec2(6.0, -4.0)), corners, accent);
                }
                if keys[c.column] != By::Name {
                    return false;
                }
                let icon = Rect::from_center_size(vec2(place.min.x + 10.0, place.center().y), Vec2::splat(20.0));
                if let Some(image) = program_icon(ui.ctx, &r.name, 20.0) {
                    ui.painter().image(icon, 0.0, image);
                }
                let style = ui.ctx.theme.body().max_lines(1);
                let text = ui.layout_text(&title(&r.name), &style, Some((place.width() - 30.0).max(8.0)));
                let ink = ui.surface.text();
                ui.painter().text(vec2(place.min.x + 30.0, place.center().y - 0.5 * text.size.y), &text, ink);
                true
            })
            .show(ui, rows.len(), |c| {
                let r = &rows[c.row];
                match keys[c.column] {
                    By::Name => title(&r.name).to_string(),
                    By::Cpu => format!("{:.1}%", r.cpu),
                    By::Memory => files::size(r.memory),
                    By::Threads => r.threads.to_string(),
                    By::Core => r.core.to_string(),
                    By::Pid => r.pid.to_string(),
                }
                .into()
            });
        self.chosen = at.and_then(|c| rows.get(c.row)).map(|r| r.pid);
        match event {
            Some(GridEvent::Sorted(s)) => (self.by, self.descending) = (keys[s.column], s.descending),
            Some(GridEvent::Opened(i)) => show_window(&rows[i]),
            _ => {}
        }
        let clicked = over.filter(|_| ui.ctx.input.secondary_clicked && !ui.ctx.is_covered());
        if let Some(i) = clicked {
            self.chosen = Some(rows[i].pid);
        }
        clicked.is_some()
    }

    /// What can be done with a program, in the menu or in the bar at the bottom.
    fn actions(&mut self, ui: &mut Ui, r: &Row, menu: bool) {
        let one = |ui: &mut Ui, icon: Icon, text: &str, keys: &str, ends: bool| {
            if menu {
                let item = MenuItem::new(text).icon(icon).shortcut(keys);
                ui.add(if ends { item.destructive() } else { item }).clicked
            } else {
                let b = Button::new(text).icon(icon).small();
                let danger = ui.ctx.theme.danger;
                ui.add(if ends { b.tinted(danger) } else { b.clear() }).clicked
            }
        };
        if r.windows > 0 {
            if one(ui, icons::DISPLAY, tr("Show"), "Enter", false) {
                show_window(r);
            }
            if !is_system(r) && one(ui, icons::CLOSE, tr("Close"), "", false) {
                windows_of(r).for_each(|id| _ = rt::win::wm_config(abi::wm::CLOSE, id));
            }
        }
        if one(ui, icons::CIRCLE_STOP, tr("End task"), "Delete", true) {
            self.end(r);
        }
    }

    /// Ends a program, or asks first.
    fn end(&mut self, r: &Row) {
        if r.pid <= 1 {
            self.wrong = Some((tr("Cannot end it").into(), tr("This system process cannot be ended.").into()));
        } else if is_system(r) {
            self.asks = Some((r.pid, r.name.clone()));
        } else {
            self.kill(r.pid, &r.name);
        }
    }

    fn kill(&mut self, pid: u32, name: &str) {
        // While the question was there, the number may have gone to another program.
        if !rt::proc::ps().iter().any(|p| p.pid == pid && p.name() == name) {
            return;
        }
        match rt::proc::kill(pid) {
            Ok(()) => {
                rt::println!("taskmgr: ended {name} ({pid})");
                self.stats.rows.retain(|r| r.pid != pid);
                self.chosen = None;
            }
            Err(e) => {
                rt::println!("taskmgr: cannot end {name} ({pid}): {}", abi::err::name(e));
                let why = if e == -abi::err::EPERM { tr("It belongs to the system or to another user.").into() } else { abi::err::name(e).to_owned() };
                self.wrong = Some((format!("{} {}", tr("Cannot end"), title(name)), why));
            }
        }
    }

    fn questions(&mut self, ui: &mut Ui) {
        if let Some((pid, name)) = self.asks.clone() {
            let mut open = true;
            let what = if name == "desktop" {
                tr("The bar and the pictures go away for a moment, and the desktop starts again. Other programs go on.")
            } else {
                tr("It is a part of the system. What it does right now is lost.")
            };
            let answer = ui.alert(&mut open, &format!("{} {}?", tr("End"), title(&name)), what, &[tr("End task"), tr("Cancel")]);
            if answer == Some(0) {
                self.kill(pid, &name);
            }
            if answer.is_some() || !open {
                self.asks = None;
            }
        }
        if let Some((title, text)) = &self.wrong {
            let mut open = true;
            if ui.alert(&mut open, title, text, &[tr("OK")]).is_some() || !open {
                self.wrong = None;
            }
        }
    }

    // ---- programs that start by themselves -------------------------------------------

    fn add(&mut self) {
        self.installed = startup::installed();
        self.installed.retain(|a| self.startup.iter().all(|e| e.name != a.0));
        self.adding = true;
    }

    fn starts(&mut self, ui: &mut Ui) {
        let mut new = self.startup.clone();
        if new.is_empty() {
            let text = tr("Programs in this list open by themselves after the computer has started.");
            if kit::empty(ui, icons::POWER, tr("Nothing starts by itself"), text, Some(tr("Add a program"))) {
                self.add();
            }
        } else {
            kit::page(ui, "startup", tr("Startup"), |ui| {
                ui.secondary(tr("These programs open by themselves after the computer has started."));
                kit::card(ui, |ui| {
                    let mut gone = None;
                    for (i, e) in new.iter_mut().enumerate() {
                        ui.keyed(e.name.clone(), |ui| {
                            ui.setting(&*title(&e.name), |ui| {
                                if let Some(icon) = program_icon(ui.ctx, &e.name, 24.0) {
                                    let place = ui.allocate(Vec2::splat(24.0));
                                    ui.painter().image(place, 0.0, icon);
                                }
                                ui.add(Toggle::new(&*title(&e.name), &mut e.on).hide_label());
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
                if ui.add(Button::new(tr("Add a program")).icon(icons::PLUS)).clicked {
                    self.add();
                }
            });
        }
        let items: Vec<PaletteItem> = self.installed.iter().map(|a| PaletteItem::new(a.1.as_str()).icon(icons::PLUS).keywords(a.0.as_str())).collect();
        if let Some(i) = CommandPalette::new(tr("Find a program")).empty(tr("No program found")).show(ui, &mut self.adding, &items) {
            new.push(startup::Entry { name: self.installed[i].0.clone(), on: true });
        }
        if new != self.startup {
            match startup::write(&new) {
                Ok(()) => {
                    rt::println!("taskmgr: {} programs start with the computer", new.iter().filter(|e| e.on).count());
                    self.startup = new;
                }
                Err(e) => self.wrong = Some((tr("Cannot keep the list").into(), e.to_string())),
            }
            ui.ctx.request_repaint();
        }
    }
}

fn windows_of(r: &Row) -> impl Iterator<Item = usize> {
    let pid = r.pid;
    rt::win::windows().into_iter().filter(move |w| w.pid == pid && w.is_listed()).map(|w| w.id as usize)
}

fn show_window(r: &Row) {
    if let Some(id) = windows_of(r).last() {
        rt::win::wm_config(abi::wm::ACTIVATE, id);
    }
}

pub fn main() {
    let page = rt::args().first().and_then(|a| PAGES.iter().position(|p| p.0 == a)).unwrap_or(PROGRAMS);
    App::new("Task Manager").size(900.0, 600.0).run_program(Manager::new(page));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, name: &str, cpu: f32, memory: u64) -> Row {
        Row { pid, name: name.into(), cpu, memory, threads: 1, windows: 0, core: 0, works: false }
    }

    #[test]
    fn programs_that_are_equal_keep_their_order() {
        let mut all = [row(9, "b", 0.0, 5), row(3, "a", 0.0, 7), row(5, "c", 2.0, 1)];
        let pids = |all: &[Row]| all.iter().map(|r| r.pid).collect::<Vec<_>>();
        sort(&mut all, By::Cpu, true);
        assert_eq!(pids(&all), [5, 3, 9]);
        sort(&mut all, By::Memory, false);
        assert_eq!(pids(&all), [5, 9, 3]);
        sort(&mut all, By::Name, false);
        assert_eq!(pids(&all), [3, 9, 5]);
    }

    #[test]
    fn every_word_must_fit() {
        let words = |t: &str| t.split(' ').map(str::to_lowercase).collect::<Vec<_>>();
        let r = row(42, "demo-app", 0.0, 0);
        assert!(fits(&r, &words("DEMO 42")) && !fits(&r, &words("demo 7")) && fits(&r, &[]));
    }

    #[test]
    fn the_desktop_does_not_end_without_a_question() {
        assert!(is_system(&row(7, "desktop", 0.0, 0)) && !is_system(&row(8, "files", 0.0, 0)));
    }
}
