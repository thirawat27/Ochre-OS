//! The way out: a home folder into an archive.

use std::collections::BTreeSet;
use std::io::{self, Read, Write};

use crate::files::{Files, Info, Kind, Out};
use crate::tar::{self, Head};
use crate::{Contents, END, MARK, MOST_NAMES, Progress, Stage, VERSION, Watch, Wrong, gzip, is_left_out, join, look, note};

/// What an archive has until it is complete and was read again.
const PART: &str = ".part";

/// A backup that was made.
#[derive(Debug, Default)]
pub struct Saved {
    pub inside: Contents,
    /// Size of the archive.
    pub size: u64,
    /// What is not in it, or not whole, and why.
    pub troubles: Vec<(String, String)>,
}

/// Saves the folder `home` in the new file `to`, which has to be on another volume. Without an
/// answer of `Ok` nothing is left of it.
pub fn save(files: &dyn Files, home: &str, to: &str, watch: Watch) -> Result<Saved, Wrong> {
    let folder = match to.rsplit_once('/') {
        Some(("", _)) | None => "/",
        Some((folder, _)) => folder,
    };
    let volume = files.info(home).map_err(Wrong::io(home))?.id.0;
    if files.volume(folder).map_err(Wrong::io(folder))? == volume {
        return Err(Wrong::SameVolume);
    }
    if files.info(to).is_ok() {
        return Err(Wrong::Exists);
    }
    let part = format!("{to}{PART}");
    if files.info(&part).is_ok_and(|i| i.kind == Kind::File) {
        // From a time when the power went.
        files.remove(&part).map_err(Wrong::io(&part))?;
    }
    let out = files.create(&part).map_err(Wrong::io(&part))?;
    let done = write(files, home, volume, &part, out, watch).and_then(|mut saved| {
        let again = look(files, &part, watch)?;
        if (again.files, again.folders, again.links, again.bytes) != (saved.inside.files, saved.inside.folders, saved.inside.links, saved.inside.bytes) {
            return Err(Wrong::Damaged("it is not what was written".into()));
        }
        saved.inside = again;
        saved.size = files.info(&part).map_err(Wrong::io(&part))?.size;
        files.rename(&part, to).map_err(Wrong::io(to))?;
        // Somebody will pull out the stick as soon as it says that it is done.
        files.sync(to).map_err(Wrong::io(to))?;
        Ok(saved)
    });
    if done.is_err() {
        _ = files.remove(&part);
    }
    done
}

/// Everything in a folder that belongs in a backup, a folder always before what is in it.
fn gather(files: &dyn Files, home: &str, volume: u64, troubles: &mut Vec<(String, String)>, watch: Watch) -> Result<Vec<(String, Info)>, Wrong> {
    let mut all = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        if !watch(Progress { stage: Stage::Saving, files: all.len() as u64, bytes: 0, all: 0, path: &folder }) {
            return Err(Wrong::Stopped);
        }
        let mut names = match files.names(&join(home, &folder)) {
            Ok(names) => names,
            Err(e) if folder.is_empty() => return Err(Wrong::Io(home.into(), e)),
            Err(e) => {
                note(troubles, &folder, e);
                continue;
            }
        };
        names.sort_unstable();
        for name in names {
            let path = if folder.is_empty() { name } else { format!("{folder}/{name}") };
            if is_left_out(&path) {
                continue;
            }
            match files.info(&join(home, &path)) {
                Err(e) => note(troubles, &path, e),
                Ok(i) if i.kind == Kind::Other => note(troubles, &path, "this is no file"),
                Ok(i) if i.id.0 != volume => note(troubles, &path, "this is another disk"),
                Ok(i) => {
                    if i.kind == Kind::Folder {
                        folders.push(path.clone());
                    }
                    all.push((path, i));
                }
            }
        }
    }
    Ok(all)
}

fn write(files: &dyn Files, home: &str, volume: u64, part: &str, out: Box<dyn Out>, watch: Watch) -> Result<Saved, Wrong> {
    let mut saved = Saved::default();
    let all = gather(files, home, volume, &mut saved.troubles, watch)?;
    let whole = all.iter().filter(|(_, i)| i.kind == Kind::File).map(|(_, i)| i.size).sum();
    let now = files.now();
    let own = |path: &str, size: usize| Head { path: path.into(), kind: Kind::File, size: size as u64, time: now, mode: 0o600, uid: 0, gid: 0 };
    let mut to = gzip::Pack::new(out).map_err(Wrong::io(part))?;
    let text = |to: &mut dyn Write, name: &str, text: String| {
        tar::write_head(to, &own(name, text.len()))?;
        to.write_all(text.as_bytes())?;
        tar::end_file(to, text.len() as u64)
    };
    text(&mut to, MARK, format!("ochre-backup {VERSION}\ntime={now}\n")).map_err(Wrong::io(part))?;
    let c = &mut saved.inside;
    let mut cut = BTreeSet::new();
    let mut buf = vec![0; 64 << 10];
    for (path, info) in &all {
        let full = join(home, path);
        let head = |i: &Info| Head {
            path: path.clone(),
            kind: i.kind.clone(),
            size: if i.kind == Kind::File { i.size } else { 0 },
            time: i.time,
            mode: i.mode,
            uid: i.uid,
            gid: i.gid,
        };
        if info.kind != Kind::File {
            *(if info.kind == Kind::Folder { &mut c.folders } else { &mut c.links }) += 1;
            tar::write_head(&mut to, &head(info)).map_err(Wrong::io(part))?;
            continue;
        }
        let (mut from, opened) = match files.open(&full) {
            // Something else may have taken its place, such as a link.
            Ok((_, i)) if i.id != info.id || i.kind != Kind::File => {
                note(&mut saved.troubles, path, "it changed at this moment");
                continue;
            }
            Ok(ok) => ok,
            Err(e) => {
                note(&mut saved.troubles, path, e);
                continue;
            }
        };
        tar::write_head(&mut to, &head(&opened)).map_err(Wrong::io(part))?;
        let mut left = opened.size;
        while left > 0 {
            if !watch(Progress { stage: Stage::Saving, files: c.files, bytes: c.bytes + (opened.size - left), all: whole, path }) {
                return Err(Wrong::Stopped);
            }
            let most = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let n = match from.read(&mut buf[..most]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Ok(n) if n > 0 => n,
                end => {
                    // Its size is written already: zeros take the place of the rest.
                    note(&mut saved.troubles, path, end.map_or_else(|e| e.to_string(), |_| "it became shorter at this moment".into()));
                    cut.insert(path.escape_default().to_string());
                    io::copy(&mut io::repeat(0).take(left), &mut to).map_err(Wrong::io(part))?;
                    break;
                }
            };
            to.write_all(&buf[..n]).map_err(Wrong::io(part))?;
            left -= n as u64;
        }
        if left == 0 && files.info(&full).is_ok_and(|i| (i.size, i.time) != (opened.size, opened.time)) {
            note(&mut saved.troubles, path, "it changed while it was saved");
        }
        tar::end_file(&mut to, opened.size).map_err(Wrong::io(part))?;
        c.files += 1;
        c.bytes += opened.size;
        if cut.len() > MOST_NAMES {
            return Err(Wrong::Io(home.into(), io::Error::other("too many files cannot be read")));
        }
    }
    let mut end = format!("files={}\nbytes={}\n", c.files, c.bytes);
    cut.iter().for_each(|p| end += &format!("cut={p}\n"));
    text(&mut to, END, end).and_then(|()| tar::end(&mut to)).map_err(Wrong::io(part))?;
    to.finish().and_then(|mut out| out.sync()).map_err(Wrong::io(part))?;
    Ok(saved)
}
