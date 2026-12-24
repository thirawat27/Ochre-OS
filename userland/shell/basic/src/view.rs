//! Draws the window of `ochre.window` with the controls of the system.

use std::collections::HashMap;

use alovira::prelude::*;
use alovira::{Command, close_window, decode, waker};

use crate::panel::{self, Control, Field, Kind, Panel, Style};

/// Of a control for which the program gave no width, beside others.
const IN_ROW: f32 = 180.0;
/// Of one that has the line for itself.
const WIDEST: f32 = 560.0;
/// Height of a list for which the program gave none.
const LIST: f32 = 160.0;
const ROW: f32 = 30.0;
/// Pages that fit beside each other as tabs.
const TABS: usize = 6;

/// Shows the window that the program described, until one of them closes it.
pub fn show() {
    let Some(s) = panel::with(|p| p.settings.clone()) else { return };
    let app = App::new(s.title).size(s.size.0, s.size.1);
    if s.is_resizable { app } else { app.fixed_size() }.run_program(View::default());
    panel::with(|p| p.ended(!p.is_closing));
    panel::wake();
}

/// Has the window drawn again after the program changed something.
pub fn refresh() {
    thread_local!(static WAKER: alovira::context::Waker = waker());
    WAKER.with(|w| w.wake());
}

struct Loaded {
    file: String,
    image: Option<(ImageId, Vec2)>,
}

#[derive(Default)]
struct View {
    pictures: HashMap<i32, Loaded>,
    title: Option<String>,
}

type Events = Vec<(i32, &'static str)>;

impl Program for View {
    fn ui(&mut self, ui: &mut Ui) {
        panel::with(|p| {
            if p.is_closing {
                close_window("");
                return;
            }
            let Some(title) = p.settings.as_ref().map(|s| s.title.clone()) else { return };
            if self.title.as_ref() != Some(&title) {
                if self.title.is_some() {
                    ui.ctx.command(Command::SetTitle(title.clone()));
                }
                self.title = Some(title);
            }
            for t in std::mem::take(&mut p.toasts) {
                ui.toast(t);
            }
            self.pages(ui, p);
        });
        panel::wake();
    }

    fn header(&mut self, ui: &mut Ui) {
        panel::with(|p| {
            let mut events = Events::new();
            for (id, c) in p.controls.iter_mut().filter(|(_, c)| c.kind == Kind::Menu && c.is_shown) {
                ui.keyed(*id, |ui| ui.enabled(c.is_enabled, |ui| menu(ui, *id, c, &mut events)));
            }
            tell(p, events);
        });
        panel::wake();
    }
}

fn tell(p: &mut Panel, events: Events) {
    events.into_iter().for_each(|(id, what)| p.happened(id, what));
}

fn menu(ui: &mut Ui, id: i32, c: &mut Control, events: &mut Events) {
    let chosen = MenuButton::new(c.label.as_str()).show(ui, |ui| {
        let mut chosen = None;
        for (i, item) in c.items.iter().enumerate() {
            if item == "-" {
                ui.separator();
            } else if ui.keyed(i, |ui| ui.item(item.as_str())).inner {
                chosen = Some(i);
            }
        }
        chosen
    });
    if let Some(i) = chosen.flatten() {
        c.value = i as f64 + 1.0;
        events.push((id, "choose"));
    }
}

/// A line of a list. Returns whether it was picked.
fn list_row(ui: &mut Ui, key: usize, text: &str, is_chosen: bool) -> bool {
    let id = ui.name(("row", key));
    let r = ui.allocate_response(id, vec2(ui.available_width(), ROW), Sense::Click);
    ui.focusable(&r);
    let s = ui.surface;
    if is_chosen {
        ui.painter().fill(r.rect, Corners::Round(8.0), s.strong_fill());
    } else if r.hovered {
        ui.painter().fill(r.rect, Corners::Round(8.0), s.fill());
    }
    ui.focus_ring(id, r.rect, Corners::Round(8.0));
    let style = ui.ctx.theme.body().max_lines(1);
    let line = ui.layout_text(text, &style, Some((r.rect.width() - 20.0).max(1.0)));
    let at = vec2(r.rect.min.x + 10.0, r.rect.center().y - line.size.y / 2.0);
    ui.painter().text(at, &line, s.text());
    r.clicked
}

fn color_of(argb: u32) -> Color {
    Color::hex(argb & 0xff_ffff)
}

impl View {
    fn pages(&mut self, ui: &mut Ui, p: &mut Panel) {
        let mut events = Events::new();
        if p.has_tabs && p.pages.len() > 1 {
            let names: Vec<String> = p
                .pages
                .iter()
                .enumerate()
                .map(|(i, id)| match p.controls[id].label.as_str() {
                    "" => (i + 1).to_string(),
                    n => n.into(),
                })
                .collect();
            let mut at = p.pages.iter().position(|i| *i == p.page).unwrap_or(0);
            let before = at;
            ui.row_centered(|ui| {
                if names.len() <= TABS {
                    ui.add(Segmented::new(&mut at, &names).fit());
                } else {
                    ComboBox::new(tr("Pages"), &mut at, &names).show(ui);
                }
            });
            ui.space(4.0);
            if at != before {
                p.page = p.pages[at];
                events.push((p.page, "page"));
            }
        }
        let page = p.page;
        Scroll::vertical().id(("page", page)).show(ui, |ui| {
            ui.padded(20.0, |ui| {
                ui.spacing = 12.0;
                let from = ui.cursor();
                let all = p.controls.get(&page).map(|c| c.children.clone()).unwrap_or_default();
                let mut placed = Vec::new();
                self.list(ui, p, &all, false, &mut placed, &mut events);
                for (id, [x, y, w, h]) in placed {
                    let height = if h > 0.0 { h } else { usual_height(&p.controls[&id]) };
                    ui.at(ui.id().with(("placed", id)), rect(from.x + x, from.y + y, w.max(1.0), height), |ui| {
                        self.control(ui, p, id, true, &mut Vec::new(), &mut events);
                    });
                    ui.reserve(vec2(x + w, y + height));
                }
            });
        });
        tell(p, events);
        self.pictures.retain(|id, l| {
            let is_used = p.controls.contains_key(id);
            if let (false, Some((i, _))) = (is_used, l.image) {
                ui.ctx.remove_image(i);
            }
            is_used
        });
    }

    fn list(&mut self, ui: &mut Ui, p: &mut Panel, ids: &[i32], in_row: bool, placed: &mut Vec<(i32, [f32; 4])>, events: &mut Events) {
        for id in ids {
            let Ok(c) = p.get(*id) else { continue };
            if !c.is_shown || matches!(c.kind, Kind::Menu | Kind::Timer) {
                continue;
            }
            match c.place {
                Some(at) => placed.push((*id, at)),
                None => _ = ui.keyed(*id, |ui| self.control(ui, p, *id, in_row, placed, events)),
            }
        }
    }

    fn control(&mut self, ui: &mut Ui, p: &mut Panel, id: i32, in_row: bool, placed: &mut Vec<(i32, [f32; 4])>, events: &mut Events) {
        // It is away while it is drawn, so that what is in it can be drawn, too.
        let Some(mut c) = p.controls.remove(&id) else { return };
        let wanted = p.focus == Some(id);
        let on = c.is_enabled;
        ui.enabled(on, |ui| match c.kind {
            Kind::Row => _ = ui.row(|ui| self.list(ui, p, &c.children, true, placed, events)),
            Kind::Group => {
                let mut inside = |ui: &mut Ui| self.list(ui, p, &c.children, false, placed, events);
                let width = if in_row { IN_ROW + 40.0 } else { ui.available_width() };
                let width = if c.size.0 > 0.0 { c.size.0 } else { width };
                ui.column(width, |ui| if c.label.is_empty() { _ = ui.card(&mut inside) } else { _ = ui.section(c.label.as_str(), &mut inside) });
            }
            _ => {
                let focus = self.simple(ui, id, &mut c, in_row, events);
                if wanted && let Some(f) = focus {
                    ui.ctx.set_focus(Some(f));
                }
            }
        });
        if wanted {
            p.focus = None;
        }
        p.controls.insert(id, c);
    }

    /// A control without others in it. Returns what the keys can go to.
    fn simple(&mut self, ui: &mut Ui, id: i32, c: &mut Control, in_row: bool, events: &mut Events) -> Option<Id> {
        let room = ui.available_width().max(1.0);
        let width = match c.place {
            Some([_, _, w, _]) => w,
            None if c.size.0 > 0.0 => c.size.0,
            None if in_row => IN_ROW,
            None => room.min(WIDEST),
        }
        .min(room);
        let height = c.place.map_or(c.size.1, |p| p[3]);
        let mut on = c.value != 0.0;
        let named = |ui: &mut Ui, c: &Control| {
            if !c.label.is_empty() {
                _ = ui.secondary(c.label.as_str())
            }
        };
        let r = match c.kind {
            Kind::Heading => {
                ui.heading(c.label.as_str());
                return None;
            }
            Kind::Note => {
                ui.caption(c.label.as_str());
                return None;
            }
            Kind::Space(h) => {
                ui.space(h);
                return None;
            }
            Kind::Line => {
                ui.separator();
                return None;
            }
            Kind::Label => {
                label(ui, c, if in_row && c.size.0 <= 0.0 && c.place.is_none() { room } else { width });
                return None;
            }
            Kind::Button { main } => {
                let b = Button::new(c.label.as_str());
                let b = if main { b.prominent() } else { b };
                let b = if c.size.0 > 0.0 || c.place.is_some() { b.width(width) } else { b };
                let r = ui.add(b);
                if r.clicked {
                    events.push((id, "click"));
                }
                r
            }
            Kind::Field(kind) => {
                let f = TextField::new(c.label.as_str(), &mut c.text).name(c.label.as_str()).width(width);
                let f = match kind {
                    Field::Line => f,
                    Field::Password => f.password(),
                    Field::Lines => f.rows(if height > 0.0 { ((height - 16.0) / 18.0).max(1.0) as usize } else { 5 }),
                };
                let r = ui.add(f);
                if kind != Field::Lines && r.submitted(ui) {
                    events.push((id, "enter"));
                }
                r
            }
            Kind::Number => {
                ui.column(width, |ui| {
                    named(ui, c);
                    let f = NumberField::new(c.label.as_str(), &mut c.value).range(c.low..=c.high).width(width);
                    ui.add(if c.step > 0.0 { f.step(c.step) } else { f })
                })
                .inner
            }
            Kind::Slider => {
                ui.column(width, |ui| {
                    named(ui, c);
                    let s = Slider::new(c.label.as_str(), &mut c.value, c.low..=c.high).width(width);
                    ui.add(if c.step > 0.0 { s.step(c.step) } else { s })
                })
                .inner
            }
            Kind::CheckBox => ui.checkbox(c.label.as_str(), &mut on),
            Kind::Switch => ui.toggle(c.label.as_str(), &mut on),
            Kind::Choice => {
                ui.column(width, |ui| {
                    named(ui, c);
                    // One past the end is none.
                    let mut at = c.chosen().unwrap_or(c.items.len());
                    if ComboBox::new(c.label.as_str(), &mut at, &c.items).width(width).show(ui) {
                        c.value = at as f64 + 1.0;
                        events.push((id, "change"));
                    }
                });
                return None;
            }
            Kind::List => {
                ui.column(width, |ui| {
                    named(ui, c);
                    let height = if height > 0.0 { height } else { LIST };
                    let place = ui.allocate(vec2(width, height));
                    let ink = ui.surface.fill();
                    ui.painter().fill(place, Corners::Round(10.0), ink);
                    ui.at(ui.id().with("list"), place.shrink(4.0), |ui| {
                        ui.spacing = 0.0;
                        let chosen = c.chosen();
                        let picked = Scroll::vertical()
                            .show_rows(ui, ROW, c.items.len(), |ui, rows| rows.filter(|i| list_row(ui, *i, &c.items[*i], chosen == Some(*i))).last());
                        if let Some(i) = picked {
                            c.value = i as f64 + 1.0;
                            events.push((id, "choose"));
                        }
                    });
                });
                return None;
            }
            Kind::Progress => {
                ui.column(width, |ui| {
                    named(ui, c);
                    if c.value < 0.0 {
                        ui.spinner();
                    } else {
                        ui.add(Progress::new(c.label.as_str(), (c.value / 100.0) as f32).width(width));
                    }
                });
                return None;
            }
            Kind::Picture => {
                self.picture(ui, id, c, width, height, events);
                return None;
            }
            Kind::Page | Kind::Row | Kind::Group | Kind::Menu | Kind::Timer => return None,
        };
        if r.changed {
            if matches!(c.kind, Kind::CheckBox | Kind::Switch) {
                c.value = f64::from(u8::from(on));
            }
            events.push((id, "change"));
        }
        Some(r.id)
    }

    fn picture(&mut self, ui: &mut Ui, id: i32, c: &Control, width: f32, height: f32, events: &mut Events) {
        let l = self.pictures.entry(id).or_insert_with(|| Loaded { file: String::new(), image: None });
        if l.file != c.text {
            if let Some((i, _)) = l.image.take() {
                ui.ctx.remove_image(i);
            }
            l.file.clone_from(&c.text);
            let bytes = match c.text.strip_prefix("app:") {
                Some(name) => crate::native::app_file(name),
                None => std::fs::read(&c.text).ok(),
            };
            l.image = bytes.and_then(|b| decode(&b)).and_then(|p| {
                let size = p.size();
                Some((p.upload(ui.ctx)?, size))
            });
        }
        // It keeps its shape in what it was given.
        let size = l.image.map_or(vec2(48.0, 48.0), |i| i.1);
        let given = c.size.0 > 0.0 || c.place.is_some();
        let by_width = if given || size.x > width { width / size.x } else { 1.0 };
        let by_height = if height > 0.0 { height / size.y } else { f32::INFINITY };
        let scale = if given || height <= 0.0 { by_width.min(by_height) } else { by_height.min(width / size.x) };
        let r = ui.allocate_response(ui.id().with("picture"), size * scale, Sense::Click);
        match l.image {
            Some((i, _)) => ui.painter().image(r.rect, Corners::Round(4.0), i),
            None => {
                let ink = ui.surface.fill();
                ui.painter().fill(r.rect, Corners::Round(4.0), ink);
            }
        }
        if r.clicked {
            events.push((id, "click"));
        }
    }
}

fn label(ui: &mut Ui, c: &Control, width: f32) {
    if c.style == Style::default() && c.size.0 <= 0.0 && c.place.is_none() {
        ui.label(c.label.as_str());
        return;
    }
    let mut style = ui.ctx.theme.body();
    if c.style.size > 0.0 {
        style.size = c.style.size;
    }
    if c.style.bold {
        style.weight = Weight::Bold;
    }
    let ink = if c.style.color == 0 { ui.surface.text() } else { color_of(c.style.color) };
    if c.size.0 > 0.0 || c.place.is_some() {
        ui.column(width, |ui| ui.text(&c.label, &style, ink));
    } else {
        ui.text(&c.label, &style, ink);
    }
}

/// Of a control that stands at a place of its own.
fn usual_height(c: &Control) -> f32 {
    let name = if c.label.is_empty() { 0.0 } else { 26.0 };
    match c.kind {
        Kind::List => LIST + name,
        Kind::Number | Kind::Slider | Kind::Choice | Kind::Progress => 36.0 + name,
        Kind::Picture | Kind::Field(Field::Lines) | Kind::Group => 120.0,
        Kind::Label => (c.style.size.max(14.0) * 1.4) * c.label.lines().count().max(1) as f32,
        _ => 36.0,
    }
}
