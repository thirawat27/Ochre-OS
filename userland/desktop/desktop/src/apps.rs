//! The programs that are installed.

use alovira::{is_thai, programs, tr};

/// What programs are for, in the order of the sheet.
pub const GROUPS: [&str; 6] = ["Everyday", "Look and make", "Learn", "Play", "System", "Yours"];

/// The programs of each of the first groups, in order.
const MEMBERS: [&[&str]; 5] = [
    &["files", "browser", "notepad", "calendar", "clock", "todo", "calc", "focus", "notes", "contacts", "ledger"],
    &["imageview", "wavplay", "paint", "studio3d", "colors", "mdview", "piano", "qr", "showcase"],
    &["mathquiz", "typing", "units", "charmap", "json", "regex", "convert", "manual"],
    &["chess", "sudoku", "mines", "snake", "blocks", "reversi", "memory", "merge"],
    &[
        "settings",
        "store",
        "terminal",
        "taskmgr",
        "disks",
        "usage",
        "archives",
        "compare",
        "network",
        "vault",
        "magnifier",
        "passgen",
        "hexview",
        "logs",
        "recovery",
    ],
];
const SYSTEM: usize = 4;
const STORE: usize = 5;

/// Parts of the system and tools for the Terminal.
const HIDDEN: [&str; 13] = ["desktop", "selftest", "shot", "sudo", "chmod", "chown", "id", "whoami", "passwd", "pkg", "installer", "hello", "opener"];

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    pub path: String,
    pub title: String,
    /// In [`GROUPS`].
    pub group: usize,
}

/// The files in a folder that are no folders.
fn files_in(dir: &str) -> Vec<String> {
    rt::fs::read_dir(dir).unwrap_or_default().iter().filter(|d| d.is_dir == 0 && !d.name().starts_with('.')).map(|d| d.name().to_owned()).collect()
}

/// The group of a program that has one of its own, and its place in it.
fn place_of(name: &str) -> Option<(usize, usize)> {
    MEMBERS.iter().enumerate().find_map(|(g, m)| Some((g, m.iter().position(|n| *n == name)?)))
}

/// All programs for the user, by group.
pub fn find() -> Vec<App> {
    let thai = is_thai();
    let mut all = Vec::new();
    for name in files_in("/sys/apps") {
        let Some(title) = programs::title(&name, thai).filter(|_| !HIDDEN.contains(&name.as_str())) else {
            continue;
        };
        let (group, order) = place_of(&name).unwrap_or((SYSTEM, usize::MAX));
        all.push((order, App { path: format!("/sys/apps/{name}"), title: title.into(), group, name }));
    }
    for file in files_in("/home/apps") {
        let name = archive::app::stem(&file).unwrap_or(&file).to_owned();
        // The one of the system starts, so it is the one to show.
        if all.iter().any(|(_, a)| a.name == name) {
            continue;
        }
        let path = format!("/home/apps/{file}");
        // Programs from the App Store and those in one file have a title in both languages.
        let manifest = if file == name {
            std::fs::read_to_string(format!("/home/apps/.pkg/{name}/PACKAGE")).ok().and_then(|t| pkg::parse_manifest(&t).ok())
        } else {
            rt::app::AppFile::open(&path).ok().and_then(|f| pkg::parse_app(&f.manifest()?).ok())
        };
        let title = manifest.filter(|m| m.name == name).map_or(name.clone(), |m| m.title_in(if thai { "th" } else { "en" }).to_owned());
        let (group, order) = place_of(&name).unwrap_or((STORE, usize::MAX));
        all.push((order, App { path, title, group, name }));
    }
    all.sort_by(|(a, x), (b, y)| (x.group, a, &x.title).cmp(&(y.group, b, &y.title)));
    all.into_iter().map(|a| a.1).collect()
}

/// Tells whether the programs in `/home/apps` are still the same.
pub fn signature() -> u64 {
    let of = |name: &str| name.bytes().fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
    rt::fs::read_dir("/home/apps").unwrap_or_default().iter().fold(0, |h, d| h.wrapping_add(of(d.name()).wrapping_mul(d.size | 1)))
}

pub fn launch(path: &str, args: &[String]) {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let name = path.rsplit('/').next().unwrap_or(path);
    match rt::proc::spawn(path, &args) {
        Ok(_) => rt::println!("desktop: started {name}"),
        Err(e) => {
            rt::println!("desktop: cannot start {name}: {}", abi::err::name(e));
            _ = rt::win::notify(tr("Cannot start the app"), &format!("{name}: {}", abi::err::name(e)), "");
        }
    }
}
