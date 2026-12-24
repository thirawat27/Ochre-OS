//! The boot partition of an installed system, mounted on `/boot` for root: which system image the
//! next start loads, and how that is changed.
//!
//! `boot/initrd.tar` is the image with the desktop and `boot/text.tar` the one without; the menu of
//! the boot loader names the one that is in use. An image is written while nothing names it, read
//! back, and only then does the menu change. While the menu is replaced, a complete copy of the new
//! one lies in a place where the boot loader looks too. So a stop at any time leaves a system that
//! starts, the old one or the new one.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha256::Sha256;

const MENU: &str = "boot/limine/limine.conf";
const NEW_MENU: &str = "boot/limine/limine.new";
const OLD_MENU: &str = "boot/limine/limine.old";
/// The boot loader reads this one if [`MENU`] is not there.
const SPARE: &str = "limine.conf";
const NEW_SPARE: &str = "limine.new";
const NEW_IMAGE: &str = "boot/image.new";
/// What is on every install medium, and only there.
const OF_MEDIUM: &str = "boot/desktop.txt";

/// Writes everything to the disk before the next change.
type Sync = Box<dyn Fn(&Path) -> io::Result<()>>;
/// Takes a part of an image.
pub type Take<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Desktop,
    Text,
}

impl System {
    pub fn image(self) -> &'static str {
        match self {
            Self::Desktop => "boot/initrd.tar",
            Self::Text => "boot/text.tar",
        }
    }

    /// The menu of the boot loader for this system, from that of any.
    pub fn menu(self, menu: &str) -> String {
        [Self::Desktop, Self::Text].iter().fold(menu.to_owned(), |m, s| m.replace(s.image(), self.image()))
    }
}

pub struct Esp {
    root: PathBuf,
    sync: Sync,
}

impl Esp {
    /// The one of the running system. The error says why there is none to change.
    pub fn of_this_system() -> Result<Self, String> {
        let sync = |any: &Path| {
            let path = any.to_string_lossy();
            rt::fs::File::open_read(&path).and_then(|f| f.sync()).map_err(|e| io::Error::other(abi::err::name(e)))
        };
        let esp = Self { root: "/boot".into(), sync: Box::new(sync) };
        if !esp.at("boot/kernel").exists() {
            return Err("this system was not started from a fixed disk that it is installed on, so there is nothing to change. \
                        Install it first ('admin installer --list' shows the disks)"
                .into());
        }
        if esp.at(OF_MEDIUM).exists() {
            return Err("this is the install medium. Install the system on a disk and start it from there".into());
        }
        Ok(esp)
    }

    fn at(&self, name: &str) -> PathBuf {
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

    /// What the next start loads.
    pub fn next(&self) -> Result<System, String> {
        let menu = self.menu().map_err(|e| format!("the boot menu {} cannot be read: {e}", self.at(MENU).display()))?;
        [System::Text, System::Desktop]
            .into_iter()
            .find(|s| menu.contains(s.image()))
            .ok_or_else(|| format!("the boot menu {} names no system image", self.at(MENU).display()))
    }

    /// Ends or takes back what an earlier run did not finish. Before any other change.
    pub fn tidy(&self) -> io::Result<()> {
        if !self.at(MENU).exists() {
            self.write(NEW_MENU, &fs::read_to_string(self.at(SPARE))?)?;
            self.rename(NEW_MENU, MENU)?;
        }
        for left in [SPARE, NEW_SPARE, NEW_MENU, OLD_MENU, NEW_IMAGE] {
            self.remove(left)?;
        }
        self.sync()
    }

    /// Writes the image of a system that the menu does not name. `fill` gives its parts.
    pub fn put(&self, system: System, size: u64, sum: &[u8; 32], fill: &mut dyn FnMut(Take) -> Result<(), String>) -> Result<(), String> {
        let done = self
            .put_new(size, sum, fill)
            .and_then(|()| self.remove(system.image()).and_then(|()| self.rename(NEW_IMAGE, system.image())).map_err(|e| format!("the boot partition: {e}")));
        if done.is_err() {
            // The reason is more important than what this says.
            let _ = self.remove(NEW_IMAGE).and_then(|()| self.sync());
        }
        done
    }

    fn put_new(&self, size: u64, sum: &[u8; 32], fill: &mut dyn FnMut(Take) -> Result<(), String>) -> Result<(), String> {
        let failed = |e: io::Error| format!("the boot partition: {e}");
        let mut file = File::create(self.at(NEW_IMAGE)).map_err(failed)?;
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
        let mut file = File::open(self.at(NEW_IMAGE)).map_err(failed)?;
        let (mut hash, mut buf) = (Sha256::new(), vec![0; 256 << 10]);
        loop {
            match file.read(&mut buf).map_err(failed)? {
                0 => break,
                n => hash.update(&buf[..n]),
            }
        }
        if hash.finish() == *sum { Ok(()) } else { Err("the disk did not keep what was written to it. Check the disk".into()) }
    }

    /// Makes the next start load `system`, whose image is there.
    pub fn switch(&self, system: System) -> io::Result<()> {
        let menu = system.menu(&self.menu()?);
        self.write(NEW_SPARE, &menu)?;
        self.rename(NEW_SPARE, SPARE)?;
        self.write(NEW_MENU, &menu)?;
        self.rename(MENU, OLD_MENU)?;
        self.rename(NEW_MENU, MENU)?;
        self.tidy()
    }

    /// Deletes the image of a system that the menu does not name.
    pub fn delete(&self, system: System) -> io::Result<()> {
        self.remove(system.image())?;
        self.sync()
    }

    /// Whether the image of a system is there and is this one.
    pub fn has(&self, system: System, image: &[u8]) -> bool {
        fs::metadata(self.at(system.image())).is_ok_and(|m| m.len() == image.len() as u64) && fs::read(self.at(system.image())).is_ok_and(|b| b == image)
    }

    /// An error if an image of `size` bytes does not fit.
    pub fn check_room(&self, size: u64) -> Result<(), String> {
        let space = rt::fs::space(&self.root.to_string_lossy()).map_err(|e| format!("the boot partition: {}", abi::err::name(e)))?;
        let need = size + ROOM;
        if space.free >= need {
            return Ok(());
        }
        let (free, need) = (crate::ops::size(space.free), crate::ops::size(need));
        Err(format!(
            "the boot partition has {free} free and {need} are needed. The system starts as before. Delete what does not belong on /boot, then try again"
        ))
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

    const START: &str = "/Ochre-OS\n    module_path: boot():/boot/text.tar\n\n/Ochre-OS (verbose)\n    module_path: boot():/boot/text.tar\n";

    /// A boot partition in a folder, whose power goes off after so many writes.
    fn esp(name: &str) -> (Esp, Rc<Cell<usize>>) {
        let root = std::env::temp_dir().join(format!("ochre-esp-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("boot/limine")).unwrap();
        fs::write(root.join(MENU), START).unwrap();
        fs::write(root.join("boot/text.tar"), b"text").unwrap();
        let left = Rc::new(Cell::new(usize::MAX));
        let n = left.clone();
        let sync = move |any: &Path| {
            assert!(any.exists());
            n.set(n.get().checked_sub(1).ok_or(io::Error::other("no power"))?);
            Ok(())
        };
        (Esp { root, sync: Box::new(sync) }, left)
    }

    fn put(e: &Esp, data: &[u8]) -> Result<(), String> {
        e.put(System::Desktop, data.len() as u64, &sha256::digest(data), &mut |take| data.chunks(3).try_for_each(&mut *take))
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
            assert_eq!(menu, next.menu(START), "{stop}");
            let image: &[u8] = if next == System::Desktop { b"the desktop" } else { b"text" };
            assert_eq!(fs::read(e.at(next.image())).unwrap(), image, "{stop}");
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
            assert!(e.at(MENU).exists() && !e.at(SPARE).exists() && !e.at(NEW_IMAGE).exists());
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
            assert!(!e.at("boot/initrd.tar").exists() && !e.at(NEW_IMAGE).exists());
        }
        assert_eq!(e.put(System::Desktop, 4, &sum, &mut |_| Err("gone".into())), Err("gone".into()));
        assert_eq!((e.menu().unwrap().as_str(), try_with(b"good")), (START, Ok(())));
        let _ = fs::remove_dir_all(&e.root);
    }
}
