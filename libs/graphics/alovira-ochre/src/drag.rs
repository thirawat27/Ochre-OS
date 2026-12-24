//! Dragging files and text from one program to another.
//!
//! A program that starts to drag [`Files`] or [`Text`] with [`Context::start_drag`] needs nothing
//! else: outside of its window the system carries them. What comes from another program is dragged
//! like something of its own, so [`take`] is for both. Until it is let go, what comes from outside
//! is empty: the system tells a window only then what it is.
//!
//! Text can be dropped on every text field without a word from the program.

use std::cell::Cell;

use abi::{drag, ev};
use alovira_core::access::AccessNode;
use alovira_core::input::Event;
use alovira_core::{Context, Id, Rect, Vec2};

use crate::field::field_at;

/// Whole paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files(pub Vec<String>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text(pub String);

/// What happens with something that is dropped here. The label next to the pointer says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Effect {
    Copy = drag::COPY,
    Move = drag::MOVE,
    /// Something else, such as opening it.
    Take = drag::TAKE,
}

thread_local! {
    static ANSWER: Cell<u32> = const { Cell::new(drag::NOTHING) };
}

/// Says that an area takes this ([`Files`] or [`Text`]), and returns it once it was let go there.
/// The first area that is under the pointer gets it.
pub fn take<T: 'static>(ctx: &mut Context, area: Rect, effect: Effect) -> Option<T> {
    if ctx.is_dragged_over::<T>(area) && ANSWER.get() == drag::NOTHING {
        ANSWER.set(effect as u32);
    }
    ctx.take_drop(area)
}

/// Whether what is dragged comes from another window.
pub fn is_from_outside(ctx: &Context) -> bool {
    ctx.drag_source() == Some(outside())
}

fn outside() -> Id {
    Id::new("dragged from another window")
}

/// What a window knows of dragging between programs.
#[derive(Default)]
pub struct Drags {
    /// The system carries what this window drags.
    goes_out: bool,
    /// The system was asked to, whether it does or not.
    asked: bool,
    /// Something from another window is over this one.
    comes_in: bool,
    /// What the system was told last.
    answered: Option<u32>,
    /// The window lost the keyboard meanwhile.
    lost_focus: bool,
    /// Text that was let go where the program did not take it.
    left: Option<(Vec2, String)>,
    /// Goes into the field that was clicked for it.
    paste: Option<String>,
}

impl Drags {
    /// Takes an event of the system, at a place in points. Returns whether that was all of it.
    /// `fetch` gets what was dropped.
    pub fn event(&mut self, ctx: &mut Context, events: &mut Vec<Event>, e: &abi::Event, at: Vec2, fetch: impl FnOnce() -> Option<String>) -> bool {
        match e.kind {
            ev::DRAG_OVER => {
                if !self.comes_in {
                    (self.comes_in, self.answered) = (hang(ctx, e.code, ""), None);
                }
                if self.comes_in {
                    events.push(Event::PointerMoved(at));
                }
            }
            ev::DRAG_LEAVE => self.leave(ctx, events),
            ev::DROP => {
                self.comes_in = false;
                match fetch() {
                    Some(data) if hang(ctx, e.code, &data) => events.extend([Event::PointerMoved(at), Event::PointerUp]),
                    _ => self.leave(ctx, events),
                }
            }
            ev::DRAG_END => {
                // The button came up somewhere else.
                self.goes_out = false;
                ctx.cancel_drag();
                self.leave(ctx, events);
                if std::mem::take(&mut self.lost_focus) {
                    events.push(Event::Focus(false));
                }
            }
            // While its button is held, Alovira takes the pointer to be in the window.
            ev::MOUSE_LEAVE if self.goes_out => {
                self.answered = None;
                events.retain(|e| !matches!(e, Event::PointerMoved(_)));
                ctx.input.pointer = None;
            }
            // Without the keyboard Alovira would let go.
            ev::BLUR if self.goes_out => self.lost_focus = true,
            ev::FOCUS => {
                self.lost_focus = false;
                return false;
            }
            ev::MOUSE_UP if e.code == abi::button::LEFT => {
                self.goes_out = false;
                return false;
            }
            _ => return false,
        }
        true
    }

    fn leave(&mut self, ctx: &mut Context, events: &mut Vec<Event>) {
        self.comes_in = false;
        if is_from_outside(ctx) {
            ctx.cancel_drag();
        }
        ctx.input.down = false;
        events.retain(|e| !matches!(e, Event::PointerMoved(_)));
        events.push(Event::PointerLeft);
    }

    /// Before the program describes the window.
    pub fn begin(&mut self, ctx: &mut Context) {
        ANSWER.set(drag::NOTHING);
        if ctx.dragged::<Text>().is_some() {
            // Where the text fields are is only known when the widgets are asked to tell.
            ctx.set_accessibility(true);
        }
    }

    /// After the program described it.
    pub fn look(&mut self, ctx: &Context) {
        if ctx.input.released
            && !ctx.input.canceled
            && let (Some(at), Some(Text(text))) = (ctx.input.pointer, ctx.dragged())
        {
            self.left = Some((at, text.clone()));
        }
    }

    /// After a frame, with what the widgets told about themselves. Returns what the system has to
    /// carry from now on.
    pub fn end(&mut self, ctx: &mut Context, nodes: Option<&[AccessNode]>, events: &mut Vec<Event>) -> Option<(u32, String)> {
        if let Some(text) = self.paste.take() {
            events.push(Event::Paste(text));
        }
        let is_field = |at: Vec2| nodes.is_some_and(|n| field_at(n, at).is_some());
        if let Some((at, text)) = self.left.take()
            && is_field(at)
        {
            // A click puts the caret there, and the frame after it has the text.
            events.extend([Event::PointerMoved(at), Event::PointerDown, Event::PointerUp]);
            self.paste = Some(text);
        }
        let text = ctx.dragged::<Text>();
        if text.is_some() && ANSWER.get() == drag::NOTHING && ctx.input.pointer.is_some_and(is_field) {
            ANSWER.set(drag::COPY);
        }
        if nodes.is_some() && text.is_none() {
            ctx.set_accessibility(false);
        }
        if ctx.drag_source().is_none() {
            self.asked = false;
        }
        if self.asked || self.comes_in || !ctx.input.down || is_from_outside(ctx) {
            return None;
        }
        let out = match (ctx.dragged::<Files>(), ctx.dragged::<Text>()) {
            (Some(Files(paths)), _) => (drag::FILES, paths.join("\n")),
            (_, Some(Text(text))) => (drag::TEXT, text.clone()),
            _ => return None,
        };
        self.asked = true;
        Some(out)
    }

    /// Whether the system carries what this window asked it to. If it does not, for example because
    /// the text is too long, it still can be dropped in this window.
    pub fn started(&mut self, started: bool) {
        (self.goes_out, self.answered) = (started, None);
    }

    /// What the system has to hear about the last frame, if that is news.
    pub fn answer(&mut self) -> Option<u32> {
        let answer = Some(ANSWER.get()).filter(|_| self.comes_in || self.goes_out)?;
        (self.answered.replace(answer) != Some(answer)).then_some(answer)
    }

    /// There is a frame to come.
    pub fn is_busy(&self) -> bool {
        self.paste.is_some()
    }
}

/// Lets something from outside hang on the pointer. Returns whether Alovira programs know the kind.
fn hang(ctx: &mut Context, kind: u32, data: &str) -> bool {
    match kind {
        drag::FILES => ctx.start_drag(outside(), Files(data.split('\n').filter(|p| p.starts_with('/')).map(Into::into).collect())),
        drag::TEXT => ctx.start_drag(outside(), Text(data.into())),
        _ => return false,
    }
    // Alovira forgets what is dragged when no button is held.
    ctx.input.down = true;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use alovira_core::context::Viewport;
    use alovira_core::{Sense, TextEngine, rect, vec2};
    use alovira_widgets::TextField;

    /// A window with a text field at the top, a place that takes files below it, and one that
    /// files can be dragged from at the bottom.
    struct Page {
        ctx: Context,
        drags: Drags,
        text: String,
        got: Vec<Files>,
        carried: Vec<(u32, String)>,
        next: Vec<Event>,
        time: f64,
    }

    const FIELD: Vec2 = Vec2 { x: 60.0, y: 20.0 };
    const FILES: Vec2 = Vec2 { x: 60.0, y: 150.0 };
    const SOURCE: Vec2 = Vec2 { x: 60.0, y: 250.0 };

    impl Page {
        fn new() -> Self {
            let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../assets/fonts/NotoSans-Regular.ttf")).expect("the font");
            let ctx = Context::new(TextEngine::from_fonts([font]));
            let mut p = Self { ctx, drags: Drags::default(), text: "abc".into(), got: Vec::new(), carried: Vec::new(), next: Vec::new(), time: 0.0 };
            p.frame();
            p
        }

        /// Draws a frame. Returns what the system hears.
        fn frame(&mut self) -> Option<u32> {
            self.time += 0.05;
            let view = Viewport { size: vec2(400.0, 300.0), pixels_per_point: 1.0 };
            let (drags, text, got) = (&mut self.drags, &mut self.text, &mut self.got);
            let out = self.ctx.run(view, self.time, self.next.drain(..), |ctx| {
                drags.begin(ctx);
                alovira_widgets::run(ctx, |ui| {
                    ui.add(TextField::new("Name", text).width(300.0));
                    got.extend(take::<Files>(ui.ctx, rect(0.0, 100.0, 400.0, 100.0), Effect::Move));
                    let r = ui.interact(Id::new("source"), rect(0.0, 200.0, 400.0, 100.0), Sense::Drag);
                    if r.held && r.delta != Vec2::ZERO && ui.ctx.drag_source().is_none() {
                        ui.ctx.start_drag(r.id, Files(vec!["/a".into(), "/b".into()]));
                    }
                });
                drags.look(ctx);
            });
            if let Some(c) = self.drags.end(&mut self.ctx, out.access.as_deref(), &mut self.next) {
                self.carried.push(c);
                self.drags.started(true);
            }
            self.drags.answer()
        }

        fn event(&mut self, kind: u16, code: u32, at: Vec2, data: &str) -> bool {
            let e = abi::Event { kind, code, ..Default::default() };
            self.drags.event(&mut self.ctx, &mut self.next, &e, at, || Some(data.into()))
        }

        /// Everything comes to rest.
        fn rest(&mut self) {
            for _ in 0..10 {
                self.frame();
            }
        }

        /// Presses the button on the source and pulls.
        fn pull(&mut self) {
            self.next = vec![Event::PointerMoved(SOURCE), Event::PointerDown];
            self.frame();
            self.next = vec![Event::PointerMoved(SOURCE + vec2(20.0, 0.0))];
            self.rest();
            assert_eq!(self.carried, [(drag::FILES, "/a\n/b".into())], "the system is asked once");
        }
    }

    #[test]
    fn files_from_outside_are_only_known_when_they_are_dropped() {
        let mut p = Page::new();
        assert!(p.event(ev::DRAG_OVER, drag::FILES, FILES, ""));
        assert_eq!(p.frame(), Some(drag::MOVE));
        assert!(is_from_outside(&p.ctx) && p.ctx.dragged::<Files>() == Some(&Files(vec![])));
        assert_eq!(p.frame(), None, "the answer is the same");
        p.event(ev::DRAG_OVER, drag::FILES, FIELD, "");
        assert_eq!(p.frame(), Some(drag::NOTHING), "the field takes no files");
        p.event(ev::DRAG_OVER, drag::FILES, FILES, "");
        p.event(ev::DROP, drag::FILES, FILES, "/a\n/b c");
        p.rest();
        assert_eq!(p.got, [Files(vec!["/a".into(), "/b c".into()])]);
        assert!(p.ctx.drag_source().is_none() && !p.ctx.input.down && p.carried.is_empty());
    }

    #[test]
    fn what_goes_away_leaves_nothing() {
        let mut p = Page::new();
        p.event(ev::DRAG_OVER, drag::FILES, FILES, "");
        p.frame();
        p.event(ev::DRAG_LEAVE, 0, Vec2::ZERO, "");
        assert_eq!(p.frame(), None);
        assert!(p.ctx.drag_source().is_none() && !p.ctx.input.down && p.ctx.input.pointer.is_none());
        p.event(ev::DRAG_OVER, drag::FILES, FILES, "");
        assert_eq!(p.frame(), Some(drag::MOVE), "it is asked again");
        p.event(ev::DRAG_LEAVE, 0, Vec2::ZERO, "");
        // A kind of a later version.
        p.event(ev::DRAG_OVER, 77, FILES, "");
        assert_eq!(p.frame(), None);
        p.event(ev::DROP, 77, FILES, "x");
        p.rest();
        assert!(p.got.is_empty() && !p.ctx.input.down);
    }

    #[test]
    fn text_goes_into_any_field() {
        let mut p = Page::new();
        p.event(ev::DRAG_OVER, drag::TEXT, FILES, "");
        assert_eq!(p.frame(), Some(drag::NOTHING));
        p.event(ev::DRAG_OVER, drag::TEXT, FIELD, "");
        assert_eq!(p.frame(), Some(drag::COPY));
        p.event(ev::DROP, drag::TEXT, FIELD, "XY");
        p.rest();
        assert!(p.text.contains("XY") && p.text.len() == 5, "{}", p.text);
        assert!(!p.ctx.accessibility() && !p.drags.is_busy());
        p.event(ev::DRAG_OVER, drag::TEXT, FILES, "");
        p.event(ev::DROP, drag::TEXT, FILES, "no");
        p.rest();
        assert_eq!(p.text.len(), 5, "beside the field it goes nowhere");
    }

    #[test]
    fn files_go_out_and_come_back() {
        let mut p = Page::new();
        p.pull();
        assert!(p.event(ev::MOUSE_LEAVE, 0, Vec2::ZERO, ""));
        assert!(p.event(ev::BLUR, 0, Vec2::ZERO, ""), "the drag goes on without the keyboard");
        p.rest();
        assert!(p.ctx.dragged::<Files>().is_some() && p.ctx.input.pointer.is_none());
        // It comes back and is let go in the window that it is from.
        p.next.push(Event::PointerMoved(FILES));
        assert_eq!(p.frame(), Some(drag::MOVE));
        assert!(!p.event(ev::MOUSE_UP, abi::button::LEFT, FILES, ""));
        p.next.extend([Event::PointerMoved(FILES), Event::PointerUp]);
        p.rest();
        assert_eq!(p.got, [Files(vec!["/a".into(), "/b".into()])]);
        p.carried.clear();
        p.pull();
    }

    #[test]
    fn it_ends_when_the_system_says_so() {
        let mut p = Page::new();
        p.pull();
        p.next.push(Event::PointerMoved(FILES));
        p.event(ev::BLUR, 0, Vec2::ZERO, "");
        p.event(ev::DRAG_END, drag::COPY, Vec2::ZERO, "");
        assert_eq!(p.next, [Event::PointerLeft, Event::Focus(false)]);
        p.rest();
        assert!(p.got.is_empty() && p.ctx.drag_source().is_none() && !p.ctx.input.down);
        p.carried.clear();
        p.pull();
    }
}
