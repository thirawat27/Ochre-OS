//! System Log: what the kernel and the programs wrote since the start, and the crash reports in
//! `/home/logs`.
//!
//! From a terminal: `logs --grep TEXT` prints the lines of the log that contain TEXT and how many
//! there were.

mod line;

use std::collections::HashSet;

use alovira::input::Event;
use alovira::prelude::*;
use alovira::{FileDialog, Key, icons, kit};

use line::{Filter, Level, Line};

const TICK: u32 = 1;
const TICK_MS: u64 = 1000;
const REPORTS: &str = "/home/logs";
const MOST_REPORTS: usize = 50;
/// A report is a page or two. What is longer is something else.
const MOST_BYTES: u64 = 1 << 20;
const MAX_FILTER: usize = 100;
const LEVELS: [&str; 3] = ["All", "Warnings", "Errors"];

struct Logs {
    /// 0 is the log, then the crash reports.
    section: usize,
    /// Names of the files, the newest first.
    reports: Vec<String>,
    text: String,
    lines: Vec<Line>,
    filter: Filter,
    /// New lines come in by themselves, and the last one stays in view.
    follow: bool,
    to_end: bool,
    /// Keys of the lines that are selected, the one where that began, and the last one.
    marked: HashSet<u64>,
    from: Option<u64>,
    at: Option<u64>,
    /// The search field gets the keyboard.
    finding: bool,
    field: Option<Id>,
    wrong: Option<String>,
}

fn reports() -> Vec<String> {
    let mut all: Vec<String> = rt::fs::read_dir(REPORTS).unwrap_or_default().iter().filter(|e| e.is_dir == 0).map(|e| e.name().to_owned()).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.truncate(MOST_REPORTS);
    all
}

/// "crash-20261223-101500-files.txt" as "23/12 10:15 files", or the name itself.
fn report_title(name: &str) -> String {
    let short = || {
        let n = name.strip_prefix("crash-")?.strip_suffix(".txt")?;
        let (day, clock) = (n.get(..8)?, n.get(9..13)?);
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        (digits(day) && digits(clock))
            .then(|| format!("{}/{} {}:{} {}", &day[6..], &day[4..6], &clock[..2], &clock[2..], n.get(16..).unwrap_or("")).trim_end().to_owned())
    };
    short().unwrap_or_else(|| name.into())
}

impl Program for Logs {
    fn setup(&mut self, _ctx: &mut Context) {
        rt::win::timer_set(TICK, TICK_MS);
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == abi::ev::TIMER && e.code == TICK {
            if self.follow && self.section == 0 && self.read() {
                ctx.request_repaint();
            }
            return true;
        }
        if e.kind == abi::ev::KEY_DOWN && e.code == abi::key::f(5) {
            self.look_again();
            return true;
        }
        false
    }

    fn header(&mut self, ui: &mut Ui) {
        let rows = self.rows();
        let before = self.section;
        kit::sections_menu(ui, &mut self.section, &rows);
        self.turn(before);
        ui.row_right(|ui| {
            let r = ui.add(Button::icon_only(icons::SAVE).clear().small()).tooltip(ui, tr("Save as… (Ctrl+S)"));
            if r.clicked {
                self.save(ui);
            }
            // Without room for it there is still the key.
            if !kit::is_narrow(ui) && ui.add(Button::icon_only(icons::REFRESH).clear().small()).tooltip(ui, tr("Read again (F5)")).clicked {
                self.look_again();
            }
            if self.section == 0
                && ui.add(Button::icon_only(icons::ARROW_TO_BOTTOM).clear().small().selected(self.follow)).tooltip(ui, tr("Follow new lines")).clicked
            {
                self.follow = !self.follow;
                self.to_end = self.follow;
            }
            if !kit::is_narrow(ui) {
                self.field(ui, 220.0);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let (rows, before) = (self.rows(), self.section);
        let mut section = self.section;
        kit::sections(ui, &mut section, &rows, |ui, _| self.page(ui));
        self.section = section;
        self.turn(before);
        if let Some(files) = ui.ctx.chosen_files("save") {
            if let Some(path) = files.first() {
                self.write(ui, &path.to_string_lossy());
            }
        }
        if let Some(text) = &self.wrong {
            let mut open = true;
            if ui.alert(&mut open, tr("That did not work"), text, &[tr("OK")]).is_some() || !open {
                self.wrong = None;
            }
        }
    }
}

impl Logs {
    fn new() -> Self {
        let mut l = Self {
            section: 0,
            reports: reports(),
            text: String::new(),
            lines: Vec::new(),
            filter: Filter::default(),
            follow: true,
            to_end: true,
            marked: HashSet::new(),
            from: None,
            at: None,
            finding: false,
            field: None,
            wrong: None,
        };
        l.read();
        l
    }

    fn rows(&self) -> Vec<(Icon, String)> {
        let log = (icons::TERMINAL, tr("System log").to_owned());
        std::iter::once(log).chain(self.reports.iter().map(|r| (icons::BUG, report_title(r)))).collect()
    }

    /// Reads what is shown. Returns whether it is something else than before.
    fn read(&mut self) -> bool {
        let text = match self.section.checked_sub(1).and_then(|i| self.reports.get(i)) {
            None => rt::dmesg(),
            Some(name) => {
                let path = format!("{REPORTS}/{name}");
                match std::fs::metadata(&path) {
                    Ok(m) if m.len() > MOST_BYTES => tr("The file is too large.").into(),
                    _ => rt::fs::read_to_string(&path).unwrap_or_else(|e| format!("{}: {}", tr("Cannot open the file"), abi::err::name(e))),
                }
            }
        };
        if text == self.text {
            return false;
        }
        self.lines = line::read(&text);
        self.text = text;
        true
    }

    fn look_again(&mut self) {
        let open = self.section.checked_sub(1).and_then(|i| self.reports.get(i)).cloned();
        self.reports = reports();
        // The report that is open keeps its place, also when a newer one came.
        self.section = open.and_then(|o| self.reports.iter().position(|r| *r == o)).map_or(0, |i| i + 1);
        self.read();
    }

    /// Another section was chosen.
    fn turn(&mut self, before: usize) {
        if self.section != before {
            self.unmark();
            self.filter = Filter { search: std::mem::take(&mut self.filter.search), ..Filter::default() };
            self.to_end = self.section == 0;
            self.read();
        }
    }

    fn unmark(&mut self) {
        self.marked.clear();
        (self.from, self.at) = (None, None);
    }

    fn field(&mut self, ui: &mut Ui, width: f32) {
        let r = ui.add(TextField::new(tr("Find in the log"), &mut self.filter.search).search().max_length(MAX_FILTER).width(width));
        self.field = Some(r.id);
        if std::mem::take(&mut self.finding) {
            ui.ctx.set_focus(Some(r.id));
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() {
            return;
        }
        if ui.ctx.input.take_shortcut('f') {
            self.finding = true;
            ui.ctx.request_repaint();
        }
        if ui.ctx.input.take_shortcut('s') {
            self.save(ui);
        }
        // The rest belongs to the search field while one writes there.
        if self.field.is_some() && ui.ctx.focus() == self.field {
            return;
        }
        if ui.ctx.input.take_shortcut('a') {
            self.marked = self.filter.of(&self.lines).into_iter().map(|i| self.lines[i].key).collect();
        }
        if ui.ctx.input.take_shortcut('c') {
            self.copy(ui);
        }
        if !self.marked.is_empty() && ui.ctx.take_escape() {
            self.unmark();
        }
    }

    /// The selected lines, or all that are shown.
    fn chosen(&self) -> String {
        let shown = self.filter.of(&self.lines);
        let some = shown.iter().any(|i| self.marked.contains(&self.lines[*i].key));
        shown.into_iter().map(|i| &self.lines[i]).filter(|l| !some || self.marked.contains(&l.key)).map(|l| format!("{}\n", l.text)).collect()
    }

    fn copy(&mut self, ui: &mut Ui) {
        ui.ctx.copy_text(self.chosen());
        ui.toast_with(icons::CHECK, tr("Copied"));
    }

    fn save(&mut self, ui: &mut Ui) {
        let (y, mo, d, h, mi, s) = rt::time::civil(rt::time::local_secs());
        let name = format!("System log {y}-{mo:02}-{d:02} {h:02}{mi:02}{s:02}.txt");
        _ = std::fs::create_dir_all("/home/Documents");
        ui.ctx.choose_files(FileDialog::save("save").title(tr("Save the log")).kind(tr("Text"), &["txt"]).starts_in("/home/Documents").file_name(name));
    }

    fn write(&mut self, ui: &mut Ui, path: &str) {
        let said = match rt::fs::write(path, self.chosen().as_bytes()) {
            Ok(()) => {
                ui.toast_with(icons::CHECK, format!("{} {path}", tr("Saved to")));
                format!("Saved to {path}")
            }
            Err(e) => {
                self.wrong = Some(format!("{}: {}", tr("Cannot save"), abi::err::name(e)));
                format!("Cannot save: {}", abi::err::name(e))
            }
        };
        rt::log(&format!("logs: {said}"));
    }

    // ---- the page --------------------------------------------------------------------

    fn page(&mut self, ui: &mut Ui) {
        let shown = self.filter.of(&self.lines);
        ui.padded(12.0, |ui| {
            if kit::is_narrow(ui) {
                let width = ui.available_width();
                self.field(ui, width);
            }
            if self.section == 0 {
                self.choices(ui, shown.len());
            }
            if shown.is_empty() {
                let (title, text) = if self.lines.is_empty() {
                    (tr("The log is empty"), "")
                } else {
                    (tr("No line fits"), tr("Search for something else, or show all levels."))
                };
                if kit::empty(ui, icons::SEARCH, title, text, (!self.lines.is_empty()).then_some(tr("Show everything"))) {
                    self.filter = Filter::default();
                }
                return;
            }
            self.list(ui, &shown);
        });
        kit::shelf(ui, !self.marked.is_empty(), |ui| {
            ui.label(format!("{} {}", self.marked.len(), tr("lines")));
            if ui.add(Button::new(tr("Copy")).icon(icons::COPY).clear().small()).clicked {
                self.copy(ui);
            }
            if ui.add(Button::new(tr("Save…")).icon(icons::SAVE).clear().small()).clicked {
                self.save(ui);
            }
            if ui.add(Button::icon_only(icons::CLOSE).clear().small()).tooltip(ui, tr("Select nothing")).clicked {
                self.unmark();
            }
        });
    }

    fn choices(&mut self, ui: &mut Ui, count: usize) {
        let mut sources: Vec<String> = self.lines.iter().map(|l| l.source.clone()).filter(|s| !s.is_empty()).collect();
        sources.sort();
        sources.dedup();
        ui.row(|ui| {
            ui.add(Segmented::new(&mut self.filter.least, &LEVELS.map(tr)).fit());
            let mut names = vec![tr("Everything").to_owned()];
            names.extend(sources);
            let mut now = self.filter.source.as_ref().and_then(|s| names.iter().skip(1).position(|n| n == s)).map_or(0, |i| i + 1);
            if ComboBox::new(tr("From"), &mut now, &names).hint(tr("Find")).width(if kit::is_narrow(ui) { 124.0 } else { 140.0 }).show(ui) {
                self.filter.source = (now > 0).then(|| names[now].clone());
            }
            if !kit::is_narrow(ui) {
                ui.secondary(format!("{count} {}", tr("lines")));
            }
        });
    }

    fn list(&mut self, ui: &mut Ui, shown: &[usize]) {
        let mut area = Scroll::vertical().id(("lines", self.section)).insets(0.0, if self.marked.is_empty() { 8.0 } else { 72.0 });
        // What is selected stays where it is.
        if self.section == 0 && self.follow && self.marked.is_empty() {
            area = area.stick_to_end();
        }
        if std::mem::take(&mut self.to_end) {
            area.scroll_to_end(ui);
        }
        self.arrows(ui, &area, shown);
        let wide = ui.available_width() > 560.0;
        let mono = TextStyle::new(ui.ctx.theme.caption_size + 0.5).monospace();
        let (danger, warning, accent) = (ui.ctx.theme.danger, ui.ctx.theme.warning, ui.ctx.theme.accent);
        let (mut hit, mut menu) = (None, None);
        area.show_items(
            ui,
            24.0,
            shown.len(),
            |i| self.lines[shown[i]].key,
            |ui, i| {
                let l = &self.lines[shown[i]];
                let width = ui.available_width();
                // In a wide window the time and the source have columns of their own.
                let columns = wide && l.time.is_some();
                let from = if columns { 196.0 } else { 14.0 };
                let message = if columns { &l.text[l.message..] } else { l.text.as_str() };
                let text = ui.layout_text(message, &mono, Some((width - from - 8.0).max(40.0)));
                let id = ui.id().with(("line", l.key));
                let r = ui.allocate_response(id, vec2(width, text.size.y + 7.0), Sense::Click);
                let place = r.rect;
                let marked = self.marked.contains(&l.key);
                let corners = ui.ctx.theme.corners(5.0, place.size());
                let ground = if marked {
                    accent.alpha(0.22)
                } else if r.hovered {
                    ui.surface.fill().fade(0.6)
                } else {
                    Color::TRANSPARENT
                };
                ui.painter().fill(place, corners, ground);
                let mark = match l.level {
                    Level::Error => Some(danger),
                    Level::Warning => Some(warning),
                    Level::Usual => None,
                };
                if let Some(color) = mark {
                    ui.painter().fill(rect(place.min.x + 3.0, place.min.y + 4.0, 3.0, place.height() - 8.0), 1.5, color);
                }
                let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
                if columns {
                    let one = mono.clone().max_lines(1);
                    let time = ui.layout_text(&format!("{:.3}", l.time.unwrap_or_default()), &one, None);
                    let source = ui.layout_text(&l.source, &one, Some(94.0));
                    ui.painter().text(vec2(place.min.x + 84.0 - time.size.x, place.min.y + 3.5), &time, quiet);
                    ui.painter().text(vec2(place.min.x + 96.0, place.min.y + 3.5), &source, quiet);
                }
                let ink = if l.level == Level::Error { ink.lerp(danger, 0.55) } else { ink };
                ui.painter().text(vec2(place.min.x + from, place.min.y + 3.5), &text, ink);
                if r.clicked {
                    hit = Some(i);
                }
                if r.secondary_clicked {
                    menu = Some((i, r.pointer));
                }
            },
        );
        if let Some(i) = hit {
            let m = ui.ctx.input.modifiers;
            self.mark(shown, i, m.command, m.shift);
            ui.ctx.set_focus(None);
        }
        if let Some((i, _)) = menu.filter(|(i, _)| !self.marked.contains(&self.lines[shown[*i]].key)) {
            self.mark(shown, i, false, false);
        }
        let mut target = Response::idle(ui.id().with("log"), ui.area());
        target.secondary_clicked = menu.is_some();
        target.pointer = menu.and_then(|m| m.1);
        target.context_menu(ui, |ui| self.menu(ui));
    }

    fn menu(&mut self, ui: &mut Ui) {
        if ui.add(MenuItem::new(tr("Copy")).icon(icons::COPY).shortcut("Ctrl+C")).clicked {
            self.copy(ui);
        }
        let source = self.at.and_then(|k| self.lines.iter().find(|l| l.key == k)).map(|l| l.source.clone()).filter(|s| !s.is_empty());
        if let Some(s) = source
            && ui.add(MenuItem::new(format!("{} {s}", tr("Only lines of"))).icon(icons::FILTER)).clicked
        {
            self.filter.source = Some(s);
        }
        if ui.add(MenuItem::new(tr("Save…")).icon(icons::SAVE).shortcut("Ctrl+S")).clicked {
            self.save(ui);
        }
    }

    /// Selects a line, adds it to the others, or selects all up to it.
    fn mark(&mut self, shown: &[usize], i: usize, add: bool, range: bool) {
        let key = |i: usize| self.lines[shown[i]].key;
        let to = key(i);
        let from = self.from.filter(|_| range).and_then(|k| (0..shown.len()).find(|n| key(*n) == k));
        if let Some(from) = from {
            self.marked = (from.min(i)..=from.max(i)).map(key).collect();
        } else {
            let had = self.marked.contains(&to);
            // A second click on the only one takes it away again.
            if !add {
                let only = had && self.marked.len() == 1;
                self.marked.clear();
                if !only {
                    self.marked.insert(to);
                }
            } else if had {
                self.marked.remove(&to);
            } else {
                self.marked.insert(to);
            }
            self.from = Some(to);
        }
        self.at = Some(to);
    }

    fn arrows(&mut self, ui: &mut Ui, area: &Scroll, shown: &[usize]) {
        if !ui.ctx.has_keyboard() || ui.ctx.focus().is_some() {
            return;
        }
        let page = ((ui.available_height() / 24.0) as usize).max(2) - 1;
        let last = shown.len() - 1;
        for key in ui.ctx.input.take_keys() {
            let now = self.at.and_then(|k| shown.iter().position(|i| self.lines[*i].key == k)).unwrap_or(last);
            let to = match key {
                Key::Up => now.saturating_sub(1),
                Key::Down => (now + 1).min(last),
                Key::PageUp => now.saturating_sub(page),
                Key::PageDown => (now + page).min(last),
                Key::Home => 0,
                Key::End => last,
                other => {
                    let time = ui.ctx.time();
                    ui.ctx.input.apply(&Event::Key(other), time);
                    continue;
                }
            };
            let range = ui.ctx.input.modifiers.shift;
            if self.marked.len() > 1 || !self.marked.contains(&self.lines[shown[to]].key) || range {
                self.mark(shown, to, false, range);
            }
            area.scroll_to_item(ui, to);
        }
    }
}

fn grep(needle: &str) -> i32 {
    if needle.is_empty() || needle.chars().count() > MAX_FILTER {
        println!("logs: give a text of 1 to {MAX_FILTER} characters");
        rt::log("logs: refused an empty or over-long filter");
        return 2;
    }
    let log = rt::dmesg();
    let found: Vec<&str> = log.lines().filter(|l| l.contains(needle) && !l.contains("logs: ")).collect();
    for l in &found {
        println!("{l}");
    }
    rt::log(&format!("logs: {} lines contain {needle:?}", found.len()));
    0
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if args.first().is_some_and(|a| a == "--grep") {
        std::process::exit(grep(args.get(1).map_or("", String::as_str)));
    }
    App::new("System Log").size(900.0, 620.0).run_program(Logs::new());
}

#[cfg(test)]
mod tests {
    use super::report_title;

    #[test]
    fn reports_are_named_by_their_time() {
        assert_eq!(report_title("crash-20261223-101500-files.txt"), "23/12 10:15 files");
        assert_eq!(report_title("crash-20261223-101500.txt"), "23/12 10:15");
        for odd in ["notes.txt", "crash-.txt", "crash-กกกกกกก-ข.txt", "crash-2026.txt"] {
            assert_eq!(report_title(odd), odd);
        }
    }
}
