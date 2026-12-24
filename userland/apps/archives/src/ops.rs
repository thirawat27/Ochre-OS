//! The work of Archives, without any user interface: look into an archive, take files out into a
//! folder without ever writing over one, and pack files into a new archive.

use std::sync::atomic::{AtomicBool, Ordering};

use archive::{Limits, NewEntry};
use rt::fs;

/// Larger archives are not opened, because everything is read into memory.
pub const MAX_FILE: u64 = 512 << 20;
const MOST: usize = 100_000;

pub fn limits() -> Limits {
    Limits { max_total: 1 << 30, max_entries: MOST }
}

fn err(e: isize) -> String {
    abi::err::name(e).to_string()
}

/// How far the work is, and whether it is to end.
#[derive(Default)]
pub struct Watch {
    pub stop: AtomicBool,
    /// Entries that are done and all of them, in the upper and the lower half.
    at: std::sync::atomic::AtomicU64,
}

impl Watch {
    fn tell(&self, done: usize, all: usize) -> Result<(), String> {
        self.at.store((done as u64) << 32 | all as u64, Ordering::Relaxed);
        if self.stop.load(Ordering::Relaxed) { Err("stopped".into()) } else { Ok(()) }
    }

    pub fn part(&self) -> f32 {
        let at = self.at.load(Ordering::Relaxed);
        (at >> 32) as f32 / (at as u32).max(1) as f32
    }
}

/// The bytes of an archive, after a look at its size.
pub fn read(path: &str) -> Result<Vec<u8>, String> {
    let st = fs::stat(path).map_err(|e| format!("{path}: {}", err(e)))?;
    if st.is_dir != 0 {
        return Err(format!("{path} is a folder"));
    }
    if st.size > MAX_FILE {
        return Err(format!("{path} is larger than {} MB", MAX_FILE >> 20));
    }
    fs::read(path).map_err(|e| format!("{path}: {}", err(e)))
}

/// Something in an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// A link or a device, which is never taken out.
    pub special: bool,
}

/// What an archive holds.
pub fn list(path: &str) -> Result<Vec<Item>, String> {
    let data = read(path)?;
    let a = archive::open(&data, path, limits()).map_err(|e| e.to_string())?;
    let one = |e: &archive::Entry| Item { name: e.name.trim_end_matches('/').into(), is_dir: e.is_dir, size: e.size, special: e.special };
    Ok(a.entries().iter().map(one).collect())
}

/// `dir/name`, `dir/name (2)` and so on: a path that nothing has yet.
pub fn fresh(dir: &str, name: &str, ending: &str) -> String {
    let made = |i: usize| fs::join(dir, &if i < 2 { format!("{name}{ending}") } else { format!("{name} ({i}){ending}") });
    (1..10_000).map(made).find(|p| fs::lstat(p).is_err()).unwrap_or_else(|| made(1))
}

/// The name of an archive without its endings.
pub fn stem(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    let lower = base.to_ascii_lowercase();
    let all = [".tar.gz", ".tar.xz", ".tar.zst", ".tgz", ".txz", ".tzst", ".zip", ".tar", ".gz", ".xz", ".zst", ".7z"];
    let ending = all.into_iter().find(|e| lower.ends_with(e) && base.len() > e.len());
    ending.map_or_else(|| format!("{base} contents"), |e| base[..base.len() - e.len()].to_string())
}

pub fn parent(path: &str) -> String {
    match path.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => path[..i].into(),
        None => ".".into(),
    }
}

fn mkdirs(path: &str) -> Result<(), String> {
    let mut cur = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        cur.push('/');
        cur.push_str(part);
        if !fs::exists(&cur) {
            fs::mkdir(&cur).map_err(|e| format!("{cur}: {}", err(e)))?;
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct Extracted {
    pub dir: String,
    pub files: usize,
    pub skipped: usize,
}

/// Whether an entry is one of the chosen ones or lies in one of them.
fn is_chosen(name: &str, only: &[String]) -> bool {
    only.is_empty() || only.iter().any(|o| name.strip_prefix(o.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
}

/// Takes all entries, or `only` some, out into a new folder next to the archive or into `into`.
/// The names were made safe when the archive was opened, so nothing gets outside of that folder.
/// Links and devices are left out. A new folder goes away again when something fails.
pub fn extract(path: &str, into: Option<&str>, only: &[String], watch: &Watch) -> Result<Extracted, String> {
    let data = read(path)?;
    let a = archive::open(&data, path, limits()).map_err(|e| e.to_string())?;
    let base = into.map_or_else(|| fresh(&parent(path), &stem(path), ""), str::to_string);
    let is_new = fs::lstat(&base).is_err();
    let done = take_out(&a, &base, only, watch);
    if done.is_err() && is_new {
        _ = fs::remove_all(&base);
    }
    let (files, skipped) = done?;
    Ok(Extracted { dir: base, files, skipped })
}

fn take_out(a: &archive::Opened, base: &str, only: &[String], watch: &Watch) -> Result<(usize, usize), String> {
    mkdirs(base)?;
    let (mut files, mut skipped) = (0, 0);
    let n = a.entries().len();
    for (i, e) in a.entries().iter().enumerate() {
        watch.tell(i, n)?;
        if !is_chosen(e.name.trim_end_matches('/'), only) {
            continue;
        }
        if e.special {
            skipped += 1;
            continue;
        }
        let target = fs::join(base, &e.name);
        if e.is_dir {
            mkdirs(&target)?;
            continue;
        }
        mkdirs(&parent(&target))?;
        let bytes = a.read(i).map_err(|x| format!("{}: {x}", e.name))?;
        if fs::lstat(&target).is_ok() {
            return Err(format!("{target} already exists"));
        }
        fs::write(&target, &bytes).map_err(|x| format!("{target}: {}", err(x)))?;
        files += 1;
    }
    Ok((files, skipped))
}

/// A file or folder to pack: its path, its name in the archive, and whether it is a folder.
type Found = (String, String, bool);

/// Everything at a path and below it. Links are left out.
fn walk(path: &str, name: &str, out: &mut Vec<Found>, total: &mut u64) -> Result<(), String> {
    let st = fs::lstat(path).map_err(|e| format!("{path}: {}", err(e)))?;
    if st.is_link != 0 {
        return Ok(());
    }
    if out.len() >= MOST {
        return Err("too many files".into());
    }
    out.push((path.into(), name.into(), st.is_dir != 0));
    if st.is_dir == 0 {
        *total += st.size;
        return if *total > MAX_FILE { Err(format!("the files are larger than {} MB together", MAX_FILE >> 20)) } else { Ok(()) };
    }
    let mut list = fs::read_dir(path).map_err(|e| format!("{path}: {}", err(e)))?;
    list.sort_by(|a, b| a.name().cmp(b.name()));
    for e in list.iter().filter(|e| !matches!(e.name(), "." | "..")) {
        walk(&fs::join(path, e.name()), &format!("{name}/{}", e.name()), out, total)?;
    }
    Ok(())
}

/// Packs a folder. Returns the number of files.
pub fn create(dir: &str, out: &str) -> Result<usize, String> {
    let st = fs::stat(dir).map_err(|e| format!("{dir}: {}", err(e)))?;
    if st.is_dir == 0 {
        return Err(format!("{dir} is not a folder"));
    }
    pack(&[dir.to_string()], out, &Watch::default())
}

/// Packs files and folders into `out`, whose ending tells the kind. Returns the number of files.
pub fn pack(paths: &[String], out: &str, watch: &Watch) -> Result<usize, String> {
    if fs::lstat(out).is_ok() {
        return Err(format!("{out} already exists"));
    }
    let lower = out.to_ascii_lowercase();
    let kind = match () {
        () if lower.ends_with(".zip") => archive::Kind::Zip,
        () if lower.ends_with(".tar") => archive::Kind::Tar,
        () if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") => archive::Kind::TarGz,
        () => return Err("the name must end in .zip, .tar or .tar.gz".into()),
    };
    let (mut list, mut total) = (Vec::new(), 0);
    for p in paths {
        let p = p.trim_end_matches('/');
        let name = p.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("folder");
        if list.iter().any(|f: &Found| f.1 == name) {
            return Err(format!("{name}: {}", err(abi::err::EEXIST)));
        }
        walk(p, name, &mut list, &mut total)?;
    }
    let mut datas = Vec::with_capacity(list.len());
    for (i, (path, name, is_dir)) in list.iter().enumerate() {
        watch.tell(i, list.len())?;
        datas.push(if *is_dir { Vec::new() } else { fs::read(path).map_err(|e| format!("{name}: {}", err(e)))? });
    }
    let now = rt::time::now_ms() / 1000;
    let items: Vec<NewEntry> = list.iter().zip(&datas).map(|((_, name, is_dir), data)| NewEntry { name, data, is_dir: *is_dir, mtime: now, mode: 0 }).collect();
    let bytes = match kind {
        archive::Kind::Zip => archive::write_zip(&items),
        archive::Kind::Tar => archive::write_tar(&items),
        _ => archive::write_tar(&items).map(|t| archive::gzip(&t)),
    }
    .map_err(|e| e.to_string())?;
    watch.tell(1, 1)?;
    fs::write(out, &bytes).map_err(|e| {
        _ = fs::remove(out);
        format!("{out}: {}", err(e))
    })?;
    Ok(list.iter().filter(|x| !x.2).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder for a test, on the drive that is the current one, so that its path begins with `/`.
    fn folder(name: &str) -> String {
        let all = std::env::temp_dir();
        std::env::set_current_dir(&all).unwrap();
        let all = all.to_string_lossy().replace('\\', "/");
        let all = all.split_once(':').map_or(all.as_str(), |p| p.1).trim_end_matches('/').to_owned();
        let path = format!("{all}/ochre-archives-{}-{name}", std::process::id());
        _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(format!("{path}/in/sub")).unwrap();
        std::fs::write(format!("{path}/in/a.txt"), "aaa").unwrap();
        std::fs::write(format!("{path}/in/sub/b.txt"), "b").unwrap();
        path
    }

    #[test]
    fn what_was_packed_comes_out_again() {
        let f = folder("round");
        for ending in ["zip", "tar", "tar.gz", "tgz"] {
            let out = format!("{f}/x.{ending}");
            assert_eq!(create(&format!("{f}/in"), &out), Ok(2));
            assert!(create(&format!("{f}/in"), &out).unwrap_err().ends_with("already exists"));
            assert_eq!(list(&out).unwrap().iter().filter(|i| !i.is_dir).count(), 2);
            let x = extract(&out, None, &[], &Watch::default()).unwrap();
            assert_eq!((x.files, x.skipped), (2, 0));
            assert_eq!(std::fs::read_to_string(format!("{}/in/sub/b.txt", x.dir)).unwrap(), "b");
        }
        let some = extract(&format!("{f}/x.zip"), Some(&format!("{f}/some")), &["in/sub".into()], &Watch::default()).unwrap();
        assert_eq!(some.files, 1);
        assert!(!fs::exists(&format!("{f}/some/in/a.txt")));
        _ = std::fs::remove_dir_all(f);
    }

    #[test]
    fn other_kinds_are_read_and_not_made() {
        let f = folder("kinds");
        for name in ["t.tar.zst", "t.7z"] {
            let from = format!("{}/../../../libs/storage/archive/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
            let at = format!("{f}/{name}");
            std::fs::copy(from, &at).unwrap();
            let x = extract(&at, None, &["t/docs".into()], &Watch::default()).unwrap();
            assert_eq!(x.files, 2);
            assert_eq!(std::fs::read_to_string(format!("{}/t/docs/ไทย.txt", x.dir)).unwrap(), "สวัสดี");
            assert!(create(&format!("{f}/in"), &format!("{f}/new-{name}")).unwrap_err().starts_with("the name must end in"));
            _ = std::fs::remove_dir_all(&x.dir);
        }
        _ = std::fs::remove_dir_all(f);
    }

    #[test]
    fn nothing_is_overwritten_and_nothing_half_done_stays() {
        let f = folder("safe");
        let zip = format!("{f}/x.zip");
        assert_eq!(pack(&[format!("{f}/in/a.txt"), format!("{f}/in/sub")], &zip, &Watch::default()), Ok(2));
        std::fs::create_dir_all(format!("{f}/to")).unwrap();
        std::fs::write(format!("{f}/to/a.txt"), "mine").unwrap();
        assert!(extract(&zip, Some(&format!("{f}/to")), &[], &Watch::default()).unwrap_err().ends_with("/to/a.txt already exists"));
        assert_eq!(std::fs::read_to_string(format!("{f}/to/a.txt")).unwrap(), "mine");
        let stopped = Watch::default();
        stopped.stop.store(true, Ordering::Relaxed);
        assert!(extract(&zip, None, &[], &stopped).is_err() && !fs::exists(&format!("{f}/x")));
        assert!(pack(&[format!("{f}/in")], &format!("{f}/y.rar"), &Watch::default()).is_err());
        _ = std::fs::remove_dir_all(f);
    }

    #[test]
    fn damaged_archives_stay_in_their_folder() {
        let f = folder("evil");
        let evil = [NewEntry { name: "ok.txt", data: b"x", is_dir: false, mtime: 0, mode: 0 }];
        let mut tar = archive::write_tar(&evil).unwrap();
        // Another name of the same length, with the sum of the header made right again.
        tar[..6].copy_from_slice(b"../a.b");
        tar[148..156].fill(b' ');
        let sum: u32 = tar[..512].iter().map(|b| u32::from(*b)).sum();
        tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        std::fs::create_dir_all(format!("{f}/deep")).unwrap();
        std::fs::write(format!("{f}/deep/x.tar"), &tar).unwrap();
        _ = extract(&format!("{f}/deep/x.tar"), Some(&format!("{f}/deep/to")), &[], &Watch::default());
        assert!(!fs::exists(&format!("{f}/deep/a.b")) && !fs::exists(&format!("{f}/a.b")));
        std::fs::write(format!("{f}/bad.zip"), &tar[..300]).unwrap();
        assert!(list(&format!("{f}/bad.zip")).is_err() && list(&f).is_err() && list("/nowhere/x.zip").is_err());
        _ = std::fs::remove_dir_all(f);
    }

    #[test]
    fn names_lose_their_endings() {
        assert_eq!(["/a/x.tar.gz", "x.ZIP", "/a/.zip", "noend"].map(stem), ["x", "x", ".zip contents", "noend contents"]);
        assert!(is_chosen("a/b", &["a".into()]) && !is_chosen("ab", &["a".into()]) && is_chosen("x", &[]));
    }
}
