//! Settings: what the user can make of the system. A section can be given as an argument
//! (`settings network`).

mod about;
mod account;
mod backup;
mod desktop;
mod find;
mod look;
mod looks;
mod machines;
mod permissions;
mod startup;
mod system;

use abi::config;
use alovira::prelude::*;
use alovira::{Key, icons, kit};
use find::{row, wide_row};

const TICK: u32 = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Section {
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
    About,
}

impl Section {
    /// What it is called on the command line, its title, its icon, and words to find it by.
    const ALL: [(Self, &str, &str, Icon, &str); 18] = [
        (
            Self::Look,
            "look",
            "Appearance",
            icons::PALETTE,
            "theme dark light evening accent color material glass round font text size contrast motion bounce animation effects save looks",
        ),
        (Self::Desktop, "desktop", "Desktop", icons::PHOTO, "wallpaper picture color fit slides darker clock files icons corners"),
        (Self::Bar, "bar", "Bar", icons::PICTURE_IN_PICTURE, "taskbar top bottom hide size centered names seconds date battery"),
        (Self::Windows, "windows", "Windows", icons::MAXIMIZE, "buttons left right shadow glass snap focus pointer"),
        (Self::Display, "display", "Display", icons::DISPLAY, "resolution screen size brightness night light warm"),
        (Self::Sound, "sound", "Sound", icons::SPEAKER, "volume music startup events"),
        (Self::Notifications, "notifications", "Notifications", icons::BELL, "do not disturb seconds corner place sound"),
        (Self::Network, "network", "Network", icons::ETHERNET, "address ip dns gateway"),
        (Self::Time, "time", "Time and language", icons::CLOCK, "time zone 12 hour era thai english"),
        (Self::Input, "mouse", "Mouse and keys", icons::MOUSE, "keyboard pointer speed size left handed wheel scroll natural layout thai repeat delay"),
        (Self::Account, "accounts", "Account and lock", icons::USER, "password lock screen minutes message picture name avatar"),
        (Self::Startup, "startup", "Startup", icons::POWER, "start boot login programs autostart"),
        (Self::Storage, "storage", "Storage", icons::DRIVE, "disk space volumes"),
        (Self::Programs, "apps", "Default apps", icons::APPS, "open files with"),
        (Self::Machines, "machines", "Other machines", icons::LAPTOP, "peer pair send files share folder remote computers nearby"),
        (
            Self::Permissions,
            "permissions",
            "Program permissions",
            icons::SHIELD,
            "security privacy allow ask programs screen picture power close notifications",
        ),
        (Self::Backup, "backup", "Save and restore", icons::SAVE, "export import file backup move reset"),
        (Self::About, "about", "About", icons::INFO, "version processor memory uptime restart shut down recovery power"),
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
    section: usize,
    /// The panel with a search field is open.
    finding: bool,
    /// What is in the search field of the side column, which of the results is meant, and whether
    /// the field gets the keyboard.
    search: String,
    hit: usize,
    seeks: bool,
    /// The question before a page is reset.
    resets: bool,
    wrong: Option<String>,
    look: look::Look,
    desktop: desktop::Desktop,
    system: system::System,
    startup: startup::Page,
    machines: machines::Page,
    permissions: permissions::Page,
    backup: backup::Page,
}

/// Changes a setting and keeps it.
fn set(name: &str, value: i64) {
    if let Err(e) = rt::settings::set(name, value) {
        rt::println!("settings: cannot set {name} to {value}: {}", abi::err::name(e));
    }
}

fn get(key: usize) -> i64 {
    rt::config_get(key)
}

/// A setting that is on or off.
fn switch(ui: &mut Ui, title: &str, name: &str, key: usize) {
    let mut on = get(key) != 0;
    row(ui, title, |ui| {
        if ui.add(Toggle::new(title, &mut on).hide_label()).changed {
            set(name, i64::from(on));
        }
    });
}

/// A setting that is a number. It is kept when the user lets go.
fn slide(ui: &mut Ui, title: &str, name: &str, key: usize, range: (i64, i64), step: i64, unit: &str) {
    let mut v = get(key);
    wide_row(ui, title, 180.0, |ui| {
        let width = (ui.available_width() - 70.0).clamp(80.0, 200.0);
        let r = ui.add(Slider::new(title, &mut v, range.0..=range.1).step(step).width(width));
        let is_set = !r.changed || rt::config_set(key, v).is_ok();
        // One that was refused must not come with the next start.
        if is_set && (r.released || (r.changed && !r.pressed)) {
            rt::settings::store(name, v);
        }
        let value = ui.layout_text(&format!("{v}{unit}"), &ui.ctx.theme.body(), None);
        let (place, ink) = (ui.allocate(vec2(52.0, value.size.y.max(20.0))), ui.surface.secondary());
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
        if ui.add(Toggle::new(title, &mut on).hide_label()).changed {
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
    if chosen {
        ui.painter().stroke(round(grown + 2.5), Corners::Round(grown + 2.5), 1.5, ink);
    }
    ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, r.rect, name).selected(chosen));
    r.clicked
}

/// A fact, which can be selected to copy it.
fn fact(ui: &mut Ui, title: &str, value: &str) {
    let need = ui.layout_text(value, &ui.ctx.theme.body(), None).size.x;
    wide_row(ui, title, need, |ui| ui.secondary(value));
}

impl Settings {
    /// Another page is shown from now on.
    fn turned(&mut self) {
        self.resets = false;
        self.startup.leave();
        self.machines.leave();
        self.permissions.leave();
        self.system.look_again();
    }
}

impl Program for Settings {
    fn setup(&mut self, ctx: &mut Context) {
        self.desktop.pictures(ctx);
        rt::win::timer_set(TICK, 1000);
    }

    fn header(&mut self, ui: &mut Ui) {
        let before = self.section;
        kit::sections_menu(ui, &mut self.section, &rows());
        if self.section != before {
            self.turned();
        }
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind == abi::ev::SETTINGS_CHANGED && e.code as usize == config::WALLPAPER {
            self.desktop.pictures(ctx);
        }
        if e.kind == abi::ev::FOCUS {
            self.system.look_again();
            self.permissions.leave();
        }
        // Only these pages show something that changes by itself.
        e.kind == abi::ev::TIMER && !matches!(Section::ALL[self.section].0, Section::Network | Section::Time | Section::About)
    }

    fn ui(&mut self, ui: &mut Ui) {
        if ui.ctx.input.take_shortcut('f') {
            (self.seeks, self.finding) = (!kit::is_narrow(ui), kit::is_narrow(ui));
        }
        if ui.ctx.input.take_shortcut('k') {
            self.finding = true;
        }
        let before = self.section;
        let mut section = self.section;
        let mut goal = None;
        let found = find::search(&self.search);
        let shown = self.section;
        // The parts of the program are taken apart: the side column needs some, the page the rest.
        let (search, hit, seeks, finding) = (&mut self.search, &mut self.hit, &mut self.seeks, &mut self.finding);
        let (look, desk, system, startup) = (&mut self.look, &mut self.desktop, &mut self.system, &mut self.startup);
        let (machines, backup, resets) = (&mut self.machines, &mut self.backup, &mut self.resets);
        let (look, desk, system, startup, backup, resets) =
            (&mut self.look, &mut self.desktop, &mut self.system, &mut self.startup, &mut self.backup, &mut self.resets);
        let permissions = &mut self.permissions;
        kit::beside(
            ui,
            |ui| goal = side(ui, &mut section, &found, search, hit, seeks),
            0.0,
            |_| {},
            |ui| {
                let (which, key, title, ..) = Section::ALL[shown];
                find::before_page(ui, key);
                kit::page(ui, key, tr(title), |ui| {
                    find::top(ui);
                    // A wide window has a field for it in the side column.
                    if kit::is_narrow(ui) && ui.add(Button::new(tr("Find a setting")).icon(icons::SEARCH).small()).clicked {
                        *finding = true;
                    }
                    match which {
                        Section::Look => look.page(ui),
                        Section::Desktop => desk.page(ui),
                        Section::Bar => desktop::bar(ui),
                        Section::Windows => desktop::windows(ui),
                        Section::Startup => startup.ui(ui),
                        Section::Machines => machines.ui(ui),
                        Section::Permissions => permissions.ui(ui),
                        Section::Backup => backup.ui(ui),
                        _ => system.page(ui, which),
                    }
                    backup::reset_button(ui, which, system, resets);
                });
            },
        );
        if self.finding {
            let pages = Section::ALL.iter().map(|s| PaletteItem::new(tr(s.2)).icon(s.3).keywords(s.4));
            let single = find::ENTRIES.iter().map(|e| PaletteItem::new(tr(e.1)).icon(Section::ALL[find::place(e.0)].3).keywords(format!("{} {}", e.1, e.2)));
            let items: Vec<_> = pages.chain(single).collect();
            if let Some(i) = CommandPalette::new(tr("Find a setting")).empty(tr("Nothing found")).show(ui, &mut self.finding, &items) {
                goal = Some(match i.checked_sub(Section::ALL.len()) {
                    None => (i, None),
                    Some(e) => (find::place(find::ENTRIES[e].0), Some(find::ENTRIES[e].1)),
                });
            }
        }
        if let Some((place, title)) = goal {
            section = place;
            if let Some(t) = title {
                find::want(ui, tr(t));
            }
        }
        if section != before {
            self.section = section;
            self.turned();
            ui.ctx.request_repaint();
        }
        if std::mem::take(&mut self.backup.changed) {
            self.system.read_again(ui.ctx);
            self.startup.leave();
        }
        if let Some(what) = [
            &mut self.look.wrong,
            &mut self.desktop.wrong,
            &mut self.system.wrong,
            &mut self.startup.wrong,
            &mut self.machines.wrong,
            &mut self.backup.wrong,
            &mut self.permissions.wrong,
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

/// The side column: a field to search in, and the pages or what was found. Returns where to go.
fn side(
    ui: &mut Ui,
    section: &mut usize,
    found: &[(usize, Option<&'static str>)],
    search: &mut String,
    hit: &mut usize,
    seeks: &mut bool,
) -> Option<(usize, Option<&'static str>)> {
    let width = ui.available_width();
    let r = ui.add(TextField::new(tr("Find a setting"), search).search().max_length(60).width(width));
    if std::mem::take(seeks) {
        ui.ctx.set_focus(Some(r.id));
    }
    if r.changed {
        *hit = 0;
    }
    if search.trim().is_empty() {
        ui.nav_list(section, &rows());
        return None;
    }
    if found.is_empty() {
        ui.padded(10.0, |ui| ui.secondary(tr("Nothing found")));
        return None;
    }
    let mut go = r.submitted(ui).then_some((*hit).min(found.len() - 1));
    if r.focused {
        if ui.ctx.input.take_key(Key::Down) {
            *hit = (*hit + 1).min(found.len() - 1);
        }
        if ui.ctx.input.take_key(Key::Up) {
            *hit = hit.saturating_sub(1);
        }
    }
    for (i, (place, title)) in found.iter().enumerate() {
        let (_, _, page, icon, _) = Section::ALL[*place];
        ui.keyed(i, |ui| {
            if result(ui, icon, tr(title.unwrap_or(page)), title.map(|_| tr(page)), i == *hit) {
                go = Some(i);
            }
        });
    }
    let i = go?;
    *hit = i;
    Some(found[i])
}

/// A setting that was found, with the page it is on.
fn result(ui: &mut Ui, icon: Icon, title: &str, page: Option<&str>, chosen: bool) -> bool {
    let (width, id) = (ui.available_width(), ui.id().with("result"));
    let r = ui.allocate_response(id, vec2(width, if page.is_some() { 46.0 } else { 38.0 }), Sense::Click);
    ui.focusable(&r);
    let (place, corners) = (r.rect, ui.ctx.theme.corners(10.0, r.rect.size()));
    let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
    if chosen || r.hovered {
        let fill = if chosen { ui.surface.strong_fill() } else { ui.surface.fill() };
        ui.painter().fill(place, corners, fill);
    }
    ui.painter().icon(vec2(place.min.x + 20.0, place.center().y), 16.0, icon, ink);
    let room = Some((width - 46.0).max(20.0));
    let name = ui.layout_text(title, &ui.ctx.theme.body().max_lines(1), room);
    let below = page.map(|p| ui.layout_text(p, &ui.ctx.theme.caption().max_lines(1), room));
    let height = name.size.y + below.as_ref().map_or(0.0, |b| b.size.y);
    let top = place.center().y - 0.5 * height;
    ui.painter().text(vec2(place.min.x + 38.0, top), &name, ink);
    if let Some(b) = below {
        ui.painter().text(vec2(place.min.x + 38.0, top + name.size.y), &b, quiet);
    }
    ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, place, title).selected(chosen));
    r.clicked
}

fn rows() -> Vec<(Icon, &'static str)> {
    Section::ALL.iter().map(|s| (s.3, tr(s.2))).collect()
}

pub fn main() {
    let app = App::new("Settings").size(900.0, 620.0);
    let section = rt::args().first().and_then(|a| Section::named(a)).unwrap_or(0);
    app.run_program(Settings {
        section,
        finding: false,
        search: String::new(),
        hit: 0,
        seeks: false,
        resets: false,
        wrong: None,
        look: look::Look::new(),
        desktop: desktop::Desktop::default(),
        system: system::System::new(),
        startup: startup::Page::default(),
        machines: machines::Page::default(),
        permissions: permissions::Page::default(),
        backup: backup::Page::default(),
    });
}
