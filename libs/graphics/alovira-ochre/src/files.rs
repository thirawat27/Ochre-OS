//! Which program opens a file, and how files are shown.

use std::io::Write;

/// Kinds of files that have a default program, and the programs that can open each. The first is
/// the default. The setting for it is `default.<kind>`.
pub const KINDS: [(&str, &[&str]); 9] = [
    ("text", &["notepad", "browser"]),
    ("web", &["browser", "notepad"]),
    ("image", &["imageview", "paint", "browser"]),
    ("audio", &["wavplay"]),
    ("video", &["video"]),
    ("archive", &["archives"]),
    ("json", &["json", "notepad", "browser"]),
    ("contact", &["contacts", "notepad"]),
    ("pdf", &["pdfview"]),
];

/// The kind of a file, by the end of its name.
pub fn kind(path: &str) -> Option<&'static str> {
    let name = path.to_ascii_lowercase();
    Some(match name.rsplit_once('.')?.1 {
        "png" | "bmp" | "jpg" | "jpeg" | "gif" => "image",
        "wav" | "mp3" | "flac" | "ogg" | "oga" | "opus" | "m4a" => "audio",
        "mp4" | "m4v" | "mov" | "3gp" | "webm" | "mkv" | "avi" | "mpg" | "mpeg" | "m1v" => "video",
        "json" => "json",
        "vcf" => "contact",
        "pdf" => "pdf",
        "htm" | "html" => "web",
        "zip" | "tar" | "gz" | "tgz" | "xz" | "txz" | "zst" | "tzst" | "7z" => "archive",
        "txt" | "md" | "ini" | "conf" | "cfg" | "log" | "csv" | "rs" | "c" | "h" | "toml" | "sh" | "xml" => "text",
        _ => return None,
    })
}

/// The program for a kind: the chosen one if it can open that kind, else the first that is
/// installed. So a wrong setting never starts something else. If there is none, it is the default,
/// which [`start`] shows in the App Store.
pub fn choice(kind: &str, chosen: Option<&str>) -> Option<&'static str> {
    choose(kind, chosen, crate::apps::is_installed)
}

/// The same for somebody who knows already what is installed.
pub fn choose(kind: &str, chosen: Option<&str>, has: impl Fn(&str) -> bool) -> Option<&'static str> {
    let (_, programs) = KINDS.iter().find(|k| k.0 == kind)?;
    let own = chosen.and_then(|c| programs.iter().find(|p| **p == c && has(p)));
    own.or_else(|| programs.iter().find(|p| has(p))).or(programs.first()).copied()
}

/// What starts for a file: the program for its kind, and if that is not here an app that opens such
/// files.
fn starter(program: Option<&str>, has: impl Fn(&str) -> bool, own: impl FnOnce() -> Option<String>) -> Option<String> {
    let here = program.filter(|p| has(p)).map(str::to_owned);
    here.or_else(own).or_else(|| program.map(str::to_owned))
}

/// Starts a program by its name. One that is not installed is shown in the App Store.
pub fn start(program: &str, args: &[&str]) -> Result<u32, isize> {
    match rt::proc::spawn(program, args) {
        Err(e) if e == -rt::abi::err::ENOENT => rt::proc::spawn("store", &[program]),
        done => done,
    }
}

/// The program that opens a file, as chosen in Settings.
pub fn program_for(path: &str) -> Option<&'static str> {
    let kind = kind(path)?;
    choice(kind, rt::settings::get_str(&format!("default.{kind}")).as_deref())
}

/// Opens a file with the program for it, or runs it when it is one. An app from outside asks
/// first, and so does a file that no program here can read. Returns whether that worked.
pub fn open(path: &str) -> bool {
    use std::io::Read;
    if archive::app::stem(path).is_some() {
        let own = if crate::apps::is_trusted(path) { rt::proc::spawn(path, &[]) } else { rt::proc::spawn("opener", &[path]) };
        return own.is_ok();
    }
    if is_script(path) {
        let own = if crate::apps::is_trusted(path) { rt::proc::spawn("terminal", &["--run", path]) } else { rt::proc::spawn("opener", &[path]) };
        return own.is_ok();
    }
    if let Some(program) = starter(program_for(path), crate::apps::is_installed, || crate::apps::openers_of(path).into_iter().next()) {
        return start(&program, &[path]).is_ok();
    }
    let mut start = Vec::new();
    _ = std::fs::File::open(path).and_then(|f| f.take(BEGINNING).read_to_end(&mut start));
    if start.starts_with(b"\x7fELF") {
        return rt::proc::spawn(path, &[]).is_ok();
    }
    // An app from the App Store may know what it is.
    rt::proc::spawn(if is_text(&start) { "notepad" } else { "opener" }, &[path]).is_ok()
}

/// How much of a file tells whether it is a text.
const BEGINNING: u64 = 4096;

/// Whether a file that begins like this is for people to read as it is. An empty one is.
fn is_text(start: &[u8]) -> bool {
    let is_wide = start.starts_with(b"\xff\xfe") || start.starts_with(b"\xfe\xff");
    (is_wide || !start.contains(&0)) && !start.starts_with(b"{\\rtf")
}

/// Whether it is a script in BASIC, which runs in a Terminal.
pub fn is_script(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, end)| end.eq_ignore_ascii_case("bas"))
}

/// What [`crate::program_icon`] shows for the file at a path: app files have an icon of their own.
pub fn icon_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    if archive::app::stem(name).is_some() { path } else { icon(name) }
}

/// Name of the icon for a file, in [`crate::program_icon`].
pub fn icon(name: &str) -> &'static str {
    if archive::app::stem(name).is_some() {
        return "app";
    }
    match kind(name) {
        Some("image") => "imageview",
        Some("audio") => "wavplay",
        Some("video") => "video",
        Some("web") => "browser",
        Some("archive") => "archives",
        Some(_) => "document",
        None if name.contains('.') => "document",
        None => "app",
    }
}

/// A number of bytes for people: "1.5 MB".
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let unit = (0..UNITS.len() - 1).find(|u| bytes >> (10 * (u + 1)) == 0).unwrap_or(UNITS.len() - 1);
    if unit == 0 { format!("{bytes} B") } else { format!("{:.1} {}", bytes as f64 / (1u64 << (10 * unit)) as f64, UNITS[unit]) }
}

/// Writes a whole file in place of the old one, which stays as it was if that fails. Makes the
/// folder if there is none.
pub fn replace(path: &str, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    if let Some((folder, _)) = path.rsplit_once('/').filter(|(f, _)| !f.is_empty()) {
        std::fs::create_dir_all(folder)?;
    }
    let new = format!("{path}.new");
    let done = std::fs::File::create(&new).and_then(|mut f| {
        f.write_all(bytes.as_ref())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&new, path)
    });
    if done.is_err() {
        _ = std::fs::remove_file(&new);
    }
    done
}

/// Whether a file is of a kind, which is given by the ends of names, without dots.
pub(crate) fn has_ending(name: &str, endings: &[String]) -> bool {
    endings.is_empty() || name.rsplit_once('.').is_some_and(|(stem, e)| !stem.is_empty() && endings.iter().any(|w| w.eq_ignore_ascii_case(e)))
}

/// The name for a new file of a kind: with its first ending unless it has one of them.
pub(crate) fn with_ending(name: &str, endings: &[String]) -> String {
    match endings.first() {
        Some(first) if !has_ending(name, endings) => format!("{name}.{first}"),
        _ => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_files_get_the_ending_of_their_kind() {
        let png = ["png".to_owned(), "bmp".to_owned()];
        assert!(has_ending("A.PNG", &png) && has_ending("a.bmp", &png) && has_ending("x", &[]));
        assert!(!has_ending("png", &png) && !has_ending(".png", &png) && !has_ending("a.txt", &png));
        assert_eq!(["a", "a.png", "a.BMP", "a.txt"].map(|n| with_ending(n, &png)), ["a.png", "a.png", "a.BMP", "a.txt.png"]);
        assert_eq!(with_ending("notes", &[]), "notes");
    }

    #[test]
    fn notepad_only_gets_what_people_can_read() {
        for text in [&b""[..], b"a,b\n", "\u{e44}\u{e17}\u{e22}".as_bytes(), b"caf\xe9", b"\xff\xfea\0b\0", b"\xfe\xff\0a\0b", b"{\"rtf\": 1}"] {
            assert!(is_text(text), "{text:?}");
        }
        for other in [&b"PK\x03\x04\x14\0\x06\0"[..], b"{\\rtf1\\ansi Hello}", b"\x89HDF\0"] {
            assert!(!is_text(other), "{other:?}");
        }
    }

    #[test]
    fn a_kind_opens_with_what_is_installed() {
        let of = |chosen, all: &'static [&'static str]| choose("image", chosen, |p| all.contains(&p));
        assert_eq!(of(None, &["browser"]), Some("browser"));
        assert_eq!(of(Some("paint"), &["browser", "imageview"]), Some("imageview"), "the chosen one is gone");
        assert_eq!(of(Some("paint"), &["browser", "paint"]), Some("paint"));
        assert_eq!(of(Some("terminal"), &["terminal"]), Some("imageview"), "to be found in the App Store");
        assert_eq!(choose("nothing", None, |_| true), None);
    }

    #[test]
    fn an_app_that_is_here_goes_before_one_that_is_not() {
        let own = || Some("/home/apps/tunes.oapp".to_owned());
        let of = |program, has: bool, own: Option<String>| starter(program, |_| has, || own);
        assert_eq!(of(Some("wavplay"), true, own()).as_deref(), Some("wavplay"));
        assert_eq!(of(Some("wavplay"), false, own()), own());
        assert_eq!(of(Some("wavplay"), false, None).as_deref(), Some("wavplay"), "to be found in the App Store");
        assert_eq!((of(None, false, own()), of(None, false, None)), (own(), None));
    }

    #[test]
    fn a_file_is_replaced_whole_or_not_at_all() {
        let folder = std::env::temp_dir().join(format!("ochre-replace-{}", std::process::id()));
        let place = |n: &str| folder.join(n).to_str().expect("a plain name").replace('\\', "/");
        let path = place("deep/list");
        replace(&path, "one").expect("a new file");
        replace(&path, "two").expect("in place of the old one");
        assert_eq!(std::fs::read_to_string(&path).expect("the file"), "two");
        // A folder cannot be replaced by a file, and nothing is left behind.
        assert!(replace(&place("deep"), "three").is_err());
        let left = std::fs::read_dir(&folder).expect("the folder").count();
        std::fs::remove_dir_all(&folder).expect("cleaned up");
        assert_eq!(left, 1);
    }

    #[test]
    fn a_wrong_setting_starts_nothing_else() {
        let of = |kind, chosen| choose(kind, chosen, |_| true);
        assert_eq!(of("text", None), Some("notepad"));
        assert_eq!(of("text", Some("browser")), Some("browser"));
        assert_eq!(of("text", Some("/home/evil")), Some("notepad"));
        assert_eq!(of("nothing", Some("notepad")), None);
    }

    #[test]
    fn files_have_a_kind_an_icon_and_a_size() {
        assert_eq!(kind("/home/A.PNG"), Some("image"));
        assert_eq!((kind("a.MP4"), icon("a.webm")), (Some("video"), "video"));
        assert_eq!((kind("README"), icon("README"), icon("a.xyz")), (None, "app", "document"));
        assert_eq!([0, 1023, 1024, 1536 << 10, 3 << 40].map(size), ["0 B", "1023 B", "1.0 KB", "1.5 MB", "3.0 TB"]);
    }
}
