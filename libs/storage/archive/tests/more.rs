//! `.xz`, `.zst` and `.7z`: files made by the usual tools (in `data/`: 7-Zip 26
//! and libzstd 1.5) and by the packing halves of the libraries, with the same
//! refusals as the other formats.

use archive::*;
use std::io::{Cursor, Write};
use std::process::Command;

fn xz(data: &[u8]) -> Vec<u8> {
    let mut w = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    w.write_all(data).unwrap();
    w.finish().unwrap()
}

fn zst(data: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
}

/// Names, contents (none for a folder) and attributes of the entries of a 7z archive.
fn seven(items: &[(&str, Option<&[u8]>, u32)]) -> Vec<u8> {
    let mut w = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    for (name, data, attributes) in items {
        let mut e = if data.is_some() { sevenz_rust2::ArchiveEntry::new_file(name) } else { sevenz_rust2::ArchiveEntry::new_directory(name) };
        e.has_windows_attributes = *attributes != 0;
        e.windows_attributes = *attributes;
        w.push_archive_entry(e, data.map(Cursor::new)).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn tar(name: &str, data: &[u8]) -> Vec<u8> {
    write_tar(&[NewEntry { name, data, is_dir: false, mtime: 1_700_000_000, mode: 0o640 }]).unwrap()
}

fn check_tree(data: &[u8], name: &str, kind: Kind) {
    let o = open(data, name, Limits::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(o.kind(), kind, "{name}");
    let read = |n: &str| {
        let i = o.entries().iter().position(|e| e.name == n).unwrap_or_else(|| panic!("{n} missing in {name}: {:?}", o.entries()));
        assert_eq!(o.read(i).unwrap().len() as u64, o.entries()[i].size, "{n} in {name}");
        o.read(i).unwrap()
    };
    assert!(o.entries().iter().any(|e| e.is_dir && e.name == "t/docs/deep"));
    assert_eq!(read("t/hello.txt"), "hello world\n".repeat(50).as_bytes());
    assert_eq!(read("t/docs/deep/bytes.bin"), (0..20000u32).map(|i| (i * 7 % 251) as u8).collect::<Vec<_>>());
    assert_eq!(read("t/docs/ไทย.txt"), "สวัสดี".as_bytes());
    assert_eq!(read("t/empty"), b"");
    assert!(o.entries().iter().all(|e| e.mtime > 1_750_000_000 && !e.special), "{:?}", o.entries());
}

#[test]
fn reads_what_the_usual_tools_wrote() {
    check_tree(include_bytes!("data/t.tar.zst"), "t.tar.zst", Kind::TarZst);
    check_tree(include_bytes!("data/t.7z"), "t.7z", Kind::SevenZ);
    check_tree(include_bytes!("data/lzma.7z"), "lzma.7z", Kind::SevenZ);
    // xz is on most computers.
    if Command::new("xz").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let raw = decompress(include_bytes!("data/t.tar.zst"), 1 << 20).unwrap();
        for options in [&["-9e", "-T1"][..], &["--check=sha256", "-T2", "--block-size=4096"], &["--check=crc32", "--delta=dist=2", "--lzma2=preset=1"]] {
            let mut child =
                Command::new("xz").args(options).arg("-c").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(&raw).unwrap();
            check_tree(&child.wait_with_output().unwrap().stdout, "t.tar.xz", Kind::TarXz);
        }
    }
}

#[test]
fn both_ways_with_the_libraries() {
    let text = b"some text to pack, some text to pack\n".repeat(9000);
    for (packed, name, kind) in [(xz(&text), "a/notes.txt.xz", Kind::Xz), (zst(&text), "notes.txt.zst", Kind::Zst)] {
        assert!(packed.len() < text.len() / 10);
        let o = open(&packed, name, Limits::default()).unwrap();
        assert_eq!((o.kind(), o.entries()[0].name.as_str(), o.entries()[0].size), (kind, "notes.txt", text.len() as u64));
        assert_eq!(o.read(0).unwrap(), text);
        assert_eq!(decompress(&packed, 1 << 20).unwrap(), text);
        // Files that were packed one after the other count as one.
        let twice = [&packed[..], &packed].concat();
        assert_eq!(decompress(&twice, 1 << 20).unwrap().len(), 2 * text.len());
    }
    // Frames for others are passed over, at the beginning too.
    let extra = [&0x184d_2a50u32.to_le_bytes()[..], &3u32.to_le_bytes(), b"abc"].concat();
    assert_eq!(decompress(&[&extra[..], &zst(b"x"), &extra].concat(), 10).unwrap(), b"x");
    assert_eq!(decompress(&zst(b""), 10).unwrap(), b"");
    assert_eq!(decompress(&xz(b""), 10).unwrap(), b"");
    assert_eq!(open(&zst(&tar("a.txt", b"hi")), "x", Limits::default()).unwrap().entries()[0].mode, 0o640);

    let link = 0x8000 | 0o120777 << 16;
    let z = seven(&[
        ("dir", None, 0x10),
        ("dir/b.txt", Some(&text), 0x8000 | 0o100640 << 16),
        ("dir/link", Some(b"/etc/passwd"), link),
        ("none", Some(b""), 0),
        ("z", Some(b"last"), 0),
    ]);
    let o = open(&z, "x.7z", Limits::default()).unwrap();
    let by = |n: &str| o.entries().iter().position(|e| e.name == n).unwrap();
    assert!(o.entries()[by("dir")].is_dir);
    assert_eq!(o.entries()[by("dir/b.txt")].mode, 0o640);
    assert_eq!(o.read(by("dir/b.txt")).unwrap(), text);
    assert_eq!(o.read(by("z")).unwrap(), b"last");
    // Links are listed and have no contents, as in the other formats.
    assert!(o.entries()[by("dir/link")].special && o.read(by("dir/link")).unwrap().is_empty());
}

#[test]
fn unsafe_names_are_refused() {
    for bad in ["../evil", "/etc/passwd", "a/../../b", "C:\\x"] {
        assert!(matches!(open(&seven(&[("ok", Some(b"x"), 0), (bad, Some(b"x"), 0)]), "x.7z", Limits::default()), Err(Error::UnsafePath(_))), "{bad}");
    }
    let mut evil = tar("xx/evil", b"x");
    evil[..2].copy_from_slice(b"..");
    let sum: u32 = evil[..512].iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u32::from(*b) }).sum();
    evil[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    for packed in [xz(&evil), zst(&evil)] {
        assert!(matches!(open(&packed, "x", Limits::default()), Err(Error::UnsafePath(_))));
    }
}

#[test]
fn limits_hold() {
    let small = Limits { max_total: 1 << 20, max_entries: 10 };
    let zeros = vec![0u8; 50 << 20];
    for (bomb, name) in [(xz(&zeros), "b.xz"), (zst(&zeros), "b.zst"), (seven(&[("z", Some(&zeros), 0)]), "b.7z")] {
        assert!(bomb.len() < 200_000, "{name}: {}", bomb.len());
        assert_eq!(open(&bomb, name, small).err(), Some(Error::TooLarge), "{name}");
    }
    let exact = vec![1u8; 1 << 20];
    assert_eq!(decompress(&xz(&exact), 1 << 20).unwrap(), exact);
    assert_eq!(decompress(&zst(&exact), 1 << 20).unwrap(), exact);
    assert_eq!(decompress(&zst(&exact), (1 << 20) - 1).err(), Some(Error::TooLarge));
    assert_eq!(decompress(&xz(&exact), (1 << 20) - 1).err(), Some(Error::TooLarge));
    let names: Vec<String> = (0..20).map(|i| format!("f{i}")).collect();
    let many: Vec<_> = names.iter().map(|n| (n.as_str(), Some(&b""[..]), 0)).collect();
    assert_eq!(open(&seven(&many), "m.7z", small).err(), Some(Error::TooLarge));
    // A frame that asks for a window of 2 GB, and an xz file for a dictionary of 4 GB.
    assert_eq!(decompress(&[0x28, 0xb5, 0x2f, 0xfd, 0, 21 << 3, 1, 0, 0], 1 << 30).err(), Some(Error::TooLarge));
    let mut big = xz(b"x");
    let at = big.windows(2).position(|w| w == [0x21, 1]).unwrap();
    big[at + 2] = 40;
    let end = 12 + (big[12] as usize + 1) * 4 - 4;
    let sum = crc32(&big[12..end]).to_le_bytes();
    big[end..end + 4].copy_from_slice(&sum);
    assert_eq!(decompress(&big, 1 << 30).err(), Some(Error::TooLarge));
}

#[test]
fn what_is_not_supported_is_said() {
    assert_eq!(open(include_bytes!("data/locked.7z"), "x.7z", Limits::default()).err(), Some(Error::Unsupported("encrypted entries")));
    assert_eq!(open(include_bytes!("data/ppmd.7z"), "x.7z", Limits::default()).err(), Some(Error::Unsupported("compression method")));
}

#[test]
fn damage_is_noticed() {
    let text = b"some text to pack, some text to pack\n".repeat(20);
    let mut x = xz(&text);
    // The check of the only block lies before the index and the footer.
    let index = u32::from_le_bytes(x[x.len() - 8..x.len() - 4].try_into().unwrap()) as usize * 4 + 4;
    let at = x.len() - 12 - index - 1;
    x[at] ^= 1;
    assert_eq!(decompress(&x, 1 << 20).err(), Some(Error::Checksum));
    let real = include_bytes!("data/t.tar.zst");
    let mut z = real.to_vec();
    *z.last_mut().unwrap() ^= 1;
    assert_eq!(decompress(&z, 1 << 20).err(), Some(Error::Checksum));

    let two = seven(&[("a.txt", Some(&text), 0), ("d", None, 0), ("b", Some(b"bb"), 0)]);
    let all: [&[u8]; 6] = [&xz(&text), &xz(&tar("a", &text)), &zst(&text), real, &two, include_bytes!("data/t.7z")];
    let read = |d: &[u8]| -> Result<Vec<Vec<u8>>> {
        let o = open(d, "x", Limits { max_total: 1 << 22, max_entries: 100 })?;
        (0..o.entries().len()).map(|i| o.read(i)).collect()
    };
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for data in all {
        let whole = read(data).unwrap();
        for cut in 0..data.len() {
            assert!(read(&data[..cut]).is_err(), "cut at {cut} of {}", data.len());
        }
        for _ in 0..4000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut m = data.to_vec();
            let i = seed as usize % m.len();
            m[i] = (seed >> 32) as u8;
            // Contents have checksums: either they are right or there is an error.
            if let Ok(got) = read(&m) {
                assert!(got == whole, "byte {i} of {}", data.len());
            }
        }
    }
}
