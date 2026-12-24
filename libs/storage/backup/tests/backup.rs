//! A home folder in memory goes into an archive and comes back, with everything that can go wrong.

mod common;

use backup::{Files, Kind, Progress, Stage, Wrong, look, restore, save};
use common::{Mem, at};

const TO: &str = "/usb/b.tar.gz";

fn go(_: Progress) -> bool {
    true
}

fn home() -> Mem {
    let m = Mem::default();
    for f in [
        "/home",
        "/usb",
        "/home/Documents",
        "/home/Documents/ก",
        "/home/apps",
        "/home/.browser",
        "/home/.browser/cache",
        "/home/.ochre",
        "/home/logs",
        "/home/.trash",
    ] {
        m.folder(f);
    }
    m.file("/home/Documents/a.txt", b"first", 100);
    m.file(&format!("/home/Documents/ก/{}", "ยาว".repeat(25)), &[7; 200_000], 200);
    m.file("/home/apps/x.oapp", b"app", 300);
    m.file("/home/settings.ini", b"volume=5\n", 400);
    m.file("/home/empty", b"", 5);
    m.file("/home/.browser/history", b"h", 1);
    for left_out in ["/home/.browser/cache/x", "/home/.ochre/passwd", "/home/logs/crash", "/home/.trash/old"] {
        m.file(left_out, b"no", 1);
    }
    m.link("/usb/secret", "/home/out");
    m.link("a.txt", "/home/Documents/link");
    m.change("/home/apps/x.oapp", |n| (n.info.mode, n.info.uid, n.info.gid) = (0o4750, 1001, 70_000_000));
    m.change("/home/Documents", |n| (n.info.mode, n.info.time) = (0o500, 77));
    m.file("/usb/secret", b"not mine", 9);
    m
}

#[test]
fn everything_comes_back() {
    let m = home();
    let saved = save(&m, "/home", TO, &mut go).unwrap();
    assert!(saved.troubles.is_empty(), "{:?}", saved.troubles);
    assert_eq!((saved.inside.files, saved.inside.folders, saved.inside.links), (6, 4, 2));
    assert_eq!(saved.size, m.data(TO).len() as u64);
    assert_eq!(saved.inside, look(&m, TO, &mut go).unwrap());
    assert_eq!(saved.inside.top["Documents"], 200_005);
    assert!(!m.has("/usb/b.tar.gz.part"));

    // Other programs can read it.
    let packed = m.data(TO);
    let limits = archive::Limits { max_total: 1 << 30, max_entries: 1000 };
    let a = archive::open(&packed, "b.tar.gz", limits).unwrap();
    let at_ = a.entries().iter().position(|e| e.name == "Documents/a.txt").unwrap();
    assert_eq!(a.read(at_).unwrap(), b"first");
    assert!(a.entries().iter().any(|e| e.name.ends_with(&"ยาว".repeat(25))));
    assert!(!a.entries().iter().any(|e| ["passwd", "crash", "old", "cache"].iter().any(|n| e.name.contains(n))));

    let before = m.tree("/home");
    m.wipe("/home");
    m.user(0);
    let r = restore(&m, TO, "/home", None, false, &mut go).unwrap();
    assert!(r.ended.is_none() && r.troubles.is_empty() && r.kept.is_empty(), "{r:?}");
    assert_eq!((r.files, r.folders, r.links, r.owners), (6, 4, 2, 0));
    let after = m.tree("/home");
    assert_eq!(after.len(), 12);
    for (path, node) in &after {
        let old = &before[path];
        assert_eq!((&node.data, &node.info.kind), (&old.data, &old.info.kind), "{path}");
        if !matches!(node.info.kind, Kind::Link(_)) {
            // A program does not get the rights of its owner back.
            assert_eq!((node.info.uid, node.info.gid), (old.info.uid, old.info.gid), "{path}");
            assert_eq!((node.info.mode, node.info.time), (old.info.mode & 0o1777, old.info.time), "{path}");
        }
    }
    assert_eq!(m.data("/usb/secret"), b"not mine");
}

#[test]
fn newer_files_stay() {
    let m = home();
    save(&m, "/home", TO, &mut go).unwrap();
    m.file("/home/Documents/a.txt", b"later", 101);
    m.file("/home/settings.ini", b"older", 399);
    m.file("/home/mine", b"new", 1);
    let r = restore(&m, TO, "/home", None, false, &mut go).unwrap();
    assert_eq!(r.kept, ["Documents/a.txt"]);
    assert_eq!((m.data("/home/Documents/a.txt"), m.data("/home/settings.ini")), (b"later".to_vec(), b"volume=5\n".to_vec()));
    assert_eq!(m.data("/home/mine"), b"new");
    // The file of somebody else is of the one who brought it back.
    assert_eq!(r.owners, 1);
    let r = restore(&m, TO, "/home", None, true, &mut go).unwrap();
    assert!(r.kept.is_empty());
    assert_eq!(m.data("/home/Documents/a.txt"), b"first");
}

#[test]
fn one_folder_or_file() {
    let m = home();
    save(&m, "/home", TO, &mut go).unwrap();
    m.wipe("/home");
    let r = restore(&m, TO, "/home", Some("Documents/ก/"), false, &mut go).unwrap();
    assert_eq!((r.files, r.folders), (1, 2));
    assert!(!m.has("/home/Documents/a.txt") && !m.has("/home/apps"));
    assert_eq!(restore(&m, TO, "/home", Some("Documents/a.txt"), false, &mut go).unwrap().files, 1);
    for none in ["Doc", "Documents/a", ".ochre", "../usb"] {
        assert!(matches!(restore(&m, TO, "/home", Some(none), false, &mut go), Err(Wrong::NotInside)), "{none}");
    }
}

#[test]
fn links_lead_nowhere() {
    let m = home();
    save(&m, "/home", TO, &mut go).unwrap();
    m.wipe("/home");
    m.folder("/usb/trap");
    m.link("/usb/trap", "/home/Documents");
    m.link("/usb/secret", "/home/settings.ini");
    m.user(0);
    let r = restore(&m, TO, "/home", None, true, &mut go).unwrap();
    assert_eq!(r.troubles.len(), 5, "{:?}", r.troubles);
    assert!(m.tree("/usb/trap").is_empty());
    assert_eq!(m.data("/usb/secret"), b"not mine");
    assert_eq!(m.data("/home/settings.ini"), b"volume=5\n");
    assert_eq!(m.info("/home/settings.ini").unwrap().kind, Kind::File);
}

#[test]
fn only_on_another_volume() {
    let m = home();
    assert!(matches!(save(&m, "/home", "/home/b.tar.gz", &mut go), Err(Wrong::SameVolume)));
    m.file(TO, b"there", 1);
    assert!(matches!(save(&m, "/home", TO, &mut go), Err(Wrong::Exists)));
    assert_eq!(m.data(TO), b"there");
    assert!(save(&m, "/home", "/usb/none/b.tar.gz", &mut go).is_err());
}

#[test]
fn a_full_disk_leaves_nothing_behind() {
    let m = home();
    let size = {
        save(&m, "/home", TO, &mut go).unwrap();
        m.data(TO).len()
    };
    m.remove(TO).unwrap();
    for space in (0..size).step_by(97) {
        m.space("/usb", space);
        assert!(matches!(save(&m, "/home", TO, &mut go), Err(Wrong::Full)), "{space}");
        assert!(!m.has(TO) && !m.has("/usb/b.tar.gz.part"));
    }
    m.space("/usb", usize::MAX);
    save(&m, "/home", TO, &mut go).unwrap();

    // Halfway back: what was there is whole, old or new.
    m.file("/home/settings.ini", b"old", 1);
    m.space("/home", 5);
    let r = restore(&m, TO, "/home", None, false, &mut go).unwrap();
    assert!(matches!(r.ended, Some(Wrong::Full)), "{r:?}");
    assert!([&b"old"[..], b"volume=5\n"].contains(&&m.data("/home/settings.ini")[..]));
    assert!(!m.has("/home/.ochre-restore"));
}

#[test]
fn what_cannot_be_read_is_told() {
    let m = home();
    m.change("/home/settings.ini", |n| n.breaks = Some(3));
    m.change("/home/empty", |n| n.closed = true);
    let saved = save(&m, "/home", TO, &mut go).unwrap();
    let told: Vec<&str> = saved.troubles.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(told, ["empty", "settings.ini"]);
    // A file that is not whole does not take the place of one that is.
    m.change("/home/settings.ini", |n| n.breaks = None);
    let r = restore(&m, TO, "/home", None, true, &mut go).unwrap();
    assert_eq!(r.troubles.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["settings.ini"]);
    assert_eq!(m.data("/home/settings.ini"), b"volume=5\n");
}

#[test]
fn a_damaged_archive_changes_nothing() {
    let m = home();
    save(&m, "/home", TO, &mut go).unwrap();
    let good = m.data(TO);
    m.wipe("/home");
    let mut bad = Vec::new();
    for i in (0..good.len()).step_by(7) {
        bad.push(good[..i].to_vec());
        let mut b = good.clone();
        b[i] ^= 0x10;
        // Time, level and system in the head of gzip mean nothing.
        if !(4..10).contains(&i) {
            bad.push(b);
        }
    }
    bad.push([&good[..], b"x"].concat());
    for b in bad {
        m.file("/usb/bad", &b, 1);
        assert!(restore(&m, "/usb/bad", "/home", None, true, &mut go).is_err());
        assert!(m.tree("/home").is_empty());
    }
    let mut tar = archive::gunzip(&good, 1 << 30).unwrap();
    // Two empty blocks at once: the end is missing.
    let end = tar.windows(17).rposition(|w| w == b".ochre-backup-end").unwrap();
    tar[end..].fill(0);
    m.file("/usb/bad", &archive::gzip(&tar), 1);
    assert!(matches!(restore(&m, "/usb/bad", "/home", None, true, &mut go), Err(Wrong::Damaged(_))));
}

/// Archives that somebody made by hand, with right checksums.
#[test]
fn strange_archives() {
    let m = home();
    m.wipe("/home");
    let entry = |name: &str, data: &[u8]| {
        archive::write_tar(&[archive::NewEntry { name, data, is_dir: false, mtime: 1, mode: 0o644 }]).unwrap()[..512 + data.len().next_multiple_of(512)]
            .to_vec()
    };
    let made = |mark: &str, inside: Vec<Vec<u8>>| {
        let n = inside.len();
        let all = [
            vec![entry(".ochre-backup", mark.as_bytes())],
            inside,
            vec![entry(".ochre-backup-end", format!("files={n}\nbytes={n}\n").as_bytes()), vec![0; 1024]],
        ]
        .concat();
        m.file(TO, &archive::gzip(&all.concat()), 1);
    };
    let back = || restore(&m, TO, "/home", None, true, &mut go);
    made("ochre-backup 1\n", vec![entry("fine", b"x"), entry(".ochre", b"x"), entry("logs", b"x")]);
    let r = back().unwrap();
    assert_eq!((r.files, m.tree("/home").len()), (1, 1));
    m.wipe("/home");

    made("ochre-backup 2\n", Vec::new());
    assert!(matches!(back(), Err(Wrong::Newer)));
    made("something 1\n", Vec::new());
    assert!(matches!(back(), Err(Wrong::NotOurs)));
    for other in [&b""[..], b"text", &archive::gzip(b"text"), &archive::gzip(&entry("a", b"b"))] {
        m.file(TO, other, 1);
        assert!(matches!(back(), Err(Wrong::NotOurs | Wrong::Damaged(_))));
    }
    for name in ["../out", "/home/x", "a/../../out", "a//b", "./a"] {
        let mut e = entry("a", b"x");
        e[..100].fill(0);
        e[..name.len()].copy_from_slice(name.as_bytes());
        let sum: u32 = e[..512].iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u32::from(*b) }).sum();
        e[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        made("ochre-backup 1\n", vec![entry("before", b"x"), e]);
        assert!(matches!(back(), Err(Wrong::Damaged(_))), "{name}");
        assert!(m.tree("/home").is_empty());
    }
}

#[test]
fn it_can_be_stopped() {
    let m = home();
    let stop = |stage: Stage| move |p: Progress| !(p.stage == stage && p.bytes > 1000);
    for stage in [Stage::Saving, Stage::Checking] {
        assert!(matches!(save(&m, "/home", TO, &mut stop(stage)), Err(Wrong::Stopped)));
        assert!(!m.has(TO) && !m.has("/usb/b.tar.gz.part"));
    }
    save(&m, "/home", TO, &mut go).unwrap();
    let r = restore(&m, TO, "/home", None, true, &mut stop(Stage::Restoring)).unwrap();
    assert!(matches!(r.ended, Some(Wrong::Stopped)));
    assert!(!m.has("/home/.ochre-restore"));
}

/// The leftovers of a computer that went off are cleared away.
#[test]
fn after_a_power_cut() {
    let m = home();
    m.file("/usb/b.tar.gz.part", b"half", 1);
    save(&m, "/home", TO, &mut go).unwrap();
    m.folder("/home/.ochre-restore");
    m.file("/home/.ochre-restore/new", b"half", 1);
    assert!(restore(&m, TO, "/home", None, true, &mut go).unwrap().ended.is_none());
    assert!(!m.has("/home/.ochre-restore") && !m.has("/usb/b.tar.gz.part"));
    assert_eq!(at("/home/a/b"), ("/home/a", "b"));
}
