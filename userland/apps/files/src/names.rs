//! Names of files, and what people read about them: sizes, times and kinds.

use std::cmp::Ordering;

use alovira::{CalendarNames, files, tr};

/// Longest name that the file systems take, in bytes.
pub const LONGEST: usize = 255;

/// The last part of a path.
pub fn name_of(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

/// The folder that something lies in. The root lies in itself.
pub fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rfind('/') {
        Some(0) | None => "/",
        Some(i) => &path[..i],
    }
}

/// Whether `path` is `folder` or lies somewhere in it.
pub fn is_in(path: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A path as somebody typed it, without `.`, `..` and spare slashes. `~` is the home folder.
pub fn tidy(typed: &str, folder: &str) -> String {
    let typed = typed.trim();
    let whole = match typed.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("/home{rest}"),
        _ if typed.starts_with('/') => typed.to_owned(),
        _ => format!("{folder}/{typed}"),
    };
    let mut parts: Vec<&str> = Vec::new();
    for p in whole.split('/') {
        match p {
            "" | "." => {}
            ".." => _ = parts.pop(),
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

/// Where the ending of a name begins: `a.txt` 1, `a.tar.gz` 1, `.hidden` at its end.
pub fn stem_len(name: &str) -> usize {
    let lower = name.to_ascii_lowercase();
    if let Some(stem) = [".tar.gz", ".tar.xz", ".tar.zst"].iter().find_map(|e| lower.strip_suffix(e)).filter(|s| !s.is_empty()) {
        return stem.len();
    }
    name.rfind('.').filter(|i| *i > 0).unwrap_or(name.len())
}

/// The name with a number that no other one has: `a.txt`, `a (2).txt`.
pub fn free_name(name: &str, is_dir: bool, taken: impl Fn(&str) -> bool) -> String {
    let at = if is_dir { name.len() } else { stem_len(name) };
    let (stem, ending) = name.split_at(at);
    numbered(stem, ending, taken)
}

/// The name for a copy next to the original: `a - Copy.txt`, `a - Copy (2).txt`.
pub fn copy_name(name: &str, is_dir: bool, taken: impl Fn(&str) -> bool) -> String {
    let at = if is_dir { name.len() } else { stem_len(name) };
    let (stem, ending) = name.split_at(at);
    numbered(&format!("{stem} - {}", tr("Copy")), ending, taken)
}

fn numbered(stem: &str, ending: &str, taken: impl Fn(&str) -> bool) -> String {
    let made = |n: u32| {
        let number = if n < 2 { String::new() } else { format!(" ({n})") };
        // A long name makes room for the number.
        let mut most = LONGEST.saturating_sub(number.len() + ending.len()).min(stem.len());
        while !stem.is_char_boundary(most) {
            most -= 1;
        }
        format!("{}{number}{ending}", &stem[..most])
    };
    (1..100_000).map(made).find(|n| !taken(n)).unwrap_or_else(|| made(100_000))
}

/// What is wrong with a name that somebody typed.
pub fn fault(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("Give it a name")
    } else if name.contains('/') || name.chars().any(char::is_control) {
        Some("A name cannot have a slash in it")
    } else if name == "." || name == ".." {
        Some("This name has a meaning of its own")
    } else if name.len() > LONGEST {
        Some("The name is too long")
    } else {
        None
    }
}

/// The order that people expect: `file 2` before `file 10`, and capitals make no difference.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let number = |i: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = i.next_if(char::is_ascii_digit) {
                        n.push(c);
                    }
                    n.trim_start_matches('0').to_owned()
                };
                let (n, m) = (number(&mut x), number(&mut y));
                match n.len().cmp(&m.len()).then_with(|| n.cmp(&m)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(c), Some(d)) => {
                (x.next(), y.next());
                match c.to_lowercase().cmp(d.to_lowercase()) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
        }
    }
}

/// What a file is, for people.
pub fn kind(name: &str, is_dir: bool) -> String {
    if is_dir {
        return tr("Folder").into();
    }
    if archive::app::stem(name).is_some() {
        return tr("App").into();
    }
    match (files::kind(name), name.rsplit_once('.').filter(|n| !n.0.is_empty())) {
        (Some("image"), _) => tr("Picture").into(),
        (Some("audio"), _) => tr("Sound").into(),
        (Some("video"), _) => tr("Video").into(),
        (Some("web"), _) => tr("Web page").into(),
        (Some("archive"), _) => tr("Archive").into(),
        (_, Some((_, "txt" | "md"))) => tr("Text").into(),
        (_, Some((_, e))) if e.len() <= 8 && alovira::is_thai() => format!("ไฟล์ {}", e.to_uppercase()),
        (_, Some((_, e))) if e.len() <= 8 => format!("{} file", e.to_uppercase()),
        _ => tr("File").into(),
    }
}

/// A time of the file system, short: today only the hour, this year without the year.
pub fn time(utc: u64, names: &CalendarNames) -> String {
    if utc == 0 {
        return String::new();
    }
    let zone = rt::config_get(abi::config::TZ_OFFSET) * 60;
    let local = |t: u64| (t as i64).saturating_add(zone).max(0) as u64;
    spell(local(utc), local(rt::time::now_ms() / 1000), rt::config_get(abi::config::CLOCK_12H) == 1, names)
}

/// The same with everything in it.
pub fn full_time(utc: u64, names: &CalendarNames) -> String {
    if utc == 0 {
        return tr("Unknown").into();
    }
    let zone = rt::config_get(abi::config::TZ_OFFSET) * 60;
    let t = (utc as i64).saturating_add(zone).max(0) as u64;
    let (y, mo, d, ..) = rt::time::civil(t);
    format!("{d} {} {} {}", names.months[month(mo)], y + names.year_offset, clock(t, rt::config_get(abi::config::CLOCK_12H) == 1))
}

fn month(m: u32) -> usize {
    (m as usize).clamp(1, 12) - 1
}

fn clock(t: u64, halves: bool) -> String {
    let (.., h, m, _) = rt::time::civil(t);
    if halves { format!("{}:{m:02} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" }) } else { format!("{h:02}:{m:02}") }
}

fn spell(t: u64, now: u64, halves: bool, names: &CalendarNames) -> String {
    let (y, mo, d, ..) = rt::time::civil(t);
    let (year, this_month, today, ..) = rt::time::civil(now);
    let day = format!("{d} {}", names.short_months[month(mo)]);
    if (y, mo, d) == (year, this_month, today) {
        clock(t, halves)
    } else if y == year {
        format!("{day} {}", clock(t, halves))
    } else {
        format!("{day} {}", y + names.year_offset)
    }
}

/// An error of the system, for people.
pub fn why(e: isize) -> &'static str {
    use abi::err;
    let e = e.unsigned_abs() as isize;
    tr(match e {
        err::ENOENT => "It is not there any more",
        err::EACCES | err::EPERM => "You are not allowed to do this",
        err::EROFS => "This place can only be read",
        err::ENOSPC => "The disk is full",
        err::EINVAL => "It cannot go there",
        err::EEXIST => "There is already something with this name",
        err::EIO => "The disk has an error",
        err::ENOTDIR => "This is not a folder",
        err::EBUSY => "Something is using it",
        e => err::name(e),
    })
}

/// "1 item", "12 items".
pub fn count(n: usize) -> String {
    if n == 1 { tr("1 item").into() } else { format!("{n} {}", tr("items")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_come_apart() {
        assert_eq!([name_of("/a/b.txt"), name_of("/a/b/"), name_of("/")], ["b.txt", "b", ""]);
        assert_eq!([parent("/a/b"), parent("/a/b/"), parent("/a"), parent("/")], ["/a", "/a", "/", "/"]);
        assert!(is_in("/a/b", "/a") && is_in("/a", "/a") && is_in("/a", "/") && !is_in("/ab", "/a"));
        let typed = ["/a//b/./c/..", "x", "~", "~/x", "..", "../../../..", " /a ", "~x"].map(|t| tidy(t, "/home/m"));
        assert_eq!(typed, ["/a/b", "/home/m/x", "/home", "/home/x", "/home", "/", "/a", "/home/m/~x"]);
    }

    #[test]
    fn a_new_name_is_free_and_keeps_the_ending() {
        let taken = |n: &str| ["a.txt", "a (2).txt", "b.tar.gz", "v1.2", ".rc"].contains(&n);
        assert_eq!(free_name("c.txt", false, taken), "c.txt");
        assert_eq!(free_name("a.txt", false, taken), "a (3).txt");
        assert_eq!(free_name("b.tar.gz", false, taken), "b (2).tar.gz");
        assert_eq!(free_name("v1.2", true, taken), "v1.2 (2)", "a folder has no ending");
        assert_eq!(free_name(".rc", false, taken), ".rc (2)");
        assert_eq!(copy_name("a.txt", false, taken), "a - Copy.txt");
        let long = "ก".repeat(85);
        let new = free_name(&long, false, |n| n == long);
        assert!(new.len() <= LONGEST && new.ends_with(" (2)"), "{new}");
    }

    #[test]
    fn bad_names_are_refused() {
        assert!(["a", "ไทย.txt", "...", "a b"].iter().all(|n| fault(n).is_none()));
        assert!(["", ".", "..", "a/b", "a\nb", &"x".repeat(256)].iter().all(|n| fault(n).is_some()));
    }

    #[test]
    fn numbers_in_names_count() {
        let mut all = ["file 10", "File 2", "file 1", "b", "a", "file 02x", "ไฟล์ 3", "ไฟล์ 12"];
        all.sort_by(|a, b| compare(a, b));
        assert_eq!(all, ["a", "b", "file 1", "File 2", "file 02x", "file 10", "ไฟล์ 3", "ไฟล์ 12"]);
        assert_ne!(compare("a", "A"), Ordering::Equal, "two files are never the same");
        assert_eq!(compare(&"9".repeat(50), &format!("1{}", "0".repeat(50))), Ordering::Less);
    }

    #[test]
    fn times_say_no_more_than_needed() {
        let names = &CalendarNames::ENGLISH;
        // 23 December 2026, 10:42.
        let now = 1_798_022_520;
        assert_eq!(rt::time::civil(now), (2026, 12, 23, 10, 42, 0));
        assert_eq!(spell(now - 3600, now, false, names), "09:42");
        assert_eq!(spell(now + 3 * 3600, now, true, names), "1:42 PM");
        assert_eq!(spell(now - 86_400, now, false, names), "22 Dec 10:42");
        assert_eq!(spell(now - 366 * 86_400, now, false, &CalendarNames::THAI), format!("22 {} 2568", CalendarNames::THAI.short_months[11]));
    }
}
