//! Volumes with features beyond the `mke2fs` defaults: random operations on
//! images made by mkfs.ext4 are compared with a model, then `e2fsck -fn` and
//! our own checker must find nothing and debugfs must read the same data.
//! Skipped if the tools are missing.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::*;
use ext4::{CheckOptions, Error, Ext4Fs, IssueKind, Owner, check_device};

type Fs = Ext4Fs<MemDev>;

fn mount(img: &Path) -> Fs {
    let mut fs = Ext4Fs::mount(MemDev::load(img)).expect("mount");
    fs.set_clock(clock);
    assert_eq!(fs.read_only_reason(), None);
    fs
}

fn unmount(fs: Fs, img: &Path) {
    fs.into_inner().save(img);
    fsck_clean(img);
    let (r, _) = check_device(MemDev::load(img), &CheckOptions::CHECK).expect("check");
    assert!(r.is_clean(), "{}", r.to_text());
}

fn read_path(fs: &mut Fs, path: &str) -> Vec<u8> {
    let n = fs.lookup_path(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let size = fs.meta(n).unwrap().size;
    let mut v = vec![0u8; size as usize + 5];
    let mut off = 0;
    while off < size as usize {
        let k = fs.read(n, off as u64, &mut v[off..]).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(k > 0, "{path}: short read at {off}");
        off += k;
    }
    assert_eq!(off, size as usize, "{path}: read past the end");
    v.truncate(off);
    v
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

#[test]
fn clear_leaves_only_what_was_named() {
    if !have_e2fsprogs() {
        return;
    }
    let t = TempDir::new("clear");
    let img = t.path("v.img");
    mkfs(&img, 16, &[], None);
    let mut fs = mount(&img);
    let root = fs.root();
    let empty = fs.free_bytes();
    let kept = fs.create(root, "kept", true).unwrap();
    fs.create(kept, "inside", false).unwrap();
    let mut at = root;
    for i in 0..40 {
        // Deep, and with more files than a block of a folder holds.
        at = fs.create(at, &format!("deep{i}"), true).unwrap();
        for k in 0..if i == 20 { 400 } else { 3 } {
            let f = fs.create(at, &format!("file{k}"), false).unwrap();
            fs.write(f, 0, &[7; 5000]).unwrap();
        }
    }
    let lost = fs.lookup_path("lost+found").unwrap();
    fs.create(lost, "#12", false).unwrap();
    let all = 1 + 40 + 39 * 3 + 400;
    assert_eq!(fs.clear(root, Some("kept")).unwrap(), (all, 0));
    let names = |fs: &mut Fs, d| fs.readdir(d).unwrap().into_iter().map(|e| e.name).collect::<Vec<_>>();
    assert_eq!((names(&mut fs, root), names(&mut fs, kept)), (vec!["lost+found".to_owned(), "kept".to_owned()], vec!["inside".to_owned()]));
    assert_eq!(fs.clear(root, None).unwrap(), (2, 0));
    assert_eq!(names(&mut fs, root), ["lost+found"]);
    assert!(names(&mut fs, lost).is_empty() && fs.free_bytes() >= empty);
    fs.create(root, "new", false).unwrap();
    fs.flush().unwrap();
    unmount(fs, &img);
}

/// What a volume should hold: folders and files by path.
#[derive(Default)]
struct Model {
    dirs: Vec<String>,
    files: BTreeMap<String, Vec<u8>>,
    /// Writes that found no room.
    full: u32,
}

impl Model {
    fn verify(&self, fs: &mut Fs) {
        for (p, d) in &self.files {
            let got = read_path(fs, p);
            let at = got.iter().zip(d).position(|(a, b)| a != b);
            assert!(got == *d, "{p} differs ({} bytes, should be {}, from {at:?} on)", got.len(), d.len());
        }
        for d in &self.dirs {
            let n = fs.lookup_path(d).unwrap();
            let mut got: Vec<String> = fs.readdir(n).unwrap().into_iter().map(|e| e.name).filter(|n| n != "lost+found").collect();
            got.sort();
            let mut want: Vec<String> =
                self.files.keys().chain(&self.dirs).filter(|p| !p.is_empty() && split(p).0 == d).map(|p| split(p).1.to_string()).collect();
            want.sort();
            assert_eq!(got, want, "entries of '{d}'");
        }
    }

    /// With `EXT4_TEST_MOUNT=1`, as root on a host whose kernel mounts ext4:
    /// its driver must read the same data, and what it then writes must be
    /// right for e2fsck and for us.
    fn host_mount(&mut self, t: &TempDir, img: &Path) {
        if std::env::var_os("EXT4_TEST_MOUNT").is_none() {
            return;
        }
        // On a full volume it may find out only after a write that it has no
        // room, and lose the data.
        let room = mount(img).free_bytes() > 2 << 20;
        let at = t.path("mnt");
        std::fs::create_dir_all(&at).unwrap();
        let run = |c: &str, args: &[&str]| {
            let out = tool(c).args(args).output().unwrap();
            assert!(out.status.success(), "{c} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        run("mount", &["-o", "loop", &hp(img), &hp(&at)]);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for (i, (p, d)) in self.files.iter_mut().enumerate() {
                let f = at.join(p.as_str());
                assert!(std::fs::read(&f).unwrap() == *d, "the host reads {p} differently");
                if room && i % 5 == 0 {
                    let more = vec![i as u8; 1 + i * 37 % 6000];
                    if std::fs::OpenOptions::new().append(true).open(&f).and_then(|mut f| std::io::Write::write_all(&mut f, &more)).is_ok() {
                        d.extend_from_slice(&more);
                    } else {
                        *d = std::fs::read(&f).unwrap();
                    }
                }
            }
            for d in self.dirs.clone().into_iter().filter(|_| room) {
                let p = if d.is_empty() { "by-host".to_string() } else { format!("{d}/by-host") };
                if std::fs::write(at.join(&p), b"made by the host").is_ok() {
                    self.files.insert(p, b"made by the host".to_vec());
                } else {
                    let _ = std::fs::remove_file(at.join(&p));
                }
            }
        }));
        run("umount", &[&hp(&at)]);
        if let Err(e) = r {
            std::panic::resume_unwind(e);
        }
        fsck_clean(img);
        let (r, _) = check_device(MemDev::load(img), &CheckOptions::CHECK).expect("check");
        assert!(r.is_clean(), "after the host wrote: {}", r.to_text());
    }

    /// One random operation. `NoSpace` is accepted and must change nothing
    /// but a file being written.
    fn step(&mut self, fs: &mut Fs, rng: &mut Rng, i: u32) {
        let dir = self.dirs[rng.below(self.dirs.len() as u64) as usize].clone();
        let dn = fs.lookup_path(&dir).unwrap();
        let join = |n: String| if dir.is_empty() { n } else { format!("{dir}/{n}") };
        let file = self.files.keys().nth(rng.below(self.files.len().max(1) as u64) as usize).cloned();
        // Sizes around the limits of inline data, blocks and clusters.
        let size = |rng: &mut Rng| match rng.below(8) {
            0..=2 => rng.below(200),
            3 => 50 + rng.below(20),
            4 => rng.below(2000),
            5 => 4090 + rng.below(12),
            6 => rng.below(20_000),
            _ => rng.below(300_000),
        } as usize;
        match (rng.below(16), file) {
            (0, _) => {
                let p = join(format!("d{i}"));
                match fs.create(dn, split(&p).1, true) {
                    Ok(_) => self.dirs.push(p),
                    Err(e) => assert_eq!(e, Error::NoSpace, "{p}"),
                }
            }
            (1..=4, _) | (_, None) => {
                let p = join(format!("f{i}{}", "x".repeat(rng.below(40) as usize)));
                let owner = Owner { uid: rng.below(5) as u32 * 1000, gid: rng.below(3) as u32 * 70_000, perm: 0o640 };
                match fs.create_as(dn, split(&p).1, false, Some(owner)) {
                    Ok(_) => {
                        self.files.insert(p.clone(), Vec::new());
                        let n = size(rng);
                        self.write(fs, &p, 0, &rng.bytes(n));
                    }
                    Err(e) => assert_eq!(e, Error::NoSpace, "{p}"),
                }
            }
            (5..=8, Some(p)) => {
                // Append, overwrite, or leave a hole.
                let len = self.files[&p].len() as u64;
                let at = match rng.below(3) {
                    0 => len,
                    1 => rng.below(len + 1),
                    _ => len + rng.below(30_000),
                };
                let n = size(rng);
                self.write(fs, &p, at, &rng.bytes(n));
            }
            (9..=10, Some(p)) => {
                let n = fs.lookup_path(&p).unwrap();
                let len = self.files[&p].len() as u64;
                let to = if rng.below(4) == 0 { len + rng.below(9000) } else { rng.below(len + 1) };
                match fs.truncate(n, to) {
                    Ok(()) => self.files.get_mut(&p).unwrap().resize(to as usize, 0),
                    Err(e) => assert_eq!(e, Error::NoSpace, "{p}"),
                }
            }
            (11..=12, Some(p)) => {
                let (d, name) = split(&p);
                let d = fs.lookup_path(d).unwrap();
                fs.remove(d, name).unwrap();
                self.files.remove(&p);
            }
            (13, Some(p)) => {
                let n = fs.lookup_path(&p).unwrap();
                match fs.set_attr(n, None, Some((rng.below(400) as u32 * 977, rng.below(4) as u32))) {
                    Ok(()) | Err(Error::NoSpace) => {}
                    Err(e) => panic!("{p}: {e}"),
                }
            }
            (14, Some(p)) => {
                let to = join(format!("r{i}"));
                let (d, name) = split(&p);
                let d = fs.lookup_path(d).unwrap();
                match fs.rename(d, name, dn, split(&to).1) {
                    Ok(()) => {
                        let v = self.files.remove(&p).unwrap();
                        self.files.insert(to, v);
                    }
                    Err(e) => assert_eq!(e, Error::NoSpace, "{p}"),
                }
            }
            (_, Some(_)) => {
                // Move a folder (not into itself), or remove an empty one.
                let from = self.dirs[rng.below(self.dirs.len() as u64) as usize].clone();
                if from.is_empty() {
                    return;
                }
                let (d, name) = split(&from);
                let d = fs.lookup_path(d).unwrap();
                let below = |p: &str| p == from || p.starts_with(&format!("{from}/"));
                if !self.files.keys().any(|p| below(p)) && self.dirs.iter().filter(|p| below(p)).count() == 1 {
                    fs.remove(d, name).unwrap();
                    self.dirs.retain(|p| *p != from);
                } else if !below(&dir) {
                    let to = join(format!("m{i}"));
                    match fs.rename(d, name, dn, split(&to).1) {
                        Ok(()) => {
                            let moved = |p: &String| if below(p) { format!("{to}{}", &p[from.len()..]) } else { p.clone() };
                            self.dirs = self.dirs.iter().map(moved).collect();
                            self.files = std::mem::take(&mut self.files).into_iter().map(|(p, v)| (moved(&p), v)).collect();
                        }
                        Err(e) => assert_eq!(e, Error::NoSpace, "{from}"),
                    }
                }
            }
        }
    }

    fn write(&mut self, fs: &mut Fs, p: &str, at: u64, data: &[u8]) {
        let n = fs.lookup_path(p).unwrap();
        match fs.write(n, at, data) {
            Ok(k) => {
                assert_eq!(k, data.len());
                let v = self.files.get_mut(p).unwrap();
                if !data.is_empty() {
                    let end = at as usize + data.len();
                    v.resize(end.max(v.len()), 0);
                    v[at as usize..end].copy_from_slice(data);
                }
            }
            Err(e) => {
                assert_eq!(e, Error::NoSpace, "{p}");
                self.full += 1;
                // Part of the data may be there: take what the file holds.
                let got = read_path(fs, p);
                self.files.insert(p.to_string(), got);
            }
        }
    }
}

/// Random operations on a volume made with `args`, checked and mounted
/// again now and then; `mb` small enough makes it run full.
fn churn(name: &str, mb: usize, args: &[&str], steps: u32) {
    eprintln!("--- {name}: {args:?}, {mb} MiB");
    let t = TempDir::new(name);
    let img = t.path("img");
    mkfs(&img, mb, args, None);
    let mut rng = Rng(name.bytes().fold(77u64, |a, b| a.wrapping_mul(31) + b as u64));
    let mut m = Model { dirs: vec![String::new()], ..Default::default() };
    let mut fs = mount(&img);
    for i in 0..steps {
        if name.ends_with("-full") && i % 50 == 0 && fs.free_bytes() > 600_000 {
            let root = fs.root();
            let p = format!("fill{i}");
            fs.create(root, &p, false).unwrap();
            m.files.insert(p.clone(), Vec::new());
            let d = rng.bytes(fs.free_bytes() as usize - 400_000);
            m.write(&mut fs, &p, 0, &d);
        }
        m.step(&mut fs, &mut rng, i);
        if i % 40 == 39 {
            fs.flush().unwrap();
        }
        if i % 250 == 249 || i + 1 == steps {
            m.verify(&mut fs);
            unmount(fs, &img);
            fs = mount(&img);
            m.verify(&mut fs);
        }
    }
    if fs.has_journal() {
        // The machine stops right after a commit: the journal has it all.
        for i in steps..steps + 30 {
            m.step(&mut fs, &mut rng, i);
        }
        fs.set_crash_after_commit(true);
        fs.flush().unwrap();
        fs = Ext4Fs::mount(fs.abandon()).unwrap();
        fs.set_clock(clock);
        assert_eq!(fs.replay_stats().transactions, 1);
        m.verify(&mut fs);
        unmount(fs, &img);
    }
    assert!(m.full > 0 || !name.ends_with("-full"), "the volume never ran full");
    for (p, d) in m.files.iter().step_by(1 + m.files.len() / 25) {
        debugfs_same(&img, p, d);
    }
    m.host_mount(&t, &img);
    let mut fs = mount(&img);
    m.verify(&mut fs);
    drop(fs);
    // Remove everything: nothing may be left behind.
    let mut fs = mount(&img);
    for p in m.files.keys().chain(m.dirs.iter().rev()).filter(|p| !p.is_empty()) {
        let (d, n) = split(p);
        if let Ok(d) = fs.lookup_path(d) {
            match fs.remove(d, n) {
                Ok(()) => {}
                Err(Error::NotEmpty) => {}
                Err(e) => panic!("{p}: {e}"),
            }
        }
    }
    unmount(fs, &img);
}

#[test]
fn inline_data_survives_random_changes() {
    if !have_e2fsprogs() {
        return;
    }
    churn("inline-256", 32, &["-O", "inline_data"], 1000);
    churn("inline-1k-512", 32, &["-b", "1024", "-I", "512", "-O", "inline_data"], 1000);
    churn("inline-1k-1024-nocsum", 32, &["-b", "1024", "-I", "1024", "-O", "inline_data,^metadata_csum"], 1000);
    churn("inline-full", 9, &["-b", "1024", "-O", "inline_data"], 1500);
}

/// Small files and folders that mkfs.ext4 stored in inodes read back, at
/// every size around the limits; so does what the crate stores there.
#[test]
fn inline_files_interoperate() {
    if !have_e2fsprogs() {
        return;
    }
    let sizes = [0usize, 1, 59, 60, 61, 100, 127, 128, 129, 159, 160, 161, 300, 400, 5000];
    for isize in ["256", "512", "1024"] {
        let t = TempDir::new(&format!("inline-files-{isize}"));
        let st = t.path("st");
        std::fs::create_dir_all(st.join("few/deeper")).unwrap();
        std::fs::create_dir_all(st.join("none")).unwrap();
        let mut rng = Rng(3);
        let mut m = Model { dirs: ["", "few", "few/deeper", "none"].map(String::from).to_vec(), ..Default::default() };
        for n in sizes {
            m.files.insert(format!("made-{n}"), rng.bytes(n));
        }
        for i in 0..3 {
            m.files.insert(format!("few/{i}"), format!("file {i}").into_bytes());
        }
        m.files.insert("few/deeper/x".into(), b"x".to_vec());
        for (p, d) in &m.files {
            std::fs::write(st.join(p), d).unwrap();
        }
        let long = format!("few/{}made-1", "deeper/../".repeat(9)); // 100 bytes: inline, but not a "fast" link
        symlink(&long, &st.join("few/link"));
        let img = t.path("img");
        mkfs(&img, 16, &["-I", isize, "-O", "inline_data"], Some(&st));
        fsck_clean(&img);
        for p in ["few/deeper", "made-100", "few/link"] {
            let stat = String::from_utf8_lossy(&debugfs(&img, &format!("stat /{p}"))).into_owned();
            assert!(stat.contains("Flags: 0x10000000"), "{p} is not inline:\n{stat}");
        }
        let mut fs = mount(&img);
        let few = fs.lookup_path("few").unwrap();
        let link = fs.lookup(few, "link").unwrap();
        assert_eq!(fs.read_link(link).unwrap(), long);
        fs.remove(few, "link").unwrap();
        m.verify(&mut fs);
        // Read from the middle, across the two parts, and at the end.
        let n = fs.lookup_path("made-100").unwrap();
        let mut b = [0u8; 50];
        assert_eq!(fs.read(n, 40, &mut b), Ok(50));
        assert_eq!(b[..], m.files["made-100"][40..90]);
        assert_eq!(fs.read(n, 90, &mut b), Ok(10));
        assert_eq!(fs.read(n, 100, &mut b), Ok(0));
        // The same sizes written by the crate, in one piece and byte by byte.
        let root = fs.root();
        for size in sizes {
            let d = rng.bytes(size);
            for (kind, step) in [("whole", size.max(1)), ("bytes", 1)] {
                if step == 1 && size > 500 {
                    continue;
                }
                let name = format!("{kind}-{size}");
                let n = fs.create(root, &name, false).unwrap();
                for (i, c) in d.chunks(step).enumerate() {
                    fs.write(n, (i * step) as u64, c).unwrap();
                }
                m.files.insert(name, d.clone());
            }
        }
        // Grow and shrink around the limits; what comes back must be zeros.
        for (i, to) in [59u64, 200, 61, 60, 90, 10, 100_000].into_iter().enumerate() {
            let p = format!("made-{}", sizes[4 + i % 6]);
            let n = fs.lookup_path(&p).unwrap();
            let v = m.files.get_mut(&p).unwrap();
            for to in [to, v.len() as u64 / 2, 150] {
                fs.truncate(n, to).unwrap();
                v.resize(to as usize, 0);
            }
        }
        m.verify(&mut fs);
        unmount(fs, &img);
        assert!(String::from_utf8_lossy(&debugfs(&img, "stat /bytes-100")).contains("Flags: 0x10000000"));
        let mut fs = mount(&img);
        m.verify(&mut fs);
        for (p, d) in &m.files {
            debugfs_same(&img, p, d);
        }
        // A folder grows through both parts of its inode into blocks.
        let d = fs.create(root, "grows", true).unwrap();
        m.dirs.push("grows".into());
        for i in 0..60 {
            let p = format!("grows/entry-{i}");
            fs.create(d, split(&p).1, false).unwrap();
            m.files.insert(p, Vec::new());
            if i % 6 == 0 {
                fs.flush().unwrap();
                std::fs::write(&img, &*fs.device().data.borrow()).unwrap();
                fsck_clean(&img);
            }
        }
        m.verify(&mut fs);
        unmount(fs, &img);
        m.host_mount(&t, &img);
        m.verify(&mut mount(&img));
    }
}

/// The usage in the quota files stays right (`e2fsck` compares it with the
/// inodes) while files grow, shrink and change hands, also on a full volume.
#[test]
fn quota_follows_random_changes() {
    if !have_e2fsprogs() {
        return;
    }
    churn("quota", 48, &["-O", "quota"], 1000);
    churn("quota-1k-project", 48, &["-b", "1024", "-O", "quota,project", "-E", "quotatype=usrquota:grpquota:prjquota"], 1000);
    churn("quota-inline-nojournal", 32, &["-b", "1024", "-O", "quota,inline_data,^has_journal,^metadata_csum"], 1000);
    churn("quota-full", 9, &["-b", "1024", "-O", "quota"], 1500);
}

/// A debugfs request that changes the volume.
fn debugfs_w(img: &Path, req: &str) {
    let out = tool("debugfs").args(["-w", "-R", req]).arg(hp(img)).output().unwrap();
    assert!(out.status.success(), "debugfs {req} failed: {}", String::from_utf8_lossy(&out.stderr));
}

/// Folders with a project hand it to what is made in them, and take no files
/// of other projects.
#[test]
fn projects_are_inherited() {
    if !have_e2fsprogs() {
        return;
    }
    let t = TempDir::new("projects");
    let img = t.path("img");
    mkfs(&img, 32, &["-O", "quota,project", "-E", "quotatype=usrquota:grpquota:prjquota"], None);
    let mut fs = mount(&img);
    let root = fs.root();
    fs.create(root, "p", true).unwrap();
    fs.create(root, "outside", false).unwrap();
    unmount(fs, &img);
    debugfs_w(&img, "sif /p projid 77");
    debugfs_w(&img, "sif /p flags 0x20080000");
    // The volume was changed behind the quota's back: the check repairs it.
    let (r, dev) = check_device(MemDev::load(&img), &CheckOptions::REPAIR).unwrap();
    assert_eq!(r.fixed(), r.problems(), "{}", r.to_text());
    assert!(r.issues.iter().any(|i| i.kind == IssueKind::Quota), "{}", r.to_text());
    dev.save(&img);
    fsck_clean(&img);
    let mut fs = mount(&img);
    let p = fs.lookup(root, "p").unwrap();
    let sub = fs.create(p, "sub", true).unwrap();
    let f = fs.create(sub, "file", false).unwrap();
    fs.write(f, 0, &[7; 10_000]).unwrap();
    fs.symlink(sub, "link", "file").unwrap();
    assert_eq!(fs.rename(root, "outside", p, "in"), Err(Error::Unsupported));
    fs.rename(sub, "file", p, "file").unwrap();
    fs.rename(p, "file", root, "file").unwrap();
    unmount(fs, &img);
    for (path, id) in [("p/sub", 77), ("p/sub/link", 77), ("file", 77), ("outside", 0)] {
        let s = String::from_utf8_lossy(&debugfs(&img, &format!("stat /{path}"))).into_owned();
        assert!(s.contains(&format!("Project: {id:5}")) || s.contains(&format!("Project:    {id}")) || id == 0, "{path}: {s}");
    }
}

/// Clusters: every size of blocks and clusters, with holes, shared clusters
/// at the ends of extents, and a full volume.
#[test]
fn bigalloc_survives_random_changes() {
    if !have_e2fsprogs() {
        return;
    }
    churn("bigalloc-4k-16k", 128, &["-O", "bigalloc", "-C", "16384"], 1200);
    churn("bigalloc-4k-64k", 256, &["-O", "bigalloc,quota", "-C", "65536"], 1200);
    churn("bigalloc-1k-8k", 160, &["-b", "1024", "-O", "bigalloc,inline_data", "-C", "8192"], 1200);
    churn("bigalloc-2k-nojournal", 64, &["-b", "2048", "-O", "bigalloc,^has_journal,^metadata_csum", "-C", "32768"], 1200);
    churn("bigalloc-full", 14, &["-b", "1024", "-O", "bigalloc", "-C", "4096", "-J", "size=1"], 1500);
}

/// Many blocks of one file written one by one in a bad order: extents that
/// share clusters split the tree and join again.
#[test]
fn bigalloc_scattered_writes() {
    if !have_e2fsprogs() {
        return;
    }
    let t = TempDir::new("scattered");
    let img = t.path("img");
    mkfs(&img, 128, &["-b", "1024", "-O", "bigalloc", "-C", "16384"], None);
    let mut fs = mount(&img);
    let root = fs.root();
    let n = fs.create(root, "f", false).unwrap();
    let blocks = 6000u64;
    let mut v = vec![0u8; blocks as usize * 1024];
    let mut rng = Rng(5);
    for i in 0..blocks {
        // Every block once; every third stays a hole.
        let l = i * 1031 % blocks;
        if !l.is_multiple_of(3) {
            let d = rng.bytes(1024);
            v[l as usize * 1024..][..1024].copy_from_slice(&d);
            fs.write(n, l * 1024, &d).unwrap();
        }
    }
    v.truncate((blocks as usize - if blocks % 3 == 1 { 1 } else { 0 }) * 1024);
    assert!(read_path(&mut fs, "f") == v);
    unmount(fs, &img);
    debugfs_same(&img, "f", &v);
    let mut fs = mount(&img);
    let n = fs.lookup(root, "f").unwrap();
    for to in [5_000_123usize, 3_333_333, 1_000_000, 40_000, 17_000, 15_000, 1024, 1] {
        fs.truncate(n, to as u64).unwrap();
        v.truncate(to);
        assert!(read_path(&mut fs, "f") == v, "cut to {to}");
        fs.flush().unwrap();
        std::fs::write(&img, &*fs.device().data.borrow()).unwrap();
        fsck_clean(&img);
    }
    unmount(fs, &img);
}

/// Give inode `ino` the flag and the attribute of encrypted files (its
/// checksum is then wrong).
fn encrypt_inode(img: &Path, v: &mut [u8], ino: u32) {
    let s = String::from_utf8_lossy(&debugfs(img, &format!("imap <{ino}>"))).into_owned();
    // "... part of block group 0\n located at block 37, offset 0x0b00"
    let (blk, off) = s.split_once("at block ").and_then(|(_, r)| r.trim().split_once(", offset 0x")).unwrap_or_else(|| panic!("{s}"));
    let at = blk.parse::<usize>().unwrap() * 4096 + usize::from_str_radix(off, 16).unwrap();
    let r = &mut v[at..at + 256];
    r[0x21] |= 0x08;
    r[160..].fill(0);
    r[160..164].copy_from_slice(&0xEA02_0000u32.to_le_bytes());
    // Name length, index (encryption), offset of the value, its inode and size.
    r[164..176].copy_from_slice(&[1, 9, 64, 0, 0, 0, 0, 0, 28, 0, 0, 0]);
    r[180] = b'c';
    // Version, modes, flags, key descriptor, nonce.
    r[228..232].copy_from_slice(&[1, 1, 4, 0]);
    r[232..240].fill(0xAA);
    r[240..256].fill(ino as u8);
}

/// On a volume with encrypted files the others work as usual; the encrypted
/// ones are refused, and are the same afterwards.
#[test]
fn encrypted_files_are_left_alone() {
    if !have_e2fsprogs() {
        return;
    }
    let t = TempDir::new("encrypt");
    let img = t.path("img");
    mkfs(&img, 32, &["-O", "encrypt"], None);
    let mut fs = mount(&img);
    let root = fs.root();
    let dir = fs.create(root, "secret", true).unwrap();
    let names: Vec<String> = (0..5).map(|i| format!("sixteen-letters{i}")).collect();
    for n in &names {
        let f = fs.create(dir, n, false).unwrap();
        fs.write(f, 0, n.repeat(1000).as_bytes()).unwrap();
    }
    let f = fs.create(root, "secret-file", false).unwrap();
    fs.write(f, 0, &[9; 5000]).unwrap();
    let mut inos: Vec<u32> = fs.readdir(dir).unwrap().iter().map(|e| e.node.ino()).collect();
    inos.extend([dir.ino(), f.ino()]);
    unmount(fs, &img);
    // Make them encrypted: the flag, and the context as an attribute.
    let mut v = std::fs::read(&img).unwrap();
    for i in &inos {
        encrypt_inode(&img, &mut v, *i);
    }
    // Encrypted names may hold any byte.
    let at = v.windows(16).position(|w| w == names[1].as_bytes()).unwrap();
    v[at + 3] = b'/';
    v[at + 7] = 0;
    let (r, dev) = check_device(MemDev::from_vec(v), &CheckOptions::REPAIR).unwrap();
    assert!(r.issues.iter().all(|i| matches!(i.kind, IssueKind::DirChecksum | IssueKind::InodeChecksum)), "{}", r.to_text());
    dev.save(&img);
    fsck_clean(&img);
    let data = |img: &Path| inos.iter().map(|i| debugfs(img, &format!("cat <{i}>"))).collect::<Vec<_>>();
    let before = data(&img);

    let mut fs = mount(&img);
    let (dir, f) = (fs.lookup(root, "secret").unwrap(), fs.lookup(root, "secret-file").unwrap());
    assert!(fs.meta(dir).unwrap().is_dir);
    let mut b = [0; 10];
    assert_eq!(fs.read(f, 0, &mut b), Err(Error::Unsupported));
    assert_eq!(fs.write(f, 0, b"x"), Err(Error::Unsupported));
    assert_eq!(fs.truncate(f, 0), Err(Error::Unsupported));
    assert_eq!(fs.readdir(dir).err(), Some(Error::Unsupported));
    assert_eq!(fs.lookup(dir, &names[0]), Err(Error::Unsupported));
    assert_eq!(fs.create(dir, "new", false), Err(Error::Unsupported));
    assert_eq!(fs.symlink(dir, "new", "x"), Err(Error::Unsupported));
    assert_eq!(fs.remove(dir, &names[0]), Err(Error::Unsupported));
    assert_eq!(fs.rename(dir, &names[0], root, "out"), Err(Error::Unsupported));
    let plain = fs.create(root, "plain", false).unwrap();
    assert_eq!(fs.rename(root, "plain", dir, "in"), Err(Error::Unsupported));
    assert_eq!(fs.remove(root, "secret"), Err(Error::NotEmpty));
    fs.write(plain, 0, &[1; 70_000]).unwrap();
    fs.rename(root, "secret", root, "moved").unwrap();
    unmount(fs, &img);
    assert!(data(&img) == before, "encrypted data changed");
    let mut fs = mount(&img);
    assert_eq!(read_path(&mut fs, "plain"), vec![1; 70_000]);
    fs.remove(root, "secret-file").unwrap();
    unmount(fs, &img);
}
