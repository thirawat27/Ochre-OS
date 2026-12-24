//! All settings by page: back to how they were at first, and as one file. The files of the user are
//! in `copies.rs`.
//!
//! The file is text: a first line that tells what it is, then `name=value` as in `settings.ini`,
//! and lines for what is kept elsewhere (`shown-name`, `lock-message`, `start`). Passwords,
//! pictures and the resolution are not in it: they belong to this computer.

use abi::config;
use alovira::prelude::*;
use alovira::startup::{self, Entry};
use alovira::{ACCENTS, FileDialog, WALLPAPERS, files, icons};
use rt::settings::{get_str, key_of, store_str};

use crate::looks;
use crate::system::System;
use crate::{Section, account, get, set};

const HEAD: &str = "ochre-settings";
const VERSION: u32 = 1;
/// A file of all settings has a few thousand bytes.
const MOST_BYTES: u64 = 64 << 10;

/// The settings of a page that have a usual value. Language and resolution are not among them:
/// going back could leave the user without a page they can read.
pub fn names(section: Section) -> &'static [&'static str] {
    match section {
        Section::Look => &[
            "theme",
            "dark_times",
            "accent",
            "accent_follows",
            "material",
            "glass_tint",
            "roundness",
            "font",
            "text_size",
            "contrast",
            "effects",
            "motion_speed",
            "bounce",
        ],
        Section::Desktop => &["wallpaper", "ground", "picture_fit", "picture_dim", "slides", "desk_clock", "desk_icons", "corners"],
        Section::Bar => &["bar_top", "bar_size", "bar_centered", "bar_follows", "bar_hides", "bar_shows"],
        Section::Windows => &["buttons_left", "shadows", "window_glass", "snap", "focus_follows"],
        Section::Display => &["brightness", "night_light", "night_times", "draw_on_card"],
        Section::Sound => &["volume", "startup_sound", "sounds", "sound_events"],
        Section::Notifications => &["dnd", "toast_time", "toast_place", "notify_sound"],
        Section::Time => &["timezone", "clock_12h", "era_ce"],
        Section::Input => &["mouse_speed", "cursor_size", "left_handed", "scroll_speed", "scroll_natural", "key_delay", "key_rate", "keyboard"],
        Section::Account => &["lock_after", "lock_look"],
        _ => &[],
    }
}

/// What the file has as numbers.
fn all() -> impl Iterator<Item = &'static str> {
    Section::ALL.iter().flat_map(|s| names(s.0)).copied().chain(["language"])
}

fn is_usual(section: Section, system: &mut System) -> bool {
    let own = names(section).iter().filter_map(|n| key_of(n)).all(|k| get(k) == config::usual(k));
    own && (section != Section::Programs || system.has_first_openers())
}

/// Whether nobody has chosen another program for a kind of file. What is installed does not matter:
/// the first one opens the files again as soon as it is there.
pub fn is_first(all: &[&str], chosen: Option<&str>) -> bool {
    chosen.is_none_or(|c| all.first() == Some(&c))
}

fn reset(section: Section) {
    for n in names(section) {
        if let Some(k) = key_of(n).filter(|k| get(*k) != config::usual(*k)) {
            set(n, config::usual(k));
        }
    }
    if section == Section::Programs {
        for (kind, all) in files::KINDS {
            _ = store_str(&format!("default.{kind}"), all[0]);
        }
    }
    rt::println!("settings: page back to its first values");
}

/// The button at the end of a page that makes everything on it as it was at first.
pub fn reset_button(ui: &mut Ui, section: Section, system: &mut System, asks: &mut bool) {
    if names(section).is_empty() && section != Section::Programs {
        return;
    }
    let usual = is_usual(section, system);
    // A look is also about the bar and the windows, so there are two ways back.
    ui.flow(if section == Section::Look { 2 } else { 1 }, |ui, i| match i {
        0 if ui.enabled(!usual, |ui| ui.add(Button::new(tr("Reset this page")).icon(icons::UNDO)).clicked) => *asks = true,
        1 if ui.add(Button::new(tr("Back to the first look")).icon(icons::UNDO)).clicked => looks::first(),
        _ => {}
    });
    if !*asks {
        return;
    }
    let text = tr("Everything on this page goes back to how it was at first. Language, resolution, passwords and your files stay.");
    match ui.alert(asks, tr("Reset this page?"), text, &[tr("Cancel"), tr("Reset")]) {
        Some(1) => {
            reset(section);
            system.look_again();
            *asks = false;
        }
        Some(_) => *asks = false,
        None => {}
    }
}

/// What a setting can be, also for those where the system does not say.
fn limits(key: usize) -> (i64, i64) {
    match key {
        config::LANGUAGE => (0, 1),
        config::THEME => (0, (ACCENTS.len() as i64 - 1) << 4 | 1),
        config::TZ_OFFSET => (-12 * 60, 14 * 60),
        config::WALLPAPER => (0, 100),
        config::VOLUME => (0, 100),
        config::MOUSE_SPEED => (1, 10),
        k => config::allowed(k),
    }
}

fn is_good(key: usize, v: i64) -> bool {
    let (least, most) = limits(key);
    (least..=most).contains(&v)
        && match key {
            config::THEME => v & 0xe == 0,
            config::WALLPAPER => v < WALLPAPERS.len() as i64 || v >= config::PLAIN,
            config::DARK_TIMES | config::NIGHT_TIMES => {
                let (from, to) = config::ends(v);
                v == 0 || (from < 1440 && to < 1440 && v == config::span(from, to))
            }
            _ => true,
        }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Backup {
    pub values: Vec<(String, i64)>,
    /// Kinds of files with their programs.
    pub programs: Vec<(String, String)>,
    pub name: Option<String>,
    pub message: Option<String>,
    pub startup: Option<Vec<Entry>>,
    /// Lines that mean nothing here.
    pub odd: usize,
}

#[derive(Debug, PartialEq)]
pub enum Wrong {
    NotOurs,
    Newer,
}

impl Backup {
    fn now() -> Self {
        Self {
            values: all().filter_map(|n| Some((n.to_owned(), get(key_of(n)?)))).collect(),
            programs: files::KINDS.iter().filter_map(|(kind, _)| Some(((*kind).to_owned(), get_str(&format!("default.{kind}"))?))).collect(),
            name: Some(account::shown_name()),
            message: Some(account::message()),
            startup: Some(startup::read()),
            odd: 0,
        }
    }

    fn text(&self) -> String {
        // One line for each: what is written there cannot begin another one.
        let line = |t: &str| t.split(char::is_control).collect::<Vec<_>>().join(" ");
        let mut out = format!("{HEAD} {VERSION}\n");
        self.values.iter().for_each(|(n, v)| out += &format!("{n}={v}\n"));
        self.programs.iter().for_each(|(k, p)| out += &format!("default.{k}={p}\n"));
        self.name.iter().for_each(|n| out += &format!("shown-name={}\n", line(n)));
        self.message.iter().for_each(|m| out += &format!("lock-message={}\n", line(m)));
        if let Some(all) = &self.startup {
            // Also when there is none, so that the list becomes empty.
            out += "start=\n";
            all.iter().for_each(|e| out += &format!("start={}{}\n", if e.on { "" } else { "#" }, e.name));
        }
        out
    }

    /// Somebody else may have written the file: only what can be set counts.
    fn parse(text: &str) -> Result<Self, Wrong> {
        let mut lines = text.trim_start_matches('\u{feff}').lines();
        let version = lines.next().and_then(|l| l.trim().strip_prefix(HEAD)?.trim().parse::<u32>().ok()).ok_or(Wrong::NotOurs)?;
        if version > VERSION {
            return Err(Wrong::Newer);
        }
        let mut b = Self::default();
        let mut start = None::<String>;
        for l in lines.filter(|l| !l.trim().is_empty()) {
            let (name, value) = l.split_once('=').map_or((l, ""), |(n, v)| (n.trim(), v.trim()));
            let number = || value.parse::<i64>().ok();
            let known = match name {
                "shown-name" => {
                    b.name = Some(account::clean(value, account::MOST_NAME));
                    true
                }
                "lock-message" => {
                    b.message = Some(account::clean(value, account::MOST_MESSAGE));
                    true
                }
                "start" => {
                    *start.get_or_insert_default() += &format!("{value}\n");
                    true
                }
                n if n.starts_with("default.") => {
                    let kind = &n["default.".len()..];
                    let fits = files::KINDS.iter().any(|(k, all)| *k == kind && all.contains(&value));
                    if fits {
                        b.programs.push((kind.into(), value.into()));
                    }
                    fits
                }
                n => match all().find(|a| *a == n).and_then(key_of).zip(number()) {
                    Some((key, v)) if is_good(key, v) => {
                        b.values.retain(|old| old.0 != n);
                        b.values.push((n.into(), v));
                        true
                    }
                    _ => false,
                },
            };
            b.odd += usize::from(!known);
        }
        b.startup = start.map(|t| startup::parse(&t));
        Ok(b)
    }

    fn count(&self) -> usize {
        self.values.len() + self.programs.len() + [self.name.is_some(), self.message.is_some(), self.startup.is_some()].into_iter().filter(|b| *b).count()
    }

    fn apply(&self) -> std::io::Result<()> {
        let there = |f: &str| std::path::Path::new(f).exists();
        for (name, v) in &self.values {
            // The picture and the font of another computer are not here.
            let lacks = (name == "wallpaper" && *v == crate::desktop::OWN && !there(crate::desktop::OWN_FILE))
                || (name == "font" && *v == 2 && !there(alovira::OWN_FONT));
            if !lacks && key_of(name).is_some_and(|k| get(k) != *v) {
                set(name, *v);
            }
        }
        for (kind, p) in &self.programs {
            _ = store_str(&format!("default.{kind}"), p);
        }
        if let Some(n) = &self.name {
            files::replace(account::NAME, n)?;
        }
        if let Some(m) = &self.message {
            files::replace(account::MESSAGE, m)?;
        }
        self.startup.as_ref().map_or(Ok(()), |s| startup::write(s))
    }
}

#[derive(Default)]
pub struct Page {
    /// A file that was read, until the user agrees.
    read: Option<Backup>,
    pub wrong: Option<String>,
    files: crate::copies::Copies,
    /// Something changed that other pages have in memory.
    pub changed: bool,
}

impl Page {
    pub fn ui(&mut self, ui: &mut Ui) {
        self.files.ui(ui, &mut self.wrong);
        crate::find::group(ui, tr("Save all settings"));
        ui.section(tr("Save all settings"), |ui| {
            ui.secondary(tr("Puts everything from these pages in one file: for a new computer, or to come back to it."));
            ui.caption(tr("Passwords, pictures, fonts and the resolution are not in it."));
            if ui.add(Button::new(tr("Save to a file…")).icon(icons::SAVE)).clicked {
                let (y, m, d, ..) = rt::time::civil(rt::time::local_secs());
                _ = std::fs::create_dir_all("/home/Documents");
                let name = format!("Ochre settings {y}-{m:02}-{d:02}.txt");
                ui.ctx.choose_files(
                    FileDialog::save("export").title(tr("Save all settings")).kind(tr("Settings"), &["txt"]).starts_in("/home/Documents").file_name(name),
                );
            }
        });
        crate::find::group(ui, tr("Take settings from a file"));
        ui.section(tr("Take settings from a file"), |ui| {
            ui.secondary(tr("Reads a file that was saved here. You see what is in it before anything changes."));
            if ui.add(Button::new(tr("Choose a file…")).icon(icons::FOLDER_OPEN)).clicked {
                ui.ctx.choose_files(
                    FileDialog::open("import").title(tr("Take settings from a file")).kind(tr("Settings"), &["txt"]).starts_in("/home/Documents"),
                );
            }
        });
        if let Some(path) = ui.ctx.chosen_files("export").and_then(|f| f.into_iter().next()) {
            match std::fs::write(&path, Backup::now().text()) {
                Ok(()) => {
                    rt::println!("settings: saved to {}", path.display());
                    ui.toast_with(icons::CHECK, tr("Settings saved"));
                }
                Err(e) => self.wrong = Some(format!("{}: {e}", tr("Cannot save"))),
            }
        }
        if let Some(path) = ui.ctx.chosen_files("import").and_then(|f| f.into_iter().next()) {
            match open(&path) {
                Ok(b) => self.read = Some(b),
                Err(e) => self.wrong = Some(e),
            }
        }
        self.question(ui);
    }

    fn question(&mut self, ui: &mut Ui) {
        let Some(b) = &self.read else { return };
        let mut text = format!("{} {}. {}", tr("Settings in the file:"), b.count(), tr("They take the place of what you have now."));
        let starts: Vec<&str> = b.startup.iter().flatten().filter(|e| e.on).map(|e| e.name.as_str()).collect();
        if !starts.is_empty() {
            text += &format!("\n{} {}", tr("Starts with the computer:"), starts.join(", "));
        }
        if b.odd > 0 {
            text += &format!("\n{} {}", tr("Lines that mean nothing here:"), b.odd);
        }
        let mut open = true;
        let answer = ui.alert(&mut open, tr("Take over these settings?"), &text, &[tr("Cancel"), tr("Take over")]);
        if answer == Some(1) {
            match b.apply() {
                Ok(()) => {
                    rt::println!("settings: took over {} settings from a file", b.count());
                    ui.toast_with(icons::CHECK, tr("Settings taken over"));
                }
                Err(e) => self.wrong = Some(format!("{}: {e}", tr("Cannot keep it"))),
            }
            self.changed = true;
        }
        if answer.is_some() || !open {
            self.read = None;
        }
    }
}

fn open(path: &std::path::Path) -> Result<Backup, String> {
    let cannot = |e: std::io::Error| format!("{}: {e}", tr("Cannot open the file"));
    let not_ours = || tr("This is not a file with settings of Ochre.").to_owned();
    if std::fs::metadata(path).map_err(cannot)?.len() > MOST_BYTES {
        return Err(not_ours());
    }
    let bytes = std::fs::read(path).map_err(cannot)?;
    let text = String::from_utf8(bytes).map_err(|_| not_ours())?;
    Backup::parse(&text).map_err(|w| match w {
        Wrong::NotOurs => not_ours(),
        Wrong::Newer => tr("The file is from a newer Ochre.").into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_is_on_one_page() {
        let mut keys: Vec<usize> = all().map(|n| key_of(n).unwrap_or_else(|| panic!("{n}"))).collect();
        let many = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), many);
        let last = config::WINDOW_GLASS;
        let without = [config::RESOLUTION];
        assert_eq!((1..=last).filter(|k| !keys.contains(k)).collect::<Vec<_>>(), without);
        assert!(keys.iter().all(|k| is_good(*k, config::usual(*k))));
    }

    #[test]
    fn a_reset_does_not_choose_what_stands_in() {
        // Without Photos a picture opens in Browser, but Browser is not what the reset leaves.
        let (_, all) = files::KINDS.into_iter().find(|k| k.0 == "image").unwrap();
        assert_eq!(files::choose("image", Some(all[0]), |p| p == "browser"), Some("browser"));
        assert_eq!(files::choose("image", Some(all[0]), |_| true), Some("imageview"));
        assert!(is_first(all, None) && is_first(all, Some("imageview")) && !is_first(all, Some("browser")));
    }

    #[test]
    fn a_file_is_read_as_it_was_written() {
        let b = Backup {
            values: vec![("theme".into(), 0x21), ("timezone".into(), -480), ("dark_times".into(), config::span(1140, 360))],
            programs: vec![("text".into(), "notepad".into())],
            name: Some("สมชาย ใจดี".into()),
            message: Some("a = b".into()),
            startup: Some(vec![Entry { name: "files".into(), on: true }, Entry { name: "clock".into(), on: false }]),
            odd: 0,
        };
        assert_eq!(Backup::parse(&b.text()), Ok(b.clone()));
        assert_eq!(Backup::parse(&b.text().replace('\n', "\r\n")), Ok(b));
        let empty = Backup { startup: Some(Vec::new()), ..Backup::default() };
        assert_eq!(Backup::parse(&empty.text()), Ok(empty));
    }

    #[test]
    fn only_what_can_be_set_counts() {
        let b = Backup::parse("ochre-settings 1\nvolume=900\ntheme=2\nresolution=1\nwallpaper=50\nlanguage=x\nnight_times=5\ndefault.text=../evil\npassword=1\nnonsense\nstart=../x\nvolume=5\nvolume=7\n").unwrap();
        assert_eq!((b.values, b.odd), (vec![("volume".to_owned(), 7)], 9));
        assert_eq!((b.programs, b.startup), (Vec::new(), Some(Vec::new())));
    }

    #[test]
    fn other_files_are_refused() {
        for t in ["", "volume=5", "ochre-settings", "ochre-settings x\nvolume=5"] {
            assert_eq!(Backup::parse(t), Err(Wrong::NotOurs), "{t}");
        }
        assert_eq!(Backup::parse("ochre-settings 2\nvolume=5"), Err(Wrong::Newer));
    }

    #[test]
    fn a_text_stays_in_its_line() {
        let b = Backup { message: Some("a\nvolume=0".into()), ..Backup::default() };
        let read = Backup::parse(&b.text()).unwrap();
        assert_eq!((read.message.as_deref(), read.values.len()), (Some("a volume=0"), 0));
    }
}
