//! gzip (RFC 1952) in small parts. `libs/storage/archive` has whole files in memory.

use std::io::{self, Read, Write};

use archive::crc32_more;
use miniz_oxide::deflate::core::{CompressorOxide, create_comp_flags_from_zip_params};
use miniz_oxide::deflate::stream::deflate;
use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

const PART: usize = 64 << 10;

/// Packs what is written to it.
pub struct Pack<W: Write> {
    to: W,
    state: Box<CompressorOxide>,
    part: Vec<u8>,
    sum: u32,
    size: u64,
}

impl<W: Write> Pack<W> {
    pub fn new(mut to: W) -> io::Result<Self> {
        to.write_all(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff])?;
        // No window bits: deflate without a header. It takes a level that is quick.
        let state = Box::new(CompressorOxide::new(create_comp_flags_from_zip_params(4, 0, 0)));
        Ok(Self { to, state, part: vec![0; PART], sum: 0, size: 0 })
    }

    fn work(&mut self, mut data: &[u8], flush: MZFlush) -> io::Result<()> {
        loop {
            let r = deflate(&mut self.state, data, &mut self.part, flush);
            data = &data[r.bytes_consumed..];
            self.to.write_all(&self.part[..r.bytes_written])?;
            match r.status {
                Ok(MZStatus::StreamEnd) => return Ok(()),
                Ok(_) if flush == MZFlush::None && data.is_empty() => return Ok(()),
                Ok(_) => {}
                Err(_) => return Err(io::Error::other("packing failed")),
            }
        }
    }

    /// Writes the end.
    pub fn finish(mut self) -> io::Result<W> {
        self.work(&[], MZFlush::Finish)?;
        self.to.write_all(&self.sum.to_le_bytes())?;
        self.to.write_all(&(self.size as u32).to_le_bytes())?;
        Ok(self.to)
    }
}

impl<W: Write> Write for Pack<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if !data.is_empty() {
            self.work(data, MZFlush::None)?;
            self.sum = crc32_more(self.sum, data);
            self.size += data.len() as u64;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

fn damaged(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Unpacks what it reads. The end comes only after the checksum was right.
pub struct Unpack<R: Read> {
    from: R,
    part: Vec<u8>,
    /// What of `part` is not used yet.
    left: std::ops::Range<usize>,
    /// Nothing before the beginning and after the end.
    state: Option<Box<InflateState>>,
    begun: bool,
    sum: u32,
    size: u64,
}

impl<R: Read> Unpack<R> {
    pub fn new(from: R) -> Self {
        Self { from, part: vec![0; PART], left: 0..0, state: None, begun: false, sum: 0, size: 0 }
    }

    /// Whether there is more to read.
    fn fill(&mut self) -> io::Result<bool> {
        while self.left.is_empty() {
            match self.from.read(&mut self.part) {
                Ok(0) => return Ok(false),
                Ok(n) => self.left = 0..n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    fn bytes<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut all = [0; N];
        for b in &mut all {
            if !self.fill()? {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            *b = self.part[self.left.start];
            self.left.start += 1;
        }
        Ok(all)
    }
}

impl<R: Read> Read for Unpack<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if to.is_empty() {
            return Ok(0);
        }
        if !self.begun {
            // A name and the like in front are for other files than ours.
            if self.bytes::<4>().ok() != Some([0x1f, 0x8b, 8, 0]) {
                return Err(damaged("this is no gzip file"));
            }
            self.bytes::<6>()?;
            self.begun = true;
            self.state = Some(InflateState::new_boxed(DataFormat::Raw));
        }
        loop {
            let more = self.fill()?;
            let Some(state) = &mut self.state else { return Ok(0) };
            let r = inflate(state, &self.part[self.left.clone()], to, MZFlush::None);
            self.left.start += r.bytes_consumed;
            self.sum = crc32_more(self.sum, &to[..r.bytes_written]);
            self.size += r.bytes_written as u64;
            match r.status {
                Ok(MZStatus::StreamEnd) => {
                    self.state = None;
                    let (sum, size) = (u32::from_le_bytes(self.bytes()?), u32::from_le_bytes(self.bytes()?));
                    if (sum, size) != (self.sum, self.size as u32) || self.fill()? {
                        return Err(damaged("a checksum does not match"));
                    }
                    return Ok(r.bytes_written);
                }
                Ok(_) | Err(MZError::Buf) if r.bytes_written > 0 => return Ok(r.bytes_written),
                Ok(_) | Err(MZError::Buf) if more => {}
                Ok(_) | Err(MZError::Buf) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Err(_) => return Err(damaged("it cannot be unpacked")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_both_ways() {
        let mut x = 1u32;
        let noise: Vec<u8> = (0..300_000)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (x >> 16) as u8
            })
            .collect();
        for data in [&b""[..], b"x", &[7; 500_000], &noise] {
            for part in [1, 13, 4096, 1 << 20] {
                if part == 1 && data.len() > 1000 {
                    continue;
                }
                let mut p = Pack::new(Vec::new()).unwrap();
                data.chunks(part).for_each(|c| p.write_all(c).unwrap());
                let packed = p.finish().unwrap();
                assert!(archive::gunzip(&packed, 1 << 20).unwrap() == data);
                let mut back = Vec::new();
                Unpack::new(&packed[..]).read_to_end(&mut back).unwrap();
                assert!(back == data);
                for cut in [0, 5, 10, packed.len() / 2, packed.len() - 1] {
                    assert!(Unpack::new(&packed[..cut]).read_to_end(&mut Vec::new()).is_err(), "{cut}");
                }
                let mut bad = packed.clone();
                *bad.last_mut().unwrap() ^= 1;
                assert!(Unpack::new(&bad[..]).read_to_end(&mut Vec::new()).is_err());
            }
        }
    }
}
