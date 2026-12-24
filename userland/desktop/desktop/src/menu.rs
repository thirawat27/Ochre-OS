//! Menus that are windows of their own: those of the bar, of the desktop and of title bars.

use abi::win;
use alovira::prelude::*;
use alovira::{Key, close_window, icons};

use crate::seam::{BODY, LITTLE, SMALL, chosen, on_seam, text_at};
use crate::state::State;
use crate::{MENU, Want};

const W: f32 = 236.0;
const LINE: f32 = 34.0;
const GAP: f32 = 9.0;
const EDGE: f32 = 6.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    text: String,
    keys: &'static str,
    icon: Option<Icon>,
    checked: bool,
    /// Nothing for a gap between lines.
    wants: Vec<Want>,
}

impl Line {
    pub fn new(text: impl Into<String>, want: Want) -> Self {
        Self { text: text.into(), keys: "", icon: None, checked: false, wants: vec![want] }
    }

    pub fn gap() -> Self {
        Self { text: String::new(), keys: "", icon: None, checked: false, wants: Vec::new() }
    }

    pub fn icon(self, icon: Icon) -> Self {
        Self { icon: Some(icon), ..self }
    }

    pub fn keys(self, keys: &'static str) -> Self {
        Self { keys, ..self }
    }

    pub fn checked(self, checked: bool) -> Self {
        Self { checked, ..self }
    }

    /// Does this as well.
    pub fn and(mut self, want: Want) -> Self {
        self.wants.push(want);
        self
    }

    fn height(&self) -> f32 {
        if self.wants.is_empty() { GAP } else { LINE }
    }
}

#[derive(Default)]
pub struct Menu {
    lines: Vec<Line>,
    selected: Option<usize>,
}

impl Menu {
    pub fn open(&mut self, at: (i32, i32), lines: Vec<Line>) {
        // The title bar of a window may be on another screen.
        let on = rt::win::screen_at(at.0, at.1);
        let room = if on.main == 0 { on.room } else { crate::room() };
        let height = lines.iter().map(Line::height).sum::<f32>() + 2.0 * EDGE;
        let place = |at: i32, size: f32, from: i32, to: i32| at.min(to - size as i32 - 8).max(from + 8);
        let place = abi::Rect::new(place(at.0, W, room.x, room.right()), place(at.1, height, room.y, room.bottom()), W as i32, height as i32);
        (self.lines, self.selected) = (lines, None);
        // The one that is open is about another thing.
        close_window(MENU);
        crate::part("Menu", place, win::TOPMOST | win::POPUP).open(MENU);
    }

    /// The menu of a title bar.
    pub fn of_window(&mut self, state: &State, id: u32, at: (i32, i32)) {
        let Some(w) = state.windows.iter().find(|w| w.id == id) else { return };
        let does = |op| Want::Window(op, id);
        let mut lines = vec![Line::new(tr("Minimize"), does(abi::wm::MINIMIZE)).icon(icons::MINUS).keys("Win+↓")];
        if w.flags & win::RESIZABLE != 0 {
            let title = if w.maximized != 0 { tr("Restore") } else { tr("Maximize") };
            lines.push(Line::new(title, does(abi::wm::TOGGLE_MAXIMIZED)).icon(icons::MAXIMIZE).keys("Win+↑"));
        }
        lines.push(Line::new(tr("Always on top"), does(abi::wm::TOGGLE_ON_TOP)).checked(w.flags & win::TOPMOST != 0));
        lines.push(Line::gap());
        lines.push(Line::new(tr("Close"), does(abi::wm::CLOSE)).icon(icons::CLOSE).keys("Alt+F4"));
        self.open(at, lines);
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<Want> {
        let mut picked = None;
        let real: Vec<usize> = (0..self.lines.len()).filter(|i| !self.lines[*i].wants.is_empty()).collect();
        let step = |from: Option<usize>, by: isize| {
            let n = real.len() as isize;
            let now = from.and_then(|f| real.iter().position(|r| *r == f));
            let next = now.map_or(if by > 0 { 0 } else { n - 1 }, |i| (i as isize + by).rem_euclid(n.max(1)));
            real.get(next as usize).copied()
        };
        if ui.ctx.input.take_key(Key::Down) {
            self.selected = step(self.selected, 1);
        }
        if ui.ctx.input.take_key(Key::Up) {
            self.selected = step(self.selected, -1);
        }
        if ui.ctx.input.take_key(Key::Enter) {
            picked = self.selected;
        }
        if ui.ctx.input.take_key(Key::Escape) {
            close_window(MENU);
        }
        on_seam(ui, LITTLE, |ui| {
            let mut y = EDGE;
            for (i, line) in self.lines.iter().enumerate() {
                let place = rect(EDGE, y, W - 2.0 * EDGE, line.height());
                y += line.height();
                if line.wants.is_empty() {
                    let color = ui.surface.separator();
                    ui.painter().fill(rect(place.min.x + 8.0, place.center().y - 0.5, place.width() - 16.0, 1.0), 0.0, color);
                    continue;
                }
                let id = ui.id().with(i);
                let r = ui.interact(id, place, Sense::Click);
                if r.hovered {
                    self.selected = Some(i);
                }
                chosen(ui, place, false, self.selected == Some(i));
                let (ink, faint, accent) = (ui.surface.text(), ui.surface.secondary(), ui.ctx.theme.accent);
                let middle = place.center().y;
                let icon = if line.checked { Some((icons::CHECK, accent)) } else { line.icon.map(|i| (i, ink)) };
                if let Some((icon, color)) = icon {
                    ui.painter().icon(vec2(place.min.x + 18.0, middle), 16.0, icon, color);
                }
                let keys = ui.layout_text(line.keys, &SMALL, None);
                text_at(ui, place.min.x + 36.0, middle, place.width() - 48.0 - keys.size.x, &line.text, BODY, ink);
                ui.painter().text(vec2(place.max.x - 10.0 - keys.size.x, middle - 0.5 * keys.size.y), &keys, faint);
                if r.clicked {
                    picked = Some(i);
                }
            }
        });
        let Some(line) = picked.and_then(|i| self.lines.get(i)) else { return Vec::new() };
        let mut wants = line.wants.clone();
        wants.insert(0, Want::Close(MENU));
        wants
    }
}
