//! The programs that the desktop starts by itself. They are in a file of the user, one name in a
//! line, with `#` before those that are switched off.

use alovira::{is_thai, programs};

pub const FILE: &str = "/home/.desktop/startup";
/// So that a damaged file cannot start any number of programs.
const MOST: usize = 32;
/// Programs that make no sense at the start.
const NEVER: [&str; 3] = ["taskmgr", "recovery", "shot"];

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub on: bool,
}

fn is_name(n: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    !n.is_empty() && n.len() <= 64 && n.bytes().all(plain) && !n.starts_with('.')
}

fn parse(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for line in text.lines().map(str::trim) {
        let name = line.trim_start_matches('#').trim();
        if is_name(name) && all.len() < MOST && all.iter().all(|e| e.name != name) {
            all.push(Entry { name: name.into(), on: !line.starts_with('#') });
        }
    }
    all
}

fn text(all: &[Entry]) -> String {
    all.iter().map(|e| format!("{}{}\n", if e.on { "" } else { "#" }, e.name)).collect()
}

pub fn read() -> Vec<Entry> {
    std::fs::read_to_string(FILE).map(|t| parse(&t)).unwrap_or_default()
}

/// Writes a new file first, so that a failed write leaves the old one.
pub fn write(all: &[Entry]) -> std::io::Result<()> {
    std::fs::create_dir_all("/home/.desktop")?;
    let new = format!("{FILE}.new");
    std::fs::write(&new, text(all))?;
    // The file systems of Ochre do not replace a file.
    _ = std::fs::remove_file(FILE);
    std::fs::rename(&new, FILE)
}

/// Programs to choose from, by name, with their titles.
pub fn installed() -> Vec<(String, String)> {
    let files = |dir: &str| rt::fs::read_dir(dir).unwrap_or_default().iter().filter(|d| d.is_dir == 0).map(|d| d.name().to_owned()).collect::<Vec<_>>();
    let mut all: Vec<(String, String)> =
        files("/sys/apps").into_iter().filter_map(|n| Some((programs::title(&n, is_thai())?.to_owned(), n))).map(|(t, n)| (n, t)).collect();
    for file in files("/home/apps") {
        let name = file.strip_suffix(".oapp").unwrap_or(&file);
        if is_name(name) && all.iter().all(|a| a.0 != name) {
            all.push((name.into(), name.into()));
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
        let all = parse("files\n\n../evil\n/sys/apps/x\nfiles\n# clock \na b\n.hidden\n");
        assert_eq!(all, [Entry { name: "files".into(), on: true }, Entry { name: "clock".into(), on: false }]);
        let many: String = (0..100).map(|i| format!("p{i}\n")).collect();
        assert_eq!(parse(&many).len(), MOST);
    }
}
