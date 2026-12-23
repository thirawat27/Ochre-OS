//! What is known about files, and who may do what with them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use alovira::prelude::*;
use alovira::{files, program_icon};
use rt::fs;

use crate::folder::Entry;
use crate::names::{count, full_time, kind, why};
use crate::work::measure;

pub struct Details {
    entries: Vec<Entry>,
    /// Of a single one.
    stat: Option<abi::Stat>,
    /// Bytes and files, once they are counted.
    size: Option<(u64, u64)>,
    news: Receiver<(u64, u64)>,
    stop: Arc<AtomicBool>,
    wrong: Option<isize>,
    pub open: bool,
}

impl Drop for Details {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Details {
    pub fn new(entries: Vec<Entry>) -> Self {
        let ((tell, news), stop) = (channel(), Arc::new(AtomicBool::new(false)));
        let (paths, ends): (Vec<String>, _) = (entries.iter().map(|e| e.path.clone()).collect(), stop.clone());
        std::thread::spawn(move || {
            let sum = paths.iter().map(|p| measure(p, &ends)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            _ = tell.send(sum);
            alovira::waker().wake();
        });
        let stat = match entries.as_slice() {
            [one] => fs::lstat(&one.path).ok(),
            _ => None,
        };
        Self { entries, stat, size: None, news, stop, wrong: None, open: true }
    }

    /// Whether the user may change the permissions.
    fn may_change(s: &abi::Stat) -> bool {
        let me = rt::user::uid();
        s.is_link == 0 && s.read_only == 0 && s.mode != 0 && (me == rt::user::ROOT || me == s.uid)
    }

    pub fn show(&mut self, ui: &mut Ui) {
        if let Ok(size) = self.news.try_recv() {
            self.size = Some(size);
        }
        let mut open = self.open;
        let mut done = false;
        ui.modal("properties", &mut open, 400.0, |ui| {
            ui.spacing = 10.0;
            let single = if let [one] = self.entries.as_slice() { Some(one.clone()) } else { None };
            ui.row(|ui| {
                let icon = single.as_ref().map_or("document", |e| if e.is_dir { "folder" } else { files::icon_of(&e.path) });
                let place = ui.allocate(Vec2::splat(44.0));
                if let Some(i) = program_icon(ui.ctx, icon, 40.0) {
                    ui.painter().image(Rect::from_center_size(place.center(), Vec2::splat(40.0)), 0.0, i);
                }
                let room = ui.available_width();
                ui.column(room, |ui| {
                    ui.spacing = 2.0;
                    let title = single.as_ref().map_or_else(|| count(self.entries.len()), |e| e.name.clone());
                    ui.subheading(title.as_str());
                    if let Some(e) = &single {
                        ui.secondary(kind(&e.name, e.is_dir));
                    }
                });
            });
            let size = self.size.map_or_else(|| tr("Counting…").to_owned(), |s| files::size(s.0));
            line(ui, tr("Size"), &size);
            if let Some((_, n)) = self.size
                && single.as_ref().is_none_or(|e| e.is_dir)
            {
                line(ui, tr("Files"), &n.to_string());
            }
            if let Some(e) = &single {
                line(ui, tr("Place"), &if e.trashed.is_some() { e.note.clone() } else { crate::names::parent(&e.path).to_owned() });
                let when = full_time(e.time, &ui.ctx.theme.words.calendar);
                line(ui, tr(if e.trashed.is_some() { "Deleted" } else { "Changed" }), &when);
            }
            if let (Some(e), Some(s)) = (&single, self.stat) {
                if s.is_link != 0 {
                    line(ui, tr("Link to"), &fs::read_link(&e.path).unwrap_or_else(|e| why(e).into()));
                }
                if s.mode != 0 {
                    let owner = rt::user::name_of(s.uid).unwrap_or_else(|_| s.uid.to_string());
                    line(ui, tr("Owner"), &owner);
                    self.permissions(ui, e, s);
                } else if s.read_only != 0 {
                    line(ui, tr("Permissions"), tr("Read only"));
                }
            }
            ui.space(4.0);
            done = ui.row_right(|ui| ui.prominent_button(tr("Done")).clicked).inner;
        });
        self.open = open && !done;
    }

    /// Who may read, write and open: three rows of boxes.
    fn permissions(&mut self, ui: &mut Ui, e: &Entry, s: abi::Stat) {
        ui.separator();
        let may = Self::may_change(&s);
        let third = if s.is_dir != 0 { "Enter" } else { "Run" };
        let first = 0.31 * ui.available_width();
        let each = (ui.available_width() - first) / 3.0;
        let caption = ui.ctx.theme.caption().max_lines(1);
        let (top, ink) = (ui.allocate(vec2(ui.available_width(), 16.0)), ui.surface.secondary());
        for (i, name) in ["Read", "Write", third].into_iter().enumerate() {
            let words = ui.layout_text(tr(name), &caption, Some(each));
            let cell = rect(top.min.x + first + i as f32 * each, top.min.y, each, top.height());
            ui.painter().text_centered(cell, &words, ink, 1.0);
        }
        let mut mode = s.mode;
        for (row, who) in ["Owner", "Group", "Others"].into_iter().enumerate() {
            let line = ui.allocate(vec2(ui.available_width(), 28.0));
            let style = ui.ctx.theme.body().max_lines(1);
            let (words, ink) = (ui.layout_text(tr(who), &style, Some(first)), ui.surface.text());
            ui.painter().text(vec2(line.min.x, line.center().y - 0.5 * words.size.y), &words, ink);
            for (i, what) in ["Read", "Write", third].into_iter().enumerate() {
                let bit = 1 << ((2 - row) * 3 + (2 - i));
                let mut on = mode & bit != 0;
                let id = ui.id().with(("may", row, i));
                let place = Rect::from_center_size(vec2(line.min.x + first + (i as f32 + 0.5) * each, line.center().y), Vec2::splat(18.0));
                if check(ui, id, place, &mut on, may, &format!("{}: {}", tr(who), tr(what))) {
                    mode ^= bit;
                }
            }
        }
        if mode != s.mode {
            self.wrong = rt::user::chmod(&e.path, mode & 0o7777).err();
            self.stat = fs::lstat(&e.path).ok();
        }
        let ink = ui.surface.secondary();
        let code = format!("{}  ·  {:o}", rt::user::mode_string(s.mode, s.is_dir != 0), s.mode & 0o7777);
        ui.text(&code, &TextStyle::new(12.0).monospace(), ink);
        if !may {
            ui.caption(tr("Only the owner can change this"));
        }
        if let Some(e) = self.wrong {
            Banner::error(format!("{}: {}", tr("Cannot change this"), why(e))).show(ui);
        }
    }
}

/// A box without words, because its row and column tell what it is.
fn check(ui: &mut Ui, id: Id, place: Rect, on: &mut bool, may: bool, name: &str) -> bool {
    let r = ui.interact(id, place.expand2(vec2(8.0, 4.0)), if may { Sense::Click } else { Sense::Hover });
    if may {
        ui.focusable(&r);
    }
    let accent = ui.ctx.theme.accent;
    let faint = if may { 1.0 } else { 0.5 };
    if *on {
        ui.painter().fill(place, Corners::Round(5.0), accent.fade(faint));
        ui.painter().icon(place.center(), 13.0, alovira::icons::CHECK, accent.contrasting());
    } else {
        let (fill, edge) = (ui.surface.fill(), ui.surface.tertiary());
        ui.painter().fill(place, Corners::Round(5.0), fill);
        ui.painter().stroke(place, Corners::Round(5.0), 1.0, edge.fade(faint));
    }
    ui.focus_ring(id, place, 5.0);
    ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::CheckBox, place, name).toggled(*on));
    r.clicked && may
}

/// A name and what is known about it. Long paths go over several lines.
fn line(ui: &mut Ui, name: &str, value: &str) {
    let first = 0.31 * ui.available_width();
    let style = ui.ctx.theme.body().max_lines(4);
    let (a, b) = (ui.layout_text(name, &style, Some(first - 8.0)), ui.layout_text(value, &style, Some(ui.available_width() - first)));
    let place = ui.allocate(vec2(ui.available_width(), a.size.y.max(b.size.y)));
    let (quiet, ink) = (ui.surface.secondary(), ui.surface.text());
    ui.painter().text(place.min, &a, quiet);
    ui.painter().text(vec2(place.min.x + first, place.min.y), &b, ink);
    let id = ui.id().with(("line", name));
    ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Label, place, format!("{name}: {value}")));
}
