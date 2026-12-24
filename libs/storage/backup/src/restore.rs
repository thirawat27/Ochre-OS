//! The way back: files out of an archive.

use std::io::{self, Read, Write};

use crate::files::{Files, Kind};
use crate::tar::Head;
use crate::{END, MARK, MOST_NAMES, Progress, Stage, Watch, Wrong, is_in, is_left_out, join, look_at, note, walk};

/// The folder where a file is made before it takes its place. Only the one who restores can look into it, so
/// nobody can put a link where an owner is about to be set.
pub const STAGE: &str = ".ochre-restore";

/// What was done.
#[derive(Debug, Default)]
pub struct Restored {
    pub files: u64,
    pub folders: u64,
    pub links: u64,
    pub bytes: u64,
    /// What is newer here than in the backup and was left alone.
    pub kept: Vec<String>,
    /// What could not be brought back, and why.
    pub troubles: Vec<(String, String)>,
    /// How many files belong to somebody else now, because only the administrator can give files away.
    pub owners: u64,
    /// Why it ended before everything was done.
    pub ended: Option<Wrong>,
}

/// Brings back everything in an archive, or only the file or folder `only` of it, into the folder
/// `into`. What is newer there stays, unless `replace` says otherwise. Nothing is ever deleted that
/// is not in the archive. An error means that nothing was changed.
pub fn restore(files: &dyn Files, archive: &str, into: &str, only: Option<&str>, replace: bool, watch: Watch) -> Result<Restored, Wrong> {
    let only = only.unwrap_or_default().trim_matches('/');
    let is_wanted = |p: &str| only.is_empty() || is_in(p, only);
    let (mut some, mut whole) = (false, 0);
    let inside = look_at(files, archive, watch, &mut |h| {
        if is_wanted(&h.path) && !is_left_out(&h.path) {
            some = true;
            whole += h.size;
        }
    })?;
    if !some && !only.is_empty() {
        return Err(Wrong::NotInside);
    }
    if files.info(into).map_err(Wrong::io(into))?.kind != Kind::Folder {
        return Err(Wrong::Io(into.into(), io::ErrorKind::NotADirectory.into()));
    }
    let stage = join(into, STAGE);
    clear(files, &stage);
    files.create_folder(&stage).map_err(Wrong::io(&stage))?;

    let mut work = Work { files, into, new: format!("{stage}/new"), replace, whole, done: Restored::default(), made: Vec::new() };
    let ended = walk(files, archive, &mut |head, data| {
        // The folders on the way to what is wanted are needed too.
        let wanted = is_wanted(&head.path) || (head.kind == Kind::Folder && is_in(only, &head.path));
        if !wanted || is_left_out(&head.path) || head.path == MARK || head.path == END {
            return Ok(());
        }
        if inside.cut.contains(&head.path.escape_default().to_string()) {
            note(&mut work.done.troubles, &head.path, "it could not be read whole when the backup was made");
            return Ok(());
        }
        work.one(head, data, watch)
    });
    // Only now, or nothing could be put into a folder that is closed for writing.
    for (path, mode, time) in work.made.iter().rev() {
        if files.info(path).is_ok_and(|i| i.kind == Kind::Folder) {
            _ = files.set_mode(path, *mode).and_then(|()| files.set_time(path, *time));
        }
    }
    clear(files, &stage);
    work.done.ended = ended.err();
    Ok(work.done)
}

/// Removes the folder for new files. There is at most one in it.
fn clear(files: &dyn Files, stage: &str) {
    if files.info(stage).is_ok_and(|i| i.kind == Kind::Folder) {
        _ = files.remove(&format!("{stage}/new"));
    }
    _ = files.remove(stage);
}

struct Work<'a> {
    files: &'a dyn Files,
    into: &'a str,
    /// Where files are made.
    new: String,
    replace: bool,
    whole: u64,
    done: Restored,
    /// New folders with the permissions and the time that they get at the end.
    made: Vec<(String, u16, u64)>,
}

impl Work<'_> {
    /// An error ends everything; what is wrong with one file is noted.
    fn one(&mut self, head: &Head, data: &mut dyn Read, watch: Watch) -> Result<(), Wrong> {
        if !watch(Progress { stage: Stage::Restoring, files: self.done.files, bytes: self.done.bytes, all: self.whole, path: &head.path }) {
            return Err(Wrong::Stopped);
        }
        let to = join(self.into, &head.path);
        if let Err(why) = self.way(&head.path) {
            note(&mut self.done.troubles, &head.path, why);
            return Ok(());
        }
        if let Ok(there) = self.files.info(&to) {
            match (&head.kind, &there.kind) {
                (Kind::Folder, Kind::Folder) => return Ok(()),
                (Kind::Folder, _) | (_, Kind::Folder | Kind::Other) => {
                    note(&mut self.done.troubles, &head.path, "something else has this name");
                    return Ok(());
                }
                _ if there.time > head.time && !self.replace => {
                    if self.done.kept.len() < MOST_NAMES {
                        self.done.kept.push(head.path.clone());
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
        match self.make(head, data, &to, watch) {
            Ok(()) => Ok(()),
            Err(e) => {
                _ = self.files.remove(&self.new);
                match e {
                    Wrong::Io(_, e) => note(&mut self.done.troubles, &head.path, e),
                    e => return Err(e),
                }
                Ok(())
            }
        }
    }

    /// Whether all folders on the way are there, and none of them is a link that leads elsewhere.
    fn way(&self, path: &str) -> Result<(), &'static str> {
        for (i, _) in path.match_indices('/') {
            match self.files.info(&join(self.into, &path[..i])).map(|i| i.kind) {
                Ok(Kind::Folder) => {}
                Ok(Kind::Link(_)) => return Err("a link is in the way"),
                Ok(_) => return Err("something else has the name of its folder"),
                Err(_) => return Err("its folder is not there"),
            }
        }
        Ok(())
    }

    fn make(&mut self, head: &Head, data: &mut dyn Read, to: &str, watch: Watch) -> Result<(), Wrong> {
        let files = self.files;
        let io = |e| Wrong::io(&head.path)(e);
        // No program gets the rights of its owner this way.
        let mode = head.mode & 0o1777;
        match &head.kind {
            Kind::File => {
                let mut out = files.create(&self.new).map_err(io)?;
                let mut buf = vec![0; 64 << 10];
                let before = self.done.bytes;
                loop {
                    let n = match data.read(&mut buf) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        n => n.map_err(|e| match Wrong::reading(e) {
                            // That is no trouble of this file alone.
                            Wrong::Io(_, e) => Wrong::Damaged(e.to_string()),
                            w => w,
                        })?,
                    };
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n]).map_err(io)?;
                    self.done.bytes += n as u64;
                    if !watch(Progress { stage: Stage::Restoring, files: self.done.files, bytes: self.done.bytes, all: self.whole, path: &head.path }) {
                        self.done.bytes = before;
                        return Err(Wrong::Stopped);
                    }
                }
                // Without this the power could go when the old file is gone and the new one is not
                // written yet. Where there was none, restoring once more is enough.
                if files.info(to).is_ok() {
                    out.sync().map_err(io)?;
                }
            }
            Kind::Folder => files.create_folder(&self.new).map_err(io)?,
            Kind::Link(l) => files.create_link(l, &self.new).map_err(io)?,
            Kind::Other => return Ok(()),
        }
        let is_link = matches!(head.kind, Kind::Link(_));
        if !is_link {
            if files.user() == 0 {
                files.set_owner(&self.new, head.uid, head.gid).map_err(io)?;
            } else if files.user() != head.uid {
                self.done.owners += 1;
            }
            // A disk without permissions has nothing to set.
            _ = files.set_mode(&self.new, if head.kind == Kind::Folder { mode | 0o700 } else { mode });
        }
        _ = files.set_time(&self.new, head.time);
        files.rename(&self.new, to).map_err(io)?;
        match head.kind {
            Kind::File => self.done.files += 1,
            Kind::Folder => {
                self.done.folders += 1;
                self.made.push((to.to_owned(), mode, head.time));
            }
            _ => self.done.links += 1,
        }
        Ok(())
    }
}
