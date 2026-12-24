//! `info`: this computer and its system at a glance, beside the logo.

use crate::files::human;
use crate::tool::{Out, run};
use rt::abi::config;
use rt::pty;
use std::fmt::Write as _;

/// Columns of the logo, and its points from top to bottom: a cell has two of them, a bit higher than wide.
const LOGO: usize = 38;
const LOGO_HIGH: usize = 32;
const GAP: usize = 4;

/// The two ends of the logo's own colors.
const GOLD: [u8; 3] = [0xd9, 0x8f, 0x3a];
const BLUE: [u8; 3] = [0x4a, 0x66, 0xb8];

pub fn info() {
    run("info", HELP, "l1", |o, out| {
        // The colors are for people: whatever reads this gets plain lines.
        if !pty::is_terminal(1) {
            for (name, value) in facts() {
                if name.is_empty() { writeln!(out, "{value}")? } else { writeln!(out, "{name}: {value}")? }
            }
            return Ok(0);
        }
        let size = pty::size(1).unwrap_or((24, 80));
        let logo = if o.has('l') { Vec::new() } else { logo() };
        let lines = page(&logo, &facts(), size.1.into());
        lines.iter().try_for_each(|l| writeln!(out, "{l}"))?;
        if !o.has('1') && pty::is_terminal(0) {
            stay(&logo, lines, size, out)?;
        }
        Ok(0)
    });
}

const HELP: &str = "info [-l1]
Shows this computer and its system beside the logo. In a terminal the numbers stay up to date until
a key is pressed, which then is the first one of the next command.
  -l without the logo   -1 once, without waiting for a key";

/// Writes over what has changed, once a second.
fn stay(logo: &[String], mut lines: Vec<String>, size: (u16, u16), out: Out) -> std::io::Result<()> {
    let Ok(mode) = pty::mode(0) else { return Ok(()) };
    // A key comes at once and is not shown, but Ctrl+C still ends this.
    if pty::set_mode(0, mode & !(pty::ICANON | pty::ECHO)).is_err() {
        return Ok(());
    }
    let mut done = write!(out, "\x1b[2mup to date until you press a key\x1b[0m\r").and_then(|()| out.flush());
    while done.is_ok() && !pressed(1000) && pty::size(1) == Ok(size) {
        let new = page(logo, &facts(), size.1.into());
        // Something was plugged in or has gone: the places are not the same any more.
        if new.len() != lines.len() {
            break;
        }
        done = write!(out, "{}", changes(&lines, &new, size.0.into())).and_then(|()| out.flush());
        lines = new;
    }
    let done = done.and_then(|()| write!(out, "\r\x1b[K")).and_then(|()| out.flush());
    let _ = pty::set_mode(0, mode);
    done
}

/// Waits for a key, and leaves it to whoever reads next.
fn pressed(ms: u64) -> bool {
    let mut look = [rt::abi::PollFd { fd: 0, events: rt::abi::poll::IN, revents: 0 }];
    rt::fs::poll(&mut look, Some(ms)).is_err() || look[0].revents != 0
}

/// Goes up from the line below the page to each line that is different, and back. What has left a
/// window of so many rows at the top cannot be reached.
fn changes(old: &[String], new: &[String], rows: usize) -> String {
    let mut all = String::new();
    for (i, l) in new.iter().enumerate().filter(|(i, l)| old[*i] != **l) {
        let up = new.len() - i;
        if up < rows {
            _ = write!(all, "\x1b[{up}A\r{l}\x1b[K\x1b[{up}B\r");
        }
    }
    all
}

fn logo() -> Vec<String> {
    let picture = std::fs::read("/sys/icons/logo-128.png").ok().and_then(|b| image::decode(&b).ok());
    picture.map(|p| blocks(&p.scaled(LOGO as u32, LOGO_HIGH as u32))).unwrap_or_default()
}

/// A picture as text, every row of it as wide as the picture: two points in one cell, as the upper
/// half of a block and its ground.
fn blocks(p: &image::Image) -> Vec<String> {
    let color = |x: u32, y: u32| {
        let c = p.pixels.get((y * p.width + x) as usize).copied().unwrap_or(0);
        // What is more than half there is drawn solid.
        (c >> 24 >= 128).then_some([(c >> 16) as u8, (c >> 8) as u8, c as u8])
    };
    let row = |y: u32| {
        let mut line = String::new();
        for x in 0..p.width {
            _ = match (color(x, y), color(x, y + 1)) {
                (Some([r, g, b]), Some([r2, g2, b2])) => write!(line, "\x1b[38;2;{r};{g};{b};48;2;{r2};{g2};{b2}m▀\x1b[0m"),
                (Some([r, g, b]), None) => write!(line, "\x1b[38;2;{r};{g};{b}m▀\x1b[0m"),
                (None, Some([r, g, b])) => write!(line, "\x1b[38;2;{r};{g};{b}m▄\x1b[0m"),
                (None, None) => write!(line, " "),
            };
        }
        line
    };
    (0..p.height).step_by(2).map(row).collect()
}

/// Name and value; without a name it is the title. A value that begins with a share (`18%`) gets a bar.
type Fact = (&'static str, String);

fn field(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches('\0').to_owned()
}

fn how_long(ms: u64) -> String {
    let minutes = ms / 60_000;
    let parts = [(minutes / 1440, "day"), (minutes / 60 % 24, "hour"), (minutes % 60, "minute")];
    let said: Vec<String> = parts.iter().filter(|p| p.0 > 0).map(|(n, unit)| format!("{n} {unit}{}", if *n == 1 { "" } else { "s" })).collect();
    if said.is_empty() { "less than a minute".into() } else { said.join(", ") }
}

/// So much of so much.
fn used(used: u64, all: u64) -> String {
    let share = if all == 0 { 0 } else { (used * 100 / all).min(100) };
    format!("{share}% ({} of {})", human(used), human(all))
}

fn facts() -> Vec<Fact> {
    let s = rt::sysinfo();
    let account = rt::user::name_of(rt::user::uid()).unwrap_or_else(|_| "?".into());
    let count = |dir: &str| std::fs::read_dir(dir).map_or(0, Iterator::count);
    let mut all = vec![
        ("", format!("{account}@ochre")),
        ("System", format!("{} {}", field(&s.version), if s.arch == 1 { "x86_64" } else { "aarch64" })),
        ("Up for", how_long(s.uptime_ms)),
        ("Programs", format!("{} in the system, {} installed", count("/sys/apps"), count("/home/apps"))),
        ("Running", format!("{} processes", s.nproc)),
    ];
    let screen = rt::win::screen_info();
    if screen.width > 0 {
        all.push(("Screen", format!("{} × {}, {} Hz", screen.width, screen.height, screen.refresh)));
        all.push(("Look", format!("Alovira, {}", if rt::config_get(config::THEME) & 1 != 0 { "dark" } else { "light" })));
    } else {
        all.push(("Mode", "text".into()));
    }
    let cpu = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = cpu.lines().find_map(|l| l.strip_prefix("model name")).map_or("unknown", |l| l.trim_start_matches(['\t', ' ', ':']));
    all.push(("Processor", format!("{model} ({})", s.ncpu)));
    all.push(("Memory", used(s.total_mem - s.free_mem, s.total_mem)));
    if let Ok(d) = rt::fs::space("/home") {
        all.push(("Home", used(d.total - d.free, d.total)));
    }
    let sound = rt::audio::info();
    if sound.present != 0 {
        all.push(("Sound", field(&sound.driver)));
    }
    let net = rt::net::info();
    if net.up != 0 {
        let [a, b, c, d] = net.ip;
        let address = if net.has_ip != 0 { format!("{a}.{b}.{c}.{d}") } else { "no address yet".into() };
        all.push(("Network", format!("{address} ({})", field(&net.driver))));
    }
    let power = rt::power_info();
    if power.batteries > 0 && power.percent <= 100 {
        all.push(("Battery", format!("{}%", power.percent)));
    }
    all
}

/// A text whose color goes from one to the other.
fn blended(text: &str, from: [u8; 3], to: [u8; 3]) -> String {
    let last = text.chars().count().saturating_sub(1).max(1);
    let mut all = String::from("\x1b[1m");
    for (i, c) in text.chars().enumerate() {
        let [r, g, b] = [0, 1, 2].map(|k| (usize::from(from[k]) * (last - i) + usize::from(to[k]) * i) / last);
        _ = write!(all, "\x1b[38;2;{r};{g};{b}m{c}");
    }
    all + "\x1b[0m"
}

/// A share as a line of so many columns, the full part in the color of names.
const BAR: usize = 12;

fn bar(value: &str) -> Option<String> {
    let share: usize = value.split_once('%')?.0.parse().ok().filter(|s| *s <= 100)?;
    // In eighths of a column, so that it also moves a little.
    let full = (share * BAR * 8 + 50) / 100;
    let part = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'][full % 8];
    let line = "█".repeat(full / 8) + if full % 8 > 0 { part.to_string() } else { String::new() }.as_str();
    let [r, g, b] = GOLD;
    Some(format!("\x1b[38;2;{r};{g};{b}m{line}\x1b[0;2m{}\x1b[0m ", "░".repeat(BAR - full.div_ceil(8))))
}

/// How many columns a text takes: all of ours are of single signs.
fn wide((name, value): &Fact) -> usize {
    value.chars().count() + if name.is_empty() { 0 } else { NAMES } + if bar(value).is_some() { BAR + 1 } else { 0 }
}

/// Where the values begin.
const NAMES: usize = 11;

/// The lines for a terminal that is so wide.
fn page(logo: &[String], facts: &[Fact], columns: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for (name, value) in facts {
        if name.is_empty() {
            lines.push(blended(value, GOLD, BLUE));
            lines.push(blended(&"━".repeat(value.chars().count().max(24)), GOLD, BLUE));
        } else {
            let [r, g, b] = GOLD;
            lines.push(format!("\x1b[1;38;2;{r};{g};{b}m{name:<NAMES$}\x1b[0m{}{value}", bar(value).unwrap_or_default()));
        }
    }
    let most = facts.iter().map(wide).max().unwrap_or(0);
    if logo.is_empty() || columns < LOGO + GAP + most {
        return logo.iter().chain(&lines).cloned().collect();
    }
    // The shorter one stands in the middle of the other.
    let rows = logo.len().max(lines.len());
    let (above_logo, above_lines) = ((rows - logo.len()) / 2, (rows - lines.len()) / 2);
    let blank = " ".repeat(LOGO);
    let row = |y: usize| {
        let left = y.checked_sub(above_logo).and_then(|i| logo.get(i)).unwrap_or(&blank);
        let right = y.checked_sub(above_lines).and_then(|i| lines.get(i)).map_or("", String::as_str);
        format!("{left}{}{right}", " ".repeat(GAP))
    };
    (0..rows).map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(logo: &[String], columns: usize) -> Vec<String> {
        page(logo, &[("", "me@ochre".to_owned()), ("Up for", how_long(90 * 60_000))], columns)
    }

    #[test]
    fn two_points_share_a_cell_and_nothing_stays_empty() {
        let (red, blue, none) = (0xffff_0000, 0xff00_00ff, 0x10ff_ffff);
        let p = image::Image { width: 2, height: 4, pixels: vec![red, none, blue, blue, none, red, none, none] };
        let rows = blocks(&p);
        assert_eq!(rows[0], "\x1b[38;2;255;0;0;48;2;0;0;255m▀\x1b[0m\x1b[38;2;0;0;255m▄\x1b[0m");
        assert_eq!(rows[1], " \x1b[38;2;255;0;0m▀\x1b[0m");
    }

    #[test]
    fn the_logo_is_beside_what_is_told_or_above_it() {
        let logo = vec![" ".repeat(LOGO); LOGO_HIGH / 2];
        assert_eq!(shown(&logo, 100).len(), 16);
        assert_eq!(shown(&logo, 40).len(), 16 + 3);
        assert!(shown(&[], 80)[2].ends_with("1 hour, 30 minutes"));
    }

    #[test]
    fn only_what_changed_is_written_again() {
        let old = ["a", "b", "c"].map(str::to_owned);
        assert_eq!(changes(&old, &old, 24), "");
        let new = ["x", "b", "y"].map(str::to_owned);
        assert_eq!(changes(&old, &new, 24), "\x1b[3A\rx\x1b[K\x1b[3B\r\x1b[1A\ry\x1b[K\x1b[1B\r");
        // The first line is above the window.
        assert_eq!(changes(&old, &new, 3), "\x1b[1A\ry\x1b[K\x1b[1B\r");
    }

    #[test]
    fn times_and_shares() {
        assert_eq!(how_long(59_000), "less than a minute");
        assert_eq!(how_long((1440 + 61) * 60_000), "1 day, 1 hour, 1 minute");
        assert!(used(1 << 20, 4 << 20).starts_with("25% (1"));
        assert!(used(5, 0).starts_with("0% "));
        assert!(bar("25% (1M of 4M)").unwrap().contains("m███\x1b[0;2m░░░░░░░░░\x1b"));
        assert!(bar("26% (1M of 4M)").unwrap().contains("m███▏\x1b[0;2m░░░░░░░░\x1b"));
        assert!(bar("0% ").unwrap().contains("m\x1b[0;2m░░░░░░░░░░░░\x1b") && bar("100% ").unwrap().contains("m████████████\x1b[0;2m\x1b"));
        assert!(bar("Ochre 100%").is_none() && bar("101%").is_none());
    }
}
