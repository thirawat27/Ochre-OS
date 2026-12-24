//! The programs that the desktop starts by itself. They are in a file of the user, one name in a
//! line, with `#` before those that are switched off.

use crate::{files, is_thai, programs};

const FILE: &str = "/home/.desktop/startup";
/// So that a damaged file cannot start any number of programs.
pub const MOST: usize = 32;
/// Programs that make no sense at the start. The desktop starts none of them, whoever wrote the
/// file: a picture of the screen, for one, would be taken in the name of the user.
const NEVER: [&str; 3] = ["taskmgr", "recovery", "shot"];

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub on: bool,
}

/// Whether this can be the name of a program: no path, nothing hidden.
pub fn is_name(n: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    !n.is_empty() && n.len() <= 64 && n.bytes().all(plain) && !n.starts_with('.')
}

pub fn parse(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for line in text.lines().map(str::trim) {
        let name = line.trim_start_matches('#').trim();
        if is_name(name) && !NEVER.contains(&name) && all.len() < MOST && all.iter().all(|e| e.name != name) {
            all.push(Entry { name: name.into(), on: !line.starts_with('#') });
        }
    }
    all
}

fn text(all: &[Entry]) -> String {
    all.iter().map(|e| format!("{}{}\n", if e.on { "" } else { "#" }, e.name)).collect()
}

pub fn read() -> Vec<Entry> {
    crate::apps::forget_titles();
    std::fs::read_to_string(FILE).map(|t| parse(&t)).unwrap_or_default()
}

pub fn write(all: &[Entry]) -> std::io::Result<()> {
    files::replace(FILE, text(all))
}

/// Programs to choose from, by name, with their titles.
pub fn installed() -> Vec<(String, String)> {
    let files = |dir: &str| rt::fs::read_dir(dir).unwrap_or_default().iter().filter(|d| d.is_dir == 0).map(|d| d.name().to_owned()).collect::<Vec<_>>();
    let system = files("/sys/apps").into_iter().filter_map(|n| programs::title(&n, is_thai()).map(|t| (n.clone(), t.to_owned())));
    let mut all: Vec<(String, String)> = system.collect();
    for file in files("/home/apps") {
        let name = file.strip_suffix(".oapp").unwrap_or(&file);
        if is_name(name) && all.iter().all(|a| a.0 != name) {
            all.push((name.into(), crate::apps::title_of(name).to_string()));
        }
    }
    all.retain(|a| !NEVER.contains(&a.0.as_str()));
    all.sort_by_key(|a| a.1.to_lowercase());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_read_as_it_was_written() {
        let all = [Entry { name: "files".into(), on: true }, Entry { name: "my-app.2".into(), on: false }];
        assert_eq!(text(&all), "files\n#my-app.2\n");
        assert_eq!(parse(&text(&all)), all);
    }

    #[test]
    fn only_names_of_programs_count() {
        let all = parse("files\n\n../evil\n/sys/apps/x\nfiles\nshot\n# clock \na b\n.hidden\n");
        assert_eq!(all, [Entry { name: "files".into(), on: true }, Entry { name: "clock".into(), on: false }]);
        let many: String = (0..100).map(|i| format!("p{i}\n")).collect();
        assert_eq!(parse(&many).len(), MOST);
    }
}
