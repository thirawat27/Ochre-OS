//! Apps in one file (`.oapp`, see `libs/storage/archive/src/app.rs`): what is in one, and what a program
//! finds in its own.

use alloc::string::String;
use alloc::vec::Vec;

use archive::app::{App, FILES, ICON, MANIFEST, Source};
use archive::{Error, Result};

use crate::fs::File;
use crate::sys::{self, call3};

/// Largest icon and largest manifest.
const MAX_SMALL: u64 = 1 << 20;

/// The processor that this program was built for.
pub const PROCESSOR: &str = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" };

struct Disk(File, u64);

impl Source for Disk {
    fn size(&self) -> u64 {
        self.1
    }

    fn read(&self, offset: u64, mut to: &mut [u8]) -> bool {
        if self.0.seek(offset as i64, abi::seek::SET).is_err() {
            return false;
        }
        while !to.is_empty() {
            match self.0.read(to) {
                Ok(n) if n > 0 => to = &mut to[n..],
                _ => return false,
            }
        }
        true
    }
}

/// An app file on a disk.
pub struct AppFile {
    disk: Disk,
    app: App,
}

impl AppFile {
    pub fn open(path: &str) -> Result<Self> {
        let file = File::open_read(path).map_err(|_| Error::Truncated)?;
        let size = file.stat().map_err(|_| Error::Truncated)?.size;
        let disk = Disk(file, size);
        Ok(Self { app: App::open(&disk)?, disk })
    }

    /// In bytes, as it is on the disk.
    pub fn size(&self) -> u64 {
        self.disk.1
    }

    /// What it says about itself, for `pkg::parse_app`.
    pub fn manifest(&self) -> Option<String> {
        String::from_utf8(self.read(MANIFEST, MAX_SMALL).ok()?).ok()
    }

    /// A PNG file.
    pub fn icon(&self) -> Option<Vec<u8>> {
        self.read(ICON, MAX_SMALL).ok()
    }

    pub fn processors(&self) -> impl Iterator<Item = &str> {
        self.app.processors()
    }

    /// Whether it runs on this computer.
    pub fn runs_here(&self) -> bool {
        self.processors().any(|p| p == PROCESSOR)
    }

    /// Reads every part once, to find damage. Returns the first error.
    pub fn check(&self) -> Result<()> {
        self.app.parts.iter().try_for_each(|p| self.app.read(&self.disk, p, p.size).map(drop))
    }

    /// One of the files for the program, by its name below `files/`.
    pub fn file(&self, name: &str) -> Result<Vec<u8>> {
        self.read(&alloc::format!("{FILES}{name}"), u64::MAX)
    }

    /// The names of the files for the program.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.app.parts.iter().filter_map(|p| p.name.strip_prefix(FILES))
    }

    fn read(&self, name: &str, limit: u64) -> Result<Vec<u8>> {
        self.app.read(&self.disk, self.app.part(name).ok_or(Error::UnknownFormat)?, limit)
    }
}

/// The file that a process of this user runs, 0 for this one.
pub fn program_file(pid: u32) -> Option<String> {
    let mut buf = alloc::vec![0u8; 1024];
    let n = usize::try_from(call3(sys::PROGRAM_FILE, pid as usize, buf.as_mut_ptr() as usize, buf.len())).ok()?;
    buf.truncate(n);
    (n <= 1024).then(|| String::from_utf8(buf).ok())?
}

/// The app file that this program came in, if it did.
pub fn own() -> Option<AppFile> {
    let path = program_file(0)?;
    archive::app::stem(&path)?;
    AppFile::open(&path).ok()
}

/// One of the files that came with this program: `file("levels/1.txt")` is `files/levels/1.txt` in
/// the app file.
pub fn file(name: &str) -> Option<Vec<u8>> {
    own()?.file(name).ok()
}
