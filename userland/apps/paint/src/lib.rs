//! Paint: draws pictures and changes PNG and BMP files (`paint [file]`).

mod draw;
mod files;
mod look;

use std::sync::mpsc::{Receiver, Sender, channel};

use abi::{button, ev, key, mods, win};
use alovira::Key;
use alovira::prelude::*;

use draw::{History, Image, Part, Shape, State, Stroke, Tip, even};
use files::{After, News};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Pencil,
    Brush,
    Eraser,
    Fill,
    Picker,
    Line,
    Rectangle,
    Ellipse,
    Text,
    Select,
}

impl Tool {
    fn shape(self) -> Option<Shape> {
        match self {
            Self::Line => Some(Shape::Line),
            Self::Rectangle => Some(Shape::Rectangle),
            Self::Ellipse => Some(Shape::Ellipse),
            _ => None,
        }
    }

    fn tip(self) -> Option<Tip> {
        match self {
            Self::Pencil => Some(Tip::Pencil),
            Self::Brush => Some(Tip::Brush),
            Self::Eraser => Some(Tip::Eraser),
            _ => None,
        }
    }
}

/// What the pointer does while it is held.
enum Drag {
    Stroke(Stroke, (i32, i32)),
    Shape {
        shape: Shape,
        from: (i32, i32),
        color: u32,
        drawn: Part,
    },
    Select((i32, i32)),
    /// Moves the piece, held at this point of it.
    Move((i32, i32)),
}

enum What {
    Pixels(Image),
    Text(String),
}

/// Something that lies on the picture and can still be moved.
struct Piece {
    /// The picture without it.
    below: Image,
    what: What,
    at: (i32, i32),
    drawn: Part,
}

struct Paint {
    now: State,
    /// Number of the state that is in the file.
    saved: u64,
    count: u64,
    history: History,
    tool: Tool,
    size: i32,
    text_size: i32,
    filled: bool,
    /// For the left and the right button of the mouse.
    colors: [u32; 2],
    drag: Option<Drag>,
    selected: Option<Part>,
    piece: Option<Piece>,
    /// The piece has to be drawn again.
    moved: bool,
    copied: Option<Image>,
    path: Option<String>,
    title: String,
    view: look::View,
    /// The right button went down here.
    right: Option<Vec2>,
    right_held: bool,
    /// The pointer is over the picture, and nothing covers it.
    over: bool,
    /// Every place of the pointer since the last frame, so that quick lines stay round.
    trail: Vec<Vec2>,
    tracks: bool,
    after: Option<After>,
    asks: bool,
    /// Width and height that the user asks for, while the window for it is open.
    resize: (bool, i32, i32),
    wrong: Option<String>,
    busy: bool,
    /// A file is on its way that takes the place of the picture.
    reads: bool,
    news: (Sender<News>, Receiver<News>),
}

impl Paint {
    fn new() -> Self {
        Self {
            now: State { image: Image::new(800, 500, 0xff_ffff), number: 0 },
            saved: 0,
            count: 0,
            history: History::default(),
            tool: Tool::Brush,
            size: 6,
            text_size: 32,
            filled: false,
            colors: [0x1f2937, 0xff_ffff],
            drag: None,
            selected: None,
            piece: None,
            moved: false,
            copied: None,
            path: None,
            title: String::new(),
            view: look::View::default(),
            right: None,
            right_held: false,
            over: false,
            trail: Vec::new(),
            tracks: false,
            after: None,
            asks: false,
            resize: (false, 0, 0),
            wrong: None,
            busy: false,
            reads: false,
            news: channel(),
        }
    }

    /// Keeps the picture as it is before something changes it.
    fn keep(&mut self) {
        self.history.keep(self.now.clone());
        self.count += 1;
        self.now.number = self.count;
    }

    fn undo(&mut self, back: bool) {
        self.drag = None;
        if !self.settle() && self.history.go(&mut self.now, back) {
            self.view.touch_all();
        }
    }

    /// What lies on the picture becomes a part of it. Returns whether that was nothing.
    fn settle(&mut self) -> bool {
        self.selected = None;
        if let Some(Piece { what: What::Text(t), .. }) = self.piece.take()
            && t.is_empty()
        {
            // Nothing was written, so there is nothing to go back to.
            return self.history.go(&mut self.now, true);
        }
        false
    }

    /// Takes the selected part off the picture.
    fn lift(&mut self) {
        let Some(p) = self.selected.filter(|_| self.piece.is_none()) else { return };
        self.keep();
        let pixels = self.now.image.cut(p, self.colors[1]);
        let mut below = self.now.image.clone();
        below.fill(p, self.colors[1]);
        self.piece = Some(Piece { below, what: What::Pixels(pixels), at: (p.x0, p.y0), drawn: p });
    }

    fn lay(&mut self, image: Image) {
        self.settle();
        self.keep();
        let corner = self.view.corner(&self.now.image);
        let (w, h) = (image.w, image.h);
        self.piece = Some(Piece { below: self.now.image.clone(), what: What::Pixels(image), at: corner, drawn: Part::default() });
        self.selected = Some(Part { x0: corner.0, y0: corner.1, x1: corner.0 + w, y1: corner.1 + h });
        self.tool = Tool::Select;
        self.moved = true;
    }

    fn move_to(&mut self, at: (i32, i32)) {
        self.lift();
        if let (Some(p), Some(s)) = (&mut self.piece, &mut self.selected) {
            p.at = at;
            *s = Part { x0: at.0, y0: at.1, x1: at.0 + s.width(), y1: at.1 + s.height() };
            self.moved = true;
        }
    }

    /// Draws the piece where it is now.
    fn show_piece(&mut self, ctx: &mut Context) {
        self.moved = false;
        let Some(p) = &mut self.piece else { return };
        let image = &mut self.now.image;
        let was = image.restore(&p.below, p.drawn);
        p.drawn = match &p.what {
            What::Pixels(i) => image.put(i, p.at.0, p.at.1),
            What::Text(t) => look::write(ctx, image, t, self.text_size, p.at, self.colors[0]),
        };
        self.view.touch(was.and(p.drawn));
    }

    fn delete(&mut self) {
        let Some(s) = self.selected.take() else { return };
        let changed = match self.piece.take() {
            Some(p) => self.now.image.restore(&p.below, p.drawn),
            None => {
                self.keep();
                self.now.image.fill(s, self.colors[1])
            }
        };
        self.view.touch(changed);
    }

    fn copy(&mut self) {
        if let Some(s) = self.selected {
            self.copied = Some(match &self.piece {
                Some(Piece { what: What::Pixels(i), .. }) => i.clone(),
                _ => self.now.image.cut(s, self.colors[1]),
            });
        }
    }

    fn crop(&mut self) {
        if let Some(s) = self.selected.map(|s| self.now.image.inside(s)).filter(|s| !s.is_empty()) {
            self.settle();
            self.change_size(s);
        }
    }

    /// The picture is this part of the old one, which may be larger.
    fn change_size(&mut self, p: Part) {
        self.keep();
        self.now.image = self.now.image.cut(p, self.colors[1]);
        self.view.reset();
    }

    fn select_all(&mut self) {
        self.settle();
        self.tool = Tool::Select;
        self.selected = Some(self.now.image.all());
    }

    fn choose_tool(&mut self, t: Tool) {
        self.settle();
        self.tool = t;
    }

    /// A button went down on the picture, the left one or the right one.
    fn press(&mut self, at: (i32, i32), right: bool) {
        if self.selected.is_some_and(|s| s.contains(at.0, at.1)) && self.tool == Tool::Select && !right {
            self.lift();
            if let Some(p) = &self.piece {
                self.drag = Some(Drag::Move((at.0 - p.at.0, at.1 - p.at.1)));
            }
            return;
        }
        self.settle();
        let (color, other) = (self.colors[usize::from(right)], self.colors[usize::from(!right)]);
        if let Some(tip) = self.tool.tip() {
            self.keep();
            // The eraser leaves the second color.
            let color = if tip == Tip::Eraser { other } else { color };
            self.drag = Some(Drag::Stroke(Stroke::new(&self.now.image, tip, self.size, color), at));
            self.drag_to(at, false, false);
        } else if let Some(shape) = self.tool.shape() {
            self.keep();
            self.drag = Some(Drag::Shape { shape, from: at, color, drawn: Part::default() });
        } else {
            match self.tool {
                Tool::Fill if self.now.image.at(at.0, at.1).is_some_and(|c| c != color) => {
                    self.keep();
                    let changed = self.now.image.flood(at.0, at.1, color);
                    self.view.touch(changed);
                }
                Tool::Picker => {
                    if let Some(c) = self.now.image.at(at.0, at.1) {
                        self.colors[usize::from(right)] = c;
                    }
                }
                Tool::Text => {
                    self.keep();
                    let at = (at.0, at.1 - self.text_size / 2);
                    self.piece = Some(Piece { below: self.now.image.clone(), what: What::Text(String::new()), at, drawn: Part::default() });
                }
                Tool::Select => self.drag = Some(Drag::Select(at)),
                _ => {}
            }
        }
    }

    fn drag_to(&mut self, to: (i32, i32), is_even: bool, filled: bool) {
        let image = &mut self.now.image;
        let before = self.history.last();
        match (&mut self.drag, before) {
            (Some(Drag::Stroke(stroke, last)), Some(before)) => {
                let changed = stroke.line(image, &before.image, *last, to);
                *last = to;
                self.view.touch(changed);
            }
            (Some(Drag::Shape { shape, from, color, drawn }), Some(before)) => {
                let was = image.restore(&before.image, *drawn);
                let to = if is_even { even(*shape, *from, to) } else { to };
                *drawn = draw::shape(image, *shape, *from, to, self.size, *color, filled || self.filled);
                let changed = was.and(*drawn);
                self.view.touch(changed);
            }
            (Some(Drag::Select(from)), _) => {
                let p = image.inside(Part::around(*from, to));
                self.selected = Some(p).filter(|p| p.width() > 1 && p.height() > 1);
            }
            (Some(Drag::Move(held)), _) => {
                let at = (to.0 - held.0, to.1 - held.1);
                self.move_to(at);
            }
            _ => {}
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if !ui.ctx.has_keyboard() || self.drag.is_some() || self.reads {
            return;
        }
        let writes = ui.ctx.wants_keyboard();
        let shift = ui.ctx.input.modifiers.shift;
        let mut asked = |k: char| ui.ctx.input.take_shortcut(k);
        let (new, open, save) = (asked('n'), asked('o'), asked('s'));
        let (more, less, fit) = (asked('=') || asked('+'), asked('-'), asked('0'));
        let undo = !writes && asked('z');
        let redo = !writes && asked('y');
        let (copy, cut, all) = (!writes && asked('c'), !writes && asked('x'), !writes && asked('a'));
        if new {
            self.begin(ui.ctx, After::New);
        }
        if open {
            self.begin(ui.ctx, After::Open);
        }
        if save {
            self.save(ui.ctx, shift);
        }
        if more || less {
            self.view.zoom(if more { 1.25 } else { 0.8 }, None, &self.now.image);
        }
        if fit {
            self.view.reset();
        }
        if undo || redo {
            self.undo(undo && !shift);
        }
        if copy || cut {
            self.copy();
        }
        if cut {
            self.delete();
        }
        if all {
            self.select_all();
        }
        if writes {
            return;
        }
        // The system hands over text, which is not what was copied here.
        if ui.ctx.input.paste.take().is_some()
            && let Some(i) = self.copied.clone()
        {
            self.lay(i);
        }
        if ui.ctx.input.take_key(Key::Delete) || ui.ctx.input.take_key(Key::Backspace) {
            self.delete();
        }
        let by = if shift { 10 } else { 1 };
        for (k, x, y) in [(Key::Left, -1, 0), (Key::Right, 1, 0), (Key::Up, 0, -1), (Key::Down, 0, 1)] {
            if ui.ctx.input.take_key(k) {
                match self.selected {
                    Some(s) => self.move_to((s.x0 + x * by, s.y0 + y * by)),
                    None => self.view.pan(vec2(-40.0 * x as f32, -40.0 * y as f32)),
                }
            }
        }
        if ui.ctx.take_escape() {
            self.settle();
        }
    }

    /// The tool for a key, by its place on the keyboard.
    fn tool_key(&mut self, code: u32) -> bool {
        const KEYS: [(u8, Tool); 10] = [
            (b'p', Tool::Pencil),
            (b'b', Tool::Brush),
            (b'e', Tool::Eraser),
            (b'f', Tool::Fill),
            (b'i', Tool::Picker),
            (b'l', Tool::Line),
            (b'r', Tool::Rectangle),
            (b'o', Tool::Ellipse),
            (b't', Tool::Text),
            (b's', Tool::Select),
        ];
        match code {
            key::LBRACKET => self.size = (self.size - 1).max(1),
            key::RBRACKET => self.size = (self.size + 1).min(64),
            c if c == key::letter(b'x') => self.colors.swap(0, 1),
            c => match KEYS.iter().find(|k| key::letter(k.0) == c) {
                Some(k) => self.choose_tool(k.1),
                None => return false,
            },
        }
        true
    }
}

impl Program for Paint {
    fn header(&mut self, ui: &mut Ui) {
        self.bar(ui);
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        // The picture is below the title bar.
        let at = vec2(e.x as f32, (e.y + win::TITLE_H) as f32) / ctx.pixels_per_point();
        match e.kind {
            ev::MOUSE_MOVE if self.tracks => self.trail.push(at),
            ev::MOUSE_DOWN => {
                self.trail.clear();
                self.tracks = true;
                if e.code == button::RIGHT && self.over && self.drag.is_none() {
                    (self.right, self.right_held) = (Some(at), true);
                    return true;
                }
            }
            ev::MOUSE_UP => {
                self.tracks = false;
                if e.code == button::RIGHT {
                    self.right_held = false;
                }
            }
            ev::BLUR => self.right_held = false,
            ev::KEY_DOWN if e.mods & (mods::CTRL | mods::ALT | mods::GUI) == 0 => {
                return !ctx.wants_keyboard() && self.drag.is_none() && self.is_free() && self.tool_key(e.code);
            }
            _ => {}
        }
        false
    }

    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        if self.is_changed() {
            (self.after, self.asks) = (Some(After::Close), true);
        }
        !self.is_changed()
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui.ctx);
        self.keys(ui);
        self.show(ui);
    }
}

impl Paint {
    /// Nothing lies above the page that wants the keys.
    fn is_free(&self) -> bool {
        !self.asks && !self.resize.0
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut p = Paint::new();
    if let Some(path) = std::env::args().nth(1) {
        p.read(path);
    }
    App::new("Paint").size(1040.0, 680.0).run_program(p);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark(p: &Paint) -> usize {
        p.now.image.px.iter().filter(|c| **c == p.colors[0]).count()
    }

    #[test]
    fn a_moved_part_leaves_the_second_color() {
        let mut p = Paint::new();
        p.now.image.fill(Part { x0: 0, y0: 0, x1: 10, y1: 10 }, 7);
        p.tool = Tool::Select;
        p.press((0, 0), false);
        p.drag_to((9, 9), false, false);
        p.drag = None;
        p.press((5, 5), false);
        p.drag_to((25, 5), false, false);
        p.show_piece(&mut Context::default());
        assert_eq!((p.now.image.at(5, 5), p.now.image.at(20, 5), p.now.image.at(29, 9)), (Some(0xff_ffff), Some(7), Some(7)));
        p.undo(true);
        assert_eq!((p.now.image.at(5, 5), p.now.image.at(20, 5)), (Some(7), Some(0xff_ffff)));
    }

    #[test]
    fn a_shape_follows_the_pointer_and_leaves_nothing_behind() {
        let mut p = Paint::new();
        p.tool = Tool::Rectangle;
        p.press((10, 10), false);
        p.drag_to((90, 90), false, true);
        p.drag_to((19, 14), false, true);
        assert_eq!(dark(&p), 50);
        p.undo(true);
        assert!(dark(&p) == 0 && !p.is_changed());
        p.undo(false);
        assert!(dark(&p) == 50 && p.is_changed());
    }

    #[test]
    fn the_right_button_has_the_other_color() {
        let mut p = Paint::new();
        p.colors[1] = 5;
        p.tool = Tool::Fill;
        p.press((3, 3), true);
        assert_eq!(p.now.image.at(700, 400), Some(5));
        p.tool = Tool::Picker;
        p.press((3, 3), false);
        assert_eq!(p.colors, [5, 5]);
    }

    #[test]
    fn a_part_is_cut_out_and_comes_back() {
        let mut p = Paint::new();
        p.selected = Some(Part { x0: 10, y0: 10, x1: 30, y1: 25 });
        p.copy();
        p.crop();
        assert_eq!((p.now.image.w, p.now.image.h), (20, 15));
        p.undo(true);
        assert_eq!((p.now.image.w, p.now.image.h), (800, 500));
        p.selected = Some(p.now.image.all());
        p.delete();
        assert!(p.selected.is_none() && p.copied.is_some());
    }
}
