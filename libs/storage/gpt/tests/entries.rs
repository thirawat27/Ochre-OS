//! Finding the partitions of a disk that anybody may have written.

use gpt::{DATA_TYPE, ESP_TYPE, Entries, Partition, build, layout};

/// A header that says so, with nothing else in it.
fn header(lba: u64, count: u32, size: u32) -> Vec<u8> {
    let mut h = vec![0; 512];
    h[..8].copy_from_slice(b"EFI PART");
    h[72..80].copy_from_slice(&lba.to_le_bytes());
    h[80..84].copy_from_slice(&count.to_le_bytes());
    h[84..88].copy_from_slice(&size.to_le_bytes());
    h
}

#[test]
fn our_own_table() {
    let sectors = 1 << 21;
    let l = layout(sectors).unwrap();
    let part = |p: (u64, u64), type_guid| Partition { type_guid, guid: [7; 16], first: p.0, last: p.1, name: "x" };
    let t = build(sectors, [1; 16], &[part(l.esp, ESP_TYPE), part(l.home, DATA_TYPE)]).unwrap();
    let e = Entries::of(&t.primary[512..1024]).unwrap();
    assert_eq!(e, Entries { lba: 2, count: 128, size: 128 });
    let table = &t.primary[1024..1024 + e.bytes()];
    assert_eq!(e.partitions(table, sectors), [(1, l.esp.0, l.esp.1 - l.esp.0 + 1), (2, l.home.0, l.home.1 - l.home.0 + 1)]);
    // On a smaller disk the second one would end behind it.
    assert_eq!(e.partitions(table, l.home.0).len(), 1);
}

#[test]
fn impossible_sizes_are_refused() {
    for size in [0, 1, 8, 16, 40, 47, 48, 127, 129, 130, 4097, 8192, 1 << 20, 1 << 31, u32::MAX] {
        assert_eq!(Entries::of(&header(2, 128, size)), None, "{size}");
    }
    for size in [128, 256, 512, 4096] {
        let e = Entries::of(&header(2, u32::MAX, size)).unwrap();
        assert!(e.count == 128 && e.bytes() <= 512 << 10);
    }
    assert_eq!(Entries::of(&header(2, 0, 128)).unwrap().bytes(), 0);
    assert_eq!(Entries::of(&[0; 512]), None);
    assert_eq!(Entries::of(b"EFI PART"), None);
}

/// Whatever a disk holds, the answer is a list of partitions that are on the disk.
#[test]
fn random_tables() {
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut found = 0;
    for _ in 0..3_000 {
        let size = [0, 8, 40, 47, 48, 120, 128, 256, 1024, next() as u32][(next() % 10) as usize];
        let Some(e) = Entries::of(&header(next(), (next() % 140) as u32, size)) else { continue };
        assert!(e.bytes() <= 512 << 10);
        // Small numbers in the places of the sectors, so that some are right.
        let table: Vec<u8> = (0..e.bytes()).map(|i| if i % 128 >= 32 && i % 8 > 1 { 0 } else { next() as u8 }).collect();
        let sectors = next() % 100_000;
        for (n, first, len) in e.partitions(&table, sectors) {
            assert!((1..=128).contains(&n) && len > 0 && first + len <= sectors);
            found += 1;
        }
        // A table that was cut off.
        e.partitions(&table[..table.len() / 2], sectors);
    }
    assert!(found > 1000);
}
