//! Help: short pages about using Ochre, with a search across all of them. The texts are Markdown,
//! one `# Title` for each page.
//!
//! `manual NAME` opens the page with this name or about this program. `manual --list` prints the
//! names, `manual --show NAME` a page, `manual --search WORD` the titles of the pages with a word.

use std::cell::OnceCell;

use alovira::prelude::*;
use alovira::{icons, is_thai, kit};
use notepad::{parts::Row, print, words};

const ENGLISH: &str = include_str!("en.md");
const THAI: &str = include_str!("th.md");
/// The name of each page, in their order, and its icon. A page about a program has the name of it.
const PAGES: [(&str, Icon); 25] = [
    ("start", icons::STAR),
    ("keyboard", icons::KEYBOARD),
    ("mouse", icons::MOUSE),
    ("windows", icons::MAXIMIZE),
    ("files", icons::FOLDER),
    ("notepad", icons::PENCIL),
    ("browser", icons::GLOBE),
    ("video", icons::PLAY),
    ("terminal", icons::TERMINAL),
    ("commands", icons::LIST),
    ("basic", icons::CODE),
    ("store", icons::APPS),
    ("settings", icons::GEAR),
    ("updates", icons::REFRESH),
    ("language", icons::CLOCK),
    ("accounts", icons::USER),
    ("network", icons::ETHERNET),
    ("shot", icons::CAMERA),
    ("taskmgr", icons::PULSE),
    ("disks", icons::DRIVE),
    ("recovery", icons::LIFEBUOY),
    ("text", icons::TEXT_CURSOR),
    ("installer", icons::DOWNLOAD),
    ("develop", icons::CODE),
    ("trouble", icons::HELP),
];

struct Page {
    name: &'static str,
    title: &'static str,
    body: &'static str,
    /// The text with places to break Thai lines, made when the page is shown.
    spaced: OnceCell<String>,
    /// Title and text in small letters.
    search: String,
}

/// The pages of a text: each starts with `# Title {name}`.
fn pages(text: &'static str) -> Vec<Page> {
    let parts = text.split("\n# ").map(|p| p.trim_start_matches("# "));
    let page = |p: &'static str| {
        let (head, body) = p.split_once('\n').unwrap_or((p, ""));
        let (title, name) = head.trim().trim_end_matches('}').split_once(" {").unwrap_or((head, ""));
        Page { name, title, body: body.trim(), spaced: OnceCell::new(), search: format!("{title}\n{body}").to_lowercase() }
    };
    parts.map(page).collect()
}

fn own_pages() -> Vec<Page> {
    pages(if is_thai() { THAI } else { ENGLISH })
}

/// The pages with all of these words: name and title of each, those with the words in the title
/// first.
pub fn about(wanted: &str) -> Vec<(&'static str, &'static str)> {
    let mut found: Vec<Page> = own_pages().into_iter().filter(|p| p.matches(wanted)).collect();
    let wanted = wanted.trim().to_lowercase();
    found.sort_by_key(|p| !p.title.to_lowercase().contains(&wanted));
    found.iter().map(|p| (p.name, p.title)).collect()
}

/// The page with this name, as text for a terminal.
pub fn page_for_terminal(name: &str) -> Option<String> {
    own_pages().iter().find(|p| p.name == name).map(|p| format!("{}\n\n{}", p.title, plain(p.body)))
}

/// A page without the signs of Markdown, for a terminal.
fn plain(text: &str) -> String {
    let line = |l: &str| match l.strip_prefix("| ").and_then(|l| l.strip_suffix(" |")) {
        Some(row) => {
            let (first, second) = row.split_once(" | ").unwrap_or((row, ""));
            format!("  {first:<34} {second}")
        }
        None => l.to_owned(),
    };
    let lines: Vec<String> = text.lines().filter(|l| !l.starts_with("|--")).map(|l| line(&l.replace("**", "").replace('`', ""))).collect();
    lines.join("\n")
}

impl Page {
    fn spaced(&self) -> &str {
        self.spaced.get_or_init(|| words::spaced(self.body).into_owned())
    }

    /// Whether all of the words are in it.
    fn matches(&self, wanted: &str) -> bool {
        wanted.to_lowercase().split_whitespace().all(|w| self.search.contains(w))
    }
}

fn icon(name: &str) -> Icon {
    PAGES.iter().find(|p| p.0 == name).map_or(icons::HELP, |p| p.1)
}

struct Manual {
    thai: bool,
    pages: Vec<Page>,
    now: usize,
    search: String,
    focus: bool,
    print: print::Sheet,
}

impl Manual {
    fn shown(&self) -> Vec<usize> {
        (0..self.pages.len()).filter(|i| self.pages[*i].matches(&self.search)).collect()
    }

    fn field(&mut self, ui: &mut Ui, width: f32) {
        if ui.ctx.has_keyboard() {
            self.focus |= ui.ctx.input.take_shortcut('f');
        }
        let id = ui.id().with("search");
        if std::mem::take(&mut self.focus)
            && let Some(field) = ui.ctx.try_get::<Id>(id)
        {
            ui.ctx.set_focus(Some(field));
        }
        let r = ui.add(TextField::new(tr("Search help"), &mut self.search).search().width(width).max_length(100));
        ui.ctx.set(id, r.id);
        if r.changed
            && let Some(first) = self.shown().first().filter(|_| !self.pages[self.now].matches(&self.search))
        {
            self.now = *first;
        }
    }
}

impl Program for Manual {
    fn header(&mut self, ui: &mut Ui) {
        if kit::is_narrow(ui) {
            let shown = self.shown();
            MenuButton::icon_only(icons::LIST).name(tr("Pages")).menu_width(240.0).show(ui, |ui| {
                for i in shown {
                    if ui.add(MenuItem::new(self.pages[i].title).icon(icon(self.pages[i].name)).checked(i == self.now)).clicked {
                        self.now = i;
                    }
                }
            });
        }
        ui.row_right(|ui| {
            let wants = ui.add(Button::icon_only(icons::PRINT)).tooltip(ui, tr("Print this page (Ctrl+P)")).clicked;
            if wants || ui.ctx.has_keyboard() && ui.ctx.input.take_shortcut('p') {
                let p = &self.pages[self.now];
                self.print.open(print::Text { title: p.title.into(), text: p.body.into(), kind: print::Kind::Markdown });
            }
            let width = ui.available_width().min(240.0);
            self.field(ui, width);
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.print.show(ui);
        if self.thai != is_thai() {
            (self.thai, self.pages) = (is_thai(), own_pages());
        }
        let shown = self.shown();
        if shown.is_empty() {
            if kit::empty(ui, icons::SEARCH, tr("No page matches the search."), "", Some(tr("Show all pages"))) {
                self.search.clear();
            }
            return;
        }
        // The arrow keys go through the pages while one types.
        if let Some(at) = shown.iter().position(|i| *i == self.now) {
            let by = usize::from(ui.ctx.input.take_key(alovira::Key::PageDown));
            let back = usize::from(ui.ctx.input.take_key(alovira::Key::PageUp));
            self.now = shown[(at + by).saturating_sub(back).min(shown.len() - 1)];
        }
        let mut to = self.now;
        let side = |ui: &mut Ui| {
            ui.spacing = 2.0;
            for i in &shown {
                let row = Row { icon: Some(icon(self.pages[*i].name)), title: self.pages[*i].title, selected: *i == self.now, ..Row::default() };
                if row.show(ui, i).clicked {
                    to = *i;
                }
            }
        };
        let page = &self.pages[self.now];
        kit::beside(ui, side, 0.0, |_| {}, |ui| kit::page(ui, page.title, page.title, |ui| _ = Markdown::new(page.spaced()).show(ui)));
        if to != self.now {
            self.now = to;
            ui.ctx.request_repaint();
        }
    }
}

/// Prints the pages that have some words.
fn search(wanted: &str) -> i32 {
    if wanted.trim().is_empty() || wanted.chars().count() > 100 {
        println!("manual: give a word to search for");
        rt::log("manual: refused an empty search");
        return 2;
    }
    let all = own_pages();
    let found: Vec<&Page> = all.iter().filter(|p| p.matches(wanted)).collect();
    for p in &found {
        println!("{}", p.title);
    }
    rt::log(&format!("manual: {} of {} pages match {wanted:?}", found.len(), all.len()));
    0
}

/// The commands for a terminal. Returns the exit code.
fn command(args: &[String]) -> Option<i32> {
    let word = args.get(1).map_or("", String::as_str);
    match args.first()?.as_str() {
        "--search" => Some(search(word)),
        "--list" => {
            own_pages().iter().for_each(|p| println!("{:<12} {}", p.name, p.title));
            Some(0)
        }
        "--show" => match page_for_terminal(word) {
            Some(text) => {
                println!("{text}");
                Some(0)
            }
            None => {
                eprintln!("manual: there is no page {word:?} (manual --list tells their names)");
                Some(1)
            }
        },
        _ => None,
    }
}

pub fn main() {
    let args = rt::args();
    if let Some(code) = command(&args) {
        std::process::exit(code);
    }
    let pages = own_pages();
    let now = args.first().and_then(|a| pages.iter().position(|p| p.name == a)).unwrap_or(0);
    rt::log(&format!("manual: page {}", pages[now].name));
    let manual = Manual { thai: is_thai(), pages, now, search: String::new(), focus: false, print: print::Sheet::default() };
    App::new("Help").size(860.0, 620.0).run_program(manual);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_have_the_same_pages() {
        let (en, th) = (pages(ENGLISH), pages(THAI));
        let names = |all: &[Page]| all.iter().map(|p| p.name).collect::<Vec<_>>();
        let own: Vec<_> = PAGES.iter().map(|p| p.0).collect();
        assert_eq!((names(&en), names(&th)), (own.clone(), own));
        assert!(en.iter().chain(&th).all(|p| !p.title.is_empty() && !p.title.contains(['#', '{', '}']) && p.body.len() > 50));
        let tables = |p: &Page| p.body.matches("\n|").count();
        assert!(en.iter().zip(&th).all(|(a, b)| tables(a) == tables(b)));
    }

    #[test]
    fn finds_pages_by_words_in_any_case() {
        let titles = |w: &str| pages(ENGLISH).iter().filter(|p| p.matches(w)).map(|p| p.title).collect::<Vec<_>>();
        assert_eq!(titles("ADMIN minutes"), ["Accounts and safety"]);
        assert!(titles("nothing like this").is_empty());
        assert!(pages(THAI)[1].matches("ล็อก"));
    }

    #[test]
    fn a_page_for_the_terminal_has_no_signs() {
        let text = plain("**Bold** and `code`\n\n| Keys | What |\n|---|---|\n| F1 | Help |");
        assert_eq!(text, format!("Bold and code\n\n  {:<34} What\n  {:<34} Help", "Keys", "F1"));
        assert!(pages(ENGLISH).iter().chain(&pages(THAI)).all(|p| !plain(p.body).contains(['`', '|']) || p.name == "commands"));
    }
}
