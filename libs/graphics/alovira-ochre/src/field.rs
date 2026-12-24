//! The menu that a click with the secondary button opens on a text field. Alovira has none, and
//! this one works in every field of every program. It types the shortcuts that the fields know.

use std::cell::RefCell;

use alovira_core::access::{AccessNode, Role};
use alovira_core::input::{Event, Key, Modifiers};
use alovira_core::{Context, Id, Rect, Ui, Vec2};
use alovira_widgets::{MenuItem, popup};

use crate::icons;
use crate::lang::tr;

thread_local! {
    /// What [`choose_all`] presses in the next frame.
    static NEXT: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}

/// Gives a text field the keyboard and selects all of its text, so that typing replaces it. The
/// fields know this only as a shortcut, which comes with the next frame.
pub fn choose_all(ctx: &mut Context, field: Id) {
    ctx.set_focus(Some(field));
    NEXT.with_borrow_mut(|n| *n = pressed('a', ctx.input.modifiers));
    ctx.request_repaint();
}

/// A shortcut with Ctrl, and what is held after it.
fn pressed(key: char, after: Modifiers) -> Vec<Event> {
    let held = Modifiers { ctrl: true, command: true, ..Modifiers::default() };
    vec![Event::Modifiers(held), Event::Key(Key::Char(key)), Event::Modifiers(after)]
}

/// The menu of a window, while it is open.
#[derive(Default)]
pub struct FieldMenu {
    /// The field, where it was clicked, and whether its text is secret.
    at: Option<(Id, Vec2, bool)>,
    /// Where the secondary button was clicked in this frame.
    clicked: Option<Vec2>,
}

fn id() -> Id {
    Id::new("menu of a text field")
}

/// The text field at a point, unless something else lies on it.
pub fn field_at(nodes: &[AccessNode], at: Vec2) -> Option<&AccessNode> {
    let is_text = |r: Role| matches!(r, Role::TextInput | Role::MultilineTextInput | Role::SearchInput | Role::PasswordInput | Role::SpinButton);
    // The highest layer comes last.
    let hit = nodes.iter().filter(|n| n.rect.contains(at)).max_by_key(|n| n.layer.0)?;
    nodes.iter().rfind(|n| n.layer == hit.layer && is_text(n.role) && !n.disabled && n.rect.contains(at))
}

impl FieldMenu {
    /// Before the program describes a window.
    pub fn begin(&mut self, ctx: &mut Context) {
        if ctx.input.secondary_clicked {
            self.clicked = ctx.input.pointer;
            // What the widgets are is only known when they are asked to tell.
            ctx.set_accessibility(true);
        }
        // A click on the menu does not leave the field.
        if let Some((field, ..)) = self.at.filter(|_| ctx.is_open(id()) && ctx.focus().is_none()) {
            ctx.set_focus(Some(field));
        }
    }

    /// Shows the menu above the program. What was chosen comes as input for the next frame, after
    /// what [`choose_all`] asked for.
    pub fn show(&mut self, ui: &mut Ui) -> Vec<Event> {
        let mut next = NEXT.take();
        next.extend(self.chosen(ui));
        next
    }

    fn chosen(&mut self, ui: &mut Ui) -> Vec<Event> {
        let Some((field, at, secret)) = self.at else { return Vec::new() };
        let mut chosen = None;
        let shown = popup(ui, id(), Rect::from_center_size(at, Vec2::splat(18.0)), 210.0, |ui| {
            let items = [
                ("Cut", icons::CUT, "Ctrl+X", 'x', !secret),
                ("Copy", icons::COPY, "Ctrl+C", 'c', !secret),
                ("Paste", icons::PASTE, "Ctrl+V", 'v', !rt::win::clip_get().is_empty()),
                ("Select all", icons::TEXT_CURSOR, "Ctrl+A", 'a', true),
            ];
            for (name, icon, keys, key, on) in items {
                if ui.enabled(on, |ui| ui.add(MenuItem::new(tr(name)).icon(icon).shortcut(keys)).clicked) {
                    chosen = Some(key);
                }
            }
        });
        if shown.is_none() && !ui.ctx.is_open(id()) {
            self.at = None;
        }
        let Some(key) = chosen else { return Vec::new() };
        ui.ctx.set_focus(Some(field));
        ui.ctx.request_repaint();
        if key == 'v' {
            return vec![Event::Paste(rt::win::clip_get())];
        }
        pressed(key, Modifiers::default())
    }

    /// After a frame, with what the widgets told about themselves: opens the menu if a field was
    /// clicked that has none of its own.
    pub fn end(&mut self, ctx: &mut Context, nodes: &[AccessNode]) {
        let Some(at) = self.clicked.take() else { return };
        ctx.set_accessibility(false);
        let Some(field) = field_at(nodes, at) else { return };
        if ctx.is_open(field.id.with("context menu")) {
            return;
        }
        self.at = Some((field.id, at, field.role == Role::PasswordInput));
        ctx.set_focus(Some(field.id));
        ctx.set_open(id(), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alovira_core::context::Viewport;
    use alovira_core::{TextEngine, vec2};
    use alovira_widgets::{ResponseExt, TextField};

    struct Page {
        ctx: Context,
        menu: FieldMenu,
        text: String,
        time: f64,
        own: bool,
        next: Vec<Event>,
        /// Chooses all of the field once.
        all: bool,
    }

    impl Page {
        fn new(own: bool) -> Self {
            let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../assets/fonts/NotoSans-Regular.ttf")).expect("the font");
            let mut p = Self {
                ctx: Context::new(TextEngine::from_fonts([font])),
                menu: FieldMenu::default(),
                text: "abc".into(),
                time: 0.0,
                own,
                next: Vec::new(),
                all: false,
            };
            // What lies under the pointer is known from the frame before.
            p.frames(Vec::new());
            p
        }

        /// A frame, and those until everything has come to rest.
        fn frames(&mut self, events: Vec<Event>) -> Vec<alovira_core::context::Command> {
            let (mut events, mut commands) = (events, Vec::new());
            for _ in 0..60 {
                self.time += 0.05;
                events.append(&mut self.next);
                let view = Viewport { size: vec2(400.0, 300.0), pixels_per_point: 1.0 };
                let (menu, text, own, next, all) = (&mut self.menu, &mut self.text, self.own, &mut self.next, &mut self.all);
                let out = self.ctx.run(view, self.time, events.drain(..), |ctx| {
                    menu.begin(ctx);
                    alovira_widgets::run(ctx, |ui| {
                        let r = ui.add(TextField::new("Name", text).width(300.0));
                        if std::mem::take(all) {
                            choose_all(ui.ctx, r.id);
                        }
                        if own {
                            r.context_menu(ui, |_| {});
                        }
                        next.extend(menu.show(ui));
                    });
                });
                self.menu.end(&mut self.ctx, out.access.as_deref().unwrap_or_default());
                commands.extend(out.commands);
            }
            commands
        }

        fn click(&mut self, x: f32, y: f32) -> Vec<alovira_core::context::Command> {
            self.frames(vec![Event::PointerMoved(vec2(x, y)), Event::PointerDown, Event::PointerUp])
        }
    }

    /// The items are 38 points apart, and the first is 18 below the click.
    fn item(n: usize) -> f32 {
        20.0 + 18.0 + 38.0 * n as f32
    }

    #[test]
    fn a_field_has_a_menu_that_cuts_and_selects() {
        let mut p = Page::new(false);
        p.frames(vec![Event::PointerMoved(vec2(60.0, 20.0)), Event::SecondaryClick]);
        assert!(p.ctx.is_open(id()), "the menu is open");
        assert!(!p.ctx.accessibility(), "only for the one frame");
        p.click(90.0, item(3));
        assert!(!p.ctx.is_open(id()), "a choice closes it");
        assert!(p.ctx.focus().is_some(), "the field has the keyboard");
        p.frames(vec![Event::PointerMoved(vec2(60.0, 20.0)), Event::SecondaryClick]);
        let commands = p.click(90.0, item(0));
        assert!(commands.iter().any(|c| matches!(c, alovira_core::context::Command::Copy(t) if t == "abc")), "{commands:?}");
        assert_eq!(p.text, "");
    }

    #[test]
    fn typing_replaces_what_was_chosen() {
        let mut p = Page::new(false);
        p.all = true;
        p.frames(Vec::new());
        assert_eq!((p.text.as_str(), p.ctx.input.modifiers), ("abc", Modifiers::default()));
        p.frames(vec![Event::Text("x".into())]);
        p.frames(vec![Event::Text("y".into())]);
        assert_eq!(p.text, "xy");
    }

    #[test]
    fn a_field_with_a_menu_of_its_own_keeps_it() {
        let mut p = Page::new(true);
        p.frames(vec![Event::PointerMoved(vec2(60.0, 20.0)), Event::SecondaryClick]);
        assert!(!p.ctx.is_open(id()));
    }

    #[test]
    fn beside_a_field_nothing_opens() {
        let mut p = Page::new(false);
        p.frames(vec![Event::PointerMoved(vec2(60.0, 200.0)), Event::SecondaryClick]);
        assert!(!p.ctx.is_open(id()) && p.ctx.focus().is_none());
        assert!(p.menu.clicked.is_none() && !p.ctx.accessibility());
    }
}
