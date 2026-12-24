//! Browser: shows pages over HTTP and HTTPS (or from files) with Blitz: HTML and CSS
//! as in other browsers. `libs/web/web` runs the scripts, within limits.
//!
//! HTTPS uses `rt::http`, which always verifies the certificate of the server (Mozilla's roots plus
//! those of the user in /home/certs). A problem with it shows a warning instead of the page, and
//! there is no way around that.

mod canvas;
mod chrome;
mod loader;
mod net;
mod page;
mod pages;
mod screens;
mod search;
mod store;
mod tab;
mod view;
#[cfg(test)]
mod visit;

use std::time::Duration;

use abi::{button, ev, key, mods};
use alovira::input::Event;
use alovira::prelude::*;
use alovira::{ImageId, Key, MenuItem, Modifiers, Surface, drag, files, icons, popup, program_icon, waker};
use browserdata::Suggestion;
use notepad::parts::Row;

use chrome::{Colors, round_button};
use loader::Pool;
use net::{Ask, Security};
use pages::{BOOKMARKS_URL, DOWNLOADS_URL, HISTORY_URL, HOME};
use screens::{Chosen, Screens};
use store::Store;
use tab::{Nav, Tab};

/// Most addresses that are suggested.
const SUGGESTIONS: usize = 6;
/// Most files that are opened when they are dropped at once.
const AT_ONCE: usize = 12;
/// The setting for the bar with the bookmarks.
const MARKS: &str = "browser.bookmarks_bar";

#[derive(Default)]
struct Find {
    open: bool,
    focus: bool,
    text: String,
}

/// The field for the address.
#[derive(Default)]
struct Address {
    text: String,
    /// Put the keyboard there, with everything selected.
    focus: bool,
    select: bool,
    has: bool,
    /// Give the keyboard back to the page.
    leave: bool,
    suggestions: Vec<Suggestion>,
    /// The one the arrow keys went to.
    at: Option<usize>,
}

struct Browser {
    tabs: Vec<Tab>,
    now: usize,
    /// Show the bookmarks above every page, not only above new tabs.
    marks: bool,
    store: Store,
    pool: Pool,
    address: Address,
    find: Find,
    screens: Screens,
    asks_to_clear: bool,
    /// What else goes with the history: the cookies, and the kept files.
    clears: (bool, bool),
    /// Where the middle button was clicked.
    middle: Option<Vec2>,
    /// Pictures of tabs that are closed.
    old_images: Vec<ImageId>,
    /// What a key asked for that the interface cannot see.
    later: Option<Action>,
}

#[derive(Clone, Copy)]
enum Action {
    Address,
    Back,
    Forward,
    Reload,
    NewTab,
    Close,
    Turn(bool),
    Tab(usize),
    Last,
    Mark,
    Find,
    Zoom(i32),
    ZoomReset,
    Show(&'static str),
    Marks,
}

impl Browser {
    fn new(start: Option<&String>) -> Self {
        let wake = waker();
        let mut b = Self {
            tabs: vec![Tab::new()],
            now: 0,
            marks: rt::settings::get_str(MARKS).as_deref() == Some("1"),
            store: Store::load(),
            pool: Pool::new(move || wake.wake()),
            address: Address::default(),
            find: Find::default(),
            screens: Screens::default(),
            asks_to_clear: false,
            clears: (true, true),
            middle: None,
            old_images: Vec::new(),
            later: None,
        };
        let start = start.map_or(HOME, String::as_str);
        b.tabs[0].navigate(&b.pool, start, Nav::Replace, Ask::default());
        b.address.focus = start == HOME;
        b
    }

    fn go(&mut self, url: &str, nav: Nav) {
        self.go_with(url, nav, Ask::default());
    }

    fn go_with(&mut self, url: &str, nav: Nav, ask: Ask) {
        self.tabs[self.now].navigate(&self.pool, url, nav, ask);
        (self.address.has, self.address.leave) = (false, true);
        self.screens.forget();
    }

    /// Opens a tab after the current one, or at the end and in front.
    fn open_tab(&mut self, url: &str, in_front: bool, ask: Ask) {
        let mut t = Tab::new();
        t.view = self.tabs[self.now].view;
        t.navigate(&self.pool, url, Nav::Replace, ask);
        rt::println!("browser: tab opened {}", self.tabs.len() + 1);
        if in_front {
            self.tabs.push(t);
            self.turn_to(self.tabs.len() - 1);
            self.address.focus = url == HOME;
        } else {
            self.tabs.insert(self.now + 1, t);
        }
    }

    fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.old_images.extend(self.tabs.remove(i).close(&self.pool));
        rt::println!("browser: tab closed {}", self.tabs.len());
        if self.tabs.is_empty() {
            self.now = 0;
            let mut t = Tab::new();
            t.navigate(&self.pool, HOME, Nav::Replace, Ask::default());
            self.tabs.push(t);
        } else if i < self.now || self.now == self.tabs.len() {
            self.now = self.now.saturating_sub(1);
        }
        self.address.has = false;
        self.screens.forget();
    }

    fn turn_to(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.now {
            self.tabs[self.now].clear_find();
            self.find.open = false;
            self.now = i;
            self.address.has = false;
            self.screens.forget();
        }
    }

    fn reload(&mut self) {
        // Reads /home/certs again, so a certificate copied there just now takes effect.
        rt::net::tls_reload_trust();
        let url = self.tabs[self.now].url.clone();
        self.go_with(&url, Nav::Replace, Ask { reload: true, ..Ask::default() });
    }

    fn mark(&mut self) {
        let t = &self.tabs[self.now];
        if !t.is_web() {
            return;
        }
        let added = self.store.bookmarks.toggle(&t.url, &t.title, rt::time::now_ms() / 1000);
        rt::println!("browser: {} {}", if added { "bookmarked" } else { "bookmark removed" }, t.url);
        self.store.save_bookmarks();
    }

    fn act(&mut self, a: Action) {
        let n = self.tabs.len();
        match a {
            Action::Address => self.address.focus = true,
            Action::Back => {
                if let Some(u) = self.tabs[self.now].back.last().cloned() {
                    self.go(&u, Nav::Back);
                }
            }
            Action::Forward => {
                if let Some(u) = self.tabs[self.now].fwd.last().cloned() {
                    self.go(&u, Nav::Forward);
                }
            }
            Action::Reload if self.tabs[self.now].loading() => self.tabs[self.now].stop(&self.pool),
            Action::Reload => self.reload(),
            Action::NewTab => self.open_tab(HOME, true, Ask::default()),
            Action::Close => self.close(self.now),
            Action::Turn(back) => self.turn_to((self.now + if back { n - 1 } else { 1 }) % n),
            Action::Tab(i) => self.turn_to(i),
            Action::Last => self.turn_to(n - 1),
            Action::Mark => self.mark(),
            Action::Find if self.tabs[self.now].is_own() => self.screens.focus = true,
            Action::Find => (self.find.open, self.find.focus) = (true, true),
            Action::Zoom(by) => self.tabs[self.now].zoom_by(by),
            Action::ZoomReset => self.tabs[self.now].zoom_reset(),
            Action::Show(url) => self.go(url, Nav::Push),
            Action::Marks => {
                self.marks = !self.marks;
                rt::settings::store(MARKS, i64::from(self.marks));
            }
        }
    }

    /// What the threads have finished goes to the tab that asked for it.
    fn hear(&mut self) {
        for (generation, d) in self.pool.take_done() {
            if let Some(t) = self.tabs.iter_mut().find(|t| t.generation() == Some(generation)) {
                let wake = waker();
                t.accept(&self.pool, d, move || wake.wake());
            }
        }
        let mut visited = false;
        for t in &mut self.tabs {
            t.settle(&self.pool);
            if let Some(go) = t.listen() {
                t.navigate(&self.pool, &go.url, Nav::Push, go.ask);
            }
            if let Some((u, title)) = t.visited.take() {
                self.store.history.record(&u, &title, rt::time::now_ms() / 1000);
                visited = true;
            }
        }
        if visited {
            self.store.save_history();
        }
    }

    fn shortcut(ctx: &mut Context) -> Option<Action> {
        let shift = ctx.input.modifiers.shift;
        let actions = [
            ('l', Action::Address),
            ('t', Action::NewTab),
            ('w', Action::Close),
            ('h', Action::Show(HISTORY_URL)),
            ('j', Action::Show(DOWNLOADS_URL)),
            ('d', Action::Mark),
            ('f', Action::Find),
            ('r', Action::Reload),
            ('=', Action::Zoom(1)),
            ('+', Action::Zoom(1)),
            ('-', Action::Zoom(-1)),
            ('0', Action::ZoomReset),
            ('9', Action::Last),
        ];
        if shift && ctx.input.take_shortcut('b') {
            return Some(Action::Marks);
        }
        if shift && ctx.input.take_shortcut('o') {
            return Some(Action::Show(BOOKMARKS_URL));
        }
        if let Some(n) = ('1'..='8').position(|c| ctx.input.take_shortcut(c)) {
            return Some(Action::Tab(n));
        }
        actions.into_iter().find(|(c, _)| ctx.input.take_shortcut(*c)).map(|(_, a)| a)
    }

    // ---- the bar with the address

    fn bar(&mut self, ui: &mut Ui, area: Rect) {
        let y = area.center().y;
        let mut x = area.min.x + 24.0;
        let t = &self.tabs[self.now];
        let (back, forward, loading) = (!t.back.is_empty(), !t.fwd.is_empty(), t.loading());
        let again = if loading { (icons::CLOSE, "Stop") } else { (icons::REFRESH, "Reload (F5)") };
        let buttons = [
            (icons::ARROW_LEFT, "Back (Alt+Left)", back, Action::Back),
            (icons::ARROW_RIGHT, "Forward (Alt+Right)", forward, Action::Forward),
            (again.0, again.1, true, Action::Reload),
        ];
        for (i, (icon, name, on, action)) in buttons.into_iter().enumerate() {
            if round_button(ui, i, vec2(x, y), 32.0, icon, tr(name), on).clicked {
                self.later = Some(action);
            }
            x += 36.0;
        }
        let end = area.max.x - 46.0;
        let field = rect(x - 12.0, y - 17.0, (end - x + 12.0).max(80.0), 34.0);
        self.address(ui, field);
        let r = round_button(ui, "menu", vec2(area.max.x - 24.0, y), 32.0, icons::MORE, tr("More"), true);
        self.menu(ui, &r);
    }

    /// How the page came here, with more about it in a bubble: the button at the start of the field.
    fn security(&self, ui: &mut Ui, center: Vec2) {
        let (icon, name, text) = match self.tabs[self.now].sec {
            Security::Local => return,
            Security::Plain => (icons::WARNING, "Not secure", tr("Others on the way can read and change what this page sends.").to_string()),
            Security::Broken => (icons::WARNING, "Not secure", tr("A secure connection could not be set up.").to_string()),
            Security::Secure(i) => {
                (icons::LOCK, "Secure", format!("{}\n{} · {}", tr("The connection is encrypted, and the site proved its name."), i.version, i.suite))
            }
        };
        let r = round_button(ui, "security", center, 26.0, icon, tr(name), true);
        r.popover(ui, 280.0, |ui| {
            ui.strong(tr(name));
            ui.label(text);
        });
    }

    /// Whether the field shows who the page is from: while one does not type.
    fn tells_security(&self) -> bool {
        !self.address.has && !matches!(self.tabs[self.now].sec, Security::Local)
    }

    fn address(&mut self, ui: &mut Ui, area: Rect) {
        let c = Colors::of(&ui.ctx.theme);
        let tells = self.tells_security();
        let broken = tells && !matches!(self.tabs[self.now].sec, Security::Secure(_));
        let web = self.tabs[self.now].is_web();
        let star = vec2(area.max.x - 19.0, area.center().y);
        let id = ui.id().with("address");
        let field = |ui: &mut Ui, text: &mut String| {
            // The star and the button for the security lie on the field, so it leaves room for them.
            let mut f = TextField::new(tr("Search Google or enter an address"), text).name(tr("Address")).width(area.width()).max_length(4000);
            f = f.icon(if tells { icons::RECORD } else { icons::SEARCH });
            if broken {
                f = f.prefix(tr("Not secure"));
            }
            if web {
                f = f.suffix("\u{2003}\u{2003}");
            }
            ui.at(id, area, |ui| ui.add(f)).inner
        };
        let a = &mut self.address;
        if !a.has {
            let now = short(self.tabs[self.now].address());
            if a.text != now {
                a.text = now.to_string();
            }
        }
        if std::mem::take(&mut a.select) {
            // The field selects everything by this shortcut, and in no other way.
            let held = ui.ctx.input.modifiers;
            let time = ui.ctx.time();
            ui.ctx.input.apply(&Event::Modifiers(Modifiers { ctrl: true, command: true, ..Modifiers::default() }), time);
            ui.ctx.input.apply(&Event::Key(Key::Char('a')), time);
            let r = field(ui, &mut a.text);
            ui.ctx.input.apply(&Event::Modifiers(held), time);
            a.has = r.focused;
            return;
        }
        let bubble = ui.id().with("suggestions");
        let mut open: Option<String> = None;
        if a.has && !a.suggestions.is_empty() {
            let n = a.suggestions.len();
            if ui.ctx.input.take_key(Key::Down) {
                a.at = Some(a.at.map_or(0, |i| (i + 1) % n));
            }
            if ui.ctx.input.take_key(Key::Up) {
                a.at = Some(a.at.map_or(n - 1, |i| (i + n - 1) % n));
            }
        }
        let before = a.text.clone();
        let r = field(ui, &mut a.text);
        if std::mem::take(&mut a.focus) {
            ui.ctx.set_focus(Some(r.id));
            (a.select, a.has) = (true, true);
            a.text = self.tabs[self.now].address().to_string();
            ui.ctx.request_repaint();
        } else if r.focused && !a.has {
            (a.select, a.has) = (true, true);
            a.text = self.tabs[self.now].address().to_string();
            ui.ctx.request_repaint();
        }
        if r.submitted(ui) {
            open = Some(match a.at.and_then(|i| a.suggestions.get(i)) {
                Some(s) => s.url.clone(),
                None => a.text.trim().to_string(),
            });
        } else if !r.focused && !a.select {
            a.has = false;
        }
        if a.text != before && a.has {
            a.suggestions = browserdata::suggest(&a.text, &self.store.history, &self.store.bookmarks, SUGGESTIONS);
            a.at = None;
            ui.ctx.set_open(bubble, !a.suggestions.is_empty());
        }
        if !a.has || !ui.ctx.is_open(bubble) {
            ui.ctx.set_open(bubble, false);
            a.suggestions.clear();
            a.at = None;
        }
        if web {
            let on = self.store.bookmarks.contains(&self.tabs[self.now].url);
            let (icon, name) = if on { (icons::STAR, "Remove bookmark (Ctrl+D)") } else { (icons::STAR_LINE, "Bookmark this page (Ctrl+D)") };
            if round_button(ui, "star", star, 28.0, icon, tr(name), true).clicked {
                self.later = Some(Action::Mark);
            }
            if on {
                let accent = ui.ctx.theme.accent;
                ui.painter().icon(star, 15.7, icon, accent);
            }
        }
        if tells {
            // Covers the dot that keeps the place.
            let at = vec2(area.min.x + 19.0, area.center().y);
            let ground = c.bar.lerp(c.ink, if ui.ctx.theme.dark { 0.13 } else { 0.085 });
            ui.painter().fill(Rect::from_center_size(at, Vec2::splat(24.0)), Corners::Capsule, ground);
            self.security(ui, at);
        }
        let a = &mut self.address;
        popup(ui, bubble, rect(r.rect.min.x, r.rect.max.y + 2.0, r.rect.width(), 1.0), r.rect.width(), |ui| {
            ui.padded(6.0, |ui| {
                ui.spacing = 2.0;
                for (i, s) in a.suggestions.iter().enumerate() {
                    let icon = if s.bookmarked { icons::BOOKMARK_SOLID } else { icons::HISTORY };
                    let title = if s.title.trim().is_empty() { &s.url } else { &s.title };
                    if (Row { icon: Some(icon), title, detail: &s.url, selected: a.at == Some(i), ..Row::default() }).show(ui, i).clicked {
                        open = Some(s.url.clone());
                    }
                }
            });
        });
        if let Some(u) = open.filter(|u| !u.is_empty()) {
            ui.ctx.set_open(bubble, false);
            self.go(&u, Nav::Push);
        }
    }

    // ---- what lies over the page

    /// The card to look for something on the page, over its upper right corner.
    fn find_bar(&mut self, ui: &mut Ui, view: Rect) {
        if !self.find.open || self.tabs[self.now].is_own() {
            return;
        }
        let c = Colors::of(&ui.ctx.theme);
        let mut closes = ui.ctx.take_escape();
        let width = (view.width() - 24.0).min(380.0);
        let card = rect(view.max.x - width - 14.0, view.min.y + 6.0, width, 46.0);
        // What lies below does not get the pointer.
        ui.interact(ui.id().with("find card"), card, Sense::Click);
        ui.painter().shadow(card, Corners::Round(12.0), 14.0, Color::BLACK.alpha(0.3));
        ui.painter().fill(card, Corners::Round(12.0), c.bar);
        ui.painter().stroke(card, Corners::Round(12.0), 1.0, c.line);
        let y = card.center().y;
        let t = &mut self.tabs[self.now];
        let area = rect(card.min.x + 7.0, y - 16.0, width - 118.0, 32.0);
        let place = match (self.find.text.is_empty(), t.finds.is_empty()) {
            (true, _) => String::new(),
            (_, true) => "0/0".into(),
            _ => format!("{}/{}", t.find_cur + 1, t.finds.len()),
        };
        let r = ui
            .at(ui.id().with("find"), area, |ui| {
                ui.add(TextField::new(tr("Find in page…"), &mut self.find.text).suffix(place).width(area.width()).max_length(200))
            })
            .inner;
        if std::mem::take(&mut self.find.focus) {
            ui.ctx.set_focus(Some(r.id));
            if !self.find.text.is_empty() {
                t.find(&self.find.text);
            }
        } else if r.changed {
            t.find(&self.find.text);
        }
        if r.submitted(ui) {
            t.find_step(ui.ctx.input.modifiers.shift);
        }
        let any = !t.finds.is_empty();
        if round_button(ui, "previous", vec2(card.max.x - 90.0, y), 28.0, icons::CHEVRON_UP, tr("Previous"), any).clicked {
            t.find_step(true);
        }
        if round_button(ui, "next", vec2(card.max.x - 58.0, y), 28.0, icons::CHEVRON_DOWN, tr("Next"), any).clicked {
            t.find_step(false);
        }
        closes |= round_button(ui, "close find", vec2(card.max.x - 24.0, y), 28.0, icons::CLOSE, tr("Close"), true).clicked;
        if closes {
            self.find.open = false;
            self.tabs[self.now].clear_find();
            ui.ctx.set_focus(None);
        }
    }

    /// Where a link goes, or what else there is to tell, in the corner.
    fn corner(&self, ui: &mut Ui, view: Rect) {
        let t = &self.tabs[self.now];
        let text = match (&t.hover_link, &t.alert, &t.status) {
            (Some(l), ..) => l.clone(),
            (_, Some(a), _) => format!("{}: {a}", tr("Page says")),
            (.., Some(s)) if !t.loading() => s.clone(),
            _ => return,
        };
        let c = Colors::of(&ui.ctx.theme);
        let style = ui.ctx.theme.caption().max_lines(1);
        let l = ui.layout_text(&text, &style, Some((0.6 * view.width()).max(40.0)));
        let height = l.size.y + 8.0;
        let plate = rect(view.min.x, view.max.y - height, l.size.x + 20.0, height);
        // Only the corner towards the page is round.
        let body = rect(plate.min.x - 8.0, plate.min.y, plate.width() + 8.0, height + 8.0);
        ui.painter().clipped(plate).fill(body, Corners::Round(6.0), c.frame);
        ui.painter().clipped(plate).stroke(body, Corners::Round(6.0), 1.0, c.line);
        ui.painter().text(vec2(plate.min.x + 9.0, plate.min.y + 4.0), &l, c.faint);
    }

    /// Asks before the history is cleared.
    fn dialogs(&mut self, ui: &mut Ui) {
        let clears = &mut self.clears;
        let choice = ui.modal("clear", &mut self.asks_to_clear, 340.0, |ui| {
            ui.subheading(tr("Clear the history?"));
            ui.label(tr("The list of pages that you visited is deleted. Bookmarks stay."));
            ui.checkbox(tr("Also cookies, which signs you out of most sites"), &mut clears.0);
            ui.checkbox(tr("Also kept pictures and files"), &mut clears.1);
            ui.row_right(|ui| {
                let clear = ui.prominent_button(tr("Clear history")).clicked;
                (clear, ui.button(tr("Cancel")).clicked)
            })
            .inner
        });
        let Some((clear, cancel)) = choice else { return };
        if clear {
            self.store.history.clear();
            self.store.save_history();
            self.screens.forget();
            if self.clears.0 {
                net::clear_cookies();
            }
            if self.clears.1 {
                net::clear_cache();
            }
        }
        if clear || cancel {
            self.asks_to_clear = false;
        }
    }

    fn menu(&mut self, ui: &mut Ui, button: &alovira::Response) {
        let (own, percent) = (self.tabs[self.now].is_own(), self.tabs[self.now].zoom_percent());
        let mut act = None;
        let marks = self.marks;
        let bubble = button.id.with("menu");
        if button.clicked {
            let open = ui.ctx.is_open(bubble);
            ui.ctx.set_open(bubble, !open);
        }
        popup(ui, bubble, button.rect, 270.0, |ui| {
            let mut item = |ui: &mut Ui, icon, name: &str, keys: &str, a: Action| {
                if ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked {
                    act = Some(a);
                }
            };
            item(ui, icons::PLUS, "New tab", "Ctrl+T", Action::NewTab);
            item(ui, icons::HOME, "Start page", "", Action::Show(HOME));
            ui.separator();
            item(ui, icons::HISTORY, "History", "Ctrl+H", Action::Show(HISTORY_URL));
            item(ui, icons::BOOKMARK, "Bookmarks", "Ctrl+Shift+O", Action::Show(BOOKMARKS_URL));
            item(ui, icons::DOWNLOAD, "Downloads", "Ctrl+J", Action::Show(DOWNLOADS_URL));
            item(ui, if marks { icons::CHECK } else { icons::BOOKMARK }, "Bookmarks bar", "Ctrl+Shift+B", Action::Marks);
            if own {
                return;
            }
            ui.separator();
            item(ui, icons::SEARCH, "Find in page…", "Ctrl+F", Action::Find);
            item(ui, icons::ZOOM_IN, "Zoom in", "Ctrl+=", Action::Zoom(1));
            item(ui, icons::ZOOM_OUT, "Zoom out", "Ctrl+-", Action::Zoom(-1));
            if percent != 100 {
                item(ui, icons::ROTATE_LEFT, "Reset zoom", &format!("{percent} %"), Action::ZoomReset);
            }
        });
        self.later = act.or(self.later);
    }
}

/// The address as one reads it: that a page is secure is the usual case, and the lock tells it.
fn short(url: &str) -> &str {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return url };
    match rest.strip_suffix('/') {
        Some(host) if !host.contains('/') => host,
        _ => rest,
    }
}

/// At most `most` letters, with a sign that there were more.
fn shorten(s: &str, most: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(most) {
        // A Thai vowel above or below stays with its letter.
        Some((i, _)) => {
            let end = s[i..].char_indices().find(|(_, c)| !notepad::words::is_mark(*c)).map_or(s.len(), |(n, _)| i + n);
            if end == s.len() { s.into() } else { format!("{}…", s[..end].trim_end()) }
        }
        None => s.into(),
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        net::flush();
    }
}

impl Program for Browser {
    fn header(&mut self, ui: &mut Ui) {
        let globe = program_icon(ui.ctx, "browser", 16.0);
        let area = ui.area();
        let middle = self.middle.filter(|p| area.contains(*p));
        let s = chrome::strip(ui, &self.tabs, self.now, middle, globe);
        if middle.is_some() {
            self.middle = None;
        }
        if let Some(i) = s.close {
            self.close(i);
        } else if let Some(i) = s.to {
            self.turn_to(i);
        }
        if s.new {
            self.later = Some(Action::NewTab);
        }
    }

    fn bar_color(&self, theme: &Theme) -> Option<Color> {
        Some(Colors::of(theme).frame)
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == ev::MOUSE_DOWN && e.code == button::MIDDLE {
            self.middle = Some(vec2(e.x as f32, e.y as f32) / ctx.pixels_per_point());
            return true;
        }
        if e.kind != ev::KEY_DOWN || !ctx.has_keyboard() {
            return false;
        }
        let held = |m: u16| e.mods & m != 0;
        self.later = Some(match e.code {
            key::TAB if held(mods::CTRL) => Action::Turn(held(mods::SHIFT)),
            key::LEFT if held(mods::ALT) => Action::Back,
            key::RIGHT if held(mods::ALT) => Action::Forward,
            key::ESCAPE if self.tabs[self.now].loading() && !ctx.wants_keyboard() && !self.find.open => Action::Reload,
            c if c == key::f(5) => Action::Reload,
            _ => return false,
        });
        true
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear();
        for id in self.old_images.drain(..) {
            ui.ctx.remove_image(id);
        }
        if let Some(a) = Self::shortcut(ui.ctx).or(self.later.take()) {
            self.act(a);
        }
        if std::mem::take(&mut self.address.leave) {
            ui.ctx.set_focus(None);
        }
        let c = Colors::of(&ui.ctx.theme);
        let all = ui.available();
        ui.painter().fill(all, 0.0, c.page);
        let marks = (self.marks || self.tabs[self.now].url == HOME) && !self.store.bookmarks.items.is_empty();
        let bars = chrome::TOOLBAR + if marks { chrome::BOOKMARKS } else { 0.0 };
        let top = rect(all.min.x, all.min.y, all.width(), bars);
        ui.painter().fill(top, 0.0, c.bar);
        ui.painter().fill(rect(top.min.x, top.max.y - 1.0, top.width(), 1.0), 0.0, c.line);
        // Flat controls, on the colors of the bar.
        let flat = Surface::glass(f32::from(ui.ctx.theme.dark));
        ui.on_surface(flat, |ui| self.bar(ui, rect(top.min.x, top.min.y, top.width(), chrome::TOOLBAR)));
        if marks {
            let row = rect(top.min.x, top.min.y + chrome::TOOLBAR, top.width(), chrome::BOOKMARKS);
            if let Some((url, tab)) = chrome::bookmarks(ui, row, &self.store.bookmarks.items) {
                if tab { self.open_tab(&url, false, Ask::default()) } else { self.go(&url, Nav::Push) }
            }
        }
        let view = rect(all.min.x, top.max.y, all.width(), (all.height() - bars).max(1.0));
        let middle = self.middle.take();
        let mut chosen = None;
        let mut out = view::Outcome::default();
        ui.at(ui.id().with("view"), view, |ui| {
            if self.tabs[self.now].is_own() {
                let url = self.tabs[self.now].url.clone();
                ui.on_surface(flat, |ui| {
                    ui.keyed((self.tabs[self.now].id, &url), |ui| chosen = self.screens.show(ui, &url, &mut self.store));
                });
            } else {
                ui.clipped(view, |ui| out = self.tabs[self.now].show(ui, middle));
            }
        });
        self.corner(ui, view);
        ui.on_surface(flat, |ui| self.find_bar(ui, view));
        self.dialogs(ui);
        match chosen {
            Some(Chosen::Open(u)) if u.starts_with(net::DOWNLOADS) => {
                if !files::open(&u) {
                    ui.toast(tr("There is no program for this file."));
                }
            }
            Some(Chosen::Open(u)) => self.go(&u, Nav::Push),
            Some(Chosen::InNewTab(u)) => self.open_tab(&u, false, Ask::default()),
            Some(Chosen::Address) => self.address.focus = true,
            Some(Chosen::AskToClear) => self.asks_to_clear = true,
            None => {}
        }
        if let Some(drag::Files(paths)) = drag::take(ui.ctx, view, drag::Effect::Take) {
            for (i, path) in paths.iter().take(AT_ONCE).enumerate() {
                if i == 0 { self.go(path, Nav::Push) } else { self.open_tab(path, false, Ask::default()) }
            }
        }
        if out.find {
            self.act(Action::Find);
        }
        if let Some((u, ask)) = out.new_tab {
            self.open_tab(&u, false, ask);
        }
        if out.reload {
            self.reload();
        } else if let Some((u, nav, ask)) = out.go {
            self.go_with(&u, nav, ask);
        }
        if self.later.is_some() {
            ui.ctx.request_repaint();
        }
        // The timers of the pages.
        if let Some(wait) = self.tabs.iter().filter_map(Tab::next_timer).min_by(f64::total_cmp) {
            ui.ctx.request_repaint_after(Duration::from_millis(wait.clamp(10.0, 60_000.0) as u64));
        }
        let t = &self.tabs[self.now];
        let title =
            if t.loading() { format!("{} — {}", tr("Loading…"), tr("Browser")) } else { format!("{} — {}", shorten(&t.title, 60), tr("Browser")) };
        ui.ctx.command(alovira::Command::SetTitle(title));
    }
}

pub fn main() {
    App::new("Browser").size(1000.0, 680.0).run_program(Browser::new(rt::args().first()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_short_to_read() {
        assert_eq!(short("https://a.b/"), "a.b");
        assert_eq!(short("http://a.b:80/c/"), "a.b:80/c/");
        assert_eq!(short("/home/a.html"), "/home/a.html");
        assert_eq!(short(""), "");
    }

    #[test]
    fn titles_are_cut_between_letters() {
        assert_eq!(shorten("  short ", 10), "short");
        assert_eq!(shorten("a longer title", 8), "a longer…");
        assert_eq!(shorten("กี่กี่", 1), "กี่…");
        assert_eq!(shorten("", 3), "");
    }
}
