//! The machine: display, sound, network, time, input, the account, storage, programs and power.

use abi::config;
use alovira::prelude::*;
use alovira::{Ringing, files, icons, is_thai, programs, sound};

use crate::about;
use crate::account::{MESSAGE, Person};
use crate::find::group;
use crate::rows::{self, Row};
use crate::space::{self, Space};
use crate::{Section, backup, choose, choose_long, fact, get, mini, row, set, slide, switch, switch_bit, times, undo, wide_row};

const TIMEZONES: [(i64, &str); 24] = [
    (-600, "Honolulu"),
    (-480, "Los Angeles, Vancouver"),
    (-360, "Mexico City, Chicago"),
    (-300, "New York, Toronto"),
    (-180, "São Paulo, Buenos Aires"),
    (0, "London, Lisbon, UTC"),
    (60, "Paris, Berlin, Rome"),
    (120, "Athens, Cairo, Helsinki"),
    (180, "Moscow, Istanbul, Riyadh"),
    (240, "Dubai"),
    (300, "Karachi, Tashkent"),
    (330, "New Delhi, Mumbai"),
    (345, "Kathmandu"),
    (360, "Dhaka, Almaty"),
    (390, "Yangon"),
    (420, "Bangkok, Hanoi, Jakarta"),
    (480, "Singapore, Beijing, Perth"),
    (540, "Tokyo, Seoul"),
    (570, "Adelaide, Darwin"),
    (600, "Sydney, Melbourne"),
    (660, "Nouméa"),
    (720, "Auckland, Fiji"),
    (780, "Nukuʻalofa"),
    (840, "Kiritimati"),
];

/// Offered display sizes. Widths are multiples of 8 (the Bochs/QEMU standard VGA refuses others,
/// so 1360 rather than 1366).
const RESOLUTIONS: [(u32, u32); 10] =
    [(1024, 768), (1280, 720), (1280, 800), (1360, 768), (1440, 900), (1600, 900), (1680, 1050), (1920, 1080), (1920, 1200), (2560, 1440)];
const RECOMMENDED: (u32, u32) = (1600, 900);

/// What a screen is called, by its output.
fn screen_name(output: u32) -> String {
    format!("{} {}", tr("Screen"), output + 1)
}

/// The value of `config::SCREEN_ORDER` after the screen at a place went one to the left.
fn moved_left(mut outputs: Vec<u32>, place: usize) -> i64 {
    outputs.swap(place - 1, place);
    outputs.iter().enumerate().fold(0, |all, (i, o)| all | i64::from(o + 1) << (4 * i))
}

/// Which screen is the main one, and how they stand. `screens` go from left to right.
fn arrange(ui: &mut Ui, screens: &[abi::ScreenPlace]) {
    ui.secondary(tr("From left to right. The bar is on the main screen."));
    for (i, s) in screens.iter().enumerate() {
        let title = format!("{}  ·  {} × {}", screen_name(s.output), s.rect.w, s.rect.h);
        ui.keyed(("screen", s.output), |ui| {
            wide_row(ui, &title, 260.0, |ui| {
                if ui.enabled(i > 0, |ui| ui.add(Button::new(tr("Move left")).small()).clicked) {
                    set("screen_order", moved_left(screens.iter().map(|s| s.output).collect(), i));
                }
                let name = if s.main == 1 { tr("Main screen") } else { tr("Make it the main screen") };
                if ui.enabled(s.main == 0, |ui| ui.add(Button::new(name).small()).clicked) {
                    set("screen_main", i64::from(s.output));
                }
            })
        });
    }
}

/// The screens as they stand, each with its share of the room and with the light that it has now.
/// Returns the one that was clicked.
fn picture(ui: &mut Ui, screens: &[abi::ScreenPlace], shown: usize) -> Option<usize> {
    const MOST: Vec2 = vec2(420.0, 150.0);
    let mut chosen = None;
    let whole = screens.iter().map(|s| rect(s.rect.x as f32, s.rect.y as f32, s.rect.w as f32, s.rect.h as f32)).reduce(Rect::union)?;
    let gaps = 10.0 * (screens.len() - 1) as f32;
    let k = ((MOST.x.min(ui.available_width()) - gaps) / whole.width().max(1.0)).min(MOST.y / whole.height().max(1.0));
    let r = ui.allocate(vec2(ui.available_width(), (whole.height() * k).round() + 12.0));
    let mut from = r.center().x - 0.5 * (whole.width() * k + gaps);
    let warm = config::NIGHT_LIGHT;
    // What a night light takes away from white, a little stronger than it is, to be seen here.
    let warm = Color::hex(0xff8a1e).alpha(0.0034 * get(warm) as f32);
    let dim = Color::BLACK.alpha(0.9 * (1.0 - get(config::BRIGHTNESS) as f32 / 100.0));
    for (i, s) in screens.iter().enumerate() {
        let at = rect(from, r.min.y + 6.0 + (s.rect.y as f32 - whole.min.y) * k, s.rect.w as f32 * k, s.rect.h as f32 * k);
        from = at.max.x + 10.0;
        let id = ui.name(("screen picture", s.output));
        let name = format!("{}  ·  {} × {}", screen_name(s.output), s.rect.w, s.rect.h);
        let round = ui.ctx.theme.corners(at.width().sqrt() * 0.62, at.size());
        if s.main == 1 {
            mini::desk(ui, at, &get);
        } else {
            // The bar is only on the main one.
            mini::desk(ui, at, &mini::with(&[(config::BAR_HIDES, 1), (config::BAR_SHOWS, 0)]));
        }
        ui.painter().fill(at, round, warm);
        ui.painter().fill(at, round, dim);
        if screens.len() > 1 {
            let p = ui.interact(id, at, Sense::Click);
            ui.focusable(&p);
            let accent = ui.ctx.theme.accent;
            if i == shown {
                ui.painter().stroke(at.expand(3.5), round, 2.0, accent);
            }
            ui.focus_ring(id, at, round);
            if p.clicked {
                chosen = Some(i);
            }
        }
        let role = if screens.len() > 1 { alovira::access::Role::Button } else { alovira::access::Role::Image };
        ui.describe(|| alovira::access::AccessNode::new(id, role, at, name));
    }
    chosen
}

/// Minutes until the screen locks.
const LOCK_AFTER: [i64; 7] = [0, 1, 5, 10, 15, 30, 60];

/// The space of a volume.
struct Volume {
    /// Where it is in the tree of files, and what kind of file system it has.
    place: String,
    kind: String,
    /// Used and all of it, in bytes, where the file system can tell.
    space: Option<(u64, u64)>,
}

/// The programs for files: which are installed, and what was chosen for each of [`files::KINDS`].
struct Openers {
    installed: Vec<&'static str>,
    chosen: Vec<Option<String>>,
}

impl Openers {
    fn read() -> Self {
        let mut installed: Vec<_> = files::KINDS.iter().flat_map(|k| k.1).copied().collect();
        installed.sort_unstable();
        installed.dedup();
        installed.retain(|p| alovira::apps::is_installed(p));
        Self { installed, chosen: files::KINDS.iter().map(|k| rt::settings::get_str(&format!("default.{}", k.0))).collect() }
    }
}

#[derive(Default)]
pub struct System {
    volumes: Option<Vec<Volume>>,
    /// What the files of the user are, while the page with the disks shows.
    files: Option<Space>,
    pub person: Person,
    old: String,
    new: String,
    again: String,
    /// What became of the new password, and whether that is good.
    password: Option<(String, bool)>,
    /// What the lock screen says.
    message: Option<String>,
    leaving: Option<bool>,
    ringing: Option<Ringing>,
    openers: Option<Openers>,
    /// The output whose resolution is shown.
    output: u32,
    pub wrong: Option<String>,
}

impl System {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets what was read from files that something else has written.
    pub fn read_again(&mut self, ctx: &mut Context) {
        self.message = None;
        self.person.forget(ctx);
        self.look_again();
    }

    /// Programs may have come or gone.
    pub fn look_again(&mut self) {
        self.openers = None;
    }

    /// Used and all of the volume that has less than a tenth left.
    pub fn fullest(&mut self) -> Option<(u64, u64)> {
        let all = self.volumes.get_or_insert_with(volumes).iter().filter_map(|v| v.space);
        all.filter(|(used, all)| *all > 0 && used / 9 > all / 10).max_by_key(|(used, all)| used * 1000 / all)
    }

    fn openers(&mut self) -> &mut Openers {
        self.openers.get_or_insert_with(Openers::read)
    }

    /// Whether nobody has chosen another program for a kind of file.
    pub fn has_first_openers(&mut self) -> bool {
        self.openers().chosen.iter().zip(files::KINDS).all(|(chosen, (_, all))| backup::is_first(all, chosen.as_deref()))
    }

    pub fn page(&mut self, ui: &mut Ui, section: Section) {
        match section {
            Section::Display => self.display(ui),
            Section::Sound => self.sound(ui),
            Section::Notifications => notifications(ui),
            Section::Network => network(ui),
            Section::Time => time(ui),
            Section::Input => input(ui),
            Section::Account => self.account(ui),
            Section::Storage => self.storage(ui),
            Section::Programs => programs_for_files(ui, self.openers()),
            _ => self.about(ui),
        }
    }

    fn display(&mut self, ui: &mut Ui) {
        // From left to right.
        let mut screens = rt::win::screens();
        screens.sort_by_key(|s| s.rect.x);
        let place = screens.iter().position(|s| s.output == self.output).or(screens.iter().position(|s| s.main == 1)).unwrap_or(0);
        let Some(screen) = screens.get(place) else { return };
        let (output, now) = (screen.output, (screen.rect.w as u32, screen.rect.h as u32));
        rows::card(ui, |ui| {
            if let Some(i) = picture(ui, &screens, place) {
                self.output = screens[i].output;
            }
            slide(ui, tr("Brightness"), "brightness", config::BRIGHTNESS, (30, 100), 5, "%");
            slide(ui, tr("Warm colors"), "night_light", config::NIGHT_LIGHT, (0, 100), 5, "%");
            times(ui, tr("Warm colors are on"), "night_times", config::NIGHT_TIMES, tr("Always"), (20 * 60, 6 * 60));
        });
        if screens.len() > 1 {
            rows::section(ui, tr("Screens"), |ui| arrange(ui, &screens));
        }
        // The framebuffer of the firmware has one size.
        let fixed = rt::win::screen_info().flags & 2 != 0;
        let mut sizes = if fixed { Vec::new() } else { RESOLUTIONS.to_vec() };
        if !sizes.contains(&now) {
            sizes.insert(0, now);
        }
        let title = if screens.len() > 1 { screen_name(output) } else { tr("Screen").to_owned() };
        rows::section(ui, &title, |ui| {
            let names: Vec<String> = sizes
                .iter()
                .map(|s| format!("{} × {}{}", s.0, s.1, if *s == RECOMMENDED { format!("  ·  {}", tr("Recommended")) } else { String::new() }))
                .collect();
            let before = sizes.iter().position(|s| *s == now).unwrap_or(0);
            let mut chosen = before;
            wide_row(ui, tr("Resolution"), 230.0, |ui| ui.enabled(!fixed, |ui| ui.combo_sized(tr("Resolution"), &mut chosen, &names, 230.0)));
            if fixed {
                ui.caption(tr("This screen has only one size: Ochre has no driver for the graphics card and uses what the firmware set up."));
            }
            if chosen != before {
                self.resize(output, now, sizes[chosen]);
            }
        });
        rows::card(ui, |ui| {
            rows::fold(ui, "Advanced", tr("How programs draw."), "", |ui| {
                switch(ui, tr("Draw on the 3D graphics card"), "draw_on_card", config::DRAW_ON_CARD);
            })
        });
    }

    fn resize(&mut self, output: u32, now: (u32, u32), size: (u32, u32)) {
        let value = config::screen_size(output, size.0, size.1);
        let name = if output == 0 { "resolution".to_owned() } else { format!("screen_size_{output}") };
        match rt::config_set(config::SCREEN_SIZE, value) {
            Ok(()) => {
                rt::settings::store(&name, value);
                undo::note(&name, config::screen_size(output, now.0, now.1));
            }
            Err(_) => {
                let what = tr("This display cannot use {size}.").replace("{size}", &format!("{} × {}", size.0, size.1));
                self.wrong = Some(format!("{what} {}", tr("Choose another size.")));
            }
        }
    }

    fn sound(&mut self, ui: &mut Ui) {
        let device = rt::audio::info();
        if device.present == 0 {
            Banner::warning(tr("No audio device found")).text(tr("Ochre plays through Intel HDA, AC'97 and virtio sound cards.")).show(ui);
        }
        rows::card(ui, |ui| {
            slide(ui, tr("Volume"), "volume", config::VOLUME, (0, 100), 1, "%");
            wide_row(ui, tr("Listen"), 270.0, |ui| {
                for (name, file) in [("Start", "startup"), ("End", "shutdown"), ("Done", "done"), ("Alarm", "alarm")] {
                    if ui.add(Button::new(tr(name)).small()).clicked {
                        if file == "alarm" {
                            self.ringing = if self.ringing.is_some() { None } else { Some(Ringing::start(file)) };
                        } else {
                            sound::listen(file);
                        }
                    }
                }
            });
            if device.present != 0 {
                fact(ui, tr("Sound card"), &format!("{} · {} Hz · {} ch", word(&device.driver), device.rate, device.channels));
            }
        });
        rows::section(ui, tr("When something happens"), |ui| {
            use config::heard;
            switch(ui, tr("Music when Ochre starts"), "startup_sound", config::STARTUP_SOUND);
            switch(ui, tr("Sounds of the system"), "sounds", config::SOUNDS);
            if get(config::SOUNDS) == 0 {
                return;
            }
            let events = [
                ("Notifications", heard::NOTIFICATION),
                ("Locking and unlocking", heard::LOCK),
                ("Errors", heard::ERROR),
                ("Change of the volume", heard::VOLUME),
                ("Screenshots", heard::CAMERA),
                ("Emptying the trash", heard::TRASH),
            ];
            let on = events.iter().filter(|e| get(config::SOUND_EVENTS) & e.1 != 0).count();
            rows::fold(ui, "Which ones", "", &format!("{on} / {}", events.len()), |ui| {
                for (title, bit) in events {
                    switch_bit(ui, tr(title), "sound_events", config::SOUND_EVENTS, bit);
                }
            });
        });
    }

    fn account(&mut self, ui: &mut Ui) {
        let uid = rt::user::uid();
        let name = rt::user::name_of(uid).unwrap_or_else(|_| "ochre".into());
        self.person.ui(ui, &name, if uid == 0 { tr("Administrator (root)") } else { tr("Administrator: admin asks for your password") });
        if let Some(e) = self.person.wrong.take() {
            self.wrong = Some(e);
        }
        rows::card(ui, |ui| {
            rows::fold(ui, "Password", tr("It unlocks the screen and is asked for before changes to the system."), tr("Change…"), |ui| {
                let mut go = false;
                // Above the fields: below them it would be outside of a small window.
                if let Some((text, good)) = &self.password {
                    let b = if *good { Banner::success(text.as_str()) } else { Banner::error(text.as_str()) };
                    b.show(ui);
                }
                let width = ui.available_width().min(340.0);
                for (hint, text) in [("Current password", &mut self.old), ("New password", &mut self.new), ("New password again", &mut self.again)] {
                    let r = ui.add(TextField::new(tr(hint), text).password().max_length(abi::user::MAX_PASSWORD).width(width));
                    go |= r.submitted(ui);
                }
                ui.caption(tr("Leave the new password empty to remove it. The current one is empty if none is set."));
                go |= ui.prominent_button(tr("Change password")).clicked;
                if go {
                    self.change_password();
                }
                ui.space(4.0);
            });
        });
        rows::section(ui, tr("Lock screen"), |ui| {
            let minutes = |m: i64| if m == 0 { tr("Never").to_owned() } else { format!("{m} {}", tr("min")) };
            let mut all = LOCK_AFTER.to_vec();
            let set_now = get(config::LOCK_AFTER);
            if !all.contains(&set_now) {
                all.push(set_now);
            }
            let names: Vec<_> = all.iter().map(|m| minutes(*m)).collect();
            let mut now = all.iter().position(|m| *m == set_now).unwrap_or(0);
            row(ui, tr("Lock after"), |ui| {
                if ui.combo_sized(tr("Lock after"), &mut now, &names, 140.0) {
                    set("lock_after", all[now]);
                }
            });
            choose(ui, tr("Picture"), "lock_look", config::LOCK_LOOK, &[tr("Out of focus"), tr("Sharp")]);
            let message = self.message.get_or_insert_with(|| std::fs::read_to_string(MESSAGE).unwrap_or_default());
            let r = wide_row(ui, tr("A message for everybody who sees it"), 260.0, |ui| {
                let width = ui.available_width().clamp(200.0, 320.0);
                ui.add(TextField::new(tr("Whom to call, for example"), message).max_length(200).width(width))
            });
            if r.changed
                && let Err(e) = std::fs::create_dir_all("/home/.desktop").and_then(|()| std::fs::write(MESSAGE, message))
            {
                self.wrong = Some(format!("{}: {e}", tr("Cannot keep it")));
            }
            Row::new(tr("Lock now")).help(tr("Windows key + L does the same.")).show(ui, |ui| {
                if ui.add(Button::new(tr("Lock")).icon(icons::LOCK).small()).clicked {
                    rt::win::lock_screen();
                }
            });
        });
        rows::section(ui, tr("Clipboard"), |ui| {
            choose_long(ui, tr("List of what was copied"), "clip_history", config::CLIP_HISTORY, &[tr("Off"), tr("On"), tr("Until the screen locks")]);
            ui.caption(tr("Win+V shows it. It is only in memory, never on the disk, and passwords are left out."));
        });
    }

    fn change_password(&mut self) {
        let (old, new, again) = (std::mem::take(&mut self.old), std::mem::take(&mut self.new), std::mem::take(&mut self.again));
        let (text, good): (String, bool) = if new != again {
            (tr("The new passwords are not the same.").into(), false)
        } else {
            match rt::user::change_password(&old, &new) {
                Ok(()) => {
                    undo::done("password", !new.is_empty());
                    (tr(if new.is_empty() { "Password removed." } else { "Password changed." }).into(), true)
                }
                Err(e) if e == -abi::err::EPERM || e == -abi::err::EACCES => (tr("The current password is not right.").into(), false),
                Err(e) => (format!("{}: {}", tr("Cannot change the password"), abi::err::name(e)), false),
            }
        };
        rt::println!("settings: password: {text}");
        self.password = Some((text, good));
    }

    fn storage(&mut self, ui: &mut Ui) {
        group(ui, tr("Space on the disks"));
        let all = self.volumes.get_or_insert_with(volumes);
        let files = self.files.get_or_insert_with(|| Space::of("/home"));
        if !files.is_done() {
            files.go_on();
            ui.ctx.request_repaint();
        }
        // The files of the user are on the volume of the system if there is no other one.
        let own = if all.iter().any(|v| v.place == "/home") { "/home" } else { "/" };
        for v in all.iter() {
            let Some((used, whole)) = v.space else { continue };
            let title = match v.place.as_str() {
                "/" => tr("System").to_owned(),
                "/home" => tr("Your files").to_owned(),
                p if p.starts_with("/usb") => tr("USB drive").to_owned(),
                p => p.trim_start_matches('/').to_owned(),
            };
            rows::card(ui, |ui| {
                let free = files::size(whole.saturating_sub(used));
                let help = format!("{} {} {}  ·  {}  ({})", files::size(used), tr("used of"), files::size(whole), v.place, v.kind);
                Row::new(&title).help(&help).show(ui, |ui| ui.strong(format!("{free} {}", tr("free"))));
                if v.place != own {
                    space::bar(ui, &[(Color::hex(0x6f675f), used)], whole);
                    ui.space(4.0);
                    return;
                }
                let mut parts: Vec<(&str, Color, u64)> = space::KINDS.iter().zip(files.sums).map(|(k, n)| (tr(k.0), Color::hex(k.1), n)).collect();
                // What is there without being a file of the user, such as the lists of the file system.
                parts.push((tr("The system itself"), Color::hex(0x5d5750), used.saturating_sub(files.all())));
                space::bar(ui, &parts.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>(), whole);
                parts.retain(|p| p.2 > 0);
                ui.flow(parts.len(), |ui, i| legend(ui, parts[i].0, parts[i].1, parts[i].2));
                ui.space(4.0);
            });
        }
        let rest: Vec<&Volume> = all.iter().filter(|v| v.space.is_none()).collect();
        let (mut again, mut disks) = (false, false);
        rows::card(ui, |ui| {
            Row::new(tr("Disks")).help(tr("Divide, format and check them.")).show(ui, |ui| {
                again = ui.add(Button::icon_only(icons::REFRESH).plain().small()).tooltip(ui, tr("Look again")).clicked;
                disks = ui.add(Button::new(tr("Open Disks")).small()).clicked;
            });
            if !rest.is_empty() {
                rows::fold(ui, "Other places", "", &rest.len().to_string(), |ui| {
                    for v in &rest {
                        ui.keyed(&v.place, |ui| fact(ui, &format!("{}  ({})", v.place, v.kind), tr("in memory or read-only")));
                    }
                });
            }
        });
        if again {
            (self.volumes, self.files) = (None, None);
        }
        if disks {
            start("disks", &[], &mut self.wrong);
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        let i = rt::sysinfo();
        let mut copies = false;
        let all = about::facts();
        rows::card(ui, |ui| {
            ui.space(4.0);
            ui.row(|ui| {
                ui.spacing = 16.0;
                if let Some(logo) = alovira::program_icon(ui.ctx, "logo", 64.0) {
                    let place = ui.allocate(Vec2::splat(64.0));
                    ui.painter().image(place, 0.0, logo);
                }
                let room = ui.available_width();
                ui.column(room, |ui| {
                    ui.spacing = 4.0;
                    ui.space(8.0);
                    ui.heading("Ochre OS");
                    ui.secondary(format!("{}  ·  {}", word(&i.version), if i.arch == 1 { "x86_64" } else { "AArch64" }));
                });
            });
            ui.space(4.0);
        });
        let lines = |ui: &mut Ui, facts: &[(String, String)]| {
            for (i, (name, value)) in facts.iter().enumerate() {
                ui.keyed(i, |ui| fact(ui, name, value));
            }
        };
        if let Some((title, facts)) = all.first() {
            rows::section(ui, tr(title), |ui| {
                lines(ui, facts);
                Row::new(tr("Everything as text")).help(tr("To send it to somebody who helps you.")).show(ui, |ui| {
                    copies = ui.add(Button::new(tr("Copy as text")).icon(icons::COPY).small()).clicked;
                });
                let from = ui.cursor().y;
                let row = Row::new(tr("Licences")).help(tr("Of Ochre OS and of the parts that others made."));
                if row.show(ui, |ui| ui.add(Button::new(tr("Show")).icon(icons::DOCUMENT).small()).clicked) {
                    start("notepad", &["/sys/licences.txt"], &mut self.wrong);
                }
                crate::find::mark(ui, tr("Licences"), from, 44.0);
            });
        }
        rows::card(ui, |ui| {
            for (title, facts) in all.iter().skip(1) {
                rows::fold(ui, title, "", "", |ui| lines(ui, facts));
            }
        });
        if copies {
            ui.ctx.copy_text(about::text(&all));
            ui.toast_with(icons::CHECK, tr("Copied"));
        }
        rows::section(ui, tr("Power and repair"), |ui| {
            let act = |ui: &mut Ui, title: &str, icon: Icon, help: &str| {
                let from = ui.cursor().y;
                let r = Row::new(tr(title)).help(help).show(ui, |ui| ui.add(Button::new(tr(title)).icon(icon).small()).clicked);
                crate::find::mark(ui, tr(title), from, 44.0);
                r
            };
            if act(ui, "Restart", icons::REFRESH, "") {
                self.leaving = Some(false);
            }
            if act(ui, "Shut down", icons::POWER, "") {
                self.leaving = Some(true);
            }
            if act(ui, "Repair & recovery", icons::WRENCH, tr("Checks the system and brings back what is damaged.")) {
                start("recovery", &[], &mut self.wrong);
            }
            if act(ui, "Reset Ochre OS", icons::ROTATE_LEFT, tr("Removes your files and settings. You are asked first.")) {
                start("recovery", &["reset"], &mut self.wrong);
            }
        });
        let Some(off) = self.leaving else { return };
        let (title, text) = if off { ("Shut down", "Shut down the computer now?") } else { ("Restart", "Restart the computer now?") };
        let mut open = true;
        match ui.alert(&mut open, tr(title), tr(text), &[tr("Cancel"), tr(title)]) {
            Some(1) => {
                let e = if off { rt::shutdown() } else { rt::reboot() };
                self.leaving = None;
                self.wrong = Some(format!("{}: {}", tr(title), abi::err::name(e)));
            }
            _ if !open => self.leaving = None,
            _ => {}
        }
    }
}

fn start(program: &str, args: &[&str], wrong: &mut Option<String>) {
    if let Err(e) = rt::proc::spawn(program, args) {
        *wrong = Some(format!("{}: {}", tr("Cannot start the app"), abi::err::name(e)));
    }
}

/// A colored point, what it stands for, and how much of it there is.
fn legend(ui: &mut Ui, name: &str, color: Color, bytes: u64) {
    let l = ui.layout_text(&format!("{name}  {}", files::size(bytes)), &ui.ctx.theme.caption(), None);
    let r = ui.allocate(vec2(l.size.x + 24.0, l.size.y + 4.0));
    let ink = ui.surface.secondary();
    ui.painter().fill(Rect::from_center_size(vec2(r.min.x + 5.0, r.center().y), Vec2::splat(9.0)), 3.0, color);
    ui.painter().text(vec2(r.min.x + 15.0, r.center().y - 0.5 * l.size.y), &l, ink);
}

/// Whether the network can be used, and a word for how it is.
pub fn network_state() -> (bool, String) {
    let n = rt::net::info();
    let state = match (n.up != 0, n.has_ip != 0) {
        (false, _) => "Not connected",
        (_, false) => "Connecting…",
        _ => "Connected",
    };
    (state == "Connected", tr(state).into())
}

fn network(ui: &mut Ui) {
    let n = rt::net::info();
    let up = n.up != 0 && n.has_ip != 0;
    let state = match (n.up != 0, up) {
        (false, _) => Banner::error(tr("Not connected")).text(tr("Ochre sees no cable or no network card.")),
        (_, false) => Banner::info(tr("Connecting…")).text(tr("Waiting for an address from the network.")),
        _ => Banner::success(tr("Connected")),
    };
    state.show(ui);
    rows::card(ui, |ui| {
        let when = |on: bool, v: String| if on { v } else { "—".into() };
        fact(ui, tr("IPv4 address"), &when(up, format!("{}/{}", rt::net::fmt_ip(n.ip), n.prefix)));
        fact(ui, tr("Packets sent / received"), &format!("{} / {}", n.tx_packets, n.rx_packets));
        rows::fold(ui, "Details", tr("What somebody who helps you may ask for."), "", |ui| {
            fact(ui, tr("Default gateway"), &when(up, rt::net::fmt_ip(n.gateway)));
            fact(ui, tr("DNS server"), &when(up, rt::net::fmt_ip(n.dns)));
            fact(ui, tr("Physical address (MAC)"), &when(n.up != 0, n.mac.map(|b| format!("{b:02x}")).join(":")));
            fact(ui, tr("Adapter"), &when(n.driver[0] != 0, word(&n.driver)));
        });
    });
}

fn time(ui: &mut Ui) {
    let (y, mo, d, h, m, s) = rt::time::civil(rt::time::local_secs());
    rows::card(ui, |ui| {
        let big = TextStyle::new(40.0).weight(Weight::Bold);
        let ink = ui.surface.text();
        ui.text(&format!("{h:02}:{m:02}:{s:02}"), &big, ink);
        if let Some(date) = alovira::Date::new(y, mo as u8, d as u8) {
            let names = ui.ctx.theme.words.calendar;
            ui.secondary(format!("{} {} {}", date.day(), names.months[date.month() as usize - 1], date.year() + names.year_offset));
        }
    });
    rows::section(ui, tr("Time"), |ui| {
        time_zone(ui);
        switch(ui, tr("12-hour clock"), "clock_12h", config::CLOCK_12H);
        choose(ui, tr("Years in Thai"), "era_ce", config::ERA_CE, &[tr("Buddhist era"), tr("Common era")]);
    });
    rows::section(ui, tr("Language"), |ui| {
        let mut thai = usize::from(is_thai());
        row(ui, tr("Language of the system"), |ui| {
            if ui.add(Segmented::new(&mut thai, &["English", "ไทย"]).fit()).changed {
                set("language", thai as i64);
            }
        });
    });
}

pub fn time_zone(ui: &mut Ui) {
    let names = TIMEZONES.map(|(o, city)| format!("UTC{}{:02}:{:02}  {}", if o < 0 { '−' } else { '+' }, o.abs() / 60, o.abs() % 60, tr(city)));
    let mut now = TIMEZONES.iter().position(|t| t.0 == get(config::TZ_OFFSET)).unwrap_or(15);
    wide_row(ui, tr("Time zone"), 300.0, |ui| {
        if ui.combo_sized(tr("Time zone"), &mut now, &names, 290.0) {
            set("timezone", TIMEZONES[now].0);
        }
    });
}

fn notifications(ui: &mut Ui) {
    rows::card(ui, |ui| switch(ui, tr("Do not disturb"), "dnd", config::DND));
    rows::section(ui, tr("When one comes"), |ui| {
        slide(ui, tr("How long they show"), "toast_time", config::TOAST_TIME, (2, 30), 1, &format!(" {}", tr("s")));
        choose_long(ui, tr("Corner"), "toast_place", config::TOAST_PLACE, &[tr("Lower right"), tr("Upper right"), tr("Lower left"), tr("Upper left")]);
        let before = get(config::NOTIFY_SOUND);
        choose_long(ui, tr("Sound"), "notify_sound", config::NOTIFY_SOUND, &[tr("Glass"), tr("Drop"), tr("Bell"), tr("Wood")]);
        let now = get(config::NOTIFY_SOUND);
        if now != before {
            sound::listen(sound::NOTIFY[now as usize]);
        }
        Row::new(tr("Try it")).show(ui, |ui| {
            if ui.add(Button::new(tr("Show one")).small()).clicked {
                ui.ctx.notify(tr("This is a notification"), tr("A click on it opens the program that sent it."));
            }
        });
    });
}

fn input(ui: &mut Ui) {
    rows::section(ui, tr("Mouse"), |ui| {
        slide(ui, tr("Pointer speed"), "mouse_speed", config::MOUSE_SPEED, (1, 10), 1, "");
        wide_row(ui, tr("Pointer size"), 220.0, pointer);
        choose(ui, tr("Main button"), "left_handed", config::LEFT_HANDED, &[tr("Left"), tr("Right")]);
        slide(ui, tr("Wheel speed"), "scroll_speed", config::SCROLL_SPEED, (25, 400), 25, "%");
        switch(ui, tr("The page follows the wheel"), "scroll_natural", config::SCROLL_NATURAL);
    });
    rows::section(ui, tr("Keyboard"), |ui| {
        layouts(ui);
        let held = format!("{} ms  ·  {} / {}", get(config::KEY_DELAY), get(config::KEY_RATE), tr("s"));
        rows::fold(ui, "Held keys", tr("When a key that you hold down repeats."), &held, |ui| {
            slide(ui, tr("A held key repeats after"), "key_delay", config::KEY_DELAY, (150, 1000), 50, " ms");
            slide(ui, tr("How often in a second"), "key_rate", config::KEY_RATE, (5, 60), 5, "");
        });
        rows::door(ui, "Shortcuts", tr("Keys that work everywhere."), "");
        ui.caption(tr("Win+Space changes the layout while you type. So does the ` key at the upper left, if one of them is Thai or Japanese."));
    });
}

/// The pointer in its three sizes, as large as on the screen.
fn pointer(ui: &mut Ui) {
    for (i, (name, size)) in [("Usual", 18.0), ("Large", 28.0), ("Very large", 40.0)].into_iter().enumerate() {
        let id = ui.name(("pointer", i));
        let r = ui.allocate_response(id, vec2(68.0, 52.0), Sense::Click).tooltip(ui, tr(name));
        ui.focusable(&r);
        let chosen = get(config::CURSOR_SIZE) == i as i64;
        let round = ui.ctx.theme.corners(16.0, r.rect.size());
        let ink = ui.surface.text();
        alovira::wizard::choice(ui, &r, chosen, 16.0);
        ui.painter().icon(r.rect.center(), size, icons::CURSOR, if chosen || r.hovered { ink } else { ink.fade(0.6) });
        ui.focus_ring(id, r.rect, round);
        ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, r.rect, tr(name)).selected(chosen));
        if r.clicked {
            set("cursor_size", i as i64);
        }
    }
}

pub fn shortcuts(ui: &mut Ui) {
    group(ui, tr("Shortcuts"));
    rows::card(ui, |ui| {
        for (keys, what) in [
            ("Win", "Apps and search"),
            ("Win+A", "Calendar, notifications and switches"),
            ("Win+V", "What was copied"),
            ("Win+L", "Lock the screen"),
            ("Win+Space", "Another keyboard layout"),
            ("Alt+Tab", "Go to another window"),
            ("Win+←  Win+→", "Window on one half of the screen"),
            ("Win+↑  Win+↓", "Maximize or minimize"),
            ("Alt+F4", "Close the window"),
            ("Print Screen", "Screenshot"),
        ] {
            fact(ui, tr(what), keys);
        }
    });
}

/// The keyboard layout, and those to change between.
fn layouts(ui: &mut Ui) {
    let names = keymap::LAYOUTS.map(|l| l.name);
    let mut now = (get(config::KBD_LAYOUT) as usize).min(names.len() - 1);
    let chosen = get(config::KEYBOARDS);
    row(ui, tr("Layout"), |ui| {
        if ui.combo_sized(tr("Layout"), &mut now, &names, 200.0) {
            // It has to be one of those to change between.
            if chosen & 1 << now == 0 {
                set("keyboards", chosen | 1 << now);
            }
            set("keyboard", now as i64);
        }
    });
    let signs: Vec<&str> = keymap::LAYOUTS.iter().enumerate().filter(|(i, _)| chosen & 1 << i != 0).map(|(_, l)| l.sign).collect();
    let mut new = chosen;
    row(ui, tr("Layouts to change between"), |ui| {
        MenuButton::new(signs.join(", ")).name(tr("Layouts to change between")).chevron().menu_width(200.0).show(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                if ui.add(MenuItem::new(*name).checked(chosen & 1 << i != 0).keep_open()).clicked {
                    new ^= 1 << i;
                }
            }
        });
    });
    // One is always left.
    if new != chosen && new != 0 {
        set("keyboards", new);
    }
}

fn programs_for_files(ui: &mut Ui, openers: &mut Openers) {
    group(ui, tr("Open files with"));
    rows::section(ui, tr("Open files with"), |ui| {
        let installed = &openers.installed;
        for ((kind, all), choice) in files::KINDS.into_iter().zip(&mut openers.chosen) {
            let title = match kind {
                "text" => tr("Text (.txt, .md, .csv, …)"),
                "web" => tr("Web pages (.html)"),
                "image" => tr("Pictures (.png, .jpg, .gif, .bmp)"),
                "audio" => tr("Songs (.mp3, .flac, .ogg, .m4a, .wav, …)"),
                "video" => tr("Videos (.mp4, .webm, .mkv, .avi, …)"),
                "json" => tr("Data (.json)"),
                "contact" => tr("Contacts (.vcf)"),
                "pdf" => tr("Documents (.pdf)"),
                _ => tr("Archives (.zip, .tar, .7z, …)"),
            };
            let chosen = files::choose(kind, choice.as_deref(), |p| installed.contains(&p));
            let all: Vec<&str> = all.iter().copied().filter(|p| Some(*p) == chosen || installed.contains(p)).collect();
            let names: Vec<_> = all.iter().map(|p| programs::title(p, is_thai()).unwrap_or(p)).collect();
            let mut now = all.iter().position(|p| Some(*p) == chosen).unwrap_or(0);
            row(ui, title, |ui| {
                if ui.combo_sized(title, &mut now, &names, 170.0) {
                    _ = rt::settings::store_str(&format!("default.{kind}"), all[now]);
                    *choice = Some(all[now].into());
                }
            });
        }
    });
}

/// The mounted volumes and their space, used and in all.
fn volumes() -> Vec<Volume> {
    let space = |mount: &str| rt::fs::space(mount).ok().map(|s| (s.total - s.free, s.total));
    let mounts = rt::fs::mounts();
    let one = |l: &str| {
        let mut f = l.split(' ');
        let (mount, _, kind) = (f.next()?, f.next()?, f.next().unwrap_or(""));
        Some(Volume { place: mount.into(), kind: kind.into(), space: space(mount) })
    };
    mounts.lines().filter_map(one).collect()
}

/// Text that ends at the first zero.
pub fn word(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|b| *b == 0).next().unwrap_or(&[])).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_screen_moves_left_in_the_order() {
        // The number of each output and one, the left one in the lowest bits.
        assert_eq!(super::moved_left(vec![0, 1], 1), 0x12);
        assert_eq!(super::moved_left(vec![0, 1, 2], 2), 0x231);
        assert_eq!(super::moved_left(vec![2, 0, 1], 1), 0x231);
    }
}
