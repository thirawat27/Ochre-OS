//! Writes a film of JPEG pictures (Motion JPEG in AVI), and reads one that was written here.

use std::io::{self, Read, Seek, SeekFrom, Write};

/// Length of everything before the pictures.
const HEAD: u64 = 224;
/// The list of the pictures begins here, and their places count from here.
const LIST: u64 = HEAD - 4;
/// The numbers in the file have 32 bits, and many programs take them for signed ones.
pub const LARGEST: u64 = 1_900_000_000;
const NAME: &[u8; 4] = b"00dc";

pub struct Writer<W> {
    out: W,
    width: u32,
    height: u32,
    rate: u32,
    /// Where each picture is and how long it is. An empty one repeats the one before.
    index: Vec<(u32, u32)>,
    at: u64,
}

impl<W: Write + Seek> Writer<W> {
    /// `rate` pictures in a second.
    pub fn new(out: W, width: u32, height: u32, rate: u32) -> io::Result<Self> {
        let mut w = Self { out, width, height, rate: rate.max(1), index: Vec::new(), at: HEAD };
        // Until the end, it says that it was not closed.
        w.head(0, 0)?;
        Ok(w)
    }

    fn head(&mut self, movie: u32, all: u32) -> io::Result<()> {
        let count = self.index.len() as u32;
        let largest = self.index.iter().map(|i| i.1).max().unwrap_or(0);
        let mut h = Vec::with_capacity(HEAD as usize);
        let mut numbers = |name: &[u8], all: &[u32]| {
            h.extend(name);
            all.iter().for_each(|n| h.extend(n.to_le_bytes()));
        };
        numbers(b"RIFF", &[all]);
        numbers(b"AVI LIST", &[192]);
        // 0x10: there is an index.
        let second = u64::from(largest) * u64::from(self.rate);
        numbers(
            b"hdrlavih",
            &[56, 1_000_000 / self.rate, second.min(u32::MAX.into()) as u32, 0, 0x10, count, 0, 1, largest, self.width, self.height, 0, 0, 0, 0],
        );
        numbers(b"LIST", &[116]);
        let size = (self.height & 0xffff) << 16 | self.width & 0xffff;
        numbers(b"strlstrh", &[56]);
        numbers(b"vidsMJPG", &[0, 0, 0, 1, self.rate, 0, count, largest, u32::MAX, 0, 0, size]);
        numbers(b"strf", &[40, 40, self.width, self.height, 24 << 16 | 1]);
        numbers(b"MJPG", &[self.width.saturating_mul(self.height).saturating_mul(3), 0, 0, 0, 0]);
        numbers(b"LIST", &[movie]);
        numbers(b"movi", &[]);
        debug_assert_eq!(h.len() as u64, HEAD);
        self.out.write_all(&h)
    }

    /// Adds a picture. An empty one leaves the one before on the screen.
    pub fn add(&mut self, picture: &[u8]) -> io::Result<()> {
        let size = picture.len() as u32;
        self.out.write_all(NAME)?;
        self.out.write_all(&size.to_le_bytes())?;
        self.out.write_all(picture)?;
        if size % 2 == 1 {
            self.out.write_all(&[0])?;
        }
        self.index.push(((self.at - LIST) as u32, size));
        self.at += 8 + u64::from(size + size % 2);
        Ok(())
    }

    /// Bytes of the file when it ends now.
    pub fn size(&self) -> u64 {
        self.at + 8 + 16 * self.index.len() as u64
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.out.write_all(b"idx1")?;
        self.out.write_all(&(16 * self.index.len() as u32).to_le_bytes())?;
        for (at, size) in &self.index {
            // Each picture can be shown without the others.
            for n in [u32::from_le_bytes(*NAME), if *size > 0 { 0x10 } else { 0 }, *at, *size] {
                self.out.write_all(&n.to_le_bytes())?;
            }
        }
        self.out.seek(SeekFrom::Start(0))?;
        self.head((self.at - LIST) as u32, (self.size() - 8) as u32)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// What is in a film.
#[derive(Debug, PartialEq, Eq)]
pub struct Film {
    pub width: u32,
    pub height: u32,
    pub rate: u32,
    /// Places and lengths, with those that are empty.
    pub pictures: Vec<(u64, u32)>,
}

/// Reads the head and the index of a film that [`Writer`] has written.
pub fn read(f: &mut (impl Read + Seek)) -> io::Result<Film> {
    let wrong = || io::Error::from(io::ErrorKind::InvalidData);
    let end = f.seek(SeekFrom::End(0))?;
    f.seek(SeekFrom::Start(0))?;
    let mut h = [0; HEAD as usize];
    f.read_exact(&mut h)?;
    let number = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
    if &h[..4] != b"RIFF" || &h[8..12] != b"AVI " || &h[112..116] != b"MJPG" || &h[LIST as usize..] != b"movi" {
        return Err(wrong());
    }
    let at = LIST + u64::from(number(LIST as usize - 4));
    f.seek(SeekFrom::Start(at))?;
    let mut name = [0; 8];
    f.read_exact(&mut name)?;
    let size = u64::from(u32::from_le_bytes([name[4], name[5], name[6], name[7]]));
    if &name[..4] != b"idx1" || at + 8 + size > end {
        return Err(wrong());
    }
    let mut index = vec![0; size as usize];
    f.read_exact(&mut index)?;
    let pictures = index.as_chunks::<16>().0.iter().map(|e| {
        let n = |i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
        let (at, size) = (LIST + u64::from(n(8)) + 8, n(12));
        (at + u64::from(size) <= end).then_some((at, size)).ok_or_else(wrong)
    });
    Ok(Film { width: number(64), height: number(68), rate: number(132), pictures: pictures.collect::<io::Result<_>>()? })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn film(pictures: &[&[u8]]) -> Vec<u8> {
        let mut w = Writer::new(Cursor::new(Vec::new()), 640, 360, 10).unwrap();
        pictures.iter().for_each(|p| w.add(p).unwrap());
        let size = w.size();
        let out = w.finish().unwrap().into_inner();
        assert_eq!(out.len() as u64, size);
        out
    }

    #[test]
    fn pictures_are_found_again() {
        let out = film(&[b"one", b"", b"four"]);
        let f = read(&mut Cursor::new(&out)).unwrap();
        assert_eq!((f.width, f.height, f.rate), (640, 360, 10));
        let found: Vec<&[u8]> = f.pictures.iter().map(|(at, n)| &out[*at as usize..][..*n as usize]).collect();
        assert_eq!(found, [&b"one"[..], b"", b"four"]);
        assert!(read(&mut Cursor::new(film(&[]))).unwrap().pictures.is_empty());
    }

    #[test]
    fn the_parts_have_the_lengths_that_they_say() {
        let out = film(&[b"abc", b"defg"]);
        let n = |at: usize| u32::from_le_bytes(out[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(n(4) + 8, out.len());
        assert_eq!((&out[12..16], &out[20..24], n(16)), (&b"LIST"[..], &b"hdrl"[..], 192));
        let list = 20 + n(16);
        assert_eq!((&out[list..list + 4], &out[list + 8..list + 12]), (&b"LIST"[..], &b"movi"[..]));
        let index = list + 8 + n(list + 4);
        assert_eq!((&out[index..index + 4], index + 8 + n(index + 4)), (&b"idx1"[..], out.len()));
        assert_eq!(n(48), 2);
    }

    #[test]
    fn broken_films_are_refused() {
        let out = film(&[b"abc", b"defg"]);
        for end in 0..out.len() {
            assert!(read(&mut Cursor::new(&out[..end])).is_err(), "{end}");
        }
        for at in 0..out.len() {
            for v in [0, 0x7f, 0xff] {
                let mut bad = out.clone();
                bad[at] = v;
                _ = read(&mut Cursor::new(&bad));
            }
        }
    }
}
