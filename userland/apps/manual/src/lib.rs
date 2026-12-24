//! Help: short pages about using Ochre, with a search across all of them. The texts are Markdown,
//! one `# Title` for each page.
//!
//! `manual --search WORD` prints the titles of the pages that contain a word.

use alovira::prelude::*;
use alovira::{icons, is_thai, kit};
use notepad::{parts::Row, words};

const ENGLISH: &str = include_str!("en.md");
const THAI: &str = include_str!("th.md");
/// One for each page, in their order.
const ICONS: [Icon; 11] = [
    icons::STAR,
    icons::KEYBOARD,
    icons::MOUSE,
    icons::FOLDER,
    icons::PENCIL,
    icons::CLOCK,
    icons::GLOBE,
    icons::APPS,
    icons::TERMINAL,
    icons::PALETTE,
    icons::HELP,
];

struct Page {
    title: &'static str,
    text: String,
    /// Title and text in small letters.
    search: String,
}

fn pages(text: &'static str) -> Vec<Page> {
    let parts = text.split("\n# ").map(|p| p.trim_start_matches("# "));
    let page = |p: &'static str| {
        let (title, body) = p.split_once('\n').unwrap_or((p, ""));
        Page { title: title.trim(), text: words::spaced(body).into_owned(), search: p.to_lowercase() }
    };
    parts.map(page).collect()
}

fn own_pages() -> Vec<Page> {
    pages(if is_thai() { THAI } else { ENGLISH })
}

impl Page {
    /// Whether all of the words are in it.
    fn matches(&self, wanted: &str) -> bool {
        wanted.to_lowercase().split_whitespace().all(|w| self.search.contains(w))
    }
}

struct Manual {
    thai: bool,
    pages: Vec<Page>,
    now: usize,
    search: String,
    focus: bool,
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
                    if ui.add(MenuItem::new(self.pages[i].title).icon(ICONS[i]).checked(i == self.now)).clicked {
                        self.now = i;
                    }
                }
            });
        }
        ui.row_right(|ui| {
            let width = ui.available_width().min(240.0);
            self.field(ui, width);
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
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
                let row = Row { icon: Some(ICONS[*i]), title: self.pages[*i].title, selected: *i == self.now, ..Row::default() };
                if row.show(ui, i).clicked {
                    to = *i;
                }
            }
        };
        let page = &self.pages[self.now];
        kit::beside(ui, side, 0.0, |_| {}, |ui| kit::page(ui, page.title, page.title, |ui| _ = Markdown::new(page.text.as_str()).show(ui)));
        if to != self.now {
            self.now = to;
            ui.ctx.request_repaint();
        }
    }
}

/// Prints the pages that have some words.
fn search(wanted: &str) -> i32 {
    if wanted.trim().is_empty() || wanted.chars().count() > 100 {
        rt::println!("manual: give a word to search for");
        rt::log("manual: refused an empty search");
        return 2;
    }
    let all = own_pages();
    let found: Vec<&Page> = all.iter().filter(|p| p.matches(wanted)).collect();
    for p in &found {
        rt::println!("{}", p.title);
    }
    rt::log(&format!("manual: {} of {} pages match {wanted:?}", found.len(), all.len()));
    0
}

pub fn main() {
    let args = rt::args();
    if args.first().is_some_and(|a| a == "--search") {
        std::process::exit(search(args.get(1).map_or("", String::as_str)));
    }
    let manual = Manual { thai: is_thai(), pages: own_pages(), now: 0, search: String::new(), focus: false };
    App::new("Help").size(860.0, 620.0).run_program(manual);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_have_the_same_pages() {
        let (en, th) = (pages(ENGLISH), pages(THAI));
        assert_eq!((en.len(), th.len()), (ICONS.len(), ICONS.len()));
        assert!(en.iter().chain(&th).all(|p| !p.title.is_empty() && !p.title.contains('#') && p.text.len() > 50));
        let tables = |p: &Page| p.text.matches("\n|").count();
        assert!(en.iter().zip(&th).all(|(a, b)| tables(a) == tables(b)));
    }

    #[test]
    fn finds_pages_by_words_in_any_case() {
        let titles = |w: &str| pages(ENGLISH).iter().filter(|p| p.matches(w)).map(|p| p.title).collect::<Vec<_>>();
        assert_eq!(titles("SUDO password"), ["Terminal"]);
        assert!(titles("nothing like this").is_empty());
        assert!(pages(THAI)[1].matches("ล็อก"));
    }
}
