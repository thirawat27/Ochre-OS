//! Where the desktop comes from: a folder, the install medium (a file system for CDs, on a stick or
//! in an `.iso` file) or a web server. Each has the image, its description and the signature.

use abi::{disk, err, open, seek};
use pkg::desktop::{IMAGE, MAX_TEXT, SIGNATURE, TEXT};
use rt::fs::File;

use crate::esp::Take;

const PART: usize = 256 << 10;
/// Where a medium has the files.
const FOLDER: &str = "boot";

/// Fills the buffer from an offset in bytes.
type Read = Box<dyn Fn(u64, &mut [u8]) -> Result<(), String>>;

pub enum Source {
    Folder(String),
    Medium(Cd<Read>),
    Web(String),
}

impl Source {
    /// What the user named: an address, an `.iso` file or a folder.
    pub fn named(what: &str) -> Result<Self, String> {
        if what.starts_with("https://") || what.starts_with("http://") {
            return Ok(Self::Web(what.trim_end_matches('/').into()));
        }
        if what.to_ascii_lowercase().ends_with(".iso") {
            let file = File::open_read(what).map_err(|e| format!("{what}: {}", err::name(e)))?;
            return cd(file).map(Self::Medium).map_err(|e| format!("{what}: {e}"));
        }
        let what = what.trim_end_matches('/');
        [what.to_owned(), format!("{what}/{FOLDER}")]
            .into_iter()
            .find(|f| rt::fs::exists(&format!("{f}/{TEXT}")))
            .map(Self::Folder)
            .ok_or(format!("{what} has no {TEXT}. Name the folder that has {IMAGE}, {TEXT} and {SIGNATURE}, an .iso file or a web address"))
    }

    /// An install medium in this computer.
    pub fn plugged_in() -> Result<Self, String> {
        if let Ok(s) = Self::named("/usb") {
            return Ok(s);
        }
        let disks = rt::disks().into_iter().filter(|d| !d.has(disk::BOOT));
        disks.filter_map(|d| cd(rt::disk_open(&d.name, open::READ).ok()?).ok()).find(|c| c.find(TEXT).is_ok()).map(Self::Medium).ok_or(
            "no install medium found. Plug in the one that this system was installed from, or name a folder, an .iso file or a web address: \
             admin desktop install <where>"
                .into(),
        )
    }

    /// One of the two small files.
    pub fn small(&self, name: &str) -> Result<Vec<u8>, String> {
        let mut all = Vec::new();
        self.read(name, MAX_TEXT as u64, &mut |part| {
            all.extend_from_slice(part);
            if all.len() > MAX_TEXT { Err(format!("{name} is too large")) } else { Ok(()) }
        })?;
        Ok(all)
    }

    /// Gives a file of at most `limit` bytes in parts.
    pub fn read(&self, name: &str, limit: u64, take: Take) -> Result<(), String> {
        match self {
            Self::Folder(f) => {
                let path = format!("{f}/{name}");
                let why = |e| format!("{path}: {}", err::name(e));
                let (file, mut buf) = (File::open_read(&path).map_err(why)?, vec![0; PART]);
                loop {
                    match file.read(&mut buf).map_err(why)? {
                        0 => return Ok(()),
                        n => take(&buf[..n])?,
                    }
                }
            }
            Self::Medium(cd) => cd.read(name, take),
            Self::Web(address) => {
                let (url, mut failed) = (format!("{address}/{name}"), None);
                let status = rt::http::download(&url, limit, &mut |part, _| {
                    failed = take(part).err();
                    failed.is_none()
                });
                match (failed, status) {
                    (Some(e), _) => Err(e),
                    (_, Ok(200)) => Ok(()),
                    (_, Ok(s)) => Err(format!("{url}: the server answers {s}")),
                    (_, Err(e)) => Err(format!("{url}: {e}")),
                }
            }
        }
    }
}

fn cd(file: File) -> Result<Cd<Read>, String> {
    let read = move |at: u64, buf: &mut [u8]| {
        file.seek(at as i64, seek::SET).map_err(err::name)?;
        let mut done = 0;
        while done < buf.len() {
            match file.read(&mut buf[done..]).map_err(err::name)? {
                0 => return Err("the medium ends early".to_owned()),
                n => done += n,
            }
        }
        Ok(())
    };
    Cd::open(Box::new(read))
}

/// A file system for CDs (ISO 9660), as far as the install medium needs it: files in [`FOLDER`].
pub struct Cd<R> {
    /// Reads whole sectors at an offset in bytes.
    read: R,
    root: Extent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Extent {
    sector: u32,
    size: u32,
    folder: bool,
}

const SECTOR: usize = 2048;
/// More than the folders of the medium have.
const MAX_FOLDER: u32 = 1 << 20;

/// The entry at the start of `b`, with its name.
fn entry(b: &[u8]) -> Option<(Extent, &[u8])> {
    let number = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let name = b.get(33..33 + usize::from(*b.get(32)?))?;
    // Every file has a version, `;1`.
    let name = name.split(|c| *c == b';').next()?;
    Some((Extent { sector: number(2)?, size: number(10)?, folder: b.get(25)? & 2 != 0 }, name))
}

impl<R: Fn(u64, &mut [u8]) -> Result<(), String>> Cd<R> {
    fn open(read: R) -> Result<Self, String> {
        let mut s = vec![0; SECTOR];
        read(16 * SECTOR as u64, &mut s)?;
        let root = entry(&s[156..190]).filter(|e| &s[..6] == b"\x01CD001" && e.0.folder).ok_or("not an install medium")?.0;
        Ok(Self { read, root })
    }

    fn within(&self, folder: Extent, name: &str) -> Result<Extent, String> {
        let missing = || format!("the medium has no {name}");
        if !folder.folder || folder.size > MAX_FOLDER {
            return Err(missing());
        }
        let mut all = vec![0; (folder.size as usize).next_multiple_of(SECTOR)];
        (self.read)(u64::from(folder.sector) * SECTOR as u64, &mut all)?;
        // Entries do not go over the end of a sector; a length of 0 is the end of its entries.
        for sector in all.chunks(SECTOR) {
            let mut rest = sector;
            while let Some(len @ 34..) = rest.first().map(|l| usize::from(*l)) {
                let Some(one) = rest.get(..len) else { break };
                if let Some((e, found)) = entry(one)
                    && found.eq_ignore_ascii_case(name.as_bytes())
                {
                    return Ok(e);
                }
                rest = &rest[len..];
            }
        }
        Err(missing())
    }

    fn find(&self, name: &str) -> Result<Extent, String> {
        self.within(self.within(self.root, FOLDER)?, name)
    }

    fn read(&self, name: &str, take: Take) -> Result<(), String> {
        let file = self.find(name)?;
        let (mut at, mut left, mut buf) = (u64::from(file.sector) * SECTOR as u64, file.size as usize, vec![0; PART]);
        while left > 0 {
            let n = left.min(PART);
            let whole = n.next_multiple_of(SECTOR);
            (self.read)(at, &mut buf[..whole])?;
            take(&buf[..n])?;
            at += whole as u64;
            left -= n;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &[u8], sector: u32, size: u32, folder: bool) -> Vec<u8> {
        let mut r = vec![0; 33 + name.len()];
        r.resize(r.len().next_multiple_of(2), 0);
        r[0] = r.len() as u8;
        r[2..6].copy_from_slice(&sector.to_le_bytes());
        r[10..14].copy_from_slice(&size.to_le_bytes());
        r[25] = if folder { 2 } else { 0 };
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        r
    }

    /// A medium whose `boot` folder has a second sector with a file of 3000 bytes.
    fn medium() -> Vec<u8> {
        let mut d = vec![0; 24 * SECTOR];
        let mut put = |sector: usize, at: usize, b: &[u8]| d[sector * SECTOR + at..][..b.len()].copy_from_slice(b);
        put(16, 0, b"\x01CD001\x01");
        put(16, 156, &record(b"\0", 18, 2048, true));
        put(18, 0, &record(b"BOOT", 19, 4096, true));
        put(19, 0, &record(b"KERNEL.;1", 1, 1, false));
        put(20, 0, &record(b"DESKTOP.TXT;1", 21, 3000, false));
        put(21, 0, &[b'a'; 3000]);
        d
    }

    fn open(d: &[u8]) -> Result<Cd<impl Fn(u64, &mut [u8]) -> Result<(), String>>, String> {
        Cd::open(|at: u64, buf: &mut [u8]| {
            let from = d.get(at as usize..).and_then(|d| d.get(..buf.len())).ok_or("the medium ends early")?;
            buf.copy_from_slice(from);
            Ok(())
        })
    }

    #[test]
    fn a_file_of_the_medium_is_read() {
        let d = medium();
        let cd = open(&d).unwrap();
        let mut got = Vec::new();
        cd.read("desktop.txt", &mut |p| Ok(got.extend_from_slice(p))).unwrap();
        assert_eq!(got, [b'a'; 3000]);
        assert_eq!(cd.find("desktop.sig"), Err("the medium has no desktop.sig".into()));
    }

    #[test]
    fn a_damaged_medium_gives_errors() {
        assert!(open(&[0; 40 * SECTOR]).is_err() && open(&[]).is_err());
        let good = medium();
        for sector in [16, 18, 19, 20] {
            for at in 0..200 {
                for value in [0, 0x7f, 0xff] {
                    let mut d = good.clone();
                    d[sector * SECTOR + at] = value;
                    // Any answer will do, but there has to be one.
                    if let Ok(cd) = open(&d) {
                        let _ = cd.read("desktop.txt", &mut |_| Ok(()));
                    }
                }
            }
        }
    }
}
