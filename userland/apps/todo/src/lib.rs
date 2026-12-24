//! To-do: a list of tasks kept in `/home/.todo`. Enter adds what was typed, a click ticks a task
//! off, and tasks are dragged by their handle into the order that one likes.
//!
//! From a terminal: `todo --add TEXT`, `todo --done N`, `todo --list`.

mod list;

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{icons, kit};
use notepad::{parts::tool, words};

use list::{MAX_TASKS, MAX_TEXT, Task, clean, load, save};

fn log(s: &str) {
    rt::log(&format!("todo: {s}"));
}

/// The title bar of a wider window has room for the filters.
const ROOMY: f32 = 500.0;
/// How many changes can be undone.
const UNDO: usize = 100;

/// What the user does with a task.
#[derive(Clone, Copy)]
enum Act {
    Tick(u64),
    Edit(u64),
    Remove(u64),
    /// Its place among the shown tasks changes with that of the one before or after it.
    Move(u64, bool),
}

struct Todo {
    tasks: Vec<Task>,
    /// The tasks before each change.
    undo: Vec<Vec<Task>>,
    /// The task that was moved last. All steps of one way are undone at once.
    moved: Option<u64>,
    next: u64,
    new: String,
    /// 0 all, 1 open, 2 done.
    filter: usize,
    search: Option<String>,
    edit: Option<(u64, String)>,
    /// The field for new tasks, or the one to search, gets the keyboard.
    focus: bool,
    trouble: Option<String>,
}

impl Todo {
    fn new() -> Self {
        let tasks = load();
        log(&format!("ready with {} tasks", tasks.len()));
        let next = tasks.iter().map(|t| t.id + 1).max().unwrap_or(0);
        Self { tasks, undo: Vec::new(), moved: None, next, new: String::new(), filter: 0, search: None, edit: None, focus: true, trouble: None }
    }

    /// Takes over what `todo --add` and the like did meanwhile.
    fn look_again(&mut self) {
        let now = load();
        let same = |(a, b): (&Task, &Task)| (a.done, &a.text) == (b.done, &b.text);
        if now.len() == self.tasks.len() && now.iter().zip(&self.tasks).all(same) || self.trouble.is_some() || self.edit.is_some() {
            return;
        }
        let first = self.next;
        self.tasks = now.into_iter().map(|t| Task { id: first + t.id, ..t }).collect();
        self.next = self.tasks.iter().map(|t| t.id + 1).max().unwrap_or(first);
        self.undo.clear();
    }

    fn change(&mut self, f: impl FnOnce(&mut Vec<Task>)) {
        self.moved = None;
        if self.undo.len() == UNDO {
            self.undo.remove(0);
        }
        self.undo.push(self.tasks.clone());
        f(&mut self.tasks);
        self.trouble = save(&self.tasks).err();
    }

    fn undo(&mut self) {
        self.moved = None;
        if let Some(old) = self.undo.pop() {
            self.tasks = old;
            self.trouble = save(&self.tasks).err();
        }
    }

    fn add(&mut self, ui: &mut Ui) {
        let text = clean(&self.new);
        self.focus = true;
        if text.is_empty() {
            return;
        }
        if self.tasks.len() >= MAX_TASKS {
            ui.toast(tr("The list is full. Remove tasks that are done."));
            return;
        }
        let id = self.next;
        self.next += 1;
        self.change(|t| t.push(Task { done: false, text, id }));
        self.new.clear();
        (self.filter, self.search) = (0, None);
        log(&format!("added a task ({} in all)", self.tasks.len()));
    }

    fn act(&mut self, ui: &mut Ui, act: Act) {
        match act {
            Act::Tick(id) => self.change(|t| t.iter_mut().filter(|t| t.id == id).for_each(|t| t.done = !t.done)),
            Act::Remove(id) => {
                self.change(|t| t.retain(|t| t.id != id));
                ui.toast(tr("Removed. Ctrl+Z brings it back."));
            }
            Act::Move(id, up) => {
                let Some(from) = self.tasks.iter().position(|t| t.id == id) else { return };
                let to = if up { from.saturating_sub(1) } else { (from + 1).min(self.tasks.len() - 1) };
                if to != from {
                    if self.moved == Some(id) {
                        self.tasks.swap(from, to);
                        self.trouble = save(&self.tasks).err();
                    } else {
                        self.change(|t| t.swap(from, to));
                    }
                    self.moved = Some(id);
                }
            }
            Act::Edit(id) => {
                let task = self.tasks.iter().find(|t| t.id == id);
                self.edit = task.map(|t| (id, t.text.clone()));
                self.focus = true;
            }
        }
    }

    fn clear(&mut self, ui: &mut Ui) {
        let done = self.tasks.iter().filter(|t| t.done).count();
        if done > 0 {
            self.change(|t| t.retain(|t| !t.done));
            log(&format!("cleared {done} done tasks"));
            ui.toast(tr("Removed. Ctrl+Z brings it back."));
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() || self.edit.is_some() {
            return;
        }
        // A field with text has its own undo.
        if !(ui.ctx.wants_keyboard() && !self.new.is_empty()) && ui.ctx.input.take_shortcut('z') {
            self.undo();
        }
        if ui.ctx.input.take_shortcut('f') {
            (self.search, self.focus) = (Some(self.search.take().unwrap_or_default()), true);
        }
        if ui.ctx.input.take_shortcut('n') {
            (self.search, self.focus) = (None, true);
        }
        if self.search.is_some() && ui.ctx.take_escape() {
            (self.search, self.focus) = (None, true);
        }
    }

    /// The field at the top: for a new task, or to search.
    fn field(&mut self, ui: &mut Ui) {
        ui.row(|ui| {
            let width = ui.available_width();
            let r = match &mut self.search {
                Some(s) => ui.add(TextField::new(tr("Search"), s).search().width(width - 44.0).max_length(MAX_TEXT)),
                None => ui.add(TextField::new(tr("Add a task"), &mut self.new).icon(icons::PLUS).width(width - 44.0).max_length(MAX_TEXT)),
            };
            if self.edit.is_none() && std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            if self.search.is_some() {
                if tool(ui, icons::CLOSE, tr("Close")) {
                    (self.search, self.focus) = (None, true);
                }
            } else if r.submitted(ui) | tool(ui, icons::CHECK, tr("Add")) {
                self.add(ui);
            }
        });
    }

    /// How much is done, and what is left.
    fn progress(&self, ui: &mut Ui) {
        let (all, done) = (self.tasks.len(), self.tasks.iter().filter(|t| t.done).count());
        let small = ui.ctx.theme.caption().max_lines(1);
        let left = ui.layout_text(&tr("{n} left to do").replace("{n}", &(all - done).to_string()), &small, None);
        let part = ui.layout_text(&format!("{done} / {all}"), &small, None);
        let r = ui.allocate(vec2(ui.available_width(), left.size.y + 12.0));
        let (quiet, track, accent) = (ui.surface.secondary(), ui.surface.fill(), ui.ctx.theme.accent);
        ui.painter().text(vec2(r.min.x + 2.0, r.min.y), &left, quiet);
        ui.painter().text(vec2(r.max.x - 2.0 - part.size.x, r.min.y), &part, quiet);
        kit::meter(ui, rect(r.min.x, r.max.y - 7.0, r.width(), 5.0), done as f32 / all.max(1) as f32, track, accent);
        let id = ui.id().with("progress");
        ui.describe(|| AccessNode::new(id, Role::Label, r, tr("{n} left to do").replace("{n}", &(all - done).to_string())).value(format!("{done} / {all}")));
    }

    fn filters(&mut self, ui: &mut Ui) {
        ui.add(Segmented::new(&mut self.filter, &[tr("All"), tr("Open tasks"), tr("Done")]).fit());
    }

    fn list(&mut self, ui: &mut Ui) {
        let wanted = self.search.as_deref().unwrap_or_default().trim().to_lowercase();
        let filter = self.filter;
        let shown = |t: &Task| (filter == 0 || t.done == (filter == 2)) && t.text.to_lowercase().contains(&wanted);
        let mut act = None;
        if !self.tasks.iter().any(&shown) {
            let (title, text) = match self.tasks.is_empty() {
                true => ("Nothing to do", "Type a task above and press Enter."),
                false if filter == 1 => ("Everything is done", ""),
                false => ("Nothing found.", ""),
            };
            kit::empty(ui, icons::CHECK, tr(title), if text.is_empty() { "" } else { tr(text) }, None);
            return;
        }
        // The way to a neighbour is only clear while all are shown.
        let whole = filter == 0 && wanted.is_empty();
        Scroll::vertical().id("tasks").insets(0.0, 16.0).show(ui, |ui| {
            ui.spacing = 6.0;
            for t in self.tasks.iter().filter(|t| shown(t)) {
                act = act.or(ui.keyed(t.id, |ui| row(ui, t, whole)).inner);
            }
        });
        if let Some(a) = act {
            self.act(ui, a);
            ui.ctx.request_repaint();
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let Some((id, mut text)) = self.edit.take() else { return };
        let (mut open, mut done, mut cancel) = (true, false, false);
        ui.modal("edit", &mut open, 360.0, |ui| {
            ui.subheading(tr("Edit task"));
            let r = ui.add(TextField::new(tr("Add a task"), &mut text).name("edit").max_length(MAX_TEXT));
            if std::mem::take(&mut self.focus) {
                ui.ctx.set_focus(Some(r.id));
            }
            done = r.submitted(ui);
            ui.row_right(|ui| {
                cancel = ui.button(tr("Cancel")).clicked;
                done |= ui.prominent_button(tr("Save")).clicked;
            });
        });
        let new = clean(&text);
        if done && !new.is_empty() {
            self.change(|t| t.iter_mut().filter(|t| t.id == id).for_each(|t| t.text.clone_from(&new)));
        } else if open && !cancel {
            self.edit = Some((id, text));
            return;
        }
        self.focus = true;
    }
}

/// A task: a click ticks it off, and the buttons at its end change or remove it. With `moves` it
/// has a handle to drag it to another place.
fn row(ui: &mut Ui, t: &Task, moves: bool) -> Option<Act> {
    const PAD: f32 = 12.0;
    const ENDS: f32 = 96.0;
    let width = ui.available_width();
    let style = ui.ctx.theme.body();
    let text = ui.layout_text(&words::spaced(&t.text), &style, Some((width - 46.0 - ENDS).max(60.0)));
    let id = ui.name(("task", t.id));
    let r = ui.allocate_response(id, vec2(width, (text.size.y + 22.0).max(42.0)), Sense::Press);
    ui.focusable(&r);
    let (s, accent) = (ui.surface, ui.ctx.theme.accent);
    kit::plate(ui, r.rect, 12.0);
    if r.hovered {
        ui.painter().fill(r.rect, Corners::Round(12.0), s.fill().fade(0.6));
    }
    let mark = Rect::from_center_size(vec2(r.rect.min.x + PAD + 10.0, r.rect.center().y), vec2(20.0, 20.0));
    if t.done {
        ui.painter().fill(mark, Corners::Capsule, accent);
        ui.painter().icon(mark.center(), 13.0, icons::CHECK, accent.contrasting());
    } else {
        ui.painter().stroke(mark, Corners::Capsule, 1.6, s.secondary());
    }
    let at = vec2(r.rect.min.x + 46.0, r.rect.center().y - 0.5 * text.size.y);
    ui.painter().text(at, &text, if t.done { s.tertiary() } else { s.text() });
    if t.done {
        for l in &text.lines {
            let line = rect(at.x + l.rect.min.x, at.y + l.rect.center().y, l.rect.width(), 1.0);
            ui.painter().fill(line, Corners::Sharp, s.tertiary());
        }
    }
    ui.focus_ring(id, r.rect.shrink(2.0), Corners::Round(10.0));
    ui.describe(|| AccessNode::new(id, Role::CheckBox, r.rect, t.text.as_str()).selected(t.done));
    let mut act = r.clicked.then_some(Act::Tick(t.id));
    let ends = rect(r.rect.max.x - ENDS, r.rect.center().y - 14.0, 66.0, 28.0);
    if ui.ctx.input.pointer.is_some_and(|p| r.rect.contains(p)) || ui.ctx.shows_focus(id) {
        ui.at(id.with("ends"), ends, |ui| {
            ui.row(|ui| {
                ui.spacing = 4.0;
                if ui.add(Button::icon_only(icons::PENCIL).plain().small()).tooltip(ui, tr("Edit…")).clicked {
                    act = Some(Act::Edit(t.id));
                }
                if ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("Remove")).clicked {
                    act = Some(Act::Remove(t.id));
                }
            });
        });
    }
    if moves {
        let place = rect(r.rect.max.x - 28.0, r.rect.min.y, 28.0, r.rect.height());
        let grip = ui.interact(id.with("grip"), place, Sense::Drag);
        if grip.hovered || grip.held {
            ui.ctx.set_cursor(Cursor::Grab);
        }
        let ink = if grip.hovered || grip.held { s.text() } else { s.tertiary() };
        ui.painter().icon(place.center(), 16.0, icons::DRAG, ink);
        // Far enough over a neighbour to stay there when both have changed places.
        if let Some(p) = grip.pointer.filter(|_| grip.held && !grip.pressed) {
            if p.y < r.rect.min.y - 8.0 {
                act = Some(Act::Move(t.id, true));
            } else if p.y > r.rect.max.y + 8.0 {
                act = Some(Act::Move(t.id, false));
            }
        }
        if r.focused && ui.ctx.input.modifiers.alt {
            for (key, up) in [(alovira::Key::Up, true), (alovira::Key::Down, false)] {
                if ui.ctx.input.take_key(key) {
                    act = Some(Act::Move(t.id, up));
                }
            }
        }
    }
    r.context_menu(ui, |ui| {
        if ui.add(MenuItem::new(tr("Edit…")).icon(icons::PENCIL)).clicked {
            act = Some(Act::Edit(t.id));
        }
        if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).destructive()).clicked {
            act = Some(Act::Remove(t.id));
        }
    });
    if r.focused && ui.ctx.input.take_key(alovira::Key::Delete) {
        act = Some(Act::Remove(t.id));
    }
    act
}

impl Program for Todo {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            if ui.ctx.screen().width() >= ROOMY {
                self.filters(ui);
            }
            if self.tasks.iter().any(|t| t.done) && tool(ui, icons::TRASH, tr("Clear done")) {
                self.clear(ui);
            }
        });
    }

    fn system_event(&mut self, _ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == abi::ev::FOCUS {
            self.look_again();
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.keys(ui);
        let all = ui.available().shrink(14.0);
        let width = all.width().min(kit::PAGE);
        let column = rect(all.center().x - 0.5 * width, all.min.y, width, ui.available().max.y - all.min.y);
        ui.at(ui.id().with("column"), column, |ui| {
            self.field(ui);
            if let Some(e) = &self.trouble {
                Banner::error(tr("Cannot save")).text(e.as_str()).show(ui);
            }
            if !self.tasks.is_empty() {
                if ui.ctx.screen().width() < ROOMY {
                    self.filters(ui);
                }
                self.progress(ui);
            }
            self.list(ui);
        });
        self.editor(ui);
    }
}

/// Answers a command in the terminal, and writes the same to the log.
fn tell(s: &str) {
    println!("todo: {s}");
    log(s);
}

fn command(args: &[String]) -> i32 {
    let mut tasks = load();
    match args.first().map(String::as_str) {
        Some("--add") => {
            let text = clean(&args[1..].join(" "));
            if text.is_empty() {
                tell("refused an empty task");
                return 1;
            }
            if tasks.len() >= MAX_TASKS {
                tell("refused: the list is full");
                return 1;
            }
            tasks.push(Task { done: false, text: text.clone(), id: 0 });
            if let Err(e) = save(&tasks) {
                println!("todo: cannot save the list: {e}");
                return 1;
            }
            tell(&format!("added \"{text}\" ({} tasks)", tasks.len()));
            0
        }
        Some("--done") => {
            let n = args.get(1).and_then(|s| s.parse::<usize>().ok()).and_then(|n| n.checked_sub(1)).filter(|n| *n < tasks.len());
            let Some(n) = n else {
                tell("refused: no such task");
                return 1;
            };
            tasks[n].done = true;
            if let Err(e) = save(&tasks) {
                println!("todo: cannot save the list: {e}");
                return 1;
            }
            tell(&format!("done: \"{}\"", tasks[n].text));
            0
        }
        Some("--list") => {
            for (i, t) in tasks.iter().enumerate() {
                println!("{:>3}. [{}] {}", i + 1, if t.done { 'x' } else { ' ' }, t.text);
            }
            log(&format!("{} tasks, {} done", tasks.len(), tasks.iter().filter(|t| t.done).count()));
            0
        }
        _ => {
            println!("usage: todo [--add TEXT | --done N | --list]");
            2
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    if !args.is_empty() {
        std::process::exit(command(&args));
    }
    App::new("To-do").size(560.0, 640.0).run_program(Todo::new());
}
