//! What the parts of the desktop show.

use abi::{WinInfo, config};
use alovira::{CalendarNames, Date, is_thai, tr};
use rt::win::Notification;

use crate::apps::{self, App};

/// Programs that stay in the bar, one in a line.
const PINS: &str = "/home/.desktop/pins";
const FIRST_PINS: [&str; 6] = ["files", "browser", "terminal", "notepad", "calc", "settings"];

pub struct State {
    pub apps: Vec<App>,
    pub pins: Vec<String>,
    /// The windows of the user, the last used one first.
    pub windows: Vec<WinInfo>,
    /// The newest first.
    pub notes: Vec<Notification>,
    pub status: Status,
    pub time: Time,
    pub user: String,
    signature: u64,
}

/// The state of the machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub online: bool,
    pub address: String,
    pub volume: i64,
    pub has_sound: bool,
    pub thai_keys: bool,
    pub quiet: bool,
    /// In percent, and whether it is charging.
    pub battery: Option<(u8, bool)>,
}

/// What changed since the last look.
#[derive(Default)]
pub struct News {
    pub minute: bool,
    pub status: bool,
    pub apps: bool,
}

/// The name that the user chose in Settings.
fn shown_name() -> Option<String> {
    let name: String = std::fs::read_to_string("/home/.desktop/name").ok()?.trim().chars().take(40).collect();
    (!name.is_empty()).then_some(name)
}

impl State {
    pub fn new() -> Self {
        let mut s = Self {
            apps: apps::find(),
            pins: read_pins(),
            windows: Vec::new(),
            notes: rt::win::notifications(),
            status: Status::now(),
            time: Time::now(),
            user: shown_name().unwrap_or_else(|| rt::user::name_of(rt::user::uid()).unwrap_or_else(|_| "ochre".into())),
            signature: apps::signature(),
        };
        s.count_windows();
        s
    }

    pub fn read_apps(&mut self) {
        self.apps = apps::find();
    }

    pub fn count_windows(&mut self) {
        self.windows = rt::win::windows();
        self.windows.retain(WinInfo::is_listed);
        self.windows.reverse();
        self.status.thai_keys = rt::config_get(config::KBD_LAYOUT) == 1;
    }

    pub fn look_around(&mut self) -> News {
        let (time, status, signature) = (Time::now(), Status::now(), apps::signature());
        let news = News { minute: time != self.time, status: status != self.status, apps: signature != self.signature };
        (self.time, self.status, self.signature) = (time, status, signature);
        if news.apps {
            self.read_apps();
        }
        news
    }

    /// The programs that start with the computer: a name in each line, as the Task Manager writes
    /// them. `#` turns one off.
    pub fn startup(&self) -> Vec<String> {
        let list = std::fs::read_to_string("/home/.desktop/startup").unwrap_or_default();
        list.lines().map(str::trim).filter(|n| is_app_name(n)).filter_map(|n| self.app(n)).take(32).map(|a| a.path.clone()).collect()
    }

    pub fn app(&self, name: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.name == name)
    }

    /// The title of a program, also of one that is not in the list.
    pub fn title_of(&self, name: &str) -> String {
        let known = || alovira::programs::title(name, is_thai()).map(Into::into);
        self.app(name).map(|a| a.title.clone()).or_else(known).unwrap_or_else(|| name.into())
    }

    /// Keeps a program in the bar, or not any more.
    pub fn pin(&mut self, name: &str, on: bool) {
        if !is_app_name(name) || self.pins.iter().any(|p| p == name) == on {
            return;
        }
        let before = self.pins.clone();
        if on {
            self.pins.push(name.into());
        } else {
            self.pins.retain(|p| p != name);
        }
        match write_pins(&self.pins) {
            Ok(()) => rt::println!("desktop: {} {name}", if on { "pinned" } else { "unpinned" }),
            Err(e) => {
                rt::println!("desktop: cannot save pinned apps: {e}");
                self.pins = before;
            }
        }
    }
}

fn is_app_name(n: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    !n.is_empty() && n.len() <= 64 && n.bytes().all(plain) && !n.starts_with('.')
}

fn read_pins() -> Vec<String> {
    match std::fs::read_to_string(PINS) {
        Ok(t) => t.lines().map(str::trim).filter(|n| is_app_name(n)).map(Into::into).collect(),
        Err(_) => FIRST_PINS.map(Into::into).to_vec(),
    }
}

/// Writes a new file first, so that a failed write leaves the old one.
fn write_pins(pins: &[String]) -> std::io::Result<()> {
    std::fs::create_dir_all("/home/.desktop")?;
    let new = format!("{PINS}.new");
    std::fs::write(&new, pins.iter().map(|p| format!("{p}\n")).collect::<String>())?;
    // The file systems of Ochre do not replace a file.
    _ = std::fs::remove_file(PINS);
    std::fs::rename(&new, PINS)
}

impl Status {
    fn now() -> Self {
        let (net, power) = (rt::net::info(), rt::power_info());
        Self {
            online: net.up != 0 && net.has_ip != 0,
            address: match (net.up != 0, net.has_ip != 0) {
                (true, true) => rt::net::fmt_ip(net.ip),
                (true, false) => tr("Connecting…").into(),
                _ => tr("Not connected").into(),
            },
            volume: rt::config_get(config::VOLUME),
            has_sound: rt::audio::info().present != 0,
            thai_keys: rt::config_get(config::KBD_LAYOUT) == 1,
            quiet: rt::config_get(config::DND) == 1,
            battery: (power.batteries > 0 && power.percent <= 100).then_some((power.percent, power.ac == 1)),
        }
    }
}

/// The time on the wall, to the minute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Time {
    pub date: Date,
    hour: u32,
    minute: u32,
    halves: bool,
}

impl Time {
    pub fn now() -> Self {
        let (y, m, d, hour, minute, _) = rt::time::civil(rt::time::local_secs());
        let date = Date::new(y, m as u8, d as u8).unwrap_or(Date::from_days(0));
        Self { date, hour, minute, halves: rt::config_get(config::CLOCK_12H) == 1 }
    }

    pub fn hour(self) -> String {
        if self.halves { format!("{}", (self.hour + 11) % 12 + 1) } else { format!("{:02}", self.hour) }
    }

    pub fn minute(self) -> String {
        format!("{:02}", self.minute)
    }

    /// "Thursday 26 November".
    pub fn day(self, names: &CalendarNames) -> String {
        const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
        const THAI: [&str; 7] = ["จันทร์", "อังคาร", "พุธ", "พฤหัสบดี", "ศุกร์", "เสาร์", "อาทิตย์"];
        let month = names.months[self.date.month() as usize - 1];
        let day = self.date.weekday() as usize;
        if is_thai() { format!("วัน{}ที่ {} {month}", THAI[day], self.date.day()) } else { format!("{} {} {month}", DAYS[day], self.date.day()) }
    }
}
