//! Report descriptors as devices have them, and as none should.

use usbhid::{Field, PointerLayout, parse_report_desc};

/// A mouse with three buttons, X, Y and a wheel, from the HID specification (appendix E.10).
const MOUSE: [u8; 52] = [
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02,
    0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xc0, 0xc0,
];

fn values(f: &[Field], report: &[u8]) -> Vec<Option<i32>> {
    f.iter().map(|f| f.extract(report)).collect()
}

/// Whatever the descriptor says: every field can be asked for in reports of every length.
fn try_all(desc: &[u8], report: &[u8]) {
    let (fields, ids) = parse_report_desc(desc);
    assert!(fields.len() <= 4096, "{} fields", fields.len());
    for n in [0, 1, 3, 8, report.len()] {
        values(&fields, &report[..n.min(report.len())]);
    }
    if let Some(l) = PointerLayout::from_fields(&fields, ids) {
        values(&l.buttons, report);
        values(&[l.x, l.y], report);
    }
}

fn random(seed: u64) -> impl FnMut() -> u64 {
    let mut x = seed;
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }
}

#[test]
fn a_mouse() {
    let (fields, ids) = parse_report_desc(&MOUSE);
    assert!(!ids);
    let l = PointerLayout::from_fields(&fields, ids).unwrap();
    assert!(l.x.relative && l.buttons.len() == 3 && l.pan.is_none());
    let report = [0b101, 0xfe, 5, 0xff];
    assert_eq!(values(&[l.x, l.y, l.wheel.unwrap()], &report), [Some(-2), Some(5), Some(-1)]);
    assert_eq!(values(&l.buttons, &report), [Some(1), Some(0), Some(1)]);
    // A report that is too short has no such field.
    assert_eq!(l.wheel.unwrap().extract(&report[..3]), None);
}

#[test]
fn the_tablet_without_a_descriptor() {
    let l = PointerLayout::qemu_tablet();
    assert_eq!(values(&[l.x, l.y], &[0, 0xff, 0x7f, 1, 0, 0]), [Some(0x7fff), Some(1)]);
}

#[test]
fn a_field_that_starts_far_away() {
    // The first item skips 0xfffffff0 bits, and X has 32 more: together more than a u32 holds.
    let desc = [
        0x05, 0x01, 0x77, 0xf0, 0xff, 0xff, 0xff, 0x95, 0x01, 0x81, 0x01, // skipped
        0x09, 0x30, 0x75, 0x20, 0x81, 0x06, // X
        0x09, 0x31, 0x75, 0x08, 0x81, 0x06, // Y
    ];
    let (fields, _) = parse_report_desc(&desc);
    assert!(values(&fields, &[0; 64]).iter().all(Option::is_none));
    // The same with a count.
    let desc = [0x05, 0x01, 0x77, 0xff, 0xff, 0xff, 0x01, 0x96, 0x00, 0x01, 0x09, 0x30, 0x81, 0x06, 0x75, 0x10, 0x95, 0x02, 0x09, 0x31, 0x81, 0x06];
    try_all(&desc, &[0xff; 64]);
}

#[test]
fn usages_up_to_the_last_number() {
    let desc = [0x1b, 0xf0, 0xff, 0xff, 0xff, 0x2b, 0xff, 0xff, 0xff, 0xff, 0x75, 0x01, 0x95, 0xff, 0x81, 0x02];
    try_all(&desc, &[0xff; 64]);
}

#[test]
fn many_fields() {
    // As many items with 256 fields each as a descriptor has room for.
    let mut desc = vec![0x05, 0x01, 0x09, 0x30, 0x75, 0x01, 0x96, 0x00, 0x01];
    while desc.len() < 4095 {
        desc.extend([0x81, 0x02]);
    }
    try_all(&desc, &[0xff; 64]);
}

#[test]
fn every_byte_changed() {
    for i in 0..MOUSE.len() {
        for b in 0..=255 {
            let mut d = MOUSE;
            d[i] = b;
            try_all(&d, &[0xa5; 64]);
            try_all(&d[..i], &[0xa5; 64]);
        }
    }
}

#[test]
fn random_descriptors() {
    // Input, usage page and usage, usage range, logical range, size, count, id, push and pop.
    const ITEMS: [u8; 12] = [0x80, 0x04, 0x08, 0x18, 0x28, 0x14, 0x24, 0x74, 0x94, 0x84, 0xa4, 0xb4];
    let mut next = random(0x9e37_79b9_7f4a_7c15);
    for round in 0..30_000 {
        let mut d = Vec::new();
        while d.len() < 60 {
            let r = next();
            if round % 3 == 0 {
                d.push(r as u8);
                continue;
            }
            let bytes = (r >> 8) as u8 & 3;
            d.push(ITEMS[r as usize % ITEMS.len()] | bytes);
            let word = if r & 1 << 20 == 0 { next() as u32 } else { [0x30, 0x31, 1, 2, 8, 32, u32::MAX, 0xffff_fff0][next() as usize % 8] };
            d.extend(&word.to_le_bytes()[..[0, 1, 2, 4][bytes as usize]]);
        }
        let report: Vec<u8> = (0..64).map(|_| next() as u8).collect();
        try_all(&d, &report);
    }
}
