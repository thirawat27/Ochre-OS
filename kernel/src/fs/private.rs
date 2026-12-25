//! `/home/.ochre`, where the system keeps what it believes without asking: the accounts and their
//! passwords, the names of groups, the mode to start in and root's services.
//!
//! `/home` is a folder that everybody may write to, so a name in it proves nothing. The folder and
//! what is in it count only if they are root's and nobody else can change them. The folder is made
//! before the first program runs; after that nobody but root can put something in its place. What
//! was there and belongs to somebody else is moved aside.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::{Stat, err, user};

use super::{FsResult, lookup, lookup_nofollow, mkdir, read_file, rename, unlink, write_file};

const DIR: &str = "/home/.ochre";
/// The wish to empty `/home` ([`abi::sys::RESET`]), with the settings that stay.
pub const RESET: &str = "reset";

/// Root's, no link, and nobody else may write to it.
fn is_ours(st: &Stat) -> bool {
    st.uid == user::ROOT && st.is_link == 0 && st.mode & 0o022 == 0
}

/// Gives a foreign file or folder another name, which nobody can have taken before.
fn move_aside(path: &str, st: &Stat) -> FsResult<()> {
    let mut number = [0; 8];
    crate::random::fill(&mut number);
    let to = format!("{path}.aside-{:016x}", u64::from_le_bytes(number));
    let moved = rename(path, &to);
    match moved {
        Ok(()) => klog!("system folder: {} belongs to user {}: moved aside to {}", path, st.uid, to),
        Err(e) => klog!("system folder: {} belongs to user {}: not used ({})", path, st.uid, err::name(e)),
    }
    moved
}

/// The folder, root's and private: as it is, or made now.
fn ensure() -> FsResult<()> {
    // FAT has no owners: anybody could change what is in there.
    if lookup("/home")?.stat().uid != user::ROOT {
        return Err(-err::EPERM);
    }
    if let Ok(i) = lookup_nofollow(DIR) {
        let st = i.stat();
        if is_ours(&st) && st.is_dir != 0 {
            return if st.mode & 0o7777 == 0o700 { Ok(()) } else { i.set_attr(Some(0o700), None) };
        }
        move_aside(DIR, &st)?;
    }
    mkdir(DIR)?;
    lookup_nofollow(DIR)?.set_attr(Some(0o700), Some((user::ROOT, 0)))
}

/// Before the first program runs: the folder is there, and nothing foreign is in it.
pub fn prepare() {
    if let Err(e) = ensure() {
        klog!("system folder: there is none, passwords cannot be kept ({})", err::name(e));
        return;
    }
    // One level down as well: the files of the services are in a folder of their own.
    for dir in [String::from(DIR), format!("{DIR}/services")] {
        let Ok(folder) = lookup_nofollow(&dir) else { continue };
        for e in folder.readdir().unwrap_or_default() {
            let path = format!("{dir}/{}", e.name());
            if let Ok(st) = lookup_nofollow(&path).map(|i| i.stat())
                // One of root's that others may write stays, and is not believed.
                && (st.uid != user::ROOT || st.is_link != 0)
                && !path.contains(".aside-")
            {
                let _ = move_aside(&path, &st);
            }
        }
    }
}

/// The file `name` in it, if it counts.
pub fn read(name: &str) -> FsResult<Vec<u8>> {
    let dir = lookup_nofollow(DIR)?.stat();
    let path = format!("{DIR}/{name}");
    let st = lookup_nofollow(&path)?.stat();
    if !is_ours(&dir) || dir.is_dir == 0 || !is_ours(&st) || st.is_dir != 0 {
        return Err(-err::EPERM);
    }
    read_file(&path)
}

/// Writes the file `name`, for root only. A `/home` that cannot keep it private (FAT, no disk) is
/// refused. A power cut leaves the old file or the new one, and the new one once this has returned.
pub fn write(name: &str, data: &[u8]) -> FsResult<()> {
    ensure()?;
    let path = format!("{DIR}/{name}");
    let new = format!("{path}.new");
    let _ = unlink(&new);
    write_file(&new, data)?;
    if lookup_nofollow(&new)?.set_attr(Some(0o600), Some((user::ROOT, 0))).is_err() {
        let _ = unlink(&new);
        return Err(-err::EPERM);
    }
    rename(&new, &path)?;
    lookup_nofollow(&path)?.sync()
}
