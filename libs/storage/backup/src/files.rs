//! What a backup needs of the file system.

use std::io::{self, Read, Write};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// A link, with where it leads.
    Link(String),
    /// A device, a pipe and the like.
    Other,
}

/// What is known of a file, a folder or a link itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub kind: Kind,
    pub size: u64,
    /// Seconds since 1970.
    pub time: u64,
    pub mode: u16,
    pub uid: u32,
    pub gid: u32,
    /// The volume it is on and its number there.
    pub id: (u64, u64),
}

/// A new file.
pub trait Out: Write {
    /// Waits until everything is on the disk.
    fn sync(&mut self) -> io::Result<()>;
}

/// All paths are absolute, and no link at their end is followed.
pub trait Files {
    fn info(&self, path: &str) -> io::Result<Info>;
    /// The names in a folder.
    fn names(&self, folder: &str) -> io::Result<Vec<String>>;
    /// The volume of a folder, to which a link may lead.
    fn volume(&self, folder: &str) -> io::Result<u64>;
    fn open(&self, path: &str) -> io::Result<(Box<dyn Read>, Info)>;
    /// Makes a file that only its owner can read. It is an error if there is anything.
    fn create(&self, path: &str) -> io::Result<Box<dyn Out>>;
    /// The same for a folder.
    fn create_folder(&self, path: &str) -> io::Result<()>;
    fn create_link(&self, to: &str, path: &str) -> io::Result<()>;
    /// Removes a file, a link or an empty folder.
    fn remove(&self, path: &str) -> io::Result<()>;
    /// Gives a file another name; one that has that name already is replaced.
    fn rename(&self, from: &str, to: &str) -> io::Result<()>;
    /// Waits until a file and its name are on the disk.
    fn sync(&self, path: &str) -> io::Result<()>;
    fn set_owner(&self, path: &str, uid: u32, gid: u32) -> io::Result<()>;
    fn set_mode(&self, path: &str, mode: u16) -> io::Result<()>;
    fn set_time(&self, path: &str, time: u64) -> io::Result<()>;
    /// Who this program works for.
    fn user(&self) -> u32;
    /// Seconds since 1970.
    fn now(&self) -> u64;
}
