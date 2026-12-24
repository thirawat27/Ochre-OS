//! Pattern Tester: shows what a pattern finds in a text while it is written, with its groups, and
//! what replacing makes of it. The patterns are those of `grep -E` and `sed -E`, because it is the
//! same code that follows them.

#[allow(dead_code, reason = "the tools use more of it")]
#[path = "../../../shell/tools/src/regex.rs"]
mod engine;
mod work;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::prelude::*;
use alovira::{Command, icons, kit, waker};
use notepad::buffer::Buffer;
use notepad::parts::tool;
use notepad::view::View;

use work::{Answer, Asker, Part, Question};

/// Longer texts are cut, so that every pattern comes to an end soon.
const MOST_TEXT: usize = 100_000;
const ROW: f32 = 30.0;

/// Something to copy into a pattern, and what it means.
const HELP: [(&str, &[(&str, &str)]); 5] = [
    ("Letters", &[(".", "Any letter"), ("[abc]", "One of these"), ("[^abc]", "None of these"), ("[a-z]", "One from a to z"), (r"\.", "The sign itself")]),
    (
        "Kinds",
        &[
            (r"\d", "A digit"),
            (r"\w", "A letter, a digit or _"),
            (r"\s", "A space, tab or line break"),
            (r"\D", "The opposite of the small letter"),
            ("[[:punct:]]", "A punctuation mark"),
        ],
    ),
    (
        "How often",
        &[
            ("*", "Any number of times, or not at all"),
            ("+", "Once or more often"),
            ("?", "Once or not at all"),
            ("{3}", "Exactly three times"),
            ("{2,5}", "Two to five times"),
        ],
    ),
    ("Places", &[("^", "The beginning"), ("$", "The end"), (r"\b", "The edge of a word"), (r"\B", "Not the edge of a word")]),
    (
        "Groups",
        &[
            ("(…)", "A group, to repeat it or to use it in the new text"),
            ("a|b", "One or the other"),
            (r"\1", "In the new text: the first group"),
            ("&", "In the new text: all that was found"),
        ],
    ),
];

/// What the engine says about a pattern, in the language of the user.
fn explained(e: &str) -> String {
    for end in ["is no count", "is not known", "is the wrong way round"] {
        if let Some(what) = e.strip_suffix(end) {
            return format!("{what}{}", tr(end));
        }
    }
    match e.strip_prefix("nothing stands before ") {
        Some(what) => format!("{} {what}", tr("nothing stands before")),
        None => tr(e).to_owned(),
    }
}

struct Tester {
    pattern: String,
    any_case: bool,
    by_line: bool,
    new: String,
    buffer: Buffer,
    view: View,
    /// The text of the buffer at a version.
    text: (u64, Arc<str>),
    /// What was asked last, and whether it was answered.
    asked: Option<(Question, bool)>,
    asker: Asker,
    answers: (Sender<(Question, Answered)>, Receiver<(Question, Answered)>),
    /// The last answer. While the pattern is wrong it is that of the pattern before.
    answer: Answer,
    /// The matches and their groups as rows: which match, and which group of it.
    rows: Vec<(usize, usize)>,
    marks: Vec<(notepad::buffer::Pos, notepad::buffer::Pos)>,
    wrong: Option<String>,
    page: usize,
    chosen: Option<usize>,
    field: Option<Id>,
}

type Answered = Option<Result<Answer, String>>;

impl Tester {
    fn new(pattern: String, text: &str) -> Self {
        let mut view = View::default();
        view.mono = true;
        Self {
            pattern,
            any_case: false,
            by_line: true,
            new: String::new(),
            buffer: Buffer::new(text),
            view,
            text: (u64::MAX, "".into()),
            asked: None,
            asker: Asker::default(),
            answers: channel(),
            answer: Answer::default(),
            rows: Vec::new(),
            marks: Vec::new(),
            wrong: None,
            page: 0,
            chosen: None,
            field: None,
        }
    }

    /// Asks again when something has changed, and takes the answers.
    fn follow(&mut self) {
        if self.text.0 != self.buffer.version() {
            let mut text = self.buffer.text("\n");
            text.truncate(text.floor_char_boundary(MOST_TEXT));
            self.text = (self.buffer.version(), text.into());
        }
        let q = Question { pattern: self.pattern.clone(), any_case: self.any_case, by_line: self.by_line, text: self.text.1.clone(), new: self.new.clone() };
        if self.asked.as_ref().is_none_or(|a| a.0 != q) {
            let (send, back, wake) = (self.answers.0.clone(), q.clone(), waker());
            let told = move |a| {
                _ = send.send((back, a));
                wake.wake();
            };
            if self.asker.ask(q.clone(), told) {
                self.asked = Some((q, false));
            }
        }
        while let Ok((q, a)) = self.answers.1.try_recv() {
            let Some((_, done)) = self.asked.as_mut().filter(|a| a.0 == q) else { continue };
            *done = true;
            match a {
                Some(Ok(a)) => self.take(a),
                Some(Err(e)) => self.wrong = Some(explained(&e)),
                None => {}
            }
        }
    }

    fn take(&mut self, a: Answer) {
        self.marks = a.found.iter().filter_map(|m| m[0]).filter(|p| p.from != p.to).map(|p| (p.from, p.to)).collect();
        self.rows = a.found.iter().enumerate().flat_map(|(i, m)| (0..m.len()).map(move |g| (i, g))).collect();
        (self.answer, self.wrong, self.chosen) = (a, None, None);
    }

    fn part(&self, row: usize) -> Option<Part> {
        let (i, g) = *self.rows.get(row)?;
        self.answer.found[i][g]
    }

    /// Shows a match in the text.
    fn choose(&mut self, row: usize) {
        self.chosen = Some(row);
        if let Some(p) = self.part(row) {
            self.buffer.select(p.to, p.from);
            self.view.show_caret();
        }
    }

    fn top(&mut self, ui: &mut Ui) {
        ui.spacing = 8.0;
        let width = ui.available_width();
        let hint = tr("Pattern, such as [0-9]+");
        let error = self.wrong.as_deref().unwrap_or("");
        let r = ui.add(TextField::new(hint, &mut self.pattern).name(tr("Pattern")).width(width).max_length(1000).error(error));
        if self.field.replace(r.id).is_none() {
            ui.ctx.set_focus(Some(r.id));
        }
        ui.row(|ui| {
            let mut plain = !self.any_case;
            ui.chip(tr("Match case"), &mut plain);
            self.any_case = !plain;
            ui.chip(tr("Line by line"), &mut self.by_line).tooltip(ui, tr("^ and $ are the ends of every line"));
            if self.asked.as_ref().is_some_and(|a| !a.1) {
                ui.add(Spinner::new());
            }
        });
    }

    fn sample(&mut self, ui: &mut Ui) {
        let all = ui.area();
        self.view.show(ui, tr("Text to try it on"), &mut self.buffer, &self.marks);
        if self.buffer.is_empty() {
            let style = ui.ctx.theme.body();
            let l = ui.layout_text(tr("Type or paste a text to try the pattern on"), &style, Some(all.width() - 48.0));
            let ink = ui.surface.tertiary();
            ui.painter().text_centered(rect(all.min.x + 24.0, all.min.y + 0.4 * all.height(), all.width() - 48.0, l.size.y), &l, ink, 1.0);
        }
    }

    fn results(&mut self, ui: &mut Ui) {
        let (all, id) = (ui.area(), ui.id());
        let head = rect(all.min.x, all.min.y, all.width(), ui.ctx.theme.control_height + 10.0);
        ui.at(id.with("pages"), head, |ui| {
            let n = self.answer.found.len();
            let found = if n == 0 { tr("Matches").to_owned() } else { format!("{} {n}{}", tr("Matches"), if self.answer.more { "+" } else { "" }) };
            let width = ui.available_width();
            ui.add(Segmented::new(&mut self.page, &[found.as_str(), tr("Replace"), tr("Help")]).width(width));
        });
        let rest = rect(all.min.x, head.max.y, all.width(), all.height() - head.height());
        ui.at(id.with(("page", self.page)), rest, |ui| match self.page {
            0 => self.matches(ui),
            1 => self.replace(ui),
            _ => self.help(ui),
        });
    }

    fn matches(&mut self, ui: &mut Ui) {
        if self.rows.is_empty() {
            let (title, text) = if self.pattern.is_empty() {
                (tr("No pattern yet"), tr("Write one above. Help shows what it can be made of."))
            } else {
                (tr("Nothing was found"), tr("The pattern fits nowhere in the text."))
            };
            kit::empty(ui, icons::SEARCH, title, text, None);
            return;
        }
        ui.spacing = 0.0;
        let mut chosen = None;
        Scroll::vertical().id("matches").show_rows(ui, ROW, self.rows.len(), |ui, seen| {
            for row in seen {
                let (i, g) = self.rows[row];
                let r = ui.allocate(vec2(ui.available_width(), ROW));
                let hit = ui.interact(ui.id().with(row), r, Sense::Click);
                let (ink, faint, fill, accent) = (ui.surface.text(), ui.surface.secondary(), ui.surface.fill(), ui.ctx.theme.accent);
                if self.chosen == Some(row) || hit.hovered {
                    ui.painter().fill(r, Corners::Smooth(8.0), if self.chosen == Some(row) { accent.alpha(0.2) } else { fill });
                }
                let (body, small) = (ui.ctx.theme.body().max_lines(1), ui.ctx.theme.caption().max_lines(1));
                let (name, inset): (String, f32) = if g == 0 { ((i + 1).to_string(), 8.0) } else { (format!("({g})"), 24.0) };
                let part = self.answer.found[i][g];
                let at = part.map_or(String::new(), |p| format!("{}:{}", p.from.line + 1, self.buffer_column(p)));
                let (name, at) = (ui.layout_text(&name, &small, None), ui.layout_text(&at, &small, None));
                let left = r.min.x + inset + name.size.x.max(26.0) + 8.0;
                let text = match part {
                    None => tr("took no part").to_owned(),
                    Some(p) if p.bytes.0 == p.bytes.1 => tr("empty").to_owned(),
                    // Nobody reads more of it in one row.
                    Some(p) => self.text.1.get(p.bytes.0..p.bytes.1).unwrap_or("").chars().take(200).map(|c| if c == '\n' { '⏎' } else { c }).collect(),
                };
                let is_text = part.is_some_and(|p| p.bytes.0 < p.bytes.1);
                let text = ui.layout_text(&text, &body, Some((r.max.x - left - at.size.x - 16.0).max(20.0)));
                let middle = |h: f32| r.center().y - 0.5 * h;
                ui.painter().text(vec2(r.min.x + inset, middle(name.size.y)), &name, faint);
                ui.painter().text(vec2(left, middle(text.size.y)), &text, if is_text { ink } else { faint });
                ui.painter().text(vec2(r.max.x - 8.0 - at.size.x, middle(at.size.y)), &at, faint);
                if hit.clicked {
                    chosen = Some(row);
                }
            }
        });
        if let Some(row) = chosen {
            self.choose(row);
        }
    }

    /// Counts letters, not bytes.
    fn buffer_column(&self, p: Part) -> usize {
        let start = p.bytes.0 - p.from.at;
        self.text.1.get(start..p.bytes.0).map_or(0, |t| t.chars().count()) + 1
    }

    fn replace(&mut self, ui: &mut Ui) {
        Scroll::vertical().id("replace").show(ui, |ui| {
            ui.spacing = 8.0;
            let width = ui.available_width();
            ui.add(TextField::new(tr(r"New text, such as <\1>"), &mut self.new).name(tr("New text")).width(width).max_length(1000));
            let mut out = self.answer.replaced.clone();
            ui.add(TextField::new("", &mut out).name(tr("Result")).rows(8).width(width).read_only());
            if self.answer.more || self.answer.cut {
                ui.caption(tr("There is too much to replace, so the rest stays as it is."));
            }
            ui.row(|ui| {
                if ui.add(Button::new(tr("Copy")).icon(icons::COPY)).clicked {
                    copy(ui, out.clone());
                }
                // Not from an answer to another question, and not when a part would be lost.
                let whole = self.wrong.is_none() && self.asked.as_ref().is_some_and(|a| a.1) && !self.answer.cut && self.text.1.len() < MOST_TEXT;
                if ui.enabled(whole && !self.answer.found.is_empty(), |ui| {
                    ui.add(Button::new(tr("Put it in the text"))).tooltip(ui, tr("Ctrl+Z takes it back")).clicked
                }) {
                    self.buffer.select_all();
                    self.buffer.insert(&out);
                    self.view.rewind();
                }
            });
        });
    }

    fn help(&mut self, ui: &mut Ui) {
        Scroll::vertical().id("help").show(ui, |ui| {
            ui.spacing = 2.0;
            for (title, rows) in HELP {
                ui.space(6.0);
                ui.caption(tr(title));
                for (sign, meaning) in rows {
                    let style = ui.ctx.theme.body();
                    let width = ui.available_width();
                    let meaning = ui.layout_text(tr(meaning), &style, Some(width - 112.0));
                    let r = ui.allocate(vec2(width, meaning.size.y + 8.0));
                    let hit = ui.interact(ui.id().with(sign), r, Sense::Click);
                    if hit.hovered {
                        let fill = ui.surface.fill();
                        ui.painter().fill(r, Corners::Smooth(8.0), fill);
                    }
                    let strong = style.weight(Weight::Semibold);
                    let sign_text = ui.layout_text(sign, &strong, None);
                    let (accent, ink) = (ui.ctx.theme.accent, ui.surface.text());
                    ui.painter().text(vec2(r.min.x + 8.0, r.min.y + 4.0), &sign_text, accent);
                    ui.painter().text(vec2(r.min.x + 104.0, r.min.y + 4.0), &meaning, ink);
                    if hit.tooltip(ui, tr("Copy")).clicked {
                        copy(ui, sign.replace('…', ""));
                    }
                }
            }
            ui.space(8.0);
        });
    }
}

fn copy(ui: &mut Ui, text: String) {
    ui.ctx.command(Command::Copy(text));
    ui.toast(tr("Copied to the clipboard"));
}

impl Program for Tester {
    fn header(&mut self, ui: &mut Ui) {
        ui.row_right(|ui| {
            for (on, icon, name, undo) in [(self.buffer.can_undo(), icons::UNDO, "Undo", true), (self.buffer.can_redo(), icons::REDO, "Redo", false)] {
                if ui.enabled(on, |ui| tool(ui, icon, tr(name))) {
                    _ = if undo { self.buffer.undo() } else { self.buffer.redo() };
                }
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if ui.ctx.input.take_shortcut('f') {
            ui.ctx.set_focus(self.field);
        }
        for (i, key) in ['1', '2', '3'].into_iter().enumerate() {
            if ui.ctx.input.take_shortcut(key) {
                self.page = i;
            }
        }
        self.follow();
        let (all, id) = (ui.area(), ui.id());
        let narrow = kit::is_narrow(ui);
        let head: f32 = ui.ctx.try_get(id.with("head")).unwrap_or(90.0);
        let top = ui.at(id.with("top"), rect(all.min.x + 16.0, all.min.y + 8.0, all.width() - 32.0, head), |ui| self.top(ui));
        if (top.rect.height() - head).abs() > 0.5 {
            // A mistake needs a line more.
            ui.ctx.set(id.with("head"), top.rect.height());
            ui.ctx.request_relayout();
        }
        let rest = rect(all.min.x, all.min.y + head + 16.0, all.width(), (all.height() - head - 16.0).max(0.0));
        let (text, results) = if narrow {
            let half = (0.42 * rest.height()).round();
            (
                rect(rest.min.x, rest.min.y, rest.width(), half),
                rect(rest.min.x + 16.0, rest.min.y + half + 8.0, rest.width() - 32.0, rest.height() - half - 8.0),
            )
        } else {
            let side = (0.4 * rest.width()).clamp(280.0, 460.0);
            (rect(rest.min.x, rest.min.y, rest.width() - side - 16.0, rest.height()), rect(rest.max.x - side - 8.0, rest.min.y, side - 8.0, rest.height()))
        };
        // Without a ground nobody sees where one can write.
        let sheet = Rect::from_min_max(vec2(text.min.x + 16.0, text.min.y), vec2(text.max.x, text.max.y - if narrow { 0.0 } else { 16.0 }));
        let sheet = if narrow { rect(sheet.min.x, sheet.min.y, sheet.width() - 16.0, sheet.height()) } else { sheet };
        kit::plate(ui, sheet, 14.0);
        ui.at(id.with("text"), sheet.shrink(4.0), |ui| self.sample(ui));
        ui.at(id.with("results"), results, |ui| self.results(ui));
        // What was typed in this frame is looked for in the next.
        let q = self.asked.as_ref().map(|a| &a.0);
        let same = q.is_some_and(|q| q.pattern == self.pattern && q.any_case == self.any_case && q.by_line == self.by_line && q.new == self.new);
        if !same || self.text.0 != self.buffer.version() {
            ui.ctx.request_repaint();
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let mut args = rt::args().into_iter();
    let pattern = args.next().unwrap_or_default();
    let text = args.next().and_then(|p| std::fs::read(p).ok()).map(|b| String::from_utf8_lossy(&b).replace("\r\n", "\n")).unwrap_or_default();
    App::new("Pattern Tester").size(860.0, 600.0).run_program(Tester::new(pattern, &text));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(t: &mut Tester) {
        for _ in 0..500 {
            t.follow();
            if t.asked.as_ref().is_some_and(|a| a.1) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no answer");
    }

    #[test]
    fn a_wrong_pattern_keeps_what_was_found() {
        let mut t = Tester::new("(a)b".into(), "ab ab");
        settle(&mut t);
        assert_eq!((t.marks.len(), t.rows.len()), (2, 4));
        t.pattern = "(a)b[".into();
        settle(&mut t);
        assert_eq!((t.marks.len(), t.wrong.is_some()), (2, true));
        t.pattern = "ab".into();
        settle(&mut t);
        assert_eq!((t.rows.len(), t.wrong.is_some()), (2, false));
        t.choose(1);
        assert_eq!(t.buffer.selected(), "ab");
    }

    #[test]
    fn the_help_is_right() {
        let good = |p: &str| engine::Regex::new(&p.replace('…', "a"), true, true).is_ok();
        for (title, rows) in HELP {
            for (sign, _) in rows.iter().filter(|r| !matches!(r.0, r"\1" | "&")) {
                assert!(good(&if title == "How often" { format!("a{sign}") } else { (*sign).to_owned() }), "{sign}");
            }
        }
    }

    #[test]
    fn mistakes_are_explained() {
        for p in ["(", "[a", "a{x}", "*", "[[:x:]]", "[z-a]", "\\", r"\1"] {
            assert!(!explained(&engine::Regex::new(p, true, true).unwrap_err()).is_empty(), "{p}");
        }
        assert_eq!(explained("nothing stands before *"), "nothing stands before *");
    }
}
