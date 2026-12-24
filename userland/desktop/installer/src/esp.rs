//! The boot partition of an installed system, mounted on `/boot` for root: which system the next
//! start loads, and how that is changed.
//!
//! There is room for two systems, each with its kernel and its image: the first in `boot/`, the
//! second in `boot/second/`. A new version takes the place of the one that is not in use (see
//! `update`), and the menu of the boot loader keeps the other one as its last entry. Within a
//! system, `initrd.tar` is the image with the desktop and `text.tar` the one without.
//!
//! The menu names what is in use. A file is written while nothing names it, read back, and only then
//! does the menu change. While the menu is replaced, a complete copy of the new one lies in a place
//! where the boot loader looks too. So a stop at any time leaves a system that starts, the old one
//! or the new one.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use pkg::update::Release;
use sha256::Sha256;

const MENU: &str = "boot/limine/limine.conf";
const NEW_MENU: &str = "boot/limine/limine.new";
const OLD_MENU: &str = "boot/limine/limine.old";
/// The boot loader reads this one if [`MENU`] is not there.
const SPARE: &str = "limine.conf";
const NEW_SPARE: &str = "limine.new";
const NEW_FILE: &str = "boot/image.new";
/// What is on every install medium, and only there.
const OF_MEDIUM: &str = "boot/desktop.txt";
/// There until a new version has started completely.
const ON_TRIAL: &str = "boot/trial.txt";
/// The last entry of a menu with two systems.
const PREVIOUS: &str = "\n/Previous version";
/// Only one program at a time changes the boot partition: who listens under this name.
const LOCK: &str = "ochre.boot";

/// Writes everything to the disk before the next change.
type Sync = Box<dyn Fn(&Path) -> io::Result<()>>;
/// Takes a part of a file.
pub type Take<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), String>;
/// Gives a file in parts.
pub type Fill<'a> = &'a mut dyn FnMut(Take) -> Result<(), String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Desktop,
    Text,
}

impl System {
    fn file(self) -> &'static str {
        match self {
            Self::Desktop => "initrd.tar",
            Self::Text => "text.tar",
        }
    }

    /// Where the installer puts it.
    pub fn image(self) -> String {
        Slot::First.image(self)
    }

    /// The menu of the boot loader for this system, from that of a medium.
    pub fn menu(self, menu: &str) -> String {
        menu.replace(&Self::Desktop.image(), &self.image())
    }
}

/// One of the two places for a system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    First,
    Second,
}

impl Slot {
    /// The place that the words of the kernel's command line name. Menus of the installer say nothing.
    pub fn of_words(words: &str) -> Self {
        if words.split_whitespace().any(|w| w == "slot=2") { Self::Second } else { Self::First }
    }

    fn other(self) -> Self {
        if self == Self::First { Self::Second } else { Self::First }
    }

    fn folder(self) -> &'static str {
        if self == Self::First { "boot" } else { "boot/second" }
    }

    fn at(self, file: &str) -> String {
        format!("{}/{file}", self.folder())
    }

    fn kernel(self) -> String {
        self.at("kernel")
    }

    fn image(self, system: System) -> String {
        self.at(system.file())
    }

    /// What [`About`] is stored in.
    fn about(self) -> String {
        self.at("system.txt")
    }
}

/// What is in a place while two systems are there.
#[derive(Clone, Debug, PartialEq)]
struct About {
    version: Release,
    kernel: [u8; 32],
    image: [u8; 32],
}

impl About {
    fn text(&self) -> String {
        format!("version {}\nkernel {}\nimage {}\n", self.version, &*sha256::hex(&self.kernel), &*sha256::hex(&self.image))
    }

    fn parse(text: &str) -> Option<Self> {
        let word = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' '));
        let sum = |name: &str| pkg::parse_hex::<32>(word(name)?);
        Some(Self { version: Release::parse(word("version")?).ok()?, kernel: sum("kernel")?, image: sum("image")? })
    }
}

/// The part of a menu that starts the system in use.
fn main_part(menu: &str) -> &str {
    menu.split_once(PREVIOUS).map_or(menu, |(main, _)| main)
}

/// The place and the system that a part of a menu starts.
fn named(part: &str) -> Option<(Slot, System)> {
    let all = [Slot::First, Slot::Second].into_iter().flat_map(|p| [(p, System::Desktop), (p, System::Text)]);
    all.into_iter().find(|(p, s)| part.contains(&format!(":/{}", p.image(*s))))
}

/// The entries with other words about the two systems on the command line of the kernel, where
/// everybody can read them (`/proc/cmdline`).
fn with_words(entries: &str, words: &str) -> String {
    const LINE: &str = "    cmdline: ";
    let mut out = String::new();
    let mut lines = entries.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(old) = line.strip_prefix(LINE) {
            let of_others = |w: &&str| !["slot=", "previous=", "newer="].iter().any(|name| w.starts_with(name));
            let all: Vec<&str> = old.split_whitespace().filter(of_others).chain([words]).collect();
            out += &format!("{LINE}{}\n", all.join(" "));
        } else {
            out += &format!("{line}\n");
            if line.starts_with("    path: ") && !lines.peek().is_some_and(|l| l.starts_with(LINE)) {
                out += &format!("{LINE}{words}\n");
            }
        }
    }
    out
}

/// The menu that starts the system in `slot`, from that of its version (`menu`), and as the last
/// entry the one that `old` starts, with its version.
fn menu_of_two(menu: &str, (slot, system): (Slot, System), version: &Release, old: &str, old_version: &Release) -> String {
    let number = |s: Slot| if s == Slot::First { 1 } else { 2 };
    let menu = main_part(menu)
        .replace(&format!(":/{}", Slot::First.kernel()), &format!(":/{}", slot.kernel()))
        .replace(&format!(":/{}", System::Desktop.image()), &format!(":/{}", slot.image(system)));
    let menu = with_words(&menu, &format!("slot={} previous={old_version}", number(slot)));
    // Of the old menu only its first entry: what starts without choosing anything.
    let entry = format!("\n{}", main_part(old));
    let entry = entry.split("\n/").nth(1).and_then(|e| e.split_once('\n')).map_or("", |(_, lines)| lines);
    let entry = with_words(entry.trim_end(), &format!("slot={} newer={version}", number(slot.other())));
    format!("{}\n{PREVIOUS} (Ochre OS {old_version})\n{entry}", menu.trim_end())
}

/// Where the parts of a new version come from.
pub struct NewPart<'a> {
    pub size: u64,
    pub sum: [u8; 32],
    pub fill: Fill<'a>,
}

pub struct Esp {
    root: PathBuf,
    sync: Sync,
    /// The place of the system that runs, and its version.
    runs: (Slot, Release),
    /// It was chosen in the boot menu as the previous version.
    chosen: bool,
    /// Closed when the program ends.
    _lock: Option<rt::fs::File>,
}

impl Esp {
    /// The one that the running system was started from. The error says why there is none to change.
    pub fn of_this_computer() -> Result<Self, String> {
        let sync = |any: &Path| {
            let path = any.to_string_lossy();
            rt::fs::File::open_read(&path).and_then(|f| f.sync()).map_err(|e| io::Error::other(abi::err::name(e)))
        };
        let words = fs::read_to_string("/proc/cmdline").unwrap_or_default();
        let version = Release::of_system(abi::VERSION).map_err(|e| e.to_string())?;
        let chosen = words.split_whitespace().any(|w| w.starts_with("newer="));
        let esp = Self { root: "/boot".into(), sync: Box::new(sync), runs: (Slot::of_words(&words), version), chosen, _lock: None };
        if ![MENU, SPARE].iter().any(|m| esp.at(m).exists()) {
            return Err("this system was not started from a fixed disk that it is installed on, so there is nothing to change. \
                        Install it first ('admin installer --list' shows the disks)"
                .into());
        }
        if esp.at(OF_MEDIUM).exists() {
            return Err("this is the install medium. Install the system on a disk and start it from there".into());
        }
        Ok(esp)
    }

    /// The same, if the running system is also the one that the next start loads.
    pub fn of_this_system() -> Result<Self, String> {
        let esp = Self::of_this_computer()?;
        esp.check_runs()?;
        Ok(esp)
    }

    fn check_runs(&self) -> Result<(), String> {
        let menu = self.menu().map_err(|e| format!("the boot menu cannot be read: {e}"))?;
        if named(main_part(&menu)).is_none_or(|(slot, _)| slot == self.runs.0) {
            Ok(())
        } else if !self.chosen {
            Err("another version of the system is installed and begins with the next start. Restart first: reboot. Or stay with this one: admin update back"
                .into())
        } else {
            Err("this is the previous version, chosen in the boot menu. Restart to use the other one, or stay with this one: admin update back".into())
        }
    }

    /// Keeps other programs from changing the boot partition until this one ends.
    pub fn lock(mut self) -> Result<Self, String> {
        let fd = rt::local::listen(LOCK, 1).map_err(|e| match -e {
            abi::err::EADDRINUSE => "another program is changing the system already. Wait until it is done".to_owned(),
            e => format!("the boot partition cannot be locked: {}", abi::err::name(-e)),
        })?;
        self._lock = Some(rt::fs::File::from_fd(fd));
        Ok(self)
    }

    fn at(&self, name: impl AsRef<Path>) -> PathBuf {
        self.root.join(name)
    }

    fn sync(&self) -> io::Result<()> {
        // Any file of the volume will do.
        let any = [MENU, SPARE, OLD_MENU].map(|n| self.at(n)).into_iter().find(|p| p.exists());
        (self.sync)(&any.ok_or(io::ErrorKind::NotFound)?)
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        match fs::remove_file(self.at(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(self.at(from), self.at(to))?;
        self.sync()
    }

    fn write(&self, name: &str, text: &str) -> io::Result<()> {
        fs::write(self.at(name), text)?;
        self.sync()
    }

    /// The menu that the next start uses.
    fn menu(&self) -> io::Result<String> {
        fs::read_to_string(self.at(MENU)).or_else(|_| fs::read_to_string(self.at(SPARE)))
    }

    fn now(&self) -> Result<(Slot, System), String> {
        let menu = self.menu().map_err(|e| format!("the boot menu {} cannot be read: {e}", self.at(MENU).display()))?;
        named(main_part(&menu)).ok_or_else(|| format!("the boot menu {} names no system image", self.at(MENU).display()))
    }

    /// What the next start loads.
    pub fn next(&self) -> Result<System, String> {
        Ok(self.now()?.1)
    }

    /// Ends or takes back what an earlier run did not finish. Before any other change.
    pub fn tidy(&self) -> io::Result<()> {
        if !self.at(MENU).exists() {
            self.write(NEW_MENU, &fs::read_to_string(self.at(SPARE))?)?;
            self.rename(NEW_MENU, MENU)?;
        }
        for left in [SPARE, NEW_SPARE, NEW_MENU, OLD_MENU, NEW_FILE] {
            self.remove(left)?;
        }
        // A second system that the menu does not offer.
        let menu = self.menu()?;
        if let (Some((slot, _)), false) = (named(main_part(&menu)), menu.contains(PREVIOUS)) {
            self.files_of(slot.other()).iter().try_for_each(|f| self.remove(f))?;
        }
        self.sync()
    }

    fn files_of(&self, slot: Slot) -> [String; 4] {
        [slot.about(), slot.kernel(), slot.image(System::Desktop), slot.image(System::Text)]
    }

    /// Writes the image of a system that the menu does not name. `fill` gives its parts.
    pub fn put(&self, system: System, size: u64, sum: &[u8; 32], fill: Fill) -> Result<(), String> {
        self.put_file(&self.now()?.0.image(system), size, sum, fill)
    }

    fn put_file(&self, name: &str, size: u64, sum: &[u8; 32], fill: Fill) -> Result<(), String> {
        let done = self
            .put_new(size, sum, fill)
            .and_then(|()| self.remove(name).and_then(|()| self.rename(NEW_FILE, name)).map_err(|e| format!("the boot partition: {e}")));
        if done.is_err() {
            // The reason is more important than what this says.
            let _ = self.remove(NEW_FILE).and_then(|()| self.sync());
        }
        done
    }

    fn put_new(&self, size: u64, sum: &[u8; 32], fill: Fill) -> Result<(), String> {
        let failed = |e: io::Error| format!("the boot partition: {e}");
        let mut file = File::create(self.at(NEW_FILE)).map_err(failed)?;
        let (mut got, mut hash) = (0u64, Sha256::new());
        fill(&mut |part| {
            got += part.len() as u64;
            if got > size {
                return Err(DAMAGED.into());
            }
            hash.update(part);
            file.write_all(part).map_err(failed)
        })?;
        if got != size || hash.finish() != *sum {
            return Err(DAMAGED.into());
        }
        drop(file);
        self.sync().map_err(failed)?;
        // What the disk has now, not what was sent to it.
        if self.sum(NEW_FILE).map_err(failed)? == *sum { Ok(()) } else { Err("the disk did not keep what was written to it. Check the disk".into()) }
    }

    fn sum(&self, name: &str) -> io::Result<[u8; 32]> {
        let mut file = File::open(self.at(name))?;
        let (mut hash, mut buf) = (Sha256::new(), vec![0; 256 << 10]);
        loop {
            match file.read(&mut buf)? {
                0 => return Ok(hash.finish()),
                n => hash.update(&buf[..n]),
            }
        }
    }

    /// Makes the next start load `system`, whose image is there.
    pub fn switch(&self, system: System) -> Result<(), String> {
        let (slot, now) = self.now()?;
        let failed = |e: io::Error| format!("the boot partition: {e}. The system starts as before");
        let menu = self.menu().map_err(failed)?;
        let main = main_part(&menu);
        self.replace_menu(&(main.replace(&slot.image(now), &slot.image(system)) + &menu[main.len()..])).map_err(failed)
    }

    fn replace_menu(&self, menu: &str) -> io::Result<()> {
        self.write(NEW_SPARE, menu)?;
        self.rename(NEW_SPARE, SPARE)?;
        self.write(NEW_MENU, menu)?;
        // After a stop there may be none.
        if self.at(MENU).exists() {
            self.rename(MENU, OLD_MENU)?;
        }
        self.rename(NEW_MENU, MENU)?;
        self.tidy()
    }

    /// Deletes the image of a system that the menu does not name.
    pub fn delete(&self, system: System) -> io::Result<()> {
        let (slot, _) = self.now().map_err(io::Error::other)?;
        self.remove(&slot.image(system))?;
        self.sync()
    }

    /// Whether the image of a system is there and is this one.
    pub fn has(&self, system: System, image: &[u8]) -> bool {
        let Ok((slot, _)) = self.now() else { return false };
        let path = self.at(slot.image(system));
        fs::metadata(&path).is_ok_and(|m| m.len() == image.len() as u64) && fs::read(&path).is_ok_and(|b| b == image)
    }

    fn free(&self) -> Result<u64, String> {
        rt::fs::space(&self.root.to_string_lossy()).map(|s| s.free).map_err(|e| format!("the boot partition: {}", abi::err::name(e)))
    }

    /// An error if an image of `size` bytes does not fit.
    pub fn check_room(&self, size: u64) -> Result<(), String> {
        let (free, need) = (self.free()?, size + ROOM);
        if free >= need {
            return Ok(());
        }
        let (free, need) = (crate::ops::size(free), crate::ops::size(need));
        Err(format!(
            "the boot partition has {free} free and {need} are needed. The system starts as before. Delete what does not belong on /boot, then try again"
        ))
    }

    /// An error if another version of `size` bytes does not fit beside the one in use. The previous
    /// version may go.
    pub fn check_room_beside(&self, size: u64) -> Result<(), String> {
        self.room_beside(self.free()?, size)
    }

    fn room_beside(&self, free: u64, size: u64) -> Result<(), String> {
        let (slot, _) = self.now()?;
        let goes: u64 = self.files_of(slot.other()).iter().filter_map(|f| fs::metadata(self.at(f)).ok()).map(|m| m.len()).sum();
        let (free, need) = (free + goes, size + ROOM);
        if free >= need {
            return Ok(());
        }
        let (free, need) = (crate::ops::size(free), crate::ops::size(need));
        Err(format!(
            "the boot partition has room for {free}, and the new version needs {need} beside the one that runs. Nothing was changed. \
             A new installation makes a larger one on disks of 4 GiB and more: save your files ('backup'), install the new version from its medium, and bring them back"
        ))
    }

    /// Whether a new version is there that has not started completely.
    pub fn is_on_trial(&self) -> bool {
        self.at(ON_TRIAL).exists()
    }

    /// The version that runs has started completely.
    pub fn trial_is_over(&self) -> io::Result<()> {
        self.remove(ON_TRIAL)?;
        self.sync()
    }

    /// The other version that is there.
    #[cfg(test)]
    fn previous(&self) -> Option<Release> {
        let menu = self.menu().ok()?;
        let (slot, system) = named(&menu[main_part(&menu).len()..])?;
        let is_there = self.at(slot.kernel()).exists() && self.at(slot.image(system)).exists();
        self.about(slot).filter(|_| is_there).map(|a| a.version)
    }

    fn about(&self, slot: Slot) -> Option<About> {
        About::parse(&fs::read_to_string(self.at(slot.about())).ok()?)
    }

    /// Writes a new version beside the one that runs, in place of the previous one, and makes the
    /// next start load it. The one that runs becomes the last entry of the menu.
    pub fn install(&self, version: &Release, system: System, kernel: NewPart, image: NewPart) -> Result<(), String> {
        let failed = |e: io::Error| format!("the boot partition: {e}. The system starts as before");
        self.check_runs()?;
        self.tidy().map_err(failed)?;
        let done = self.install_beside(version, system, kernel, image);
        if done.is_err() {
            // What was written is of no use, and takes room.
            let _ = self.tidy();
        }
        done
    }

    fn install_beside(&self, version: &Release, system: System, kernel: NewPart, image: NewPart) -> Result<(), String> {
        let failed = |e: io::Error| format!("the boot partition: {e}. The system starts as before");
        let (slot, _) = self.now()?;
        let menu = self.menu().map_err(failed)?;
        if menu.contains(PREVIOUS) {
            // Its files go once the menu does not offer them.
            self.replace_menu(&with_words(main_part(&menu), if slot == Slot::First { "slot=1" } else { "slot=2" })).map_err(failed)?;
        }
        let to = slot.other();
        match fs::create_dir(self.at(to.folder())) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(failed(e)),
            _ => {}
        }
        let about = About { version: version.clone(), kernel: kernel.sum, image: image.sum };
        self.put_file(&to.kernel(), kernel.size, &kernel.sum, kernel.fill)?;
        self.put_file(&to.image(system), image.size, &image.sum, image.fill)?;
        self.write(&to.about(), &about.text()).map_err(failed)?;
        self.go_to(to, system, &about)
    }

    /// Makes the next start load the other version that is there. Returns which one that is.
    pub fn back(&self) -> Result<Release, String> {
        let failed = |e: io::Error| format!("the boot partition: {e}. The system starts as before");
        self.tidy().map_err(failed)?;
        let menu = self.menu().map_err(failed)?;
        let none = "there is no other version on this computer to go back to";
        let (slot, system) = named(&menu[main_part(&menu).len()..]).ok_or(none)?;
        let about = self.about(slot).ok_or("the description of the other version is damaged. The system starts as before")?;
        let is_whole = self.sum(&slot.kernel()).map_err(failed)? == about.kernel && self.sum(&slot.image(system)).map_err(failed)? == about.image;
        if !is_whole {
            return Err(format!("the files of version {} are damaged. The system starts as before", about.version));
        }
        self.go_to(slot, system, &about)?;
        Ok(about.version)
    }

    /// Changes the menu to a system that is there, whole and described.
    fn go_to(&self, slot: Slot, system: System, about: &About) -> Result<(), String> {
        let failed = |e: io::Error| format!("the boot partition: {e}");
        let (leaves, leaves_system) = self.now()?;
        // The desktop may have been added since it was described.
        if leaves == self.runs.0 {
            let (kernel, image) = (self.sum(&leaves.kernel()).map_err(failed)?, self.sum(&leaves.image(leaves_system)).map_err(failed)?);
            self.write(&leaves.about(), &About { version: self.runs.1.clone(), kernel, image }.text()).map_err(failed)?;
        }
        let leaving = self.about(leaves).ok_or("the description of the version in use is damaged. The system starts as before")?;
        let image = fs::read(self.at(slot.image(system))).map_err(failed)?;
        let menu = pkg::image::boot_menu(&image).map_err(|e| e.to_string())?;
        let menu = menu_of_two(&menu, (slot, system), &about.version, &self.menu().map_err(failed)?, &leaving.version);
        // Never a menu that starts something else than what was checked.
        if named(main_part(&menu)) != Some((slot, system)) || named(&menu[main_part(&menu).len()..]) != Some((leaves, leaves_system)) {
            return Err("the boot menu of the other version is not one that this version understands. The system starts as before".into());
        }
        if slot != self.runs.0 {
            self.write(ON_TRIAL, &format!("{}\n", about.version)).map_err(failed)?;
        }
        self.replace_menu(&menu).map_err(failed)?;
        if slot == self.runs.0 { self.trial_is_over().map_err(failed) } else { Ok(()) }
    }
}

const DAMAGED: &str = "the file is damaged or incomplete: it is not the one that was signed. Nothing was changed. Get it again, then try once more";
/// For the folders and the menus.
const ROOM: u64 = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    const START: &str = "timeout: 2\n\n/Ochre OS\n    protocol: limine\n    path: boot():/boot/kernel\n    module_path: boot():/boot/text.tar\n    module_cmdline: initrd\n\n/Ochre OS (verbose)\n    path: boot():/boot/kernel\n    cmdline: verbose\n    module_path: boot():/boot/text.tar\n";

    fn v(s: &str) -> Release {
        Release::parse(s).unwrap()
    }

    /// A system image of a version, with its menu.
    fn image(version: &str) -> Vec<u8> {
        let mut tar = pkg::image::Tar::new();
        tar.add_file("boot/limine.conf", START.replace("text.tar", "initrd.tar").replace("timeout: 2", &format!("timeout: 2\n# {version}")).as_bytes());
        tar.add_file("version.txt", version.as_bytes());
        tar.finish()
    }

    /// A boot partition in a folder, whose power goes off after so many writes.
    fn esp(name: &str) -> (Esp, Rc<Cell<usize>>) {
        let root = std::env::temp_dir().join(format!("ochre-esp-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("boot/limine")).unwrap();
        fs::write(root.join(MENU), START).unwrap();
        fs::write(root.join("boot/kernel"), b"kernel 1").unwrap();
        fs::write(root.join("boot/text.tar"), image("0.1.0")).unwrap();
        let left = Rc::new(Cell::new(usize::MAX));
        let n = left.clone();
        let sync = move |any: &Path| {
            assert!(any.exists());
            n.set(n.get().checked_sub(1).ok_or(io::Error::other("no power"))?);
            Ok(())
        };
        (Esp { root, sync: Box::new(sync), runs: (Slot::First, v("0.1.0")), chosen: false, _lock: None }, left)
    }

    fn put(e: &Esp, data: &[u8]) -> Result<(), String> {
        e.put(System::Desktop, data.len() as u64, &sha256::digest(data), &mut |take| data.chunks(3).try_for_each(&mut *take))
    }

    /// Installs a version whose kernel is called like it.
    fn update(e: &Esp, version: &str, system: System) -> Result<(), String> {
        let (kernel, image) = (format!("kernel {version}").into_bytes(), image(version));
        let sums = (sha256::digest(&kernel), sha256::digest(&image));
        e.install(
            &v(version),
            system,
            NewPart { size: kernel.len() as u64, sum: sums.0, fill: &mut |take| take(&kernel) },
            NewPart { size: image.len() as u64, sum: sums.1, fill: &mut |take| image.chunks(1000).try_for_each(&mut *take) },
        )
    }

    /// The boot loader: starts an entry of the menu, and says which kernel and version that is. Every
    /// entry has to start something whole.
    fn start(e: &mut Esp, previous: bool) -> String {
        let menu = e.menu().unwrap();
        let mut entries: Vec<&str> = menu.split("\n/").skip(1).collect();
        for entry in &entries {
            let line = |name: &str| entry.lines().find_map(|l| l.trim().strip_prefix(name)).unwrap_or_default();
            let file = |name| fs::read(e.at(line(name).strip_prefix("boot():/").unwrap())).unwrap_or_else(|x| panic!("{x}: {entry}"));
            let (kernel, image) = (file("path: "), file("module_path: "));
            let version =
                image.windows(5).rposition(|w| w == b"0.1.0" || w == b"0.2.0" || w == b"0.3.0").map(|i| String::from_utf8_lossy(&image[i..i + 5]).into_owned());
            assert!(kernel == b"kernel 1" && version.as_deref() == Some("0.1.0") || kernel == format!("kernel {}", version.unwrap()).as_bytes(), "{entry}");
        }
        assert_eq!(entries.iter().filter(|x| x.starts_with("Previous version")).count(), usize::from(menu.contains(PREVIOUS)));
        if previous {
            entries.reverse();
        }
        let words = entries[0].lines().find_map(|l| l.trim().strip_prefix("cmdline: ")).unwrap_or_default();
        let slot = Slot::of_words(words);
        assert!(entries[0].contains(&format!(":/{}\n", slot.kernel())), "{menu}");
        let kernel = fs::read_to_string(e.at(slot.kernel())).unwrap().replace("kernel 1", "0.1.0").replace("kernel ", "");
        (e.runs, e.chosen) = ((slot, v(&kernel)), words.contains("newer="));
        kernel
    }

    #[test]
    fn the_menu_goes_there_and_back() {
        let (e, _) = esp("both");
        assert_eq!(e.next(), Ok(System::Text));
        put(&e, b"the desktop").unwrap();
        assert_eq!(e.next(), Ok(System::Text));
        e.switch(System::Desktop).unwrap();
        assert_eq!(e.next(), Ok(System::Desktop));
        assert!(!e.menu().unwrap().contains("text.tar"));
        e.switch(System::Text).unwrap();
        e.delete(System::Desktop).unwrap();
        assert_eq!(e.menu().unwrap(), START);
        let names = fs::read_dir(e.at("boot/limine")).unwrap().count();
        assert!(names == 1 && !e.at(SPARE).exists() && !e.at("boot/initrd.tar").exists());
        let _ = fs::remove_dir_all(&e.root);
    }

    #[test]
    fn a_stop_at_any_time_leaves_a_system_that_starts() {
        let mut ends = [0, 0];
        for stop in 0..40 {
            let (e, left) = esp("stop");
            left.set(stop);
            let done = put(&e, b"the desktop").is_ok() && e.switch(System::Desktop).is_ok();
            // The menu is whole, and the image that it names is there and complete.
            let (menu, next) = (e.menu().unwrap(), e.next().unwrap());
            assert_eq!(menu, START.replace("text.tar", next.file()), "{stop}");
            let whole = if next == System::Desktop { b"the desktop".to_vec() } else { image("0.1.0") };
            assert_eq!(fs::read(e.at(next.image())).unwrap(), whole, "{stop}");
            assert!(!done || next == System::Desktop);
            ends[usize::from(next == System::Desktop)] += 1;
            // The next try goes on from there.
            left.set(usize::MAX);
            e.tidy().unwrap();
            assert_eq!(e.next(), Ok(next));
            if next == System::Text {
                put(&e, b"the desktop").unwrap();
                e.switch(System::Desktop).unwrap();
            }
            assert_eq!(e.next(), Ok(System::Desktop));
            assert!(e.at(MENU).exists() && !e.at(SPARE).exists() && !e.at(NEW_FILE).exists());
            let _ = fs::remove_dir_all(&e.root);
        }
        assert!(ends[0] > 3 && ends[1] > 3, "{ends:?}");
    }

    #[test]
    fn a_wrong_image_changes_nothing() {
        let (e, _) = esp("wrong");
        let sum = sha256::digest(b"good");
        let try_with = |data: &[u8]| e.put(System::Desktop, 4, &sum, &mut |take| take(data));
        for bad in [&b"goof"[..], b"goo", b"good and more", b""] {
            assert_eq!(try_with(bad), Err(DAMAGED.into()));
            assert!(!e.at("boot/initrd.tar").exists() && !e.at(NEW_FILE).exists());
        }
        assert_eq!(e.put(System::Desktop, 4, &sum, &mut |_| Err("gone".into())), Err("gone".into()));
        assert_eq!((e.menu().unwrap().as_str(), try_with(b"good")), (START, Ok(())));
        let _ = fs::remove_dir_all(&e.root);
    }

    #[test]
    fn a_new_version_and_the_one_before_it() {
        let (mut e, _) = esp("versions");
        assert_eq!((start(&mut e, false).as_str(), e.previous()), ("0.1.0", None));
        assert!(e.back().unwrap_err().contains("no other version"));
        // The next one, and it is chosen without the menu.
        update(&e, "0.2.0", System::Text).unwrap();
        assert!(e.is_on_trial() && e.previous() == Some(v("0.1.0")));
        // The one that runs is no longer the one that starts.
        assert!(e.check_runs().unwrap_err().contains("Restart first") && update(&e, "0.3.0", System::Text).is_err());
        assert_eq!(start(&mut e, false), "0.2.0");
        assert_eq!((e.runs.0, e.check_runs()), (Slot::Second, Ok(())));
        e.trial_is_over().unwrap();
        let menu = e.menu().unwrap();
        assert!(menu.contains("# 0.2.0\n") && menu.ends_with("\n\n/Previous version (Ochre OS 0.1.0)\n    protocol: limine\n    path: boot():/boot/kernel\n    cmdline: slot=1 newer=0.2.0\n    module_path: boot():/boot/text.tar\n    module_cmdline: initrd\n"), "{menu}");
        assert!(menu.contains("    cmdline: slot=2 previous=0.1.0\n") && menu.contains("    cmdline: verbose slot=2 previous=0.1.0\n"));
        // The desktop comes into the version in use and leaves the other alone.
        let desktop = image("0.2.0");
        put(&e, &desktop).unwrap();
        e.switch(System::Desktop).unwrap();
        e.delete(System::Text).unwrap();
        assert_eq!((e.next(), start(&mut e, false).as_str()), (Ok(System::Desktop), "0.2.0"));
        assert!(e.has(System::Desktop, &desktop) && !e.at("boot/initrd.tar").exists());
        // The previous one from the menu changes nothing but what runs.
        assert_eq!(start(&mut e, true), "0.1.0");
        assert!(e.check_runs().unwrap_err().contains("previous version") && !e.is_on_trial());
        // Now it stays.
        assert_eq!(e.back(), Ok(v("0.1.0")));
        assert!(!e.is_on_trial() && e.check_runs() == Ok(()));
        assert_eq!((start(&mut e, false).as_str(), e.previous()), ("0.1.0", Some(v("0.2.0"))));
        // And back to the newer one, with the desktop that it got.
        assert_eq!(e.back(), Ok(v("0.2.0")));
        assert_eq!((start(&mut e, false).as_str(), e.next()), ("0.2.0", Ok(System::Desktop)));
        // The version after that takes the place of the oldest.
        update(&e, "0.3.0", System::Desktop).unwrap();
        assert_eq!((start(&mut e, false).as_str(), e.runs.0, e.previous()), ("0.3.0", Slot::First, Some(v("0.2.0"))));
        assert!(!e.at("boot/text.tar").exists());
        let _ = fs::remove_dir_all(&e.root);
    }

    #[test]
    fn an_update_can_stop_at_any_time() {
        for round in 0..3 {
            let mut ends = [0, 0];
            for stop in 0..60 {
                let (mut e, left) = esp("update");
                if round > 0 {
                    // With a previous version, which has to go or to come back.
                    update(&e, "0.2.0", System::Text).unwrap();
                    assert_eq!(start(&mut e, false), "0.2.0");
                    e.trial_is_over().unwrap();
                }
                let (old, new) = [("0.1.0", "0.3.0"), ("0.2.0", "0.3.0"), ("0.2.0", "0.1.0")][round];
                let change = |e: &Esp| if round < 2 { update(e, new, System::Desktop) } else { e.back().map(drop) };
                left.set(stop);
                let done = change(&e).is_ok();
                // `start` looks at everything that the menu offers.
                left.set(usize::MAX);
                let now = start(&mut e, false);
                assert!(now == new || now == old && !done, "{round} {stop}: {now}");
                ends[usize::from(now == new)] += 1;
                // The next start tidies up, and then it can be done.
                e.tidy().unwrap();
                assert_eq!(start(&mut e, false), now);
                if now == old {
                    change(&e).unwrap_or_else(|x| panic!("{round} {stop}: {x}"));
                    assert_eq!(start(&mut e, false), new);
                }
                assert_eq!(e.previous(), Some(v(old)));
                for left in [SPARE, NEW_SPARE, NEW_MENU, OLD_MENU, NEW_FILE] {
                    assert!(!e.at(left).exists(), "{round} {stop}: {left}");
                }
                let _ = fs::remove_dir_all(&e.root);
                if done {
                    break;
                }
            }
            assert!(ends[0] > 5 && ends[1] > 2, "{round}: {ends:?}");
        }
    }

    #[test]
    fn a_damaged_version_is_not_used() {
        let (mut e, _) = esp("damaged");
        // It is cut off on its way.
        let part = |sum, data: &'static [u8]| (sum, data);
        let (kernel, short) = (part(sha256::digest(b"kernel 0.2.0"), b"kernel 0.2.0"), part([0; 32], b"half"));
        let done = e.install(
            &v("0.2.0"),
            System::Text,
            NewPart { size: 12, sum: kernel.0, fill: &mut |take| take(kernel.1) },
            NewPart { size: 9, sum: short.0, fill: &mut |take| take(short.1) },
        );
        assert_eq!(done, Err(DAMAGED.into()));
        assert!(!e.is_on_trial() && !e.at("boot/second/kernel").exists());
        assert_eq!((start(&mut e, false).as_str(), e.menu().unwrap().as_str()), ("0.1.0", START));
        // An image without a menu that this version understands.
        let odd = {
            let mut tar = pkg::image::Tar::new();
            tar.add_file("boot/limine.conf", b"/Other\n    path: boot():/vmlinuz\n");
            tar.finish()
        };
        let done = e.install(
            &v("0.2.0"),
            System::Text,
            NewPart { size: 12, sum: kernel.0, fill: &mut |take| take(kernel.1) },
            NewPart { size: odd.len() as u64, sum: sha256::digest(&odd), fill: &mut |take| take(&odd) },
        );
        assert!(done.unwrap_err().contains("boot menu"));
        assert_eq!(e.menu().unwrap(), START);
        // The previous version has changed on the disk.
        update(&e, "0.2.0", System::Text).unwrap();
        start(&mut e, false);
        fs::write(e.at("boot/kernel"), b"kernel ?").unwrap();
        assert!(e.back().unwrap_err().contains("damaged"));
        fs::write(e.at("boot/system.txt"), b"version ").unwrap();
        assert!(e.back().unwrap_err().contains("damaged"));
        assert_eq!(e.next(), Ok(System::Text));
        let _ = fs::remove_dir_all(&e.root);
    }

    #[test]
    fn the_previous_version_makes_room() {
        let (mut e, _) = esp("room");
        let size = image("0.1.0").len() as u64;
        assert!(e.room_beside(ROOM + 10, 10).is_ok());
        assert!(e.room_beside(ROOM + 9, 10).unwrap_err().contains("Nothing was changed"));
        update(&e, "0.2.0", System::Text).unwrap();
        start(&mut e, false);
        assert!(e.room_beside(ROOM + 10, size).is_ok());
        assert!(e.room_beside(ROOM + 10, 2 * size).is_err());
        let _ = fs::remove_dir_all(&e.root);
    }
}
