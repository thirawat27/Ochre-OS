//! Volumes that the tests make, used and looked at again, damaged ones too.

mod common;

use std::collections::BTreeMap;

use common::*;
use exfat::{Error, ExFat, format};

#[test]
fn new_volumes() {
    for (mb, sectors) in [(1, 1), (1, 8), (3, 0), (8, 64), (64, 0), (64, 2048), (130, 0), (300, 0), (40, 65536 / 8)] {
        let d = made(mb * MB, sectors);
        assert_eq!((&d[3..11], &d[510..512], d[110]), (&b"EXFAT   "[..], &[0x55, 0xAA][..], 1));
        assert_eq!(d[..12 * 512], d[12 * 512..24 * 512]);
        let mut again = d.clone();
        seal_boot(&mut again, 0);
        assert!(again == d, "the checksum of {mb} MB");
        assert_eq!((u32_at(&d, fat(&d, 0)), u32_at(&d, fat(&d, 1))), (0xFFFF_FFF8, 0xFFFF_FFFF));
        let kinds: Vec<u8> = d[root(&d)..].chunks(32).take(4).map(|e| e[0]).collect();
        assert_eq!(kinds, [0x83, 0x81, 0x82, 0]);

        let mut fs = sound(mount(d));
        assert_eq!(fs.label(), "TEST");
        assert!(!fs.is_marked_dirty().unwrap());
        assert_eq!(fs.readdir(fs.root()).unwrap(), []);
        assert!(fs.free_bytes().unwrap() < fs.total_bytes() && fs.total_bytes() <= (mb * MB) as u64);
        let text = vec![7; 5000];
        let root = fs.root();
        put(&mut fs, root, "a", &text);
        let mut fs = sound(fs);
        let n = find(&mut fs, "a").unwrap();
        assert_eq!(contents(&mut fs, n), text);
    }
    let small = MemDev::new(vec![0; MB]);
    assert_eq!(format(&small, "", 3, 0), Err(Error::Unsupported));
    assert_eq!(format(&small, "twelve chars", 0, 0), Err(Error::InvalidName));
    assert_eq!(format(&small, "", 2048, 0), Err(Error::NoSpace));
    assert_eq!(format(&MemDev::new(vec![0; 4096]), "", 0, 0), Err(Error::Unsupported));
}

#[test]
fn names() {
    let mut fs = mount(made(4 * MB, 1));
    let root = fs.root();
    let long = "ย".repeat(255);
    for name in ["Hello World.txt", "ไทย.txt", "ÄÖÜ", "😀 smile", "a", long.as_str(), "exactly fifteen", "..."] {
        let n = put(&mut fs, root, name, name.as_bytes());
        assert_eq!(fs.lookup(root, name), Ok(n));
    }
    // Case does not matter, also outside ASCII, but it is kept.
    for (other, name) in [("HELLO world.TXT", "Hello World.txt"), ("äöü", "ÄÖÜ")] {
        let n = fs.lookup(root, other).unwrap();
        assert_eq!(contents(&mut fs, n), name.as_bytes());
        assert_eq!(fs.create(root, other, false), Err(Error::Exists));
    }
    for bad in ["", ".", "..", "a/b", "a:b", "what?", "tab\t", &"x".repeat(256)] {
        assert_eq!(fs.create(root, bad, false), Err(Error::InvalidName), "{bad:?}");
        assert_eq!(fs.lookup(root, bad), Err(Error::NotFound));
    }
    // The set of a file is as the specification says, with the hash of its name in upper case.
    let d = image(fs);
    let at = set_in_root(&d, 0);
    assert_eq!((d[at + 1], d[at + 32], d[at + 32 + 3], d[at + 64], d[at + 96]), (2, 0xC0, 15, 0xC1, 0x85));
    let hash = "HELLO WORLD.TXT".encode_utf16().flat_map(u16::to_le_bytes).fold(0u16, |h, b| h.rotate_right(1).wrapping_add(b.into()));
    assert_eq!(d[at + 36..at + 38], hash.to_le_bytes());
    let mut again = d.clone();
    seal_set(&mut again, at);
    assert!(again == d);
    let mut fs = sound(mount(d));
    let all: Vec<String> = fs.readdir(root).unwrap().into_iter().map(|e| e.name).collect();
    assert!(all.len() == 8 && all.contains(&long) && all.contains(&"😀 smile".into()));
}

#[test]
fn sizes_and_gaps() {
    let mut fs = mount(made(8 * MB, 2));
    let free = fs.free_bytes().unwrap();
    let root = fs.root();
    let mut rng = Rng(5);
    let data = rng.bytes(100_000);
    let a = put(&mut fs, root, "a", &data);
    // Behind the end: what lies between reads as zeros.
    fs.write(a, 150_000, b"end").unwrap();
    let mut want = data.clone();
    want.resize(150_000, 0);
    want.extend(b"end");
    assert_eq!(contents(&mut fs, a), want);
    // Longer without being written: nothing old shows up.
    let junk = put(&mut fs, root, "junk", &[0xEE; 300_000]);
    fs.truncate(junk, 10).unwrap();
    fs.truncate(a, 400_000).unwrap();
    want.resize(400_000, 0);
    assert_eq!(contents(&mut fs, a), want);
    fs.write(a, 300_001, b"x").unwrap();
    want[300_001] = b'x';
    let mut fs = sound(fs);
    let a = find(&mut fs, "a").unwrap();
    assert_eq!(contents(&mut fs, a), want);
    for size in [399_999, 100_000, 1025, 1024, 1, 0] {
        fs.truncate(a, size).unwrap();
        assert!(contents(&mut fs, a) == want[..size as usize]);
        fs = sound(fs);
    }
    fs.remove(root, "a").unwrap();
    fs.remove(root, "junk").unwrap();
    assert_eq!(fs.free_bytes().unwrap(), free);
    assert_eq!(fs.meta(a), Err(Error::NotFound));

    let t = fs.create(root, "t", false).unwrap();
    assert_eq!(fs.meta(t).unwrap().mtime, 1_700_000_000);
    fs.set_modified(t, 1_000_000_000).unwrap();
    assert_eq!(fs.meta(t).unwrap().mtime, 1_000_000_000);
    assert_eq!((fs.write(root, 0, b"x"), fs.read(root, 0, &mut [0])), (Err(Error::IsDir), Err(Error::IsDir)));
}

/// Files in one piece have no chain. Two that grow in turns have one.
#[test]
fn chains_only_when_needed() {
    let mut fs = mount(made(4 * MB, 1));
    let root = fs.root();
    let (a, b) = (fs.create(root, "a", false).unwrap(), fs.create(root, "b", false).unwrap());
    let whole = put(&mut fs, root, "c", &[3; 20_000]);
    for i in 0..60u8 {
        fs.write(a, u64::from(i) * 700, &[i; 700]).unwrap();
        fs.write(b, u64::from(i) * 700, &[!i; 700]).unwrap();
    }
    let mut fs = sound(fs);
    let want: Vec<u8> = (0..60).flat_map(|i| [i; 700]).collect();
    assert_eq!(contents(&mut fs, a), want);
    assert_eq!(contents(&mut fs, whole), [3; 20_000]);
    let d = image(fs);
    let flags = |i| d[set_in_root(&d, i) + 33];
    assert_eq!([flags(0), flags(1), flags(2)], [1, 1, 3]);
}

#[test]
fn a_full_volume() {
    let mut fs = mount(made(2 * MB, 8));
    let root = fs.root();
    let dir = fs.create(root, "dir", true).unwrap();
    let free = fs.free_bytes().unwrap();
    let a = put(&mut fs, root, "a", b"kept");
    assert_eq!(fs.write(a, 4, &vec![1; free as usize]), Err(Error::NoSpace));
    assert_eq!(contents(&mut fs, a), b"kept");
    fs.write(a, 0, &vec![2; free as usize]).unwrap();
    assert_eq!(fs.free_bytes().unwrap(), 0);
    assert_eq!(fs.create(root, "more", true), Err(Error::NoSpace));
    // The folder has room for 128 entries, 3 for each of these, and cannot grow.
    let made = (0..).take_while(|i| fs.create(dir, &format!("f{i}"), false).is_ok()).count();
    assert_eq!(made, 42);
    let mut fs = sound(fs);
    fs.remove(root, "a").unwrap();
    let dir = find(&mut fs, "dir").unwrap();
    (made..500).for_each(|i| assert!(fs.create(dir, &format!("f{i}"), false).is_ok()));
    let mut fs = sound(fs);
    let dir = find(&mut fs, "dir").unwrap();
    assert_eq!(fs.readdir(dir).unwrap().len(), 500);
    assert_eq!(fs.remove(root, "dir"), Err(Error::NotEmpty));
}

#[test]
fn moving() {
    let mut fs = mount(made(4 * MB, 1));
    let root = fs.root();
    let a = fs.create(root, "a", true).unwrap();
    let b = fs.create(a, "b", true).unwrap();
    let f = put(&mut fs, b, "file", b"hello");
    assert_eq!(fs.rename(root, "a", b, "inside"), Err(Error::InvalidName));
    assert_eq!(fs.rename(root, "a", a, "a"), Err(Error::InvalidName));
    assert_eq!(fs.rename(root, "none", a, "a"), Err(Error::NotFound));
    // What is in a folder that moves can still be used.
    let b2 = fs.rename(a, "b", root, "a longer name than before").unwrap();
    assert_eq!(contents(&mut fs, f), b"hello");
    assert_eq!(fs.meta(b), Err(Error::NotFound));
    fs.write(f, 5, b" there").unwrap();
    fs.rename(root, "a", root, "A").unwrap();
    put(&mut fs, b2, "other", b"");
    assert_eq!(fs.rename(b2, "file", b2, "OTHER"), Err(Error::Exists));
    let mut fs = sound(fs);
    let names: Vec<_> = fs.readdir(root).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["A", "a longer name than before"]);
    let f = find(&mut fs, "a longer name than before/file").unwrap();
    assert_eq!(contents(&mut fs, f), b"hello there");
}

/// Entries that this library does not know go with their file, and their clusters are freed with it.
#[test]
fn entries_of_other_systems() {
    let mut fs = mount(made(4 * MB, 1));
    let root = fs.root();
    put(&mut fs, root, "a", b"hello");
    let taken = put(&mut fs, root, "b", b"private");
    fs.flush().unwrap();
    let free = fs.free_bytes().unwrap();
    let mut d = image(fs);
    let (a, b) = (set_in_root(&d, 0), set_in_root(&d, 1));
    // The entries of `b` become a vendor's entry of `a` that has its cluster.
    let first = u32_at(&d, b + 32 + 20) as u32;
    d.copy_within(b + 32..b + 64, a + 96);
    d[a + 96] = 0xE1;
    d[b + 32..b + 96].fill(0);
    d[a + 1] = 3;
    seal_set(&mut d, a);
    let mut fs = sound(mount(d));
    assert_eq!(fs.meta(taken), Err(Error::NotFound));
    fs.rename(root, "a", root, "a name that needs three entries, or more").unwrap();
    let mut fs = sound(fs);
    assert_eq!(fs.free_bytes().unwrap(), free);
    fs.remove(root, "a name that needs three entries, or more").unwrap();
    let mut fs = sound(fs);
    assert_eq!(fs.free_bytes().unwrap(), free + 2 * 512, "cluster {first}");

    // An entry in the root that nobody may ignore: another system must look after this volume.
    let mut d = image(fs);
    let at = common::root(&d) + 3 * 32;
    d[at] = 0x86;
    assert_eq!(ExFat::mount(MemDev::new(d.clone())).err(), Some(Error::Unsupported));
    d[at] = 0xA0;
    assert!(ExFat::mount(MemDev::new(d)).is_ok());
}

/// Sectors of 4096 bytes: everything is counted in larger sectors.
#[test]
fn large_sectors() {
    // Clusters of 4096 bytes: the same volume with other numbers for the parts.
    let mut d = made(80 * MB, 8);
    let mut boot = d[..512].to_vec();
    for at in [80, 84, 88] {
        let v = u32_at(&boot, at) as u32;
        set_u32(&mut boot, at, v.div_ceil(8));
    }
    set_u32(&mut boot, 72, (80 * MB / 4096) as u32);
    (boot[108], boot[109]) = (12, 0);
    d[..24 * 4096].fill(0);
    for region in [0, 12 * 4096] {
        d[region..region + 512].copy_from_slice(&boot);
        seal_boot(&mut d, region);
    }
    let mut fs = sound(mount(d.clone()));
    let root = fs.root();
    put(&mut fs, root, "a", &[9; 10_000]);
    sound(fs);
    // The second region is found at its other place too.
    d[2000] ^= 1;
    let mut fs = mount(d);
    assert!(fs.is_marked_dirty().unwrap());
    let r = fs.check(true).unwrap();
    assert_eq!((r.problems(), r.fixed()), (1, 1), "{}", r.to_text());
    fs.set_dirty_mark(false).unwrap();
    assert!(!sound(fs).is_marked_dirty().unwrap());
}

#[test]
fn a_volume_that_was_pulled_out() {
    let mut fs = mount(made(4 * MB, 1));
    let root = fs.root();
    let a = put(&mut fs, root, "a", &[1; 5000]);
    fs.set_dirty_mark(true).unwrap();
    assert!(fs.is_marked_dirty().unwrap());
    let mut d = image(fs);
    // The map lost a cluster of the file and has two of nobody.
    let map = cluster(&d, 2);
    let first = u32_at(&d, set_in_root(&d, 0) + 52);
    d[map + (first - 2) / 8] ^= 1 << ((first - 2) % 8);
    d[map + 200] |= 0b11;
    let mut fs = mount(d);
    assert!(fs.is_marked_dirty().unwrap());
    let r = fs.check(false).unwrap();
    assert_eq!((r.problems(), r.fixed(), r.lost_clusters, r.files), (2, 0, 2, 1), "{}", r.to_text());
    let r = fs.check(true).unwrap();
    assert_eq!((r.problems(), r.fixed()), (2, 2), "{}", r.to_text());
    fs.set_dirty_mark(false).unwrap();
    let mut fs = sound(fs);
    assert!(!fs.is_marked_dirty().unwrap());
    assert_eq!(contents(&mut fs, a), [1; 5000]);

    // A file that begins inside another one: nothing is freed, and the volume stays marked.
    put(&mut fs, root, "b", &[2; 5000]);
    let mut d = image(fs);
    let (a, b) = (set_in_root(&d, 0), set_in_root(&d, 1));
    let second = u32_at(&d, a + 52) as u32 + 1;
    set_u32(&mut d, b + 52, second);
    seal_set(&mut d, b);
    let mut fs = mount(d);
    fs.set_dirty_mark(true).unwrap();
    let r = fs.check(true).unwrap();
    assert_eq!((r.fixed(), r.lost_clusters), (0, 10), "{}", r.to_text());
    fs.set_dirty_mark(false).unwrap();
    assert!(fs.is_marked_dirty().unwrap());
}

/// Entries that lie in two sectors, of which only one was written.
#[test]
fn half_written_entries() {
    let mut fs = mount(made(4 * MB, 1));
    let root = fs.root();
    put(&mut fs, root, "a", &[1; 5000]);
    let good = image(fs);
    let at = set_in_root(&good, 0);
    // A new time and the old checksum.
    let mut d = good.clone();
    d[at + 12] ^= 1;
    let mut fs = mount(d);
    assert_eq!(find(&mut fs, "a"), Err(Error::NotFound));
    let r = fs.check(true).unwrap();
    assert_eq!((r.problems(), r.fixed(), r.files), (1, 1, 1), "{}", r.to_text());
    let mut fs = sound(fs);
    let a = find(&mut fs, "a").unwrap();
    assert_eq!(contents(&mut fs, a), [1; 5000]);
    // Only the first entry of a new file.
    let mut d = good.clone();
    d.copy_within(at..at + 32, at + 96);
    let mut fs = mount(d);
    let r = fs.check(true).unwrap();
    assert_eq!((r.problems(), r.fixed()), (1, 1), "{}", r.to_text());
    sound(fs);
    // No name, another one than the hash is of, or no first entry: the contents get a new name.
    for (byte, v, problems) in [(64, 0x41, 1), (66, b'z', 1), (0, 5, 2)] {
        let mut d = good.clone();
        d[at + byte] = v;
        let mut fs = mount(d);
        let r = fs.check(true).unwrap();
        assert_eq!((r.problems(), r.fixed()), (problems, problems), "{}", r.to_text());
        let mut fs = sound(fs);
        let all = fs.readdir(root).unwrap();
        assert!(all.len() == 1 && all[0].name.starts_with("lost-"), "{all:?}");
        assert_eq!(contents(&mut fs, all[0].node), [1; 5000]);
    }
}

/// The device refuses writes from some moment on. What is there then can be mounted, and after a
/// repair everything fits together.
#[test]
fn power_goes_at_any_moment() {
    for stop in 0..120 {
        let mut fs = mount(made(2 * MB, 1));
        let root = fs.root();
        put(&mut fs, root, "old", &[1; 3000]);
        fs.set_dirty_mark(false).unwrap();
        fs.set_dirty_mark(true).unwrap();
        fs.device().writes.set(stop);
        let _ = (|| {
            let d = fs.create(root, "dir", true)?;
            for i in 0..12 {
                let n = fs.create(d, &format!("file {i}"), false)?;
                fs.write(n, 0, &vec![i; 1000 * usize::from(i)])?;
                fs.flush()?;
            }
            fs.remove(d, "file 3")?;
            fs.flush()?;
            fs.rename(d, "file 4", root, "moved")?;
            fs.flush()
        })();
        let data = fs.device().data.borrow().clone();
        let mut fs = mount(data);
        assert!(fs.is_marked_dirty().unwrap());
        let r = fs.check(true).unwrap();
        assert_eq!(r.fixed(), r.problems(), "stopped after {stop}: {}", r.to_text());
        let r = fs.check(false).unwrap();
        assert!(r.is_clean(), "stopped after {stop}: {}", r.to_text());
        let old = find(&mut fs, "old").unwrap();
        assert_eq!(contents(&mut fs, old), [1; 3000]);
    }
}

/// A long series of changes by chance against a model of what must be there.
#[test]
fn like_a_model() {
    for (seed, sectors) in [(1, 1), (2, 8), (3, 64)] {
        let mut rng = Rng(seed);
        let mut fs = mount(made(16 * MB, sectors));
        let free = fs.free_bytes().unwrap();
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let dirs = ["", "one", "one/two"];
        for d in &dirs[1..] {
            let (up, name) = d.rsplit_once('/').unwrap_or(("", d));
            let up = find(&mut fs, up).unwrap();
            fs.create(up, name, true).unwrap();
        }
        let name = |rng: &mut Rng| {
            let d = dirs[rng.below(3)];
            (d, format!("{} {}", ["short", "a name of more than fifteen units", "ชื่อไทย"][rng.below(3)], rng.below(12)))
        };
        for step in 0..3000 {
            let (d, f) = name(&mut rng);
            let path = format!("{d}/{f}");
            let dir = find(&mut fs, d).unwrap();
            match (files.contains_key(&path), rng.below(8)) {
                (false, _) => {
                    fs.create(dir, &f, false).unwrap();
                    files.insert(path, Vec::new());
                }
                (true, 0) => {
                    fs.remove(dir, &f).unwrap();
                    files.remove(&path);
                }
                (true, 1) => {
                    let (to, new) = name(&mut rng);
                    let there = find(&mut fs, to).unwrap();
                    let target = format!("{to}/{new}");
                    let done = fs.rename(dir, &f, there, &new);
                    if files.contains_key(&target) && target != path {
                        assert_eq!(done, Err(Error::Exists));
                    } else {
                        done.unwrap();
                        let data = files.remove(&path).unwrap();
                        files.insert(target, data);
                    }
                }
                (true, 2) => {
                    let n = fs.lookup(dir, &f).unwrap();
                    let size = rng.below(60_000);
                    fs.truncate(n, size as u64).unwrap();
                    files.get_mut(&path).unwrap().resize(size, 0);
                }
                (true, _) => {
                    let n = fs.lookup(dir, &f).unwrap();
                    let (at, len) = (rng.below(50_000), rng.below(20_000));
                    let data = rng.bytes(len);
                    assert_eq!(fs.write(n, at as u64, &data).unwrap(), len);
                    let want = files.get_mut(&path).unwrap();
                    if len > 0 {
                        want.resize(want.len().max(at + len), 0);
                        want[at..at + len].copy_from_slice(&data);
                    }
                    let mut part = vec![0; 3000];
                    let from = rng.below(want.len() + 1);
                    let got = fs.read(n, from as u64, &mut part).unwrap();
                    assert_eq!(part[..got], want[from..(from + 3000).min(want.len())]);
                }
            }
            if step % 500 == 499 {
                fs = sound(fs);
                for (path, want) in &files {
                    let n = find(&mut fs, path).unwrap();
                    assert!(contents(&mut fs, n) == *want, "{path} in step {step}");
                }
                let there: usize = dirs.iter().map(|d| find(&mut fs, d).and_then(|d| fs.readdir(d)).unwrap().iter().filter(|e| !e.meta.is_dir).count()).sum();
                assert_eq!(there, files.len());
            }
        }
        for path in files.keys() {
            let (d, f) = path.rsplit_once('/').unwrap();
            let dir = find(&mut fs, d).unwrap();
            fs.remove(dir, f).unwrap();
        }
        let (one, root) = (find(&mut fs, "one").unwrap(), fs.root());
        fs.remove(one, "two").unwrap();
        fs.remove(root, "one").unwrap();
        let mut fs = sound(fs);
        // The root keeps the clusters it grew by.
        assert!(free - fs.free_bytes().unwrap() < 16 * 1024 + u64::from(fs.cluster_size()));
    }
}

/// Everything that a program can do with a volume, damaged or not.
fn use_all(data: Vec<u8>) {
    let dev = MemDev::new(data);
    dev.left.set(200_000);
    let Ok(mut fs) = ExFat::mount(dev) else { return };
    let _ = (fs.free_bytes(), fs.check(false));
    let mut open = vec![(fs.root(), 0)];
    let mut buf = vec![0; 9000];
    while let Some((dir, depth)) = open.pop() {
        for e in fs.readdir(dir).unwrap_or_default() {
            if e.meta.is_dir && depth < 6 {
                open.push((e.node, depth + 1));
            }
            let _ = (fs.read(e.node, 0, &mut buf), fs.read(e.node, e.meta.size.saturating_sub(100), &mut buf));
            let _ = (fs.write(e.node, 3000, b"new"), fs.truncate(e.node, 700), fs.lookup(dir, &e.name));
        }
        let _ = (fs.create(dir, "new", false), fs.create(dir, "new folder", true), fs.rename(dir, "a", dir, "another, longer name"));
        let _ = (fs.remove(dir, "b"), fs.remove(dir, "folder"));
    }
    let _ = (fs.check(true), fs.check(true), fs.set_dirty_mark(false));
}

#[test]
fn damage_is_never_a_panic() {
    let mut fs = mount(made(MB, 1));
    let root = fs.root();
    let (a, b) = (put(&mut fs, root, "a", &[1; 3000]), put(&mut fs, root, "b", &[2; 3000]));
    // A chain for `b`, and for nobody else.
    fs.write(a, 3000, &[1; 3000]).unwrap();
    fs.write(b, 3000, &[2; 3000]).unwrap();
    let dir = fs.create(root, "folder", true).unwrap();
    let inside = fs.create(dir, "inside", true).unwrap();
    put(&mut fs, inside, "c", &[3; 700]);
    let good = image(sound(fs));
    use_all(good.clone());

    // Every number that the boot region has, with extreme values and a checksum that is right.
    for at in (64..120).step_by(1) {
        for v in [0, 1, 2, 3, 0x7F, 0x80, 0xFE, 0xFF] {
            for region in [&[0][..], &[0, 12 * 512]] {
                let mut d = good.clone();
                for r in region {
                    d[r + at] = v;
                    if (9..=12).contains(&d[r + 108]) {
                        seal_boot(&mut d, *r);
                    }
                }
                use_all(d);
            }
        }
    }
    // Numbers in the entries of the files, in the FAT and in the entries of the volume.
    let sets: Vec<usize> = (0..3).map(|i| set_in_root(&good, i)).collect();
    let clusters = u32_at(&good, 92) as u32;
    let special = [0, 1, 2, 3, 4, 5, 6, 7, 12, 40, clusters, clusters + 1, clusters + 2, 0x7FFF_FFFF, 0xFFFF_FFF7, 0xFFFF_FFFF];
    for v in special {
        for set in &sets {
            for at in [0, 4, 32, 36, 40, 44, 52, 56, 60, 64] {
                let mut d = good.clone();
                set_u32(&mut d, set + at, v);
                // Entries that go on after the end of the folder have no checksum.
                if d[*set] == 0x85 {
                    seal_set(&mut d, *set);
                }
                use_all(d);
            }
        }
        for c in 0..40 {
            let mut d = good.clone();
            set_u32(&mut d, fat(&good, c), v);
            use_all(d);
        }
        for at in [0, 32, 36, 52, 56, 60, 64, 68, 84, 88, 92] {
            let mut d = good.clone();
            set_u32(&mut d, common::root(&good) + at, v);
            use_all(d);
        }
    }
    // A folder inside itself.
    let mut d = good.clone();
    let (dir, inside) = (sets[2], cluster(&good, u32_at(&good, sets[2] + 52)));
    d.copy_within(dir + 52..dir + 56, inside + 52);
    seal_set(&mut d, inside);
    let mut fs = mount(d.clone());
    let outer = find(&mut fs, "folder").unwrap();
    let inner = fs.lookup(outer, "inside").unwrap();
    assert_eq!(fs.readdir(inner), Err(Error::Corrupt));
    use_all(d);
    // Bytes by chance, where the volume has something.
    let mut rng = Rng(77);
    let used = cluster(&good, 60);
    for _ in 0..4000 {
        let mut d = good.clone();
        for _ in 0..=rng.below(3) {
            d[rng.below(used)] = rng.next() as u8;
        }
        use_all(d);
    }
    for cut in [0, 512, 6000, 12_288, 100_000, MB - 512] {
        use_all(good[..cut / 512 * 512].to_vec());
    }
}
