//! Shows the page of a tab: draws it, scrolls it, and hands it what one does.

use std::cell::RefCell;
use std::sync::Arc;

use alovira::drag;
use alovira::prelude::*;
use alovira::{Cursor, Key, MenuItem, icons, popup};
use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_traits::events as ev;
use blitz_traits::events::UiEventData;
use cursor_icon::CursorIcon;
use keyboard_types::{Code, Key as WebKey, Location, Modifiers, NamedKey};
use notepad::words::{self, Dictionary};

use crate::net::Ask;
use crate::page::{Area, FRAME, Go, ListKey, View};
use crate::tab::{Nav, Tab, Tile};

/// What the page asked the window for.
#[derive(Default)]
pub struct Outcome {
    /// Go somewhere in this tab.
    pub go: Option<(String, Nav, Ask)>,
    /// Open this address in a new tab behind the current one.
    pub new_tab: Option<(String, Ask)>,
    /// Look for something on the page.
    pub find: bool,
    pub reload: bool,
}

/// How the pointer was used last.
#[derive(Clone, Default)]
struct Press {
    /// When the last press was, and how many came quickly after each other.
    at: f64,
    count: u8,
    down: bool,
    /// The last place the page heard of, in CSS pixels.
    place: Option<(f32, f32)>,
    /// The link that the menu is about.
    link: Option<String>,
    /// Selected text was pressed. The page hears of it when it is let go: it may be dragged.
    on_text: bool,
}

/// Two presses that are farther apart than this do not belong together.
const QUICK: f64 = 0.4;
/// The page is drawn in parts this high, in pixels of the screen. Scrolling draws only new ones.
const TILE: i32 = 384;

thread_local! {
    /// Draws the pages. Its memory is used again for every part.
    static PAINTER: RefCell<Option<VelloCpuImageRenderer>> = const { RefCell::new(None) };
}

fn ask(from: &str) -> Ask {
    Ask { from: Some(from.to_string()), ..Ask::default() }
}

fn modifiers(ui: &Ui) -> Modifiers {
    let m = ui.ctx.input.modifiers;
    let mut all = Modifiers::empty();
    for (on, bit) in [(m.shift, Modifiers::SHIFT), (m.ctrl, Modifiers::CONTROL), (m.alt, Modifiers::ALT)] {
        all.set(bit, on);
    }
    all
}

fn coords((x, y): (f32, f32), scroll: (f32, f32)) -> ev::PointerCoords {
    ev::PointerCoords { page_x: x + scroll.0, page_y: y + scroll.1, screen_x: x, screen_y: y, client_x: x, client_y: y }
}

fn pointer_event(ui: &Ui, at: (f32, f32), scroll: (f32, f32), down: bool) -> ev::BlitzPointerEvent {
    ev::BlitzPointerEvent {
        id: ev::BlitzPointerId::MOUSE,
        is_primary: true,
        coords: coords(at, scroll),
        button: ev::MouseEventButton::Main,
        buttons: if down { ev::MouseEventButtons::Primary } else { ev::MouseEventButtons::None },
        mods: modifiers(ui),
        details: ev::PointerDetails::default(),
        element: ev::Point::default(),
        active_pointers: Arc::default(),
    }
}

fn key_event(key: WebKey, mods: Modifiers) -> ev::BlitzKeyEvent {
    let text = match &key {
        WebKey::Character(c) if !mods.contains(Modifiers::CONTROL) => Some(c.as_str().into()),
        _ => None,
    };
    let code = match &key {
        WebKey::Named(n) => n.to_string().parse().unwrap_or(Code::Unidentified),
        WebKey::Character(c) if c == " " => Code::Space,
        WebKey::Character(c) => match c.chars().next() {
            Some(l) if l.is_ascii_alphabetic() => format!("Key{}", l.to_ascii_uppercase()).parse().unwrap_or(Code::Unidentified),
            Some(d) if d.is_ascii_digit() => format!("Digit{d}").parse().unwrap_or(Code::Unidentified),
            _ => Code::Unidentified,
        },
    };
    ev::BlitzKeyEvent {
        key,
        code,
        modifiers: mods,
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state: ev::KeyState::Pressed,
        text,
    }
}

/// The name of a key for a page; none for letters, which come as text.
fn named(key: Key) -> Option<NamedKey> {
    Some(match key {
        Key::Enter => NamedKey::Enter,
        Key::Escape => NamedKey::Escape,
        Key::Tab => NamedKey::Tab,
        Key::Backspace => NamedKey::Backspace,
        Key::Delete => NamedKey::Delete,
        Key::Left => NamedKey::ArrowLeft,
        Key::Right => NamedKey::ArrowRight,
        Key::Up => NamedKey::ArrowUp,
        Key::Down => NamedKey::ArrowDown,
        Key::Home => NamedKey::Home,
        Key::End => NamedKey::End,
        Key::PageUp => NamedKey::PageUp,
        Key::PageDown => NamedKey::PageDown,
        Key::Space | Key::Char(_) => return None,
    })
}

fn cursor(c: CursorIcon) -> Option<Cursor> {
    use CursorIcon as I;
    Some(match c {
        I::Pointer => Cursor::Hand,
        I::Text | I::VerticalText => Cursor::Text,
        I::Grab | I::Grabbing | I::Move | I::AllScroll => Cursor::Grab,
        I::Crosshair | I::Cell => Cursor::Crosshair,
        I::NotAllowed | I::NoDrop => Cursor::Forbidden,
        I::EResize | I::WResize | I::EwResize | I::ColResize => Cursor::ResizeHorizontal,
        I::NResize | I::SResize | I::NsResize | I::RowResize => Cursor::ResizeVertical,
        I::NwResize | I::SeResize | I::NwseResize => Cursor::ResizeDiagonal,
        I::NeResize | I::SwResize | I::NeswResize => Cursor::ResizeAntiDiagonal,
        _ => return None,
    })
}

impl Tab {
    fn scroll_area(&self) -> Scroll {
        Scroll::both().id(("page", self.id, self.shown))
    }

    /// Finds `needle` on the page. The first match is the current one.
    pub fn find(&mut self, needle: &str) {
        self.needle = needle.to_string();
        self.find_again();
        (self.find_cur, self.show_find) = (0, true);
        rt::println!("browser: find {:?}: {}", needle, self.finds.len());
    }

    fn find_again(&mut self) {
        let Some(p) = &self.page else { return };
        self.finds = p.find(&self.needle);
        self.found_in = p.version;
        self.find_cur = self.find_cur.min(self.finds.len().saturating_sub(1));
    }

    /// Goes to the next match, or to the one before.
    pub fn find_step(&mut self, back: bool) {
        let n = self.finds.len();
        if n > 0 {
            self.find_cur = (self.find_cur + if back { n - 1 } else { 1 }) % n;
            self.show_find = true;
        }
    }

    pub fn clear_find(&mut self) {
        self.finds.clear();
        self.needle.clear();
    }

    /// The selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        self.page.as_ref()?.selected_text()
    }

    /// The keys go to the page: into a field, to its scripts, or they move it.
    fn keys(&mut self, ui: &mut Ui, height: f32, out: &mut Outcome) {
        if !ui.ctx.has_keyboard() || ui.ctx.wants_keyboard() {
            return;
        }
        let area = self.scroll_area();
        let Some(page) = &mut self.page else { return };
        let m = ui.ctx.input.modifiers;
        if m.alt {
            return;
        }
        let mods = modifiers(ui);
        let field = page.field();
        if let Some(a) = field {
            let (view, z) = (ui.available().min, self.view.zoom);
            ui.ctx.set_text_caret(rect(view.x + a.x * z, view.y + a.y * z, 1.0, a.h * z));
            if let Some(text) = ui.ctx.input.paste.take() {
                page.event(UiEventData::Paste(text));
            }
        } else if m.command {
            if ui.ctx.input.take_key(Key::Char('c'))
                && let Some(s) = page.selected_text()
            {
                ui.ctx.copy_text(s);
            }
            if ui.ctx.input.take_key(Key::Char('a')) {
                page.select_all();
            }
        }
        if field.is_none() && m.command {
            return;
        }
        let hears = field.is_some() || page.has_focus() || page.hears_keys();
        let step = height - 40.0;
        for key in ui.ctx.input.take_keys() {
            let list = match key {
                Key::Down => Some(ListKey::Move(1)),
                Key::Up => Some(ListKey::Move(-1)),
                Key::Enter | Key::Space => Some(ListKey::Open),
                Key::Escape | Key::Tab => Some(ListKey::Close),
                _ => None,
            };
            if list.is_some_and(|k| page.list_key(k)) && key != Key::Tab {
                if key == Key::Space {
                    ui.ctx.input.text.clear();
                }
                continue;
            }
            let web = match key {
                Key::Char(c) if m.command => Some(WebKey::Character(c.to_string())),
                other => named(other).map(WebKey::Named),
            };
            if let Some(web) = web.filter(|w| hears || *w == WebKey::Named(NamedKey::Tab))
                && (page.event(UiEventData::KeyDown(key_event(web, mods))) || field.is_some())
            {
                continue;
            }
            let by = match key {
                Key::Down => vec2(0.0, 48.0),
                Key::Up => vec2(0.0, -48.0),
                Key::Right => vec2(48.0, 0.0),
                Key::Left => vec2(-48.0, 0.0),
                Key::PageDown => vec2(0.0, step),
                Key::PageUp => vec2(0.0, -step),
                Key::Space if !page.has_focus() => vec2(0.0, if m.shift { -step } else { step }),
                Key::Home => vec2(0.0, -1e9),
                Key::End => {
                    area.scroll_to_end(ui);
                    continue;
                }
                Key::Backspace => {
                    out.go = self.back.last().map(|u| (u.clone(), Nav::Back, Ask::default()));
                    continue;
                }
                _ => continue,
            };
            let at = area.offset(ui) + by;
            area.scroll_to(ui, vec2(at.x.max(0.0), at.y.max(0.0)));
        }
        if hears && !m.command {
            for c in std::mem::take(&mut ui.ctx.input.text).chars() {
                page.event(UiEventData::KeyDown(key_event(WebKey::Character(c.to_string()), mods)));
            }
        }
    }

    /// Brings the current match into view.
    fn go_to_find(&mut self, ui: &mut Ui, view: Rect) {
        if !std::mem::take(&mut self.show_find) {
            return;
        }
        let (Some(place), Some(page)) = (self.finds.get(self.find_cur), &self.page) else { return };
        let Some(r) = page.areas(*place).first().copied() else { return };
        let (z, area) = (self.view.zoom, self.scroll_area());
        if r.y < 0.0 || (r.y + r.h) * z > view.height() {
            let top = (page.scroll().1 + r.y) * z;
            let at = vec2(area.offset(ui).x, (top - view.height() / 3.0).max(0.0));
            area.scroll_to(ui, at);
        }
    }

    /// The page has the size of the window, and keeps the place one reads at.
    fn fit(&mut self, ui: &mut Ui, view: Rect) -> bool {
        let scale = ui.ctx.pixels_per_point();
        let now = View {
            width: (view.width() * scale).round() as u32,
            height: (view.height() * scale).round() as u32,
            scale,
            zoom: self.zoom(),
            dark: ui.ctx.theme.dark,
        };
        let before = std::mem::replace(&mut self.view, now);
        let area = self.scroll_area();
        let Some(page) = &mut self.page else { return false };
        let old = page.size().1 * before.zoom;
        if !page.resolve(now) {
            return false;
        }
        if (before.width, before.zoom) != (now.width, now.zoom) {
            let at = area.offset(ui);
            area.scroll_to(ui, vec2(0.0, at.y * page.size().1 * now.zoom / old.max(1.0)));
        } else if let Some((x, y)) = page.take_moved() {
            area.scroll_to(ui, vec2(x, y) * now.zoom);
        }
        if !self.needle.is_empty() && self.found_in != page.version {
            self.find_again();
        }
        true
    }

    /// Shows the page in all the room there is. `middle` is where the middle button was clicked.
    pub fn show(&mut self, ui: &mut Ui, middle: Option<Vec2>) -> Outcome {
        let mut out = Outcome::default();
        let view = ui.available();
        for id in self.old_images.drain(..) {
            ui.ctx.remove_image(id);
        }
        self.wheel(ui, view);
        self.keys(ui, view.height(), &mut out);
        ui.painter().fill(view, 0.0, Color::WHITE);
        if !self.fit(ui, view) {
            return out;
        }
        self.go_to_find(ui, view);
        let Some(page) = &self.page else { return out };
        let z = self.view.zoom;
        let (w, h) = page.size();
        // What is only a part of a pixel larger does not scroll.
        let room = |all: f32, seen: f32| if all <= seen + 1.0 { seen } else { all };
        let size = vec2(room(w * z, view.width()), room(h * z, view.height()));
        let area = self.scroll_area().height(view.height()).content_width(size.x);
        area.show(ui, |ui| {
            let id = ui.id().with("content");
            let r = ui.allocate_response(id, size, Sense::Drag);
            let at = view.min - r.rect.min;
            if let Some(p) = &mut self.page {
                p.set_scroll((at.x / z).max(0.0), (at.y / z).max(0.0));
            }
            self.pointer(ui, &r, view, middle, &mut out);
            // What was done may have changed the page just now.
            if self.page.as_mut().is_some_and(|p| p.resolve(self.view)) {
                self.draw(ui, view);
            }
            self.list(ui, view);
            self.menu(ui, &r, &mut out);
        });
        if let Some(p) = &mut self.page {
            if let Some(text) = p.take_copied() {
                ui.ctx.copy_text(text);
            }
            if p.is_animating() {
                ui.ctx.request_repaint_after(FRAME);
            }
        }
        out
    }

    /// The wheel makes the page larger with Ctrl, and moves what scrolls in the page first.
    fn wheel(&mut self, ui: &mut Ui, view: Rect) {
        let by = ui.ctx.input.scroll;
        let Some(p) = ui.ctx.input.pointer.filter(|p| view.contains(*p) && by != Vec2::ZERO && !ui.ctx.is_covered()) else { return };
        let m = ui.ctx.input.modifiers;
        if m.command {
            self.zoom_by(if by.y > 0.0 { 1 } else { -1 });
            ui.ctx.input.scroll = Vec2::ZERO;
            return;
        }
        if m.shift && by.x == 0.0 {
            ui.ctx.input.scroll = vec2(by.y, 0.0);
            return;
        }
        let mods = modifiers(ui);
        let z = self.view.zoom;
        let Some(page) = self.page.as_mut().filter(|page| page.wheel_is_inside(-by.y)) else { return };
        let at = ((p.x - view.min.x) / z, (p.y - view.min.y) / z);
        page.event(UiEventData::Wheel(ev::BlitzWheelEvent {
            delta: ev::BlitzWheelDelta::Pixels(f64::from(by.x / z), f64::from(by.y / z)),
            phase: ev::BlitzWheelPhase::Moved,
            source: ev::BlitzWheelSource::Wheel,
            coords: coords(at, page.scroll()),
            buttons: ev::MouseEventButtons::None,
            mods,
            element: ev::Point::default(),
        }));
        ui.ctx.input.scroll = Vec2::ZERO;
    }

    fn pointer(&mut self, ui: &mut Ui, r: &alovira::Response, view: Rect, middle: Option<Vec2>, out: &mut Outcome) {
        let z = self.view.zoom;
        let Some(page) = &mut self.page else { return };
        let to_page = |p: Vec2| ((p.x - view.min.x) / z, (p.y - view.min.y) / z);
        let scroll = page.scroll();
        let key = r.id.with("press");
        let mut press: Press = ui.ctx.get(key);
        let Some(p) = r.pointer.filter(|_| r.hovered || r.held || r.released) else {
            if let Some(at) = press.place.take() {
                page.event(UiEventData::PointerLeave(pointer_event(ui, at, scroll, false)));
                self.hover_link = None;
                ui.ctx.set(key, press);
            }
            return;
        };
        let at = to_page(p);
        if press.place != Some(at) || r.pressed {
            press.place = Some(at);
            page.event(UiEventData::PointerMove(pointer_event(ui, at, scroll, press.down)));
        }
        if middle.is_some_and(|p| view.contains(p) && r.hovered) {
            out.new_tab = page.link().map(|l| (l, ask(&page.url)));
        }
        if let Some(c) = page.cursor().and_then(cursor) {
            ui.ctx.set_cursor(c);
        }
        if r.pressed {
            // The keys belong to the page from here on.
            ui.ctx.set_focus(None);
            let now = ui.ctx.time();
            press.count = if r.double_clicked || (press.count >= 2 && now - press.at < QUICK) { press.count % 3 + 1 } else { 1 };
            (press.at, press.down) = (now, true);
            press.on_text = press.count == 1 && !ui.ctx.input.modifiers.shift && page.is_selected_at(at.0, at.1);
            press.down = !press.on_text;
            if press.down {
                page.event(UiEventData::PointerDown(pointer_event(ui, at, scroll, true)));
            }
            if press.count > 1 && page.field().is_none() {
                page.select_at(at.0, at.1, press.count == 3, |t, b| words::around(t, b, Dictionary::system()));
            }
        }
        if press.on_text {
            if !ui.ctx.input.down {
                press.on_text = false;
                if r.released {
                    page.event(UiEventData::PointerDown(pointer_event(ui, at, scroll, true)));
                    press.down = true;
                }
            } else if p.distance(ui.ctx.input.press_origin) > 6.0 {
                press.on_text = false;
                if let Some(text) = page.selected_text().filter(|t| !t.is_empty()) {
                    ui.ctx.start_drag(r.id, drag::Text(text));
                }
            }
        }
        if r.hovered
            && ui.ctx.is_dragged_over::<drag::Text>(view)
            && page.is_field_at(at.0, at.1)
            && let Some(drag::Text(text)) = drag::take(ui.ctx, view, drag::Effect::Copy)
        {
            // A click puts the caret there.
            for down in [true, false] {
                let e = pointer_event(ui, at, scroll, down);
                page.event(if down { UiEventData::PointerDown(e) } else { UiEventData::PointerUp(e) });
            }
            ui.ctx.set_focus(None);
            page.event(UiEventData::Paste(text));
        }
        if (r.released || !ui.ctx.input.down) && std::mem::take(&mut press.down) {
            page.event(UiEventData::PointerUp(pointer_event(ui, at, scroll, false)));
        }
        while let Some(Go { url, ask, new_tab }) = page.take_go() {
            if new_tab || (press.at > 0.0 && ui.ctx.input.modifiers.command) {
                out.new_tab = Some((url, ask));
            } else {
                out.go = Some((url, Nav::Push, ask));
            }
        }
        let link = if r.hovered { page.link() } else { None };
        if r.secondary_clicked {
            press.link = link.clone();
        }
        self.hover_link = link;
        ui.ctx.set(key, press);
    }

    /// Draws the parts of the page that are seen and not drawn yet.
    fn draw(&mut self, ui: &mut Ui, view: Rect) {
        let Some(page) = &mut self.page else { return };
        let v = self.view;
        let all = v.scale * v.zoom;
        let (left, top) = page.scroll();
        let (left, top) = ((left * all).round() as i32, (top * all).round() as i32);
        let (width, height) = (v.width, v.height as i32);
        let old = std::mem::take(&mut self.tiles);
        let (mut kept, mut drawn) = (Vec::new(), Vec::new());
        // Where parts stay while the rest scrolls, the whole window is one part.
        let rows = if page.fixed { top..top + 1 } else { top / TILE..(top + height - 1) / TILE + 1 };
        let tall = if page.fixed { height } else { TILE };
        for t in old {
            let near = page.fixed || (t.at.1 >= rows.start - 4 && t.at.1 <= rows.end + 4);
            if t.version == page.version && t.at.0 == left && near && (!page.fixed || t.at.1 == top) { kept.push(t) } else { drawn.push(t) }
        }
        for row in rows {
            let y = if page.fixed { row } else { row * TILE };
            let id = match kept.iter().find(|t| t.at == (left, row)) {
                Some(t) => t.image,
                None => {
                    let pixels = PAINTER.with_borrow_mut(|p| {
                        let p = p.get_or_insert_with(|| VelloCpuImageRenderer::new(width, tall as u32));
                        page.draw(p, width, tall as u32, y as f32 / all)
                    });
                    // An image of the same size is used again.
                    let again = drawn.pop().map(|t| t.image).filter(|id| ui.ctx.update_image(*id, width, tall as u32, pixels.clone()));
                    let Some(id) = again.or_else(|| ui.ctx.add_image(width, tall as u32, pixels)) else { continue };
                    kept.push(Tile { at: (left, row), version: page.version, image: id });
                    id
                }
            };
            let place = rect(view.min.x, view.min.y + (y - top) as f32 / v.scale, width as f32 / v.scale, tall as f32 / v.scale);
            ui.painter().image(place, 0.0, id);
        }
        for t in drawn {
            ui.ctx.remove_image(t.image);
        }
        self.tiles = kept;
        self.marks(ui, view);
    }

    /// What lies over the page: words in empty fields, and what was found.
    fn marks(&self, ui: &mut Ui, view: Rect) {
        let Some(page) = &self.page else { return };
        let z = self.view.zoom;
        let place = |a: Area| rect(view.min.x + a.x * z, view.min.y + a.y * z, a.w * z, a.h * z);
        let seen = |r: Rect| r.max.y >= view.min.y && r.min.y <= view.max.y;
        for (area, text, size) in page.hints() {
            let r = place(area);
            if seen(r) {
                let l = ui.layout_text(&text, &TextStyle::new(size * z).max_lines(1), Some(r.width().max(1.0)));
                let top = r.min.y + (0.5 * (r.height() - l.size.y)).clamp(0.0, 0.5 * r.height());
                ui.painter().clipped(r).text(vec2(r.min.x, top.min(r.min.y + 12.0 * z)), &l, Color::hex(0x757575));
            }
        }
        for (i, f) in self.finds.iter().enumerate() {
            let color = if i == self.find_cur { Color::hex(0xff961e).alpha(0.45) } else { Color::hex(0xffdc28).alpha(0.4) };
            for a in page.areas(*f) {
                let r = place(a);
                if !seen(r) {
                    break;
                }
                ui.painter().fill(r, 0.0, color);
            }
        }
    }

    /// The open list of a field to choose from.
    fn list(&mut self, ui: &mut Ui, view: Rect) {
        let id = ui.id().with(("list", self.id));
        let z = self.view.zoom;
        let Some(page) = &mut self.page else { return };
        let Some(open) = page.list else { return };
        let Some((area, options, on)) = page.open_list() else { return };
        let mut shown: Option<blitz_dom::NodeId> = ui.ctx.get(id);
        if shown != Some(open) {
            ui.ctx.set_open(id, true);
            shown = Some(open);
        } else if !ui.ctx.is_open(id) {
            page.list = None;
            shown = None;
        }
        ui.ctx.set(id, shown);
        let field = rect(view.min.x + area.x * z, view.min.y + area.y * z, area.w * z, area.h * z);
        let mut chosen = None;
        popup(ui, id, field, field.width().max(120.0), |ui| {
            let height = (options.len() as f32 * 38.0).min(280.0);
            Scroll::vertical().height(height).show(ui, |ui| {
                for (i, name) in options.iter().enumerate() {
                    if ui.add(MenuItem::new(name).checked(Some(i) == on)).clicked {
                        chosen = Some(i);
                    }
                }
            });
        });
        if let Some(i) = chosen {
            page.choose(i);
            page.list = None;
            ui.ctx.set_open(id, false);
            ui.ctx.set(id, None::<blitz_dom::NodeId>);
        }
    }

    fn menu(&mut self, ui: &mut Ui, r: &alovira::Response, out: &mut Outcome) {
        let link = ui.ctx.get::<Press>(r.id.with("press")).link;
        let selected = self.selected_text();
        r.context_menu(ui, |ui| {
            let item = |ui: &mut Ui, icon, name: &str, keys: &str| ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked;
            if let Some(l) = link {
                if item(ui, icons::ARROW_RIGHT, "Open link", "") {
                    out.go = Some((l.clone(), Nav::Push, ask(&self.url)));
                }
                if item(ui, icons::PLUS, "Open link in new tab", "") {
                    out.new_tab = Some((l.clone(), ask(&self.url)));
                }
                if item(ui, icons::COPY, "Copy link address", "") {
                    ui.ctx.copy_text(l);
                }
                return;
            }
            if let Some(s) = selected {
                if item(ui, icons::COPY, "Copy", "Ctrl+C") {
                    ui.ctx.copy_text(s);
                }
                ui.separator();
            }
            if let Some(u) = self.back.last()
                && item(ui, icons::ARROW_LEFT, "Back", "Alt+←")
            {
                out.go = Some((u.clone(), Nav::Back, Ask::default()));
            }
            if let Some(u) = self.fwd.last()
                && item(ui, icons::ARROW_RIGHT, "Forward", "Alt+→")
            {
                out.go = Some((u.clone(), Nav::Forward, Ask::default()));
            }
            out.reload = item(ui, icons::REFRESH, "Reload", "F5");
            ui.separator();
            if item(ui, icons::TEXT_CURSOR, "Select all", "Ctrl+A") {
                if let Some(p) = &mut self.page {
                    p.select_all();
                }
            }
            out.find = item(ui, icons::SEARCH, "Find in page…", "Ctrl+F");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_names_of_the_web() {
        let e = key_event(WebKey::Named(NamedKey::ArrowLeft), Modifiers::empty());
        assert_eq!((e.key.to_string(), e.code), ("ArrowLeft".into(), Code::ArrowLeft));
        let e = key_event(WebKey::Character("a".into()), Modifiers::empty());
        assert_eq!((e.code, e.text.as_deref()), (Code::KeyA, Some("a")));
        let e = key_event(WebKey::Character("a".into()), Modifiers::CONTROL);
        assert_eq!(e.text, None, "a shortcut types nothing");
        assert_eq!(key_event(WebKey::Character("7".into()), Modifiers::empty()).code, Code::Digit7);
        assert_eq!(named(Key::Char('x')), None);
    }
}
