//! Apps in one file (`.oapp`): what they are called, and which ones the user trusts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use rt::app::AppFile;

use crate::lang::{is_thai, tr};
use crate::programs;

/// Where the apps of the user are.
const FOLDER: &str = "/home/apps";

/// What an app file says about itself.
#[derive(Clone, Debug)]
pub struct AppInfo {
    /// The name to start it by.
    pub name: String,
    pub version: pkg::Version,
    /// Of the file, in bytes.
    pub size: u64,
    manifest: pkg::Manifest,
}

impl AppInfo {
    /// Reads it, or tells why the file is no app for this computer.
    pub fn read(path: &str) -> Result<Self, String> {
        rt::fs::stat(path).map_err(|e| format!("{}: {}", tr("Cannot open the file"), rt::abi::err::name(e)))?;
        let damaged = |e: &dyn std::fmt::Display| format!("{} ({e})", tr("The file is damaged or no app."));
        let file = AppFile::open(path).map_err(|e| damaged(&e))?;
        let manifest = pkg::parse_app(&file.manifest().ok_or_else(|| damaged(&"PACKAGE"))?).map_err(|e| damaged(&e))?;
        if !file.runs_here() {
            let all: Vec<&str> = file.processors().collect();
            return Err(format!("{} {}.", tr("This computer cannot run it. It is made for:"), all.join(", ")));
        }
        Ok(Self { name: manifest.name.clone(), version: manifest.version.clone(), size: file.size(), manifest })
    }

    /// In the language of the system.
    pub fn title(&self) -> &str {
        self.manifest.title_in(if is_thai() { "th" } else { "en" })
    }

    /// In the language of the system.
    pub fn summary(&self) -> &str {
        self.manifest.summary_in(if is_thai() { "th" } else { "en" })
    }
}

/// Whether the user opened this file before. Files from elsewhere come without the permission to
/// run, and a stick or a card cannot keep one.
pub fn is_trusted(path: &str) -> bool {
    let own_disk = ["/home/", "/sys/", "/tmp/"].iter().any(|f| path.starts_with(f));
    own_disk && rt::fs::stat(path).is_ok_and(|s| s.mode & 0o100 != 0)
}

/// Whether a program with this name can be started.
pub fn is_installed(name: &str) -> bool {
    let places = [format!("/sys/apps/{name}"), format!("{FOLDER}/{name}"), format!("{FOLDER}/{name}.{}", archive::app::ENDING)];
    places.iter().any(|p| is_file(p))
}

fn is_file(path: &str) -> bool {
    rt::fs::stat(path).is_ok_and(|s| s.is_dir == 0)
}

/// What an app of the user says about itself, by the name it is started by.
pub fn manifest(name: &str) -> Option<pkg::Manifest> {
    let found = if is_file(&format!("{FOLDER}/{name}")) {
        pkg::parse_manifest(&std::fs::read_to_string(format!("{FOLDER}/.pkg/{name}/PACKAGE")).ok()?).ok()?
    } else {
        pkg::parse_app(&AppFile::open(&format!("{FOLDER}/{name}.{}", archive::app::ENDING)).ok()?.manifest()?).ok()?
    };
    (found.name == name).then_some(found)
}

thread_local! {
    /// By name, and whether it is the Thai one.
    static TITLES: RefCell<HashMap<(String, bool), Rc<str>>> = RefCell::default();
}

/// What a program is called on the screen, or its name where nobody knows more. It is kept until
/// [`forget_titles`], so it can be asked for in every frame.
pub fn title_of(name: &str) -> Rc<str> {
    let key = (name.to_owned(), is_thai());
    if let Some(known) = TITLES.with_borrow(|t| t.get(&key).cloned()) {
        return known;
    }
    let title: Rc<str> = match programs::title(name, key.1) {
        Some(t) => t.into(),
        None => manifest(name).map_or(name.into(), |m| m.title_in(if key.1 { "th" } else { "en" }).into()),
    };
    TITLES.with_borrow_mut(|t| t.insert(key, title.clone()));
    title
}

/// What the user knows the program in this file as. Show the path as well where it matters which
/// one it is: a program chooses its title itself.
pub fn name_at(path: &str) -> String {
    const LONGEST: usize = 48;
    let file = path.rsplit('/').next().unwrap_or(path);
    let is_app = path.strip_prefix(FOLDER).and_then(|p| p.strip_prefix('/')) == Some(file);
    let title = is_app.then(|| title_of(archive::app::stem(file).unwrap_or(file)));
    let title = in_one_line(title.as_deref().unwrap_or_default(), LONGEST);
    if title.trim().is_empty() { in_one_line(file, LONGEST) } else { title }
}

/// A text of somebody else in one line: without characters that nobody sees or that turn the order
/// around, and without its middle if it has more than `most`. The end of a path says the most.
pub fn in_one_line(text: &str, most: usize) -> String {
    let is_hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let all: Vec<char> = text.chars().filter(|c| !is_hidden(*c)).collect();
    if all.len() <= most {
        return all.into_iter().collect();
    }
    let (first, last) = (most / 3, most - most / 3 - 1);
    all[..first].iter().chain(&['…']).chain(&all[all.len() - last..]).collect()
}

pub fn forget_titles() {
    TITLES.with_borrow_mut(HashMap::clear);
}

/// The end of the name of a file in small letters, without the dot.
pub fn ending_of(path: &str) -> Option<String> {
    let (stem, ending) = path.rsplit('/').next()?.rsplit_once('.')?;
    (!stem.is_empty() && !ending.is_empty()).then(|| ending.to_ascii_lowercase())
}

/// The apps of the user that say they open files like this one, by name. The first one opens it if
/// the system has no program for it.
pub fn openers_of(path: &str) -> Vec<String> {
    let (Some(ending), Ok(folder)) = (ending_of(path), std::fs::read_dir(FOLDER)) else { return Vec::new() };
    let mut all: Vec<String> = folder.flatten().map(|e| format!("{FOLDER}/{}", e.file_name().to_string_lossy())).collect();
    all.retain(|p| can_remove(p) && is_trusted(p));
    all.sort();
    all.retain(|p| AppInfo::read(p).is_ok_and(|a| a.manifest.opens.contains(&ending)));
    all
}

pub fn trust(path: &str) {
    _ = rt::user::chmod(path, 0o755);
}

/// Copies an app file to the apps of the user, in place of an older one. Returns the new path.
pub fn add(path: &str) -> Result<String, String> {
    let info = AppInfo::read(path)?;
    if place_of(&info) == path {
        return Ok(path.into());
    }
    // The new one is whole before the old one goes away.
    let part = format!("{FOLDER}/.{}.new", info.name);
    let copied = std::fs::create_dir_all(FOLDER).and_then(|()| std::fs::copy(path, &part));
    let done = copied.map_err(|e| format!("{}: {e}", tr("Cannot add it"))).and_then(|_| place(&part, &info));
    if done.is_err() {
        _ = std::fs::remove_file(&part);
    }
    done
}

fn place_of(info: &AppInfo) -> String {
    format!("{FOLDER}/{}.{}", info.name, archive::app::ENDING)
}

/// Moves an app file on the disk of the user to the apps, in place of an older one. Returns the new
/// path.
pub fn place(file: &str, info: &AppInfo) -> Result<String, String> {
    AppFile::open(file).and_then(|f| f.check()).map_err(|e| format!("{} ({e})", tr("The file is damaged or no app.")))?;
    if Path::new("/sys/apps").join(&info.name).exists() || Path::new(FOLDER).join(&info.name).exists() {
        return Err(format!("{}: {}", tr("There is another app with this name already"), info.name));
    }
    let target = place_of(info);
    let moved = rt::user::chmod(file, 0o755).and_then(|()| rt::fs::rename(file, &target));
    moved.map(|()| target).map_err(|e| format!("{}: {}", tr("Cannot add it"), rt::abi::err::name(e)))
}

/// Takes an app away that [`add`] put there.
pub fn remove(path: &str) -> Result<(), String> {
    if !can_remove(path) {
        return Err(tr("This app is a part of the system.").into());
    }
    std::fs::remove_file(path).map_err(|e| format!("{}: {e}", tr("Cannot remove it")))?;
    // What the App Store knows about it.
    if let Some(name) = path.rsplit('/').next().and_then(archive::app::stem) {
        _ = std::fs::remove_dir_all(format!("{FOLDER}/.pkg/{name}"));
    }
    Ok(())
}

/// Whether it is one of the apps in one file of the user.
pub fn can_remove(path: &str) -> bool {
    path.strip_prefix(FOLDER).and_then(|p| p.strip_prefix('/')).is_some_and(|name| !name.contains('/') && archive::app::stem(name).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_hide_what_it_is() {
        assert_eq!(in_one_line("/home/a\u{202e}b\n\u{200b}.oapp", 50), "/home/ab.oapp");
        assert_eq!(in_one_line("abcdefghij", 10), "abcdefghij");
        assert_eq!(in_one_line("abcdefghijk", 10), "abc…fghijk");
        assert_eq!(in_one_line("ไทย", 3), "ไทย");
        assert_eq!(name_at("/home/tools/tidy.sh"), "tidy.sh");
        assert_eq!(name_at("/tmp/files"), "files", "not the program of the system with this name");
    }

    #[test]
    fn only_apps_of_the_user_can_go() {
        assert!(can_remove("/home/apps/paint.oapp"));
        for no in ["/sys/apps/paint", "/home/apps/paint", "/home/apps/../x.oapp", "/home/x.oapp", "/home/apps/.oapp", "/home/appsx/a.oapp"] {
            assert!(!can_remove(no), "{no}");
        }
    }

    #[test]
    fn a_file_has_the_ending_of_its_name() {
        let of = |p| ending_of(p);
        assert_eq!((of("/home/a.b/Report.DOCX"), of("x.tar.gz")), (Some("docx".into()), Some("gz".into())));
        assert_eq!([of("/home/a.b/report"), of("/home/.profile"), of("/home/a."), of("")], [const { None }; 4]);
    }

    #[test]
    fn a_folder_is_no_program() {
        let folder = std::env::temp_dir().join(format!("ochre-is-file-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        std::fs::write(folder.join("app"), "x").expect("a file");
        let is = |p: &Path| is_file(&p.to_str().expect("a plain name").replace('\\', "/"));
        let found = (is(&folder), is(&folder.join("app")), is(&folder.join("none")));
        std::fs::remove_dir_all(&folder).expect("cleaned up");
        assert_eq!(found, (false, true, false));
    }

    #[test]
    fn a_program_that_nobody_knows_has_its_name() {
        assert_eq!((&*title_of("no-such-app"), &*title_of("store")), ("no-such-app", programs::title("store", is_thai()).expect("a title")));
    }

    #[test]
    fn sticks_cannot_vouch_for_an_app() {
        assert!(!is_trusted("/usb0/game.oapp"));
    }
}
