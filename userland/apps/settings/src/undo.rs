//! A way back from what was changed, for some seconds, and what was changed last.
//!
//! Whatever changes a setting leaves its old value with [`note`]. After each frame the window takes
//! what has come together, so that a look with twenty settings is one thing to undo.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use abi::config;
use alovira::access::{AccessNode, Role};
use alovira::context::Order;
use alovira::prelude::*;
use alovira::{files, icons};
use rt::settings::key_of;

use crate::backup::Backup;
use crate::{Section, notes};

/// Seconds that the way back shows.
const SHOWN: f64 = 7.0;
/// What was changed last, one line for each: when, the section and the title. And what the start
/// page no longer has to suggest.
const FILE: &str = "/home/.desktop/settings-last";
const MOST: usize = 4;

/// A setting and the value it had.
type Step = (String, i64);

thread_local! {
    static STEPS: RefCell<Vec<Step>> = const { RefCell::new(Vec::new()) };
    static CALLED: Cell<Option<&'static str>> = const { Cell::new(None) };
    /// The slider that is being moved.
    static MOVED: RefCell<Option<Step>> = const { RefCell::new(None) };
}

/// A setting has another value than this from now on.
pub fn note(name: &str, old: i64) {
    STEPS.with_borrow_mut(|s| s.push((name.into(), old)));
}

/// What the changes of this frame are called together, by the title on the screen in English.
pub fn call(title: &'static str) {
    CALLED.set(Some(title));
}

/// A slider moves away from this value, unless it does so already.
pub fn begin(name: &str, old: i64) {
    MOVED.with_borrow_mut(|m| {
        if m.as_ref().is_none_or(|m| m.0 != name) {
            *m = Some((name.into(), old));
        }
    });
}

/// The slider was let go.
pub fn end(name: &str) {
    if let Some((n, old)) = MOVED.take().filter(|m| m.0 == name) {
        note(&n, old);
    }
}

fn now_of(name: &str) -> i64 {
    match key_of(name) {
        // It reads as the last size that was set, which may be another screen's.
        Some(config::SCREEN_SIZE) => {
            let output = name.strip_prefix("screen_size_").and_then(|n| n.parse().ok()).unwrap_or(0);
            let screens = rt::win::screens();
            screens.iter().find(|s| s.output == output).map_or(0, |s| config::screen_size(output, s.rect.w as u32, s.rect.h as u32))
        }
        Some(key) => rt::config_get(key),
        None => 0,
    }
}

enum Way {
    Steps(Vec<Step>),
    /// Everything as it was, for what is more than numbers.
    Whole(Box<Backup>),
}

struct Change {
    title: String,
    way: Way,
    until: f64,
}

/// What was changed, to go there again.
#[derive(Clone, Debug, PartialEq)]
pub struct Last {
    pub when: i64,
    pub section: &'static str,
    pub title: &'static str,
}

#[derive(Default)]
pub struct Undo {
    change: Option<Change>,
    /// It goes away with what it said last.
    title: String,
    last: Option<(Vec<Last>, Vec<String>)>,
}

/// Later steps join those that are still shown if they are about the same settings.
fn join(old: &[Step], new: Vec<Step>) -> Vec<Step> {
    let mut all: Vec<Step> = Vec::new();
    for s in new {
        // The oldest value of a setting is the one to go back to.
        if all.iter().all(|a| a.0 != s.0) {
            all.push(s);
        }
    }
    if all.len() == old.len() && all.iter().all(|a| old.iter().any(|o| o.0 == a.0)) { old.to_vec() } else { all }
}

fn parse(text: &str) -> (Vec<Last>, Vec<String>) {
    let (mut last, mut done) = (Vec::new(), Vec::new());
    for l in text.lines() {
        let mut parts = l.splitn(3, '\t');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("done"), Some(what), None) => done.push(what.to_owned()),
            (Some(when), Some(section), Some(title)) => {
                let place = Section::ALL.iter().find(|s| s.1 == section);
                // Only what there is still: the file may be from another version.
                let known = place.and_then(|s| notes::note(s.0, title).map(|n| (s.1, n.title)));
                if let (Ok(when), Some((section, title))) = (when.parse(), known) {
                    last.push(Last { when, section, title });
                }
            }
            _ => {}
        }
    }
    last.truncate(MOST);
    (last, done)
}

fn text(last: &[Last], done: &[String]) -> String {
    let changes = last.iter().map(|l| format!("{}\t{}\t{}\n", l.when, l.section, l.title));
    changes.chain(done.iter().map(|d| format!("done\t{d}\n"))).collect()
}

fn write(last: &[Last], done: &[String]) {
    // Nothing is lost without it.
    if let Err(e) = std::fs::create_dir_all("/home/.desktop").and_then(|()| files::replace(FILE, text(last, done))) {
        rt::println!("settings: cannot keep what was changed last: {e}");
    }
}

/// The start page does not have to suggest this any more, or it has to again.
pub fn done(what: &str, is_done: bool) {
    let (last, mut all) = parse(&std::fs::read_to_string(FILE).unwrap_or_default());
    if all.iter().any(|d| d == what) == is_done {
        return;
    }
    all.retain(|d| d != what);
    if is_done {
        all.push(what.into());
    }
    write(&last, &all);
}

impl Undo {
    fn kept(&mut self) -> &mut (Vec<Last>, Vec<String>) {
        self.last.get_or_insert_with(|| parse(&std::fs::read_to_string(FILE).unwrap_or_default()))
    }

    /// What was changed last, the newest first.
    pub fn last(&mut self) -> Vec<Last> {
        self.kept().0.clone()
    }

    pub fn is_done(&mut self, what: &str) -> bool {
        self.kept().1.iter().any(|d| d == what)
    }

    /// Reads the file again: something else has written it.
    pub fn look_again(&mut self) {
        self.last = None;
    }

    /// A page went back to its first values.
    pub fn whole(&mut self, now: f64, title: &str, before: Backup) {
        STEPS.take();
        CALLED.take();
        self.change = Some(Change { title: title.into(), way: Way::Whole(Box::new(before)), until: now + SHOWN });
    }

    /// Takes what was changed in this frame.
    pub fn collect(&mut self, now: f64) {
        let (new, called) = (STEPS.take(), CALLED.take());
        let new: Vec<Step> = new.into_iter().filter(|(n, old)| now_of(n) != *old).collect();
        if new.is_empty() {
            return;
        }
        let first = notes::named(&new[0].0);
        let note = match called {
            Some(t) => crate::notes::NOTES.iter().find(|n| n.title == t).or(first),
            None => first,
        };
        let title = tr(called.or(note.map(|n| n.title)).unwrap_or("Settings"));
        let old = match &self.change {
            Some(Change { way: Way::Steps(s), .. }) => s.as_slice(),
            _ => &[],
        };
        let steps = join(old, new);
        // Whoever goes back by hand needs no way back.
        let is_back = steps.iter().all(|(n, old)| now_of(n) == *old);
        self.change = (!is_back).then(|| Change { title: title.into(), way: Way::Steps(steps), until: now + SHOWN });
        if let Some(n) = note {
            let section = Section::ALL.iter().find(|s| s.0 == n.section).map_or("", |s| s.1);
            // `settings` itself or something else may have marked something as done.
            self.look_again();
            let (last, done) = self.kept();
            last.retain(|l| (l.section, l.title) != (section, n.title));
            last.insert(0, Last { when: rt::time::local_secs() as i64, section, title: n.title });
            last.truncate(MOST);
            write(last, done);
        }
    }

    /// Goes back. Returns whether pages have to read again what they show.
    fn back(&mut self) -> bool {
        match self.change.take().map(|c| c.way) {
            Some(Way::Steps(steps)) => {
                for (name, old) in steps {
                    if let Err(e) = rt::settings::set(&name, old) {
                        rt::println!("settings: cannot set {name} back: {}", abi::err::name(e));
                    }
                }
                // It is as if nothing was changed.
                let (last, done) = self.kept();
                if !last.is_empty() {
                    last.remove(0);
                    write(last, done);
                }
                rt::println!("settings: undone");
                false
            }
            Some(Way::Whole(b)) => {
                if let Err(e) = b.apply() {
                    rt::println!("settings: cannot go back: {e}");
                }
                // Its own changes are not something to undo.
                STEPS.take();
                rt::println!("settings: undone");
                true
            }
            None => false,
        }
    }

    /// The way back, at the lower edge of `area`. Returns whether pages have to read again what
    /// they show.
    pub fn show(&mut self, ui: &mut Ui, area: Rect) -> bool {
        const HEIGHT: f32 = 44.0;
        let now = ui.ctx.time();
        if let Some(c) = &self.change {
            if now >= c.until {
                self.change = None;
            } else {
                self.title.clone_from(&c.title);
                ui.ctx.request_repaint_after(Duration::from_secs_f64((c.until - now).max(0.02)));
            }
        }
        let asked = self.change.is_some() && ui.ctx.input.take_shortcut('z');
        let id = Id::new("undo");
        let t = ui.ctx.animate(id.with("rise"), f32::from(self.change.is_some()), Motion::new(0.32, 0.9));
        if t < 0.01 {
            return asked && self.back();
        }
        let size = ui.ctx.theme.body_size;
        let button = ui.layout_text(tr("Undo"), &TextStyle::new(size).weight(Weight::Semibold), None);
        let said = tr("{setting}: changed").replace("{setting}", &self.title);
        let room = (area.width() - 32.0 - 72.0 - button.size.x).max(60.0);
        let text = ui.layout_text(&said, &ui.ctx.theme.body().max_lines(1), Some(room));
        let width = 18.0 + text.size.x + 16.0 + button.size.x + 46.0;
        let height = HEIGHT.max(button.size.y + 20.0);
        let r = rect((area.center().x - 0.5 * width).round(), area.max.y - 16.0 - height + (1.0 - t) * (height + 24.0), width, height);
        let (ground, ink) = if ui.ctx.theme.dark { (Color::hex(0xf3ede4), Color::hex(0x231d18)) } else { (Color::hex(0x2b2420), Color::hex(0xfaf6f0)) };
        let clicked = ui.layer(Order::Toast, id, r, ui.surface, |ui| {
            let round = ui.ctx.theme.corners(14.0, r.size());
            let press = rect(r.max.x - button.size.x - 40.0, r.min.y + 6.0, button.size.x + 34.0, height - 12.0);
            ui.interact(id.with("under"), r, Sense::Hover);
            let b = ui.interact(id.with("back"), press, Sense::Click);
            ui.focusable(&b);
            let corners = ui.ctx.theme.corners(9.0, press.size());
            let mut p = ui.painter().faded(t.min(1.0));
            p.shadow(r, round, 22.0, Color::BLACK.alpha(0.28));
            p.fill(r, round, ground);
            p.fill(press, corners, ink.alpha(if b.hovered { 0.24 } else { 0.13 }));
            p.text(vec2(r.min.x + 18.0, r.center().y - 0.5 * text.size.y), &text, ink);
            p.icon(vec2(press.min.x + 16.0, press.center().y), 14.0, icons::UNDO, ink);
            p.text(vec2(press.min.x + 26.0, press.center().y - 0.5 * button.size.y), &button, ink);
            ui.focus_ring(b.id, press, corners);
            ui.describe(|| AccessNode::new(id, Role::Label, r, said.as_str()));
            ui.describe(|| AccessNode::new(b.id, Role::Button, press, tr("Undo")));
            b.clicked
        });
        (asked || clicked.inner) && self.back()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, old: i64) -> Step {
        (name.into(), old)
    }

    #[test]
    fn the_oldest_value_is_the_one_to_go_back_to() {
        assert_eq!(join(&[], vec![step("theme", 0), step("theme", 1)]), [step("theme", 0)]);
        // The same slider again, while the way back still shows.
        assert_eq!(join(&[step("volume", 80)], vec![step("volume", 60)]), [step("volume", 80)]);
        // Something else begins anew.
        assert_eq!(join(&[step("volume", 80)], vec![step("dnd", 0)]), [step("dnd", 0)]);
        assert_eq!(join(&[step("volume", 80)], vec![step("volume", 60), step("dnd", 0)]).len(), 2);
    }

    #[test]
    fn a_slider_leaves_one_step() {
        begin("volume", 80);
        begin("volume", 70);
        end("volume");
        end("volume");
        assert_eq!(STEPS.take(), [step("volume", 80)]);
    }

    #[test]
    fn the_last_changes_are_read_as_they_were_written() {
        let last = vec![Last { when: 5, section: "sound", title: "Volume" }, Last { when: -3, section: "look", title: "Mode" }];
        let done = vec!["password".to_owned()];
        assert_eq!(parse(&text(&last, &done)), (last, done));
    }

    #[test]
    fn a_foreign_line_is_left_out() {
        let odd = "x\tsound\tVolume\n5\tsound\tNo such thing\n5\tnowhere\tVolume\n5\tsound\n\ndone\n7\tsound\tVolume\n";
        assert_eq!(parse(odd), (vec![Last { when: 7, section: "sound", title: "Volume" }], Vec::new()));
        let many = "1\tsound\tVolume\n".repeat(20);
        assert_eq!(parse(&many).0.len(), MOST);
    }
}
