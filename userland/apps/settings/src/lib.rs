//! Settings: what the user can make of the system. A section can be given as an argument
//! (`settings network`).

mod about;
mod account;
mod backup;
mod copies;
mod desktop;
mod find;
pub mod first;
mod home;
mod look;
mod looks;
mod machines;
mod mini;
mod notes;
mod permissions;
mod place;
mod rows;
mod space;
mod startup;
mod system;
mod undo;
mod updates;

use abi::config;
use alovira::prelude::*;
use alovira::{Key, icons, kit};
use find::{row, wide_row};
use place::{Spot, Way};

const TICK: u32 = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Section {
    Home,
    Look,
    Desktop,
    Bar,
    Windows,
    Display,
    Sound,
    Notifications,
    Network,
    Time,
    Input,
    Account,
    Startup,
    Storage,
    Programs,
    Machines,
    Permissions,
    Backup,
    Updates,
    About,
}

impl Section {
    /// What it is called on the command line, its title, its icon, and words to find it by.
    const ALL: [(Self, &str, &str, Icon, &str); 20] = [
        (Self::Home, "home", "Home", icons::HOME_LINE, "start overview settings หน้าแรก ภาพรวม"),
        (
            Self::Look,
            "look",
            "Appearance",
            icons::PALETTE,
            "theme dark light evening accent color material glass round font text size contrast motion bounce animation effects save looks personalize หน้าตา ธีม สี แต่งเครื่อง",
        ),
        (Self::Desktop, "desktop", "Desktop", icons::PHOTO, "personalize wallpaper picture color fit slides darker clock files icons corners วอลเปเปอร์ พื้นหลัง"),
        (Self::Bar, "bar", "Bar", icons::PICTURE_IN_PICTURE, "taskbar top bottom hide size centered names seconds date battery ทาสก์บาร์ แถบงาน"),
        (Self::Windows, "windows", "Windows", icons::MAXIMIZE, "buttons left right shadow glass snap focus pointer หน้าต่าง"),
        (Self::Display, "display", "Display", icons::DISPLAY, "resolution screen size brightness night light warm หน้าจอ ความสว่าง"),
        (Self::Sound, "sound", "Sound", icons::SPEAKER, "volume music startup events ลำโพง ความดัง"),
        (Self::Notifications, "notifications", "Notifications", icons::BELL, "do not disturb seconds corner place sound แจ้งเตือน ห้ามรบกวน"),
        (Self::Network, "network", "Network", icons::ETHERNET, "address ip dns gateway internet เน็ต อินเทอร์เน็ต แลน"),
        (Self::Time, "time", "Time and language", icons::CLOCK, "time zone 12 hour era thai english ภาษา เวลา วันที่"),
        (
            Self::Input,
            "mouse",
            "Mouse and keys",
            icons::MOUSE,
            "keyboard pointer speed size left handed wheel scroll natural layout thai repeat delay เมาส์ คีย์บอร์ด",
        ),
        (Self::Account, "accounts", "Account and lock", icons::USER, "password lock screen minutes message picture name avatar user บัญชี ผู้ใช้ รหัสผ่าน"),
        (Self::Startup, "startup", "Startup", icons::POWER, "start boot login programs autostart เปิดพร้อมเครื่อง"),
        (Self::Storage, "storage", "Storage", icons::DRIVE, "disk space volumes full ดิสก์ พื้นที่ เต็ม"),
        (Self::Programs, "apps", "Default apps", icons::APPS, "open files with เปิดไฟล์"),
        (Self::Machines, "machines", "Other machines", icons::LAPTOP, "peer pair send files share folder remote computers nearby แชร์ ส่งไฟล์"),
        (
            Self::Permissions,
            "permissions",
            "Program permissions",
            icons::SHIELD,
            "security privacy allow ask programs screen picture power close notifications สิทธิ์ ความเป็นส่วนตัว",
        ),
        (Self::Backup, "backup", "Save and restore", icons::SAVE, "export import file backup move reset usb documents สำรอง กู้คืน"),
        (Self::Updates, "updates", "Updates", icons::REFRESH, "update upgrade new version release install download previous back อัปเดต อัพเดท เวอร์ชันใหม่ รุ่นใหม่"),
        (Self::About, "about", "About", icons::INFO, "version processor memory uptime restart shut down recovery power สเปก เกี่ยวกับ ปิดเครื่อง"),
    ];

    /// The section with this name, also by the names it had before.
    fn named(name: &str) -> Option<usize> {
        let name = match name {
            "personalization" => "look",
            "language" => "time",
            "power" => "about",
            n => n,
        };
        Self::ALL.iter().position(|s| s.1 == name)
    }
}

struct Settings {
    way: Way,
    /// The panel with a search field is open.
    finding: bool,
    /// What is in the search field of the title bar, which of the results is meant, and whether the
    /// field gets the keyboard.
    search: String,
    hit: usize,
    seeks: bool,
    /// Enter was pressed there.
    entered: bool,
    wrong: Option<String>,
    undo: undo::Undo,
    look: look::Look,
    desktop: desktop::Desktop,
    system: system::System,
    startup: startup::Page,
    machines: machines::Page,
    permissions: permissions::Page,
    backup: backup::Page,
    updates: updates::Page,
}

/// Changes a setting and keeps it.
fn set(name: &str, value: i64) {
    let old = rt::settings::key_of(name).map(get);
    match rt::settings::set(name, value) {
        Ok(()) => old.filter(|o| *o != value).into_iter().for_each(|o| undo::note(name, o)),
        Err(e) => rt::println!("settings: cannot set {name} to {value}: {}", abi::err::name(e)),
    }
}

fn get(key: usize) -> i64 {
    rt::config_get(key)
}

/// A setting that is on or off.
fn switch(ui: &mut Ui, title: &str, name: &str, key: usize) {
    let mut on = get(key) != 0;
    row(ui, title, |ui| {
        if rows::toggle(ui, title, &mut on).changed {
            set(name, i64::from(on));
        }
    });
}

/// A slider for a setting. It counts while it moves, and is kept when the user lets go.
fn slider(ui: &mut Ui, title: &str, name: &str, key: usize, range: (i64, i64), step: i64, width: f32) {
    let old = get(key);
    let mut v = old;
    let r = ui.add(Slider::new(title, &mut v, range.0..=range.1).step(step).width(width));
    if r.changed {
        undo::begin(name, old);
    }
    let is_set = !r.changed || rt::config_set(key, v).is_ok();
    // One that was refused must not come with the next start.
    if is_set && (r.released || (r.changed && !r.pressed)) {
        rt::settings::store(name, v);
        undo::end(name);
    }
}

/// A setting that is a number.
fn slide(ui: &mut Ui, title: &str, name: &str, key: usize, range: (i64, i64), step: i64, unit: &str) {
    wide_row(ui, title, 180.0, |ui| {
        let style = ui.ctx.theme.body();
        // The widest number, so that the slider does not move while it is used.
        let widest = ui.layout_text(&format!("{}{unit}", range.1), &style, None).size.x;
        let width = (ui.available_width() - widest - 10.0).clamp(80.0, 200.0);
        slider(ui, title, name, key, range, step, width);
        let value = ui.layout_text(&format!("{}{unit}", get(key)), &style, None);
        let (place, ink) = (ui.allocate(vec2(widest, value.size.y.max(20.0))), ui.surface.secondary());
        ui.painter().text(vec2(place.max.x - value.size.x, place.center().y - 0.5 * value.size.y), &value, ink);
    });
}

/// A setting that is one of a few words.
fn choose(ui: &mut Ui, title: &str, name: &str, key: usize, words: &[&str]) {
    let mut now = get(key).clamp(0, words.len() as i64 - 1) as usize;
    row(ui, title, |ui| {
        if ui.add(Segmented::new(&mut now, words).fit()).changed {
            set(name, now as i64);
        }
    });
}

/// One thing of several that a setting holds as bits.
fn switch_bit(ui: &mut Ui, title: &str, name: &str, key: usize, bit: i64) {
    let now = get(key);
    let mut on = now & bit != 0;
    row(ui, title, |ui| {
        if rows::toggle(ui, title, &mut on).changed {
            set(name, now & !bit | if on { bit } else { 0 });
        }
    });
}

/// A setting that is one of many words.
fn choose_long(ui: &mut Ui, title: &str, name: &str, key: usize, words: &[&str]) {
    let mut now = get(key).clamp(0, words.len() as i64 - 1) as usize;
    row(ui, title, |ui| {
        if ui.combo_sized(title, &mut now, words, 170.0) {
            set(name, now as i64);
        }
    });
}

/// When something is on by itself: never or always, or from one time of the day until another one.
fn times(ui: &mut Ui, title: &str, name: &str, key: usize, without: &str, usual: (i64, i64)) {
    let now = get(key);
    let mut on = usize::from(now != 0);
    row(ui, title, |ui| {
        if ui.add(Segmented::new(&mut on, &[without, tr("By the clock")]).fit()).changed {
            set(name, if on == 1 { config::span(usual.0, usual.1) } else { 0 });
        }
    });
    if now == 0 {
        return;
    }
    const STEP: i64 = 30;
    let names: Vec<String> = (0..1440 / STEP).map(|i| format!("{:02}:{:02}", i * STEP / 60, i * STEP % 60)).collect();
    let (from, to) = config::ends(now);
    let (mut a, mut b) = ((from / STEP) as usize, (to / STEP) as usize);
    row(ui, tr("From – until"), |ui| {
        let first = ui.combo_sized(tr("From"), &mut a, &names, 96.0);
        if ui.combo_sized(tr("Until"), &mut b, &names, 96.0) || first {
            set(name, config::span(a as i64 * STEP, b as i64 * STEP));
        }
    });
}

/// The colors of a setting (0xRRGGBB) and one to choose freely. Returns the chosen one.
fn colors(ui: &mut Ui, title: &str, now: Color, samples: &[(&str, u32)], marked: bool) -> Option<Result<usize, i64>> {
    let mut chosen = None;
    for (i, (name, hex)) in samples.iter().enumerate() {
        if swatch(ui, tr(name), Color::hex(*hex), marked && now == Color::hex(*hex)) {
            chosen = Some(Ok(i));
        }
    }
    let mut c = now;
    if ui.add(ColorPicker::new(title, &mut c).hex_field()).changed {
        let [r, g, b] = [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as i64);
        chosen = Some(Err(r << 16 | g << 8 | b));
    }
    chosen
}

/// A round sample of a color.
fn swatch(ui: &mut Ui, name: &str, color: Color, chosen: bool) -> bool {
    let id = ui.name(("swatch", name));
    let r = ui.allocate_response(id, vec2(26.0, 32.0), Sense::Click).tooltip(ui, name);
    ui.focusable(&r);
    let grown = ui.ctx.animate(id, if chosen || r.hovered { 11.0 } else { 9.0 }, Motion::new(0.25, 0.7));
    let (middle, ink) = (r.rect.center(), ui.surface.text());
    let round = |half: f32| Rect::from_center_size(middle, Vec2::splat(2.0 * half));
    ui.painter().fill(round(grown), Corners::Round(grown), color);
    // For a sample that is like the ground.
    let edge = ui.surface.separator();
    ui.painter().stroke(round(grown), Corners::Round(grown), 1.0, edge);
    if chosen {
        ui.painter().stroke(round(grown + 2.5), Corners::Round(grown + 2.5), 1.5, ink);
    }
    ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, r.rect, name).selected(chosen));
    r.clicked
}

/// A fact, which can be selected to copy it.
fn fact(ui: &mut Ui, title: &str, value: &str) {
    let need = ui.layout_text(value, &ui.ctx.theme.body(), None).size.x;
    let need = need.min(ui.available_width());
    wide_row(ui, title, need, |ui| ui.secondary(value));
}

/// Width of the side column, with text of the usual size.
const COLUMN: f32 = 216.0;

/// Whether there is no room for the side column. Large letters need more.
fn is_narrow(ui: &Ui) -> bool {
    kit::is_narrow(ui) || ui.ctx.screen().width() < 50.0 * ui.ctx.theme.body_size
}
/// A page is not wider than this.
const PAGE: f32 = 680.0;

/// Wide enough for the longest title, also with large letters.
fn column_width(ui: &Ui) -> f32 {
    if is_narrow(ui) { 0.0 } else { (COLUMN * (ui.ctx.theme.body_size / 13.0).max(0.95)).min(0.4 * ui.ctx.screen().width()).round() }
}

impl Settings {
    /// Another page is shown from now on.
    fn turned(&mut self) {
        self.startup.leave();
        self.machines.leave();
        self.permissions.leave();
        self.updates.leave();
        self.system.look_again();
        self.undo.look_again();
    }

    fn go(&mut self, ui: &mut Ui, (spot, title): home::Goal) {
        if spot != self.way.now {
            self.way.go(spot);
            self.turned();
        }
        if !self.search.is_empty() {
            self.search.clear();
            ui.ctx.set_focus(None);
        }
        self.hit = 0;
        if let Some(t) = title {
            find::open_for(ui, spot.section, t);
            find::want(ui, tr(t));
        }
        ui.ctx.request_repaint();
    }

    fn step(&mut self, ui: &mut Ui, back: bool) {
        self.way.step(back);
        self.turned();
        self.search.clear();
        ui.ctx.request_repaint();
    }

    /// Something was changed all at once: nothing that was read before counts.
    fn read_again(&mut self, ui: &mut Ui) {
        self.system.read_again(ui.ctx);
        self.startup.leave();
        ui.ctx.request_repaint();
    }

    /// What can be done with a whole page.
    fn menu(&mut self, ui: &mut Ui) {
        let section = self.way.now.section;
        if !backup::can_reset(section) {
            return;
        }
        let usual = backup::is_usual(section, &mut self.system);
        let (mut resets, mut first) = (false, false);
        MenuButton::icon_only(icons::MORE).name(tr("More for this page")).menu_width(250.0).show(ui, |ui| {
            resets = ui.enabled(!usual, |ui| ui.add(MenuItem::new(tr("Reset this page")).icon(icons::UNDO)).clicked);
            // A look is also about the bar and the windows, so there are two ways back.
            first = section == Section::Look && ui.add(MenuItem::new(tr("Back to the first look")).icon(icons::PALETTE)).clicked;
        });
        if resets {
            let before = backup::Backup::now();
            backup::reset(section);
            let (_, _, title, ..) = Section::ALL[find::place(section)];
            self.undo.whole(ui.ctx.time(), tr(title), before);
            self.read_again(ui);
        }
        if first {
            undo::call("Looks");
            looks::first();
        }
    }

    /// The page with its title and, where sections belong together, their tabs.
    fn page(&mut self, ui: &mut Ui) -> Option<home::Goal> {
        let Spot { section, deep } = self.way.now;
        let mut goal = None;
        let (place, _) = place::of(section);
        let own = tr(Section::ALL[find::place(section)].2);
        if section != Section::Home {
            let title = deep.map_or(tr(place.title), tr);
            if rows::title(ui, deep.map(|_| own), title, |ui| self.menu(ui)) {
                goal = Some((Spot { section, deep: None }, None));
            }
        }
        if deep.is_none() && place.sections.len() > 1 {
            let mut now = place.sections.iter().position(|s| *s == section).unwrap_or(0);
            let names: Vec<&str> = place.sections.iter().map(|s| tr(Section::ALL[find::place(*s)].2)).collect();
            if rows::tabs(ui, &mut now, &names) {
                goal = Some((Spot { section: place.sections[now], deep: None }, None));
            }
        }
        match (section, deep) {
            (Section::Home, _) => goal = goal.or(home::page(ui, &mut self.system, &mut self.undo, self.updates.new_version())),
            (Section::Look, None) => self.look.page(ui),
            (Section::Look, Some(which)) => look::deeper(ui, which),
            (Section::Desktop, None) => self.desktop.page(ui),
            (Section::Desktop, _) => desktop::corners(ui),
            (Section::Bar, _) => desktop::bar(ui),
            (Section::Windows, _) => desktop::windows(ui),
            (Section::Startup, _) => self.startup.ui(ui),
            (Section::Machines, _) => self.machines.ui(ui),
            (Section::Permissions, _) => self.permissions.ui(ui),
            (Section::Backup, _) => self.backup.ui(ui),
            (Section::Updates, _) => self.updates.ui(ui),
            (Section::Input, Some(_)) => system::shortcuts(ui),
            _ => self.system.page(ui, section),
        }
        if let Some(title) = rows::opened() {
            goal = Some((Spot { section, deep: Some(title) }, None));
        }
        goal
    }

    /// What was found. A setting that is only on or off can be switched here.
    fn results(&mut self, ui: &mut Ui, found: &[(usize, Option<&'static str>)]) -> Option<home::Goal> {
        rows::title(ui, None, tr("Search results"), |_| {});
        if found.is_empty() {
            let room = Rect::from_min_size(ui.cursor(), vec2(ui.available_width(), 260.0));
            let id = ui.id().with("nothing");
            ui.at(id, room, |ui| kit::empty(ui, icons::SEARCH, tr("Nothing found"), tr("Try another word, such as sound, picture or password."), None));
            return None;
        }
        self.hit = self.hit.min(found.len() - 1);
        let mut goal = std::mem::take(&mut self.entered).then_some(self.hit);
        rows::card(ui, |ui| {
            ui.spacing = 2.0;
            for (i, (at, title)) in found.iter().enumerate() {
                let clicked = ui.keyed(i, |ui| result(ui, Section::ALL[*at].0, *title, i == self.hit)).inner;
                if clicked {
                    goal = Some(i);
                }
            }
        });
        goal.map(|i| find::way_to(Section::ALL[found[i].0].0, found[i].1))
    }

    /// The field in the title bar takes the keys for the results.
    fn seek(&mut self, ui: &mut Ui, width: f32) {
        // Before the field, which only gives the keyboard away then.
        if !self.search.is_empty() && !self.finding && self.wrong.is_none() && ui.ctx.input.take_key(Key::Escape) {
            self.search.clear();
        }
        let r = ui.add(TextField::new(tr("Find a setting"), &mut self.search).search().max_length(60).width(width));
        if std::mem::take(&mut self.seeks) {
            ui.ctx.set_focus(Some(r.id));
        }
        if r.changed {
            self.hit = 0;
        }
        self.entered = r.submitted(ui) && !self.search.trim().is_empty();
        if !r.focused {
            return;
        }
        if ui.ctx.input.take_key(Key::Down) {
            self.hit += 1;
        }
        if ui.ctx.input.take_key(Key::Up) {
            self.hit = self.hit.saturating_sub(1);
        }
    }
}

impl Program for Settings {
    fn setup(&mut self, ctx: &mut Context) {
        self.desktop.pictures(ctx);
        rt::win::timer_set(TICK, 1000);
    }

    fn header(&mut self, ui: &mut Ui) {
        // Before the field takes the arrows.
        for (key, back) in [(Key::Left, true), (Key::Right, false)] {
            if rows::alt(ui, key) && self.way.can(back) {
                self.step(ui, back);
            }
        }
        let narrow = is_narrow(ui);
        // The title bar does not grow with the letters.
        let theme = (ui.ctx.theme.body_size, ui.ctx.theme.control_height);
        (ui.ctx.theme.body_size, ui.ctx.theme.control_height) = (theme.0.min(15.0), theme.1.min(34.0));
        if narrow {
            let all: Vec<_> = place::all().map(|p| p.0).collect();
            let before = all.iter().position(|p| p.sections.contains(&self.way.now.section)).unwrap_or(0);
            let mut now = before;
            kit::pick_section(ui, &mut now, &all.iter().map(|p| (p.icon, tr(p.title))).collect::<Vec<_>>());
            if now != before {
                self.go(ui, (Spot { section: all[now].sections[0], deep: None }, None));
            }
            if ui.add(Button::icon_only(icons::SEARCH).plain()).tooltip(ui, tr("Find a setting")).clicked {
                self.finding = true;
            }
        } else {
            let end = ui.cursor().x + ui.available_width();
            ui.space((column_width(ui) + 12.0 - ui.cursor().x).max(0.0));
            for (icon, name, back) in [(icons::CHEVRON_LEFT, "Back", true), (icons::CHEVRON_RIGHT, "Forward", false)] {
                let can = self.way.can(back);
                if ui.enabled(can, |ui| ui.add(Button::icon_only(icon).plain().small()).tooltip(ui, tr(name)).clicked) {
                    self.step(ui, back);
                }
            }
            let width = (end - ui.cursor().x - 24.0).clamp(80.0, 230.0);
            ui.space(end - ui.cursor().x - width - 12.0);
            self.seek(ui, width);
        }
        (ui.ctx.theme.body_size, ui.ctx.theme.control_height) = theme;
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == abi::ev::SETTINGS_CHANGED && e.code as usize == config::WALLPAPER {
            self.desktop.pictures(ctx);
        }
        if e.kind == abi::ev::FOCUS {
            self.system.look_again();
            self.permissions.leave();
            self.updates.look_again();
        }
        // Only these pages show something that changes by itself.
        e.kind == abi::ev::TIMER && !matches!(self.way.now.section, Section::Network | Section::Time | Section::About)
    }

    fn ui(&mut self, ui: &mut Ui) {
        let narrow = is_narrow(ui);
        if ui.ctx.input.take_shortcut('f') {
            (self.seeks, self.finding) = (!narrow, narrow);
            ui.ctx.request_repaint();
        }
        if ui.ctx.input.take_shortcut('k') {
            self.finding = true;
        }
        let (all, id, width) = (ui.area(), ui.id(), column_width(ui));
        let mut goal = None;
        if width > 0.0 {
            let now = self.way.now.section;
            let chosen = ui.at(id.with("column"), rect(all.min.x, all.min.y, width, all.height()), |ui| {
                Scroll::vertical()
                    .id("column")
                    .show(ui, |ui| ui.padded(Insets { left: 10.0, top: 0.0, right: 10.0, bottom: 8.0 }, |ui| place::column(ui, now)).inner)
            });
            goal = chosen.inner.map(|section| (Spot { section, deep: None }, None));
        }
        let sheet = rect(all.min.x + width, all.min.y, all.width() - width, all.height());
        if !narrow {
            let line = ui.surface.separator();
            ui.painter().fill(rect(sheet.min.x, sheet.min.y, 1.0, sheet.height()), 0.0, line);
        }
        let found = if narrow { Vec::new() } else { find::search(&self.search) };
        let finds = !narrow && !self.search.trim().is_empty();
        let Spot { section, deep } = self.way.now;
        let key = if finds { "found".to_owned() } else { format!("{}/{}", Section::ALL[find::place(section)].1, deep.unwrap_or_default()) };
        rows::on_page(if finds { Section::Home } else { section });
        ui.at(id.with("sheet"), sheet, |ui| {
            ui.clipped(sheet, |ui| {
                find::before_page(ui, &key);
                Scroll::vertical().id(("page", key.as_str())).show(ui, |ui| {
                    let side = if narrow { 16.0 } else { 24.0_f32.max(0.5 * (sheet.width() - PAGE)) };
                    ui.padded(Insets { left: side, top: 20.0, right: side, bottom: 32.0 }, |ui| {
                        ui.spacing = 16.0;
                        find::top(ui);
                        ui.keyed(&key, |ui| {
                            ui.spacing = 16.0;
                            let next = if finds { self.results(ui, &found) } else { self.page(ui) };
                            goal = goal.take().or(next);
                        });
                    });
                });
            });
        });
        if self.finding {
            let pages = Section::ALL.iter().map(|s| PaletteItem::new(tr(s.2)).icon(s.3).keywords(s.4));
            let single = find::ENTRIES.iter().map(|e| {
                let thai = notes::note(e.0, e.1).map_or("", |n| n.thai);
                PaletteItem::new(tr(e.1)).icon(Section::ALL[find::place(e.0)].3).keywords(format!("{} {} {thai}", e.1, e.2))
            });
            let items: Vec<_> = pages.chain(single).collect();
            if let Some(i) = CommandPalette::new(tr("Find a setting")).empty(tr("Nothing found")).show(ui, &mut self.finding, &items) {
                goal = Some(match i.checked_sub(Section::ALL.len()) {
                    None => (Spot { section: Section::ALL[i].0, deep: None }, None),
                    Some(e) => find::way_to(find::ENTRIES[e].0, Some(find::ENTRIES[e].1)),
                });
            }
        }
        if let Some(g) = goal {
            self.go(ui, g);
        }
        if std::mem::take(&mut self.backup.changed) {
            self.read_again(ui);
        }
        self.undo.collect(ui.ctx.time());
        if self.undo.show(ui, sheet) {
            self.read_again(ui);
        }
        if let Some(what) = [
            &mut self.look.wrong,
            &mut self.desktop.wrong,
            &mut self.system.wrong,
            &mut self.startup.wrong,
            &mut self.machines.wrong,
            &mut self.backup.wrong,
            &mut self.permissions.wrong,
            &mut self.updates.wrong,
        ]
        .into_iter()
        .find_map(Option::take)
        {
            self.wrong = Some(what);
        }
        let mut open = self.wrong.is_some();
        if ui.alert(&mut open, tr("That did not work"), self.wrong.as_deref().unwrap_or_default(), &[tr("OK")]).is_some() || !open {
            self.wrong = None;
        }
    }
}

/// A setting or a page that was found, with where it is.
fn result(ui: &mut Ui, section: Section, title: Option<&'static str>, chosen: bool) -> bool {
    use alovira::access::{AccessNode, Role};
    let (place, color) = place::of(section);
    let page = tr(Section::ALL[find::place(section)].2);
    let name = title.map_or(page, tr);
    let id = ui.name("result");
    let width = ui.available_width();
    let control = if title.is_some_and(|t| notes::switched(section, t).is_some()) { 76.0 } else { 24.0 };
    let room = Some((width - 40.0 - control).max(40.0));
    let first = ui.layout_text(name, &ui.ctx.theme.body().max_lines(1), room);
    let where_it_is = match title {
        Some(_) if page != tr(place.title) => format!("{} › {page}", tr(place.title)),
        Some(_) => page.to_owned(),
        None => tr("Page").to_owned(),
    };
    let second = ui.layout_text(&where_it_is, &ui.ctx.theme.caption().max_lines(1), room);
    let words = first.size.y + second.size.y + 1.0;
    let r = ui.allocate_response(id, vec2(width, words + 14.0), Sense::Click);
    ui.focusable(&r);
    let back = r.rect.expand2(vec2(8.0, 0.0));
    let round = ui.ctx.theme.corners(9.0, back.size());
    let (ink, quiet, faint) = (ui.surface.text(), ui.surface.secondary(), ui.surface.tertiary());
    if chosen || r.hovered {
        let fill = if chosen { ui.ctx.theme.accent.alpha(0.16) } else { ui.surface.fill() };
        ui.painter().fill(back, round, fill);
    }
    let y = r.rect.center().y;
    rows::badge(ui, vec2(r.rect.min.x + 14.0, y), 28.0, place.icon, color);
    let at = vec2(r.rect.min.x + 40.0, y - 0.5 * words);
    ui.painter().text(at, &first, ink);
    ui.painter().text(vec2(at.x, at.y + first.size.y + 1.0), &second, quiet);
    ui.focus_ring(id, back, round);
    ui.describe(|| AccessNode::new(id, Role::Button, r.rect, name).value(where_it_is).selected(chosen));
    match title.filter(|t| notes::switched(section, t).is_some()) {
        Some(t) => {
            ui.at(id.with("switch"), rect(r.rect.max.x - 60.0, y - 0.5 * 31.0, 60.0, 31.0), |ui| home::switch_of(ui, section, t));
        }
        None => ui.painter().icon(vec2(r.rect.max.x - 8.0, y), 15.0, icons::CHEVRON_RIGHT, faint),
    }
    r.clicked
}

pub fn main() {
    let app = App::new("Settings").size(900.0, 620.0);
    let place = rt::args().first().and_then(|a| Section::named(a)).unwrap_or(0);
    app.run_program(Settings {
        way: Way::new(Section::ALL[place].0),
        finding: false,
        search: String::new(),
        hit: 0,
        seeks: false,
        entered: false,
        wrong: None,
        undo: undo::Undo::default(),
        look: look::Look::new(),
        desktop: desktop::Desktop::default(),
        system: system::System::new(),
        startup: startup::Page::default(),
        machines: machines::Page::default(),
        permissions: permissions::Page::default(),
        backup: backup::Page::default(),
        updates: updates::Page::default(),
    });
}
