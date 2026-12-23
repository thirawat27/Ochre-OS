//! The screens of the Browser itself: the start page, history, bookmarks and downloads.

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Cursor, MenuItem, Response, files, icons, kit, program_icon};
use notepad::parts::Row;

use crate::chrome::Colors;
use crate::net::DOWNLOADS;
use crate::pages::{BOOKMARKS_URL, DOWNLOADS_URL, HISTORY_URL, HOME};
use crate::store::Store;

/// Most pages of the history that are listed.
const RECENT: usize = 500;

/// What one chose on a screen.
pub enum Chosen {
    Open(String),
    InNewTab(String),
    /// Type an address.
    Address,
    /// Ask before the history is cleared.
    AskToClear,
}

/// A line of a list.
struct Line {
    title: String,
    detail: String,
    /// The address, or the path of a file.
    target: String,
}

/// What the lists show, and what one looks for in them.
#[derive(Default)]
pub struct Screens {
    /// The address of the screen the lines are for.
    of: String,
    lines: Vec<Line>,
    pub needle: String,
    pub focus: bool,
}

/// The part of an address that people know a page by.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

fn named<'a>(title: &'a str, url: &'a str) -> &'a str {
    if title.trim().is_empty() { url } else { title }
}

impl Screens {
    /// The lists are read again when they are shown next.
    pub fn forget(&mut self) {
        self.of.clear();
    }

    /// Reads what a screen lists, when it is shown for the first time.
    fn read(&mut self, url: &str, store: &Store) {
        if self.of == url {
            return;
        }
        if !self.of.is_empty() {
            self.needle.clear();
        }
        self.of = url.to_string();
        self.lines = match url {
            HISTORY_URL => {
                let recent = store.history.recent(RECENT);
                rt::println!("browser: history page {} entries", recent.len());
                recent.iter().map(|v| Line { title: named(&v.title, &v.url).into(), detail: v.url.clone(), target: v.url.clone() }).collect()
            }
            BOOKMARKS_URL => {
                rt::println!("browser: bookmarks page {} entries", store.bookmarks.items.len());
                store.bookmarks.items.iter().map(|b| Line { title: named(&b.title, &b.url).into(), detail: b.url.clone(), target: b.url.clone() }).collect()
            }
            _ => downloads(),
        };
    }

    /// The lines with what one looks for.
    fn found(&self) -> Vec<usize> {
        let n = self.needle.trim().to_lowercase();
        let fits = |l: &Line| n.is_empty() || l.title.to_lowercase().contains(&n) || l.detail.to_lowercase().contains(&n);
        self.lines.iter().enumerate().filter(|(_, l)| fits(l)).map(|(i, _)| i).collect()
    }

    pub fn show(&mut self, ui: &mut Ui, url: &str, store: &mut Store) -> Option<Chosen> {
        if url == HOME {
            self.forget();
            return start(ui, store);
        }
        self.read(url, store);
        let (title, icon, none) = match url {
            HISTORY_URL => ("History", icons::HISTORY, "Pages that you visit are listed here."),
            BOOKMARKS_URL => ("Bookmarks", icons::BOOKMARK, "Press Ctrl+D or the bookmark in the bar to keep a page."),
            _ => ("Downloads", icons::DOWNLOAD, "Files that you download are kept in the Downloads folder."),
        };
        let mut chosen = None;
        if self.lines.is_empty() {
            kit::empty(ui, icon, tr(title), tr(none), None);
            return None;
        }
        ui.padded(16.0, |ui| {
            ui.centered(kit::PAGE, |ui| {
                ui.row(|ui| {
                    ui.heading(tr(title));
                    ui.row_right(|ui| {
                        if url == HISTORY_URL && ui.button(tr("Clear history…")).clicked {
                            chosen = Some(Chosen::AskToClear);
                        }
                        if url == DOWNLOADS_URL && ui.button(tr("Open folder")).clicked {
                            _ = rt::proc::spawn("/sys/apps/files", &[DOWNLOADS]);
                        }
                    });
                });
                let before = self.needle.clone();
                let width = ui.available_width();
                notepad::parts::search(ui, tr("Search"), &mut self.needle, &mut self.focus, width);
                let found = self.found();
                if self.needle != before && !self.needle.is_empty() {
                    rt::println!("browser: find {:?}: {}", self.needle, found.len());
                }
                if found.is_empty() {
                    kit::empty(ui, icons::SEARCH, tr("Nothing found"), tr("Try other words."), None);
                    return;
                }
                let mut remove = None;
                let height = ui.available_height();
                Scroll::vertical().id(url).height(height).show_items(
                    ui,
                    50.0,
                    found.len(),
                    |i| self.lines[found[i]].target.clone(),
                    |ui, i| {
                        let l = &self.lines[found[i]];
                        let image = match url {
                            DOWNLOADS_URL => icons::DOCUMENT,
                            BOOKMARKS_URL => icons::BOOKMARK_SOLID,
                            _ => icons::GLOBE,
                        };
                        let r = Row { icon: Some(image), title: &l.title, detail: &l.detail, ..Row::default() }.show(ui, "line");
                        if r.clicked {
                            chosen = Some(Chosen::Open(l.target.clone()));
                        }
                        r.context_menu(ui, |ui| {
                            if ui.add(MenuItem::new(tr("Open")).icon(icons::ARROW_RIGHT)).clicked {
                                chosen = Some(Chosen::Open(l.target.clone()));
                            }
                            if url == DOWNLOADS_URL {
                                return;
                            }
                            if ui.add(MenuItem::new(tr("Open in new tab")).icon(icons::PLUS)).clicked {
                                chosen = Some(Chosen::InNewTab(l.target.clone()));
                            }
                            if ui.add(MenuItem::new(tr("Copy link address")).icon(icons::COPY)).clicked {
                                ui.ctx.copy_text(l.target.clone());
                            }
                            if ui.add(MenuItem::new(tr("Remove")).icon(icons::TRASH).destructive()).clicked {
                                remove = Some(l.target.clone());
                            }
                        });
                    },
                );
                if let Some(u) = remove {
                    if url == HISTORY_URL {
                        store.history.remove(&u);
                        store.save_history();
                    } else {
                        store.bookmarks.remove(&u);
                        store.save_bookmarks();
                    }
                    self.lines.retain(|l| l.target != u);
                }
            });
        });
        chosen
    }
}

/// The files in the Downloads folder, the newest first.
fn downloads() -> Vec<Line> {
    let mut all: Vec<_> = std::fs::read_dir(DOWNLOADS)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
            let name = e.file_name().to_string_lossy().into_owned();
            Some((m.modified().ok(), Line { target: format!("{DOWNLOADS}/{name}"), detail: files::size(m.len()), title: name }))
        })
        .collect();
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    all.into_iter().map(|(_, l)| l).collect()
}

/// Most pages on the start page, and how wide each is.
const TILES: usize = 10;
const TILE: f32 = 112.0;

/// The pages one goes to most: the bookmarks, then those that were visited most often.
fn favourites(store: &Store) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = Vec::new();
    let mut add = |title: &str, url: &str| {
        if all.len() < TILES && !all.iter().any(|(_, u)| u == url) {
            all.push((named(title, host(url)).to_string(), url.to_string()));
        }
    };
    store.bookmarks.items.iter().for_each(|b| add(&b.title, &b.url));
    let mut visits: Vec<_> = store.history.entries.iter().collect();
    visits.sort_by_key(|v| std::cmp::Reverse((v.visits, v.last)));
    visits.iter().for_each(|v| add(&v.title, &v.url));
    if all.is_empty() {
        for (name, url) in [("Example", "https://example.com/"), ("The first website", "http://info.cern.ch/"), ("NeverSSL", "http://neverssl.com/")] {
            all.push((tr(name).to_string(), url.to_string()));
        }
    }
    all
}

/// The start page: the sign of the Browser, a field to begin with, and the favourite pages.
fn start(ui: &mut Ui, store: &Store) -> Option<Chosen> {
    let c = Colors::of(&ui.ctx.theme);
    let all = ui.available();
    let (center, mut chosen) = (all.center().x, None);
    let tiles = favourites(store);
    let columns = (((all.width() - 24.0) / TILE) as usize).clamp(1, 5).min(tiles.len());
    let rows = tiles.len().div_ceil(columns);
    // A low window has no room for the sign.
    let sign = if all.height() > 330.0 { 110.0 } else { 0.0 };
    let shown = rows.min((((all.height() - sign - 100.0) / TILE).max(1.0)) as usize);
    let height = sign + 48.0 + 24.0 + shown as f32 * TILE;
    let mut y = all.min.y + (0.38 * (all.height() - height)).max(14.0);
    if sign > 0.0 {
        let name = ui.layout_text("Ochre", &TextStyle::new(52.0).weight(Weight::Semibold), None);
        let width = 72.0 + 16.0 + name.size.x;
        if let Some(icon) = program_icon(ui.ctx, "browser", 72.0) {
            ui.painter().image(rect(center - 0.5 * width, y, 72.0, 72.0), 0.0, icon);
        }
        ui.painter().text(vec2(center - 0.5 * width + 88.0, y + 36.0 - 0.5 * name.size.y), &name, c.ink);
        y += sign;
    }
    // It only leads to the field above, so there is one place to type.
    let width = (all.width() - 32.0).min(560.0);
    let field = rect(center - 0.5 * width, y, width, 48.0);
    let id = ui.id().with("begin");
    let r = ui.interact(id, field, Sense::Click);
    let up = ui.ctx.animate(id, f32::from(r.hovered), Motion::SNAP).clamp(0.0, 1.0);
    let ground = if ui.ctx.theme.dark { Color::hex(0x303134) } else { Color::WHITE };
    ui.painter().shadow(field, Corners::Capsule, 8.0 + 6.0 * up, Color::BLACK.alpha(0.14 + 0.08 * up));
    ui.painter().fill(field, Corners::Capsule, ground);
    ui.painter().stroke(field, Corners::Capsule, 1.0, c.line);
    ui.painter().icon(vec2(field.min.x + 26.0, field.center().y), 18.0, icons::SEARCH, c.faint);
    let hint = ui.layout_text(tr("Search Google or enter an address"), &TextStyle::new(15.0).max_lines(1), Some(width - 70.0));
    ui.painter().text(vec2(field.min.x + 48.0, field.center().y - 0.5 * hint.size.y), &hint, c.faint);
    ui.describe(|| AccessNode::new(id, Role::Button, field, tr("Search Google or enter an address")));
    if r.hovered {
        ui.ctx.set_cursor(Cursor::Text);
    }
    if r.clicked {
        chosen = Some(Chosen::Address);
    }
    y += 72.0;
    let left = center - 0.5 * columns as f32 * TILE;
    for (i, (title, url)) in tiles.iter().take(columns * shown).enumerate() {
        let place = rect(left + (i % columns) as f32 * TILE, y + (i / columns) as f32 * TILE, TILE, TILE);
        let r = tile(ui, place.shrink(3.0), title, url, i, &c);
        if r.clicked {
            chosen = Some(if ui.ctx.input.modifiers.command { Chosen::InNewTab(url.clone()) } else { Chosen::Open(url.clone()) });
        }
        r.context_menu(ui, |ui| {
            if ui.add(MenuItem::new(tr("Open in new tab")).icon(icons::PLUS)).clicked {
                chosen = Some(Chosen::InNewTab(url.clone()));
            }
            if ui.add(MenuItem::new(tr("Copy link address")).icon(icons::COPY)).clicked {
                ui.ctx.copy_text(url.clone());
            }
        });
    }
    chosen
}

/// A page as a round sign with its first letter, and its name below.
fn tile(ui: &mut Ui, area: Rect, title: &str, url: &str, i: usize, c: &Colors) -> Response {
    const TINTS: [u32; 6] = [0x1a73e8, 0xd93025, 0x188038, 0xe37400, 0x9334e6, 0x12858d];
    let id = ui.id().with(("tile", i));
    let r = ui.interact(id, area, Sense::Click);
    ui.focusable(&r);
    if r.hovered {
        ui.painter().fill(area, Corners::Round(10.0), c.hover);
        ui.ctx.set_cursor(Cursor::Hand);
    }
    let name = host(url).trim_start_matches("www.");
    // The same page always has the same color.
    let sum = name.bytes().fold(0_usize, |n, b| n.wrapping_mul(31).wrapping_add(usize::from(b)));
    let tint = Color::hex(TINTS[sum % TINTS.len()]);
    let disc = Rect::from_center_size(vec2(area.center().x, area.min.y + 38.0), Vec2::splat(48.0));
    ui.painter().fill(disc, Corners::Capsule, tint);
    let letter: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
    let l = ui.layout_text(&letter, &TextStyle::new(21.0).weight(Weight::Semibold), None);
    ui.painter().text_centered(disc, &l, Color::WHITE, 1.0);
    let label = ui.layout_text(title, &TextStyle::new(12.5).max_lines(1), Some(area.width() - 12.0));
    ui.painter().text(vec2(area.center().x - 0.5 * label.size.x, area.min.y + 72.0), &label, c.ink);
    ui.focus_ring(id, area, Corners::Round(10.0));
    ui.describe(|| AccessNode::new(id, Role::Button, area, title));
    r.tooltip(ui, url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert_eq!(host("https://a.b:80/c/d"), "a.b:80");
        assert_eq!(host("a.b"), "a.b");
        assert_eq!(host(""), "");
    }

    #[test]
    fn lists_are_searched_by_title_and_address() {
        let line = |t: &str, u: &str| Line { title: t.into(), detail: u.into(), target: u.into() };
        let mut s = Screens { lines: vec![line("สวัสดี", "http://a/"), line("Rust", "http://b/Next.html")], ..Screens::default() };
        assert_eq!(s.found(), [0, 1]);
        s.needle = "next".into();
        assert_eq!(s.found(), [1]);
        s.needle = "สวัส".into();
        assert_eq!(s.found(), [0]);
        s.needle = "nothing".into();
        assert!(s.found().is_empty());
    }
}
