//! Making an empty volume.

use alloc::vec;
use alloc::vec::Vec;

use crate::entry::{self, SIZE, Stream};
use crate::fs::BOOT_SECTORS;
use crate::{BlockDev, Error, SECTOR_SIZE, checksum32};

const SS: u64 = SECTOR_SIZE as u64;
/// The FAT and the clusters begin at a multiple of this many sectors if the
/// volume is large, which flash media like.
const ALIGN: u64 = 2048;
/// Sectors written at once.
const AT_ONCE: usize = 256;

/// Clusters of 4 KB up to 256 MB, 32 KB up to 32 GB, else 128 KB, as Windows
/// makes them. In sectors.
fn cluster_sectors(sectors: u64) -> u64 {
    match sectors {
        0..=0x8_0000 => 8,
        0x8_0001..=0x400_0000 => 64,
        _ => 256,
    }
}

/// Makes a volume on the whole of `dev`, with sectors of 512 bytes. Sectors per
/// cluster are a power of two up to 65536, or 0 for the usual size. What was
/// there is lost.
pub fn format<D: BlockDev>(dev: &D, label: &str, sectors_per_cluster: u32, serial: u32) -> Result<(), Error> {
    let label: Vec<u16> = label.encode_utf16().collect();
    if label.len() > 11 {
        return Err(Error::InvalidName);
    }
    let sectors = dev.sectors();
    let spc = if sectors_per_cluster == 0 { cluster_sectors(sectors) } else { sectors_per_cluster.into() };
    // The specification wants 1 MB or more.
    if sectors < 2048 || !spc.is_power_of_two() || spc > 1 << 16 {
        return Err(Error::Unsupported);
    }
    let align = if sectors >= 64 * ALIGN { ALIGN } else { 8 };
    let fat_start = (2 * BOOT_SECTORS).next_multiple_of(align);
    let most = (sectors - fat_start) / spc;
    let fat_sectors = ((most + 2) * 4).div_ceil(SS);
    let heap = (fat_start + fat_sectors).next_multiple_of(align.max(spc.min(ALIGN)));
    let clusters = sectors.saturating_sub(heap) / spc;
    let clusters = u32::try_from(clusters).ok().filter(|c| *c <= 1 << 31).ok_or(Error::Unsupported)?;

    let table = upper_table();
    let table_sum = checksum32(0, table.iter().copied());
    let cs = spc * SS;
    let map_len = u64::from(clusters).div_ceil(8);
    let map = (2, map_len.div_ceil(cs) as u32);
    let upper = (map.0 + map.1, (table.len() as u64).div_ceil(cs) as u32);
    let root = (upper.0 + upper.1, 1);
    let used = root.0 + root.1 - 2;
    if used >= clusters {
        return Err(Error::NoSpace);
    }

    // The FAT: three chains.
    let mut fat = vec![0xFFFF_FFF8, 0xFFFF_FFFF];
    for (first, n) in [map, upper, root] {
        fat.extend((first + 1..first + n).chain([0xFFFF_FFFF]));
    }
    zero(dev, 0, heap)?;
    put(dev, fat_start, fat.iter().flat_map(|e: &u32| e.to_le_bytes()).collect())?;

    let lba = |c: u32| heap + u64::from(c - 2) * spc;
    zero(dev, lba(map.0), u64::from(used) * spc)?;
    let mut bits = vec![0xFF; used as usize / 8];
    bits.push((1u8 << (used % 8)) - 1);
    put(dev, lba(map.0), bits)?;
    let table_len = table.len() as u64;
    put(dev, lba(upper.0), table)?;

    let mut entries = vec![0; 3 * SIZE];
    entries[0] = if label.is_empty() { entry::LABEL & !entry::IN_USE } else { entry::LABEL };
    entries[1] = label.len() as u8;
    for (to, u) in entries[2..].as_chunks_mut::<2>().0.iter_mut().zip(&label) {
        to.copy_from_slice(&u.to_le_bytes());
    }
    for (e, kind, s) in [
        (1, entry::BITMAP, Stream { first: map.0, len: map_len, ..Stream::default() }),
        (2, entry::UPCASE, Stream { first: upper.0, len: table_len, ..Stream::default() }),
    ] {
        let e = &mut entries[e * SIZE..(e + 1) * SIZE];
        e[0] = kind;
        e[20..24].copy_from_slice(&s.first.to_le_bytes());
        e[24..32].copy_from_slice(&s.len.to_le_bytes());
    }
    entries[2 * SIZE + 4..2 * SIZE + 8].copy_from_slice(&table_sum.to_le_bytes());
    put(dev, lba(root.0), entries)?;

    let mut boot = vec![0; (BOOT_SECTORS * SS) as usize];
    boot[..3].copy_from_slice(&[0xEB, 0x76, 0x90]);
    boot[3..11].copy_from_slice(b"EXFAT   ");
    boot[72..80].copy_from_slice(&sectors.to_le_bytes());
    for (at, v) in [(80, fat_start), (84, fat_sectors), (88, heap), (92, clusters.into()), (96, root.0.into()), (100, serial.into())] {
        boot[at..at + 4].copy_from_slice(&u32::try_from(v).map_err(|_| Error::Unsupported)?.to_le_bytes());
    }
    boot[105] = 1; // revision 1.00
    boot[108] = 9;
    boot[109] = spc.trailing_zeros() as u8;
    boot[110] = 1;
    boot[111] = 0x80;
    // Where a computer would begin to run: stop there.
    boot[120..510].fill(0xF4);
    for sector in 0..9 {
        boot[sector * SECTOR_SIZE + 510..][..2].copy_from_slice(&[0x55, 0xAA]);
    }
    let sums = (BOOT_SECTORS as usize - 1) * SECTOR_SIZE;
    // The state of the volume and how full it is are 0 here, but they do not count at all.
    let sum = checksum32(0, boot[..sums].iter().enumerate().filter(|(i, _)| !matches!(i, 106 | 107 | 112)).map(|(_, b)| *b));
    boot[sums..].as_chunks_mut::<4>().0.iter_mut().for_each(|c| c.copy_from_slice(&sum.to_le_bytes()));
    boot[112] = (u64::from(used) * 100 / u64::from(clusters)) as u8;
    put(dev, BOOT_SECTORS, boot.clone())?;
    put(dev, 0, boot)
}

fn put<D: BlockDev>(dev: &D, lba: u64, mut bytes: Vec<u8>) -> Result<(), Error> {
    bytes.resize(bytes.len().next_multiple_of(SECTOR_SIZE), 0);
    dev.write(lba, &bytes).map_err(|_| Error::Io)
}

fn zero<D: BlockDev>(dev: &D, from: u64, sectors: u64) -> Result<(), Error> {
    let zeros = vec![0; AT_ONCE * SECTOR_SIZE];
    let mut at = from;
    while at < from + sectors {
        let n = (from + sectors - at).min(AT_ONCE as u64);
        dev.write(at, &zeros[..n as usize * SECTOR_SIZE]).map_err(|_| Error::Io)?;
        at += n;
    }
    Ok(())
}

/// The table of upper case as it is on the volume: the letters of Unicode that
/// have one upper case of the same size. What stays as it is has only its number.
fn upper_table() -> Vec<u8> {
    let upper = |u: u16| {
        let c = char::from_u32(u.into())?;
        let mut all = c.to_uppercase();
        let (one, more) = (all.next()?, all.next());
        // Only the letters of ASCII become letters of ASCII.
        let fits = more.is_none() && (c.is_ascii() || !one.is_ascii());
        u16::try_from(u32::from(one)).ok().filter(|o| fits && *o != u)
    };
    let mut out: Vec<u16> = Vec::new();
    let mut same = 0u16;
    for u in 0..u16::MAX {
        let Some(other) = upper(u) else {
            same += 1;
            continue;
        };
        if same > 0 {
            out.extend([0xFFFF, same]);
            same = 0;
        }
        out.push(other);
    }
    // With the last unit there is one more.
    out.extend([0xFFFF, same + 1]);
    out.iter().flat_map(|u| u.to_le_bytes()).collect()
}
