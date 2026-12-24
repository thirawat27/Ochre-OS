//! `update`: looks for a new version of the system, and installs it beside the one that runs.
//!
//! A release has a signed description for each processor (`pkg::update`) and the packed parts that it
//! names. The newest one is behind an address that never changes. Everything is there and checked
//! before anything changes; `esp` tells how the new version gets its place. Settings starts this
//! program too, so there is one way to do it.

use std::io::Read;
use std::path::Path;

use archive::gunzip_parts;
pub use pkg::update::Update;
use pkg::update::{MAX_TEXT, Offer, Part, Release, Sums, description};
use sha256::Sha256;

use crate::esp::{Esp, Fill, NewPart, System, Take};
use crate::ops::size;
use crate::source::Source;

const USAGE: &str = "usage: update [check | install | back]
Shows the version of this system, and looks for a new one.
  update check             looks for a new version now
  admin update install     installs it beside the one that runs, for the next start
  admin update back        goes back to the version before
'check' and 'install' take the folder or the web address of another release too.";

/// The files of the newest release that is not an early one.
const NEWEST: &str = "https://github.com/thirawat27/Ochre-OS/releases/latest/download";
/// Those of one version.
const RELEASES: &str = "https://github.com/thirawat27/Ochre-OS/releases/download";
/// Who may sign a new version. A build for its own developer has one more key, `development.pub`.
const KEYS: &str = "/sys/update";
const DEVELOPMENT: &str = "development.pub";
/// Where root keeps what it downloads, and where a user does.
const OF_ROOT: &str = "/home/.ochre/update";
pub const OF_USER: &str = "/home/.desktop/update";
/// In the same folder: when it was looked for a version last, and which one was told of.
const LOOKED: &str = "looked";
const TOLD: &str = "told";
const DAY: u64 = 24 * 3600;
/// Left free on `/home`.
const SPARE: u64 = 32 << 20;
/// A new version is good when the desktop or the terminal has run for so long.
const STEADY_MS: u64 = 30_000;

#[cfg(target_arch = "x86_64")]
const ARCH: &str = "x86_64";
#[cfg(target_arch = "aarch64")]
const ARCH: &str = "aarch64";

pub fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // From Settings: smaller steps, and the password comes from there.
    let of_settings = args.first().is_some_and(|a| a == "--settings");
    if of_settings {
        args.remove(0);
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let step = if of_settings { 1 } else { 10 };
    let from = |w: &str| if w.starts_with('-') { Err(format!("unknown option {w}")) } else { From::named(w) };
    let done = match words[..] {
        [] | ["status"] => Ok(status()),
        ["check"] => check(&From::Newest),
        ["check", w] => from(w).and_then(|f| check(&f)),
        ["download"] => download(&From::Newest, step),
        ["download", w] => from(w).and_then(|f| download(&f, step)),
        ["install"] => root("install", of_settings).and_then(|()| install(&From::Newest, step)),
        ["install", w] => root("install", of_settings).and_then(|()| install(&from(w)?, step)),
        ["back"] => root("back", of_settings).and_then(|()| back()),
        ["daily"] => return daily(),
        ["started"] => return started(),
        _ => {
            println!("{USAGE}");
            std::process::exit(if matches!(words[..], ["--help"]) { 0 } else { 2 });
        }
    };
    let (text, code) = match done {
        Ok(text) => (text, 0),
        Err(e) => (format!("{}{e}.", if of_settings { "" } else { "update: " }), 1),
    };
    if code == 0 {
        println!("{text}");
    } else {
        eprintln!("{text}");
    }
    if !words.is_empty() {
        rt::log(&format!("update command: {}", text.lines().next().unwrap_or_default()));
    }
    std::process::exit(code);
}

fn root(what: &str, asks: bool) -> Result<(), String> {
    if rt::user::uid() == rt::user::ROOT {
        return Ok(());
    }
    if !asks {
        return Err(format!("only root may do this: admin update {what}"));
    }
    // One line, from the program that started this one.
    let mut line = String::new();
    std::io::stdin().take(abi::user::MAX_PASSWORD as u64 + 1).read_to_string(&mut line).map_err(|e| e.to_string())?;
    rt::user::elevate(line.trim_end_matches('\n')).map_err(|_| "the password is wrong, or your account has none yet".into())
}

/// Where a release is.
enum From {
    Newest,
    Folder(String),
    Web(String),
}

impl From {
    fn named(what: &str) -> Result<Self, String> {
        let is_web = what.starts_with("https://") || what.starts_with("http://");
        let what = what.trim_end_matches('/');
        if is_web {
            Ok(Self::Web(what.into()))
        } else if Path::new(what).join(description(ARCH)).is_file() {
            Ok(Self::Folder(std::path::absolute(what).map_err(|e| e.to_string())?.to_string_lossy().into_owned()))
        } else {
            Err(format!("{what} has no {}. Name a folder with the files of a release, or a web address", description(ARCH)))
        }
    }

    fn source(&self) -> Source {
        match self {
            Self::Newest => Source::Web(NEWEST.into()),
            Self::Folder(f) => Source::Folder(f.clone()),
            Self::Web(a) => Source::Web(a.clone()),
        }
    }

    /// For the parts. The newest release may be another one by the time that they are read.
    fn source_of(&self, version: &Release) -> Source {
        match self {
            Self::Newest => Source::Web(format!("{RELEASES}/v{version}")),
            _ => self.source(),
        }
    }

    /// The description that is there, signed by somebody who may.
    fn newest(&self) -> Result<(Vec<u8>, Update), String> {
        let (name, mut file) = (description(ARCH), Vec::new());
        self.source()
            .read(&name, MAX_TEXT as u64, &mut |part| {
                file.extend_from_slice(part);
                if file.len() > MAX_TEXT { Err(format!("{name} is too large")) } else { Ok(()) }
            })
            .map_err(|e| match self {
                Self::Newest if e.ends_with("answers 404") => "there is no release yet".into(),
                _ => e,
            })?;
        let u = verified(&file)?;
        Ok((file, u))
    }
}

fn verified(file: &[u8]) -> Result<Update, String> {
    Update::verified(file, &keys()).map_err(|e| match e {
        pkg::Error::BadSignature => "the release is not signed by the makers of this system. It was not used".into(),
        e => format!("{}: {e}. It was not used", description(ARCH)),
    })
}

fn key_files() -> impl Iterator<Item = std::path::PathBuf> {
    std::fs::read_dir(KEYS).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "pub"))
}

fn keys() -> Vec<[u8; 32]> {
    key_files().filter_map(|p| pkg::parse_key(&std::fs::read_to_string(p).ok()?).ok()).collect()
}

/// The version that runs.
pub fn running() -> String {
    abi::VERSION.trim_start_matches("Ochre ").into()
}

pub fn is_newer(v: &Release) -> bool {
    Release::of_system(abi::VERSION).is_ok_and(|now| *v > now)
}

fn offer(u: &Update) -> Result<Offer, String> {
    let now = Release::of_system(abi::VERSION).map_err(|e| e.to_string())?;
    u.offer(ARCH, &now).map_err(|e| match e {
        pkg::Error::WrongArch(a) => format!("the release is for {a}, and this computer has {ARCH}"),
        e => e.to_string(),
    })
}

/// The other version on this computer, as the menu of the boot loader told the kernel: the previous
/// one, or the one in use if this is the previous one, chosen in the menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Others {
    pub previous: Option<Release>,
    pub newer: Option<Release>,
}

pub fn others() -> Others {
    others_in(&std::fs::read_to_string("/proc/cmdline").unwrap_or_default())
}

fn others_in(words: &str) -> Others {
    let word = |name: &str| words.split_whitespace().find_map(|w| Release::parse(w.strip_prefix(name)?).ok());
    Others { previous: word("previous="), newer: word("newer=") }
}

/// Whether the menu of the install medium started this system.
pub fn is_medium() -> bool {
    let words = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    words.split_whitespace().any(|w| ["medium", "install", "try"].contains(&w))
}

/// What the last look for a new version found, if it can be installed over this one and is not on
/// this computer already.
pub fn known() -> Option<Update> {
    let others = others();
    let is_there = |u: &Update| [&others.previous, &others.newer].into_iter().flatten().any(|v| *v == u.version);
    last_found().filter(|u| offer(u) == Ok(Offer::New) && !is_there(u) && !is_medium())
}

/// Whether the last look has found nothing newer.
pub fn is_newest() -> bool {
    last_found().is_some_and(|u| offer(&u) == Ok(Offer::Nothing))
}

/// It is checked again: anybody could have written the file.
fn last_found() -> Option<Update> {
    verified(&std::fs::read(format!("{OF_USER}/{}", description(ARCH))).ok()?).ok()
}

/// When it was looked for a new version last, in seconds since 1970.
pub fn last_look() -> Option<u64> {
    std::fs::read_to_string(format!("{OF_USER}/{LOOKED}")).ok()?.trim().parse().ok()
}

/// What has to be downloaded for this system.
pub fn weight(u: &Update) -> u64 {
    parts(here()).iter().map(|p| u.part(*p).packed).sum()
}

pub fn notes(u: &Update, thai: bool) -> &[String] {
    if thai && !u.notes_th.is_empty() { &u.notes_th } else { &u.notes }
}

/// Whether everything of it is there. Their contents are checked when they are used.
pub fn is_downloaded(u: &Update) -> bool {
    parts(here()).iter().all(|p| std::fs::metadata(of_user(*p)).is_ok_and(|m| m.len() == u.part(*p).packed))
}

/// Removes what the user has downloaded.
pub fn forget_parts() {
    Part::ALL.iter().for_each(|p| _ = std::fs::remove_file(of_user(*p)));
}

fn of_user(part: Part) -> String {
    format!("{OF_USER}/{}", part.file(ARCH))
}

fn here() -> System {
    if rt::fs::exists("/sys/system") { System::Desktop } else { System::Text }
}

fn parts(system: System) -> [Part; 2] {
    [Part::Kernel, if system == System::Desktop { Part::Desktop } else { Part::Text }]
}

fn told_of(u: &Update) -> String {
    let notes = notes(u, rt::config_get(abi::config::LANGUAGE) == 1).iter().map(|n| format!("\n  {n}"));
    format!("Ochre OS {} is there ({}). 'admin update install' installs it.{}", u.version, size(weight(u)), notes.collect::<String>())
}

fn status() -> String {
    let mut text = format!("Ochre OS {} ({ARCH}).", running());
    let others = others();
    if let Some(v) = &others.previous {
        text += &format!("\nVersion {v} is there too: 'admin update back' changes to it.");
    }
    if let Some(v) = &others.newer {
        text += &format!("\nIt was chosen in the boot menu, and version {v} begins with the next start. 'admin update back' stays with this one.");
    }
    // Only root sees the boot partition.
    if others.newer.is_none()
        && let (Ok(_), Err(e)) = (Esp::of_this_computer(), Esp::of_this_system())
    {
        text += &format!("\nNote: {e}.");
    }
    match (known(), last_look()) {
        (Some(u), _) => text + "\n" + &told_of(&u),
        (None, Some(t)) if is_newest() => {
            let (y, m, d, ..) = rt::time::civil((t as i64 + rt::config_get(abi::config::TZ_OFFSET) * 60).max(0) as u64);
            format!("{text}\nNo newer version was there on {y}-{m:02}-{d:02}. 'update check' looks again.")
        }
        _ => text + "\n'update check' looks for a new version.",
    }
}

fn check(from: &From) -> Result<String, String> {
    let (file, u) = from.newest()?;
    let offer = offer(&u)?;
    // Only what a user found is shown in Settings, and only that of a user is a user's to write.
    if rt::user::uid() == rt::user::DEFAULT_UID {
        let keep = || {
            std::fs::create_dir_all(OF_USER)?;
            if offer != Offer::New {
                // What is left of the last one is of no use any more.
                forget_parts();
            }
            std::fs::write(format!("{OF_USER}/{}", description(ARCH)), &file)?;
            std::fs::write(format!("{OF_USER}/{LOOKED}"), (rt::time::now_ms() / 1000).to_string())
        };
        keep().map_err(|e: std::io::Error| format!("{OF_USER}: {e}"))?;
    }
    match offer {
        Offer::New => Ok(told_of(&u)),
        Offer::Nothing => Ok(newest_already()),
        Offer::TooFar(v) => Err(too_far(&u, &v)),
    }
}

fn newest_already() -> String {
    format!("Ochre OS {} is the newest version.", running())
}

fn too_far(u: &Update, minimum: &Release) -> String {
    format!("version {} can only be installed over {minimum} or newer, and this is {}. Install {minimum} first", u.version, running())
}

/// Tells how far something is, in steps of so many percent.
struct Steps {
    what: &'static str,
    step: u64,
    said: u64,
}

impl Steps {
    fn tell(&mut self, done: u64, all: u64) {
        let now = done * 100 / all.max(1) / self.step * self.step;
        if now > self.said {
            self.said = now;
            println!("{}: {now} %", self.what);
        }
    }
}

/// Gets the parts of the newest version into the folder of the user, for `install` later.
fn download(from: &From, step: u64) -> Result<String, String> {
    if rt::user::uid() != rt::user::DEFAULT_UID {
        return Err("only the user of the desktop downloads without installing".into());
    }
    let (file, u) = from.newest()?;
    if offer(&u)? != Offer::New {
        return Err(newest_already().trim_end_matches('.').into());
    }
    std::fs::create_dir_all(OF_USER).and_then(|()| std::fs::write(format!("{OF_USER}/{}", description(ARCH)), &file)).map_err(|e| format!("{OF_USER}: {e}"))?;
    fetch(&from.source_of(&u.version), &u, here(), OF_USER, step)?;
    Ok("Downloaded.".into())
}

/// Downloads the parts of a version into a folder. Whole ones that are there already stay.
fn fetch(source: &Source, u: &Update, system: System, folder: &str, step: u64) -> Result<(), String> {
    let path = |p: Part| format!("{folder}/{}", p.file(ARCH));
    let missing: Vec<Part> = parts(system).into_iter().filter(|p| check_file(&path(*p), u.part(*p)).is_err()).collect();
    let all: u64 = missing.iter().map(|p| u.part(*p).packed).sum();
    let mut steps = Steps { what: "Downloading", step, said: 0 };
    let mut done = 0;
    for p in &missing {
        let _ = std::fs::remove_file(path(*p));
        // Of one that was stopped.
        let _ = std::fs::remove_file(path(*p) + ".new");
    }
    let space = rt::fs::space(folder).map_err(|e| format!("{folder}: {}", abi::err::name(e)))?;
    if space.free < all + SPARE {
        return Err(format!("/home has {} free, and {} are needed. Nothing was changed", size(space.free), size(all + SPARE)));
    }
    for p in missing {
        let (name, path, sums) = (p.file(ARCH), path(p), u.part(p));
        let new = format!("{path}.new");
        let mut get = || {
            let mut file = std::fs::File::create(&new).map_err(|e| format!("{new}: {e}"))?;
            let mut got = 0;
            source.read(&name, sums.packed, &mut |part| {
                got += part.len() as u64;
                if got > sums.packed {
                    return Err(damaged(&name));
                }
                done += part.len() as u64;
                steps.tell(done, all);
                std::io::Write::write_all(&mut file, part).map_err(|e| format!("{new}: {e}"))
            })?;
            drop(file);
            check_file(&new, sums).map_err(|_| damaged(&name))?;
            std::fs::rename(&new, &path).map_err(|e| format!("{path}: {e}"))
        };
        if let Err(e) = get() {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
    }
    Ok(())
}

fn damaged(name: &str) -> String {
    format!("{name} is damaged or incomplete: it is not the one that was signed. Nothing was changed. Try again later")
}

/// An error unless the packed file is the one that was signed.
fn check_file(path: &str, sums: &Sums) -> Result<(), String> {
    let wrong = |e: std::io::Error| format!("{path}: {e}");
    let mut file = std::fs::File::open(path).map_err(wrong)?;
    if file.metadata().map_err(wrong)?.len() != sums.packed {
        return Err(damaged(path));
    }
    let (mut hash, mut buf) = (Sha256::new(), vec![0; 256 << 10]);
    loop {
        match file.read(&mut buf).map_err(wrong)? {
            0 => break,
            n => hash.update(&buf[..n]),
        }
    }
    if hash.finish() == sums.packed_sha256 { Ok(()) } else { Err(damaged(path)) }
}

/// An error of reading or of unpacking.
struct Stop(String);

impl std::convert::From<archive::Error> for Stop {
    fn from(e: archive::Error) -> Self {
        Self(e.to_string())
    }
}

fn unpack(path: &str, take: Take) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    gunzip_parts::<Stop>(&mut |buf| file.read(buf).map_err(|e| Stop(e.to_string())), &mut |part| take(part).map_err(Stop)).map_err(|e| e.0)
}

fn install(from: &From, step: u64) -> Result<String, String> {
    let esp = Esp::of_this_system()?.lock()?;
    if esp.is_on_trial() {
        return Err("this version has not finished its first start. Wait a minute, then try again".into());
    }
    let system = esp.next()?;
    let (_, u) = from.newest()?;
    match offer(&u)? {
        Offer::New => {}
        Offer::Nothing => return Ok(newest_already()),
        Offer::TooFar(v) => return Err(too_far(&u, &v)),
    }
    let sums = parts(system).map(|p| *u.part(p));
    esp.check_room_beside(sums[0].size + sums[1].size)?;
    println!("Ochre OS {} ...", u.version);
    let folder = match from {
        From::Folder(f) => f.as_str(),
        _ => {
            std::fs::create_dir_all(OF_ROOT).map_err(|e| format!("{OF_ROOT}: {e}"))?;
            fetch(&from.source_of(&u.version), &u, system, OF_ROOT, step)?;
            OF_ROOT
        }
    };
    let paths = parts(system).map(|p| format!("{folder}/{}", p.file(ARCH)));
    paths.iter().zip(&sums).try_for_each(|(path, sums)| check_file(path, sums))?;
    rt::log("update command: writing");
    let (all, mut done) = (sums[0].size + sums[1].size, 0);
    let steps = std::cell::RefCell::new((Steps { what: "Installing", step, said: 0 }, &mut done));
    let write = |path: &str, take: Take| {
        unpack(path, &mut |part| {
            let (steps, done) = &mut *steps.borrow_mut();
            **done += part.len() as u64;
            steps.tell(**done, all);
            take(part)
        })
    };
    let (kernel, image): (Fill, Fill) = (&mut |take| write(&paths[0], take), &mut |take| write(&paths[1], take));
    esp.install(
        &u.version,
        system,
        NewPart { size: sums[0].size, sum: sums[0].sha256, fill: kernel },
        NewPart { size: sums[1].size, sum: sums[1].sha256, fill: image },
    )?;
    let _ = std::fs::remove_dir_all(OF_ROOT);
    Ok(format!(
        "Ochre OS {} is installed. It begins with the next start: reboot\nThis version stays in the boot menu as \"Previous version\": press a key while the computer starts.",
        u.version
    ))
}

fn back() -> Result<String, String> {
    let esp = Esp::of_this_computer()?.lock()?;
    let version = esp.back()?;
    Ok(if version.to_string() == running() {
        format!("Ochre OS {version} stays, also for the next start.")
    } else {
        format!("Ochre OS {version} begins with the next start: reboot\nYour files and settings stay as they are.")
    })
}

/// The service `update`: after the first complete start of a new version, it is no longer on trial.
fn started() {
    let Ok(esp) = Esp::of_this_system() else { return };
    if !esp.is_on_trial() {
        return;
    }
    let screen = || rt::proc::ps().iter().find(|p| ["desktop", "console"].contains(&p.name())).map(|p| p.pid);
    let (mut same, mut since) = (screen(), rt::time::uptime_ms());
    while same.is_none() || rt::time::uptime_ms() < since + STEADY_MS {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let now = screen();
        if now != same {
            (same, since) = (now, rt::time::uptime_ms());
        }
    }
    let done = esp.lock().and_then(|esp| esp.trial_is_over().and_then(|()| esp.tidy()).map_err(|e| e.to_string()));
    let _ = std::fs::remove_dir_all(OF_ROOT);
    rt::log(&match done {
        Ok(()) => format!("update: version {} has started completely", running()),
        Err(e) => format!("update: the first start is not marked as complete: {e}"),
    });
}

/// Whether it is time to look for a new version again. A build without the key of the releases never
/// does so by itself.
pub fn is_due() -> bool {
    let has_key = key_files().any(|p| p.file_name().is_some_and(|n| n != DEVELOPMENT));
    has_key && !is_medium() && rt::config_get(abi::config::UPDATES) == 1 && day_is_over(last_look(), rt::time::now_ms() / 1000)
}

/// A clock that was wrong does not put it off for long.
fn day_is_over(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|l| now.abs_diff(l) >= DAY)
}

/// What the desktop starts once a day: tells of a new version, once for each.
fn daily() {
    if !is_due() {
        return;
    }
    match check(&From::Newest) {
        Ok(_) => {}
        Err(e) => return rt::log(&format!("update: {e}")),
    }
    let told = format!("{OF_USER}/{TOLD}");
    let Some(u) = known() else { return };
    let version = u.version.to_string();
    if std::fs::read_to_string(&told).is_ok_and(|t| t.trim() == version) {
        return;
    }
    let title = alovira::tr("Ochre OS {version} is there").replace("{version}", &version);
    if rt::win::notify(&title, alovira::tr("See what is new and install it when it suits you."), "settings updates").is_ok() {
        let _ = std::fs::write(&told, version);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: [u8; 32] = [4; 32];

    fn sample(folder: &Path) -> Update {
        let part = |p: Part| {
            let contents = p.name().repeat(3000).into_bytes();
            let packed = archive::gzip(&contents);
            std::fs::write(folder.join(p.file(ARCH)), &packed).unwrap();
            Sums::of(&contents, &packed)
        };
        let v = |s| Release::parse(s).unwrap();
        Update {
            version: v("99.0.0"),
            arch: ARCH.into(),
            minimum: v("0.0.1"),
            kernel: part(Part::Kernel),
            desktop: part(Part::Desktop),
            text: part(Part::Text),
            notes: vec!["New.".into()],
            notes_th: vec!["ใหม่".into()],
        }
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let f = std::env::temp_dir().join(format!("ochre-update-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&f);
        std::fs::create_dir_all(&f).unwrap();
        f
    }

    #[test]
    fn files_are_checked_before_they_are_used() {
        let f = folder("files");
        let u = sample(&f);
        let path = f.join(Part::Kernel.file(ARCH)).to_string_lossy().into_owned();
        assert_eq!(check_file(&path, &u.kernel), Ok(()));
        let mut got = Vec::new();
        unpack(&path, &mut |p| {
            got.extend_from_slice(p);
            Ok(())
        })
        .unwrap();
        assert_eq!(sha256::digest(&got), u.kernel.sha256);
        // An error of the disk goes through.
        assert_eq!(unpack(&path, &mut |_| Err("full".into())), Err("full".into()));
        let good = std::fs::read(&path).unwrap();
        for bad in [&good[..good.len() - 1], &[&good[..], b"x"].concat(), &[b"y", &good[1..]].concat(), b""] {
            std::fs::write(&path, bad).unwrap();
            assert!(check_file(&path, &u.kernel).unwrap_err().contains("damaged"));
        }
        assert!(check_file(&f.join("none").to_string_lossy(), &u.kernel).is_err());
        let _ = std::fs::remove_dir_all(&f);
    }

    #[test]
    fn a_release_in_a_folder() {
        let f = folder("release");
        let name = f.to_string_lossy().into_owned();
        assert!(From::named(&name).is_err());
        let u = sample(&f);
        std::fs::write(f.join(description(ARCH)), u.signed(&SEED)).unwrap();
        // It is there, but this system does not know who signed it.
        let from = From::named(&name).unwrap();
        assert!(matches!(from, From::Folder(_)));
        assert!(from.newest().unwrap_err().contains("not signed by the makers"));
        assert!(matches!(From::named("http://10.0.2.2:80/x/"), Ok(From::Web(a)) if a == "http://10.0.2.2:80/x"));
        assert_eq!(offer(&u), Ok(Offer::New));
        let other = if ARCH == "x86_64" { "aarch64" } else { "x86_64" };
        assert!(offer(&Update { arch: other.into(), ..u.clone() }).unwrap_err().contains(other));
        assert_eq!(offer(&Update { version: Release::of_system(abi::VERSION).unwrap(), ..u.clone() }), Ok(Offer::Nothing));
        assert_eq!((notes(&u, true), notes(&u, false)), (&["ใหม่".to_owned()][..], &["New.".to_owned()][..]));
        assert_eq!(notes(&Update { notes_th: vec![], ..u.clone() }, true), ["New."]);
        let _ = std::fs::remove_dir_all(&f);
    }

    #[test]
    fn the_command_line_tells_of_the_other_version() {
        let v = |s| Release::parse(s).ok();
        assert_eq!(others_in(""), Others::default());
        assert_eq!(others_in("verbose slot=2 previous=0.1.0\n"), Others { previous: v("0.1.0"), newer: None });
        assert_eq!(others_in("slot=1 newer=0.2.0"), Others { previous: None, newer: v("0.2.0") });
        assert_eq!(others_in("previous= newer=x"), Others::default());
    }

    #[test]
    fn once_a_day() {
        assert!(day_is_over(None, 5) && day_is_over(Some(100), 100 + DAY) && !day_is_over(Some(100), 99 + DAY));
        // It was looked in the future: the clock was wrong.
        assert!(day_is_over(Some(9 * DAY), DAY) && !day_is_over(Some(DAY + 60), DAY));
    }
}
