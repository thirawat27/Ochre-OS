//! The sheet with all programs, by what they are for, and a search.

use alovira::prelude::*;
use alovira::{ImageId, Key, close_window, icons, program_icon};

use crate::apps::{App, GROUPS};
use crate::seam::{BODY, SHEET, STRONG, chosen, on_seam, text_at, text_in};
use crate::state::State;
use crate::{START, Want};

const COLUMN: f32 = 204.0;
const LINE: f32 = 42.0;
const TITLE: f32 = 38.0;
const EDGE: f32 = 12.0;
const HEAD: f32 = 68.0;
const FOOT: f32 = 14.0;
/// Columns where there is enough room.
const MOST: usize = 5;
/// Pages of Help that a search shows.
const PAGES: usize = 10;

#[derive(Default)]
pub struct Start {
    search: String,
    /// The chosen program, in the order in which they are shown.
    selected: Option<usize>,
    /// Bring the chosen one into view.
    reveal: bool,
    fresh: bool,
    /// The pages of Help for a search in a language, by name and title.
    pages: Vec<(&'static str, &'static str)>,
    pages_for: (String, bool),
}

/// A program or a page of Help and its place, or the title of a group.
struct Place<'a> {
    at: Rect,
    app: Option<&'a App>,
    /// The name of a page of Help.
    page: Option<&'static str>,
    title: &'static str,
}

impl Start {
    /// Gets ready to be shown. Returns the size that has room for everything.
    pub fn open(&mut self, state: &State) -> (i32, i32) {
        *self = Self { fresh: true, ..Self::default() };
        rt::println!("desktop: start menu with {} apps", state.apps.len());
        let columns = (((crate::room().w as f32 - 2.0 * EDGE) / COLUMN) as usize).clamp(1, MOST);
        let width = columns as f32 * COLUMN + 2.0 * EDGE;
        let height = HEAD + self.lay_out(state, width).1 + FOOT;
        (width as i32, height as i32)
    }

    /// Looks for pages of Help when the search or the language is another one.
    fn look_up(&mut self) {
        let search = self.search.trim();
        let wanted = (search, alovira::is_thai());
        if (self.pages_for.0.as_str(), self.pages_for.1) != wanted {
            self.pages = if search.chars().count() < 3 { Vec::new() } else { manual::about(search) };
            self.pages_for = (search.to_owned(), wanted.1);
        }
    }

    /// Where everything goes, and how high it is.
    fn lay_out<'a>(&self, state: &'a State, width: f32) -> (Vec<Place<'a>>, f32) {
        let search = self.search.trim().to_lowercase();
        let columns = (((width - 2.0 * EDGE) / COLUMN) as usize).max(1);
        let mut places = Vec::new();
        if !search.is_empty() {
            let mut found: Vec<(u8, &App)> = state.apps.iter().filter_map(|a| Some((rank(a, &search)?, a))).collect();
            found.sort_by_key(|f| f.0);
            for (i, (_, app)) in found.iter().enumerate() {
                let at = rect(EDGE + (i % columns) as f32 * COLUMN, (i / columns) as f32 * LINE, COLUMN, LINE);
                places.push(Place { at, app: Some(*app), page: None, title: "" });
            }
            let mut end = found.len().div_ceil(columns) as f32 * LINE;
            let pages = &self.pages;
            if !pages.is_empty() {
                places.push(Place { at: rect(EDGE, end, COLUMN, TITLE), app: None, page: None, title: "Help" });
                end += TITLE;
            }
            for (i, (name, title)) in pages.iter().take(PAGES).enumerate() {
                let at = rect(EDGE + (i % columns) as f32 * COLUMN, end + (i / columns) as f32 * LINE, COLUMN, LINE);
                places.push(Place { at, app: None, page: Some(name), title });
            }
            return (places, end + pages.len().min(PAGES).div_ceil(columns) as f32 * LINE);
        }
        // Each group goes to the column that is the shortest so far.
        let mut heights = vec![0.0f32; columns];
        for (g, title) in GROUPS.iter().enumerate() {
            let apps: Vec<&App> = state.apps.iter().filter(|a| a.group == g).collect();
            if apps.is_empty() {
                continue;
            }
            let c = (0..columns).min_by(|a, b| heights[*a].total_cmp(&heights[*b])).unwrap_or(0);
            let (x, y) = (EDGE + c as f32 * COLUMN, &mut heights[c]);
            places.push(Place { at: rect(x, *y, COLUMN, TITLE), app: None, page: None, title });
            *y += TITLE;
            for app in apps {
                places.push(Place { at: rect(x, *y, COLUMN, LINE), app: Some(app), page: None, title: "" });
                *y += LINE;
            }
        }
        (places, heights.into_iter().fold(0.0, f32::max))
    }

    pub fn ui(&mut self, ui: &mut Ui, state: &mut State) -> Vec<Want> {
        let mut wants = Vec::new();
        on_seam(ui, SHEET, |ui| {
            let all = ui.ctx.screen();
            if ui.ctx.input.take_key(Key::Escape) {
                close_window(START);
            }
            self.look_up();
            let (places, height) = self.lay_out(state, all.width());
            let apps: Vec<&Place> = places.iter().filter(|p| p.app.is_some() || p.page.is_some()).collect();
            self.keys(ui, &apps, &mut wants);

            let field = rect(16.0, 16.0, (all.width() - 32.0 - 200.0).min(420.0), 36.0);
            let before = self.search.clone();
            ui.at(ui.id().with("search"), field, |ui| {
                let r = ui.add(TextField::new(tr("Type to search apps"), &mut self.search).search().width(field.width()));
                if std::mem::take(&mut self.fresh) || ui.ctx.focus().is_none() {
                    ui.ctx.set_focus(Some(r.id));
                }
            });
            if before != self.search {
                self.selected = (!self.search.trim().is_empty()).then_some(0);
                self.reveal = true;
                ui.ctx.request_repaint();
            }

            let view = rect(0.0, HEAD, all.width(), all.height() - HEAD);
            if apps.is_empty() {
                let faint = ui.surface.secondary();
                text_in(ui, rect(20.0, HEAD, all.width() - 40.0, 80.0), tr("No apps match your search"), BODY, faint);
            }
            ui.at(ui.id().with("apps"), view, |ui| {
                let list = Scroll::vertical().id("apps").height(view.height()).fade(0.0, 16.0).insets(0.0, FOOT);
                if std::mem::take(&mut self.reveal) {
                    let at = self.selected.and_then(|s| apps.get(s)).map_or(Rect::ZERO, |p| p.at);
                    let now = list.offset(ui).y;
                    if at.min.y < now + 8.0 {
                        list.scroll_to(ui, vec2(0.0, (at.min.y - TITLE).max(0.0)));
                    } else if at.max.y > now + view.height() - 40.0 {
                        list.scroll_to(ui, vec2(0.0, at.max.y - view.height() + 40.0));
                    }
                }
                list.show(ui, |ui| {
                    let origin = ui.cursor();
                    ui.reserve(vec2(view.width(), height));
                    let mut index = 0;
                    for p in &places {
                        let at = p.at.translate(origin);
                        match (p.app, p.page) {
                            (None, Some(page)) => {
                                self.page(ui, at, index, page, p.title, &mut wants);
                                index += 1;
                            }
                            (None, None) => {
                                let faint = ui.surface.secondary();
                                text_at(ui, at.min.x + 10.0, at.max.y - 14.0, at.width(), tr(p.title), STRONG, faint);
                            }
                            (Some(app), _) => {
                                self.app(ui, at, index, app, &state.pins, &mut wants);
                                index += 1;
                            }
                        }
                    }
                });
            });
            leave(ui, rect(all.width() - 16.0 - 190.0, 16.0, 190.0, 36.0), &state.user);
        });
        wants
    }

    fn app(&mut self, ui: &mut Ui, at: Rect, index: usize, app: &App, pins: &[String], wants: &mut Vec<Want>) {
        let id = ui.id().with(&app.path);
        let r = ui.interact(id, at, Sense::Click);
        chosen(ui, at.shrink(1.0), r.hovered, self.selected == Some(index));
        if let Some(icon) = program_icon(ui.ctx, &app.name, 32.0) {
            ui.painter().image(rect(at.min.x + 8.0, at.center().y - 15.0, 30.0, 30.0), 0.0, icon);
        }
        let ink = ui.surface.text();
        text_at(ui, at.min.x + 48.0, at.center().y, at.width() - 54.0, &app.title, BODY, ink);
        ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, at, app.title.clone()));
        if r.clicked {
            go(app, wants);
        }
        r.context_menu(ui, |ui| {
            if ui.add(MenuItem::new(tr("Open")).icon(icons::CHEVRON_RIGHT)).clicked {
                go(app, wants);
            }
            let pinned = pins.contains(&app.name);
            let (title, icon) = if pinned { (tr("Unpin from the bar"), icons::PIN_OFF) } else { (tr("Pin to the bar"), icons::PIN) };
            if ui.add(MenuItem::new(title).icon(icon)).clicked {
                wants.push(Want::Pin(app.name.clone(), !pinned));
            }
            if alovira::apps::can_remove(&app.path) && ui.add(MenuItem::new(tr("Remove…")).icon(icons::TRASH)).clicked {
                wants.push(Want::Close(START));
                wants.push(Want::Launch("/sys/apps/opener".into(), vec!["--remove".into(), app.path.clone()]));
            }
        });
    }

    /// A page of Help.
    fn page(&mut self, ui: &mut Ui, at: Rect, index: usize, name: &'static str, title: &str, wants: &mut Vec<Want>) {
        let id = ui.id().with(("page", name));
        let r = ui.interact(id, at, Sense::Click);
        chosen(ui, at.shrink(1.0), r.hovered, self.selected == Some(index));
        if let Some(icon) = program_icon(ui.ctx, "manual", 32.0) {
            ui.painter().image(rect(at.min.x + 8.0, at.center().y - 15.0, 30.0, 30.0), 0.0, icon);
        }
        let ink = ui.surface.text();
        text_at(ui, at.min.x + 48.0, at.center().y, at.width() - 54.0, title, BODY, ink);
        ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, at, title));
        if r.clicked {
            read(name, wants);
        }
    }

    /// Arrows choose a program, and Enter starts it, or the first one that was found.
    fn keys(&mut self, ui: &mut Ui, apps: &[&Place], wants: &mut Vec<Want>) {
        if apps.is_empty() {
            return;
        }
        // While there is text, the other two move the caret in it.
        let sideways = self.search.is_empty();
        for (key, way, on) in [
            (Key::Down, vec2(0.0, 1.0), true),
            (Key::Up, vec2(0.0, -1.0), true),
            (Key::Right, vec2(1.0, 0.0), sideways),
            (Key::Left, vec2(-1.0, 0.0), sideways),
        ] {
            if on && ui.ctx.input.take_key(key) {
                self.selected = Some(self.selected.filter(|s| *s < apps.len()).map_or(0, |s| next(apps, s, way)));
                self.reveal = true;
            }
        }
        if ui.ctx.input.take_key(Key::Enter)
            && let Some(p) = self.selected.or((!self.search.is_empty()).then_some(0)).and_then(|s| apps.get(s))
        {
            match (p.app, p.page) {
                (Some(app), _) => go(app, wants),
                (None, Some(name)) => read(name, wants),
                _ => {}
            }
        }
    }
}

/// How well a program fits what was typed: the lower the better.
fn rank(app: &App, search: &str) -> Option<u8> {
    let (title, english) = (app.title.to_lowercase(), app.english.to_lowercase());
    if title.starts_with(search) || english.starts_with(search) {
        Some(0)
    } else if title.contains(search) || english.contains(search) {
        Some(1)
    } else {
        app.name.contains(search).then_some(2)
    }
}

/// The closest program in a direction, or the same one where there is none.
fn next(apps: &[&Place], from: usize, way: Vec2) -> usize {
    let here = apps[from].at.center();
    let far = |i: usize| {
        let d = apps[i].at.center() - here;
        let (along, beside) = (d.x * way.x + d.y * way.y, (d.x * way.y).abs() + (d.y * way.x).abs());
        (along > 1.0).then_some(along + 0.1 * beside).filter(|_| way.x == 0.0 || beside < 1.0)
    };
    (0..apps.len()).filter_map(|i| Some((far(i)?, i))).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(from, |b| b.1)
}

fn go(app: &App, wants: &mut Vec<Want>) {
    wants.push(Want::Close(START));
    wants.push(Want::Launch(app.path.clone(), Vec::new()));
}

/// Opens a page of Help.
fn read(name: &str, wants: &mut Vec<Want>) {
    wants.push(Want::Close(START));
    wants.push(Want::Launch("/sys/apps/manual".into(), vec![name.into()]));
}

/// Who is here, and how to leave.
fn leave(ui: &mut Ui, place: Rect, user: &str) {
    // The picture that the user chose in Settings, read when the menu opens.
    let key = ui.id().with("face");
    let face = ui.ctx.try_get::<Option<ImageId>>(key).unwrap_or_else(|| {
        let picture = std::fs::read("/home/.desktop/face.bmp").ok().and_then(|f| alovira::decode(&f));
        picture.and_then(|p| p.upload(ui.ctx))
    });
    ui.ctx.set(key, face);
    ui.at(ui.id().with("user"), place, |ui| {
        ui.row_right(|ui| {
            ui.spacing = 10.0;
            let avatar = Avatar::new(user).diameter(32.0);
            ui.add(match face {
                Some(f) => avatar.image(f),
                None => avatar,
            });
            ui.strong(user);
            ui.allocate(vec2(36.0, 36.0));
        });
    });
    ui.at(ui.id().with("leave"), rect(place.max.x - 36.0, place.min.y, 36.0, 36.0), |ui| {
        MenuButton::icon_only(icons::POWER).name(tr("Power")).menu_width(200.0).show(ui, |ui| {
            if ui.add(MenuItem::new(tr("Lock")).icon(icons::LOCK).shortcut("Win+L")).clicked {
                close_window(START);
                rt::win::lock_screen();
            }
            if ui.add(MenuItem::new(tr("Restart")).icon(icons::REFRESH)).clicked {
                leave_with(|| _ = rt::reboot());
            }
            if ui.add(MenuItem::new(tr("Shut down")).icon(icons::POWER)).clicked {
                leave_with(|| _ = rt::shutdown());
            }
        });
    });
}

/// Says goodbye, then ends the session.
fn leave_with(end: fn()) {
    close_window(START);
    let farewell = move || {
        alovira::sound::play_to_end("shutdown");
        end();
    };
    if std::thread::Builder::new().spawn(farewell).is_err() {
        end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_found_by_its_english_title_in_thai() {
        let app =
            App { name: "calc".into(), path: String::new(), title: "เครื่องคิดเลข".into(), english: "Calculator".into(), group: 0 };
        assert_eq!(["calculator", "เครื่อง", "culator", "calc", "clock"].map(|s| rank(&app, s)), [Some(0), Some(0), Some(1), Some(0), None]);
    }

    #[test]
    fn help_is_asked_once_for_a_search() {
        let mut s = Start { search: "admin".into(), ..Start::default() };
        s.look_up();
        assert!(!s.pages.is_empty() && s.pages_for.0 == "admin");
        s.pages.clear();
        s.look_up();
        assert!(s.pages.is_empty(), "nothing changed");
        s.search = "su".into();
        s.look_up();
        assert!(s.pages.is_empty() && s.pages_for.0 == "su");
    }
}
