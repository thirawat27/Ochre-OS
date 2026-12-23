//! Content encodings: gzip, deflate and brotli. The size of the result is limited, since a few
//! kilobytes can unpack to gigabytes.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use brotli_decompressor::{Allocator, BrotliDecompressStream, BrotliResult, BrotliState, SliceWrapper, SliceWrapperMut};
use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags as flags};

use super::Error;

/// Encodings one inside the other that are still believable.
const MAX_LAYERS: usize = 3;

/// `data` without the encodings that a `Content-Encoding` header names.
pub(super) fn decode(names: &str, mut data: Vec<u8>, limit: usize) -> Result<Vec<u8>, Error> {
    if data.is_empty() {
        return Ok(data);
    }
    // Applied in the order they are listed, so they come off from the last to the first.
    for (i, name) in names.rsplit(',').map(str::trim).enumerate() {
        if i == MAX_LAYERS {
            return Err(Error::BadResponse("too many content encodings"));
        }
        data = match name.to_ascii_lowercase().as_str() {
            "" | "identity" => data,
            "gzip" | "x-gzip" => gunzip(&data, limit)?,
            "deflate" => deflate(&data, limit)?,
            "br" => brotli(&data, limit)?,
            _ => return Err(Error::BadResponse("unknown content encoding")),
        };
    }
    Ok(data)
}

/// Appends what a deflate stream holds to `out`; returns how much of `data` it took.
fn inflate(data: &[u8], zlib: bool, limit: usize, out: &mut Vec<u8>, bad: &'static str) -> Result<usize, Error> {
    let start = out.len();
    let mut state = Box::<DecompressorOxide>::default();
    let (mut taken, mut made) = (0, 0);
    let how = flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF | if zlib { flags::TINFL_FLAG_PARSE_ZLIB_HEADER } else { 0 };
    let room = limit.saturating_sub(start);
    out.resize(start + data.len().saturating_mul(3).clamp(1024, 1 << 20).min(room), 0);
    loop {
        let (status, i, o) = decompress(&mut state, &data[taken..], &mut out[start..], made, how);
        taken += i;
        made += o;
        match status {
            TINFLStatus::Done => {
                out.truncate(start + made);
                return Ok(taken);
            }
            TINFLStatus::HasMoreOutput => {
                let now = out.len() - start;
                if now >= room {
                    return Err(Error::TooLarge);
                }
                out.resize(start + (now * 2).max(1024).min(room), 0);
            }
            _ => return Err(Error::BadResponse(bad)),
        }
    }
}

fn deflate(data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    // It means zlib, but some servers send the stream without its header.
    let zlib = data.len() > 2 && data[0] & 0xf == 8 && (u32::from(data[0]) << 8 | u32::from(data[1])) % 31 == 0;
    let mut out = Vec::new();
    inflate(data, zlib, limit, &mut out, "bad deflate data")?;
    Ok(out)
}

/// Decompress gzip (RFC 1952): one member after the other.
fn gunzip(mut data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    const BAD: &str = "bad gzip data";
    let mut out = Vec::new();
    loop {
        let from = member(data).ok_or(Error::BadResponse(BAD))?;
        let before = out.len();
        let end = from + inflate(&data[from..], false, limit, &mut out, BAD)?;
        // Some servers forget the checksum; a wrong one means damage.
        let Some(tail) = data.get(end..end + 8) else { return Ok(out) };
        if tail[..4] != crc32(&out[before..]).to_le_bytes() {
            return Err(Error::BadResponse("damaged gzip data"));
        }
        data = &data[end + 8..];
        // Anything but another member is padding.
        if !data.starts_with(&[0x1f, 0x8b, 8]) {
            return Ok(out);
        }
    }
}

/// Where the data of a gzip member begins.
fn member(data: &[u8]) -> Option<usize> {
    if data.len() < 10 || !data.starts_with(&[0x1f, 0x8b, 8]) {
        return None;
    }
    let bits = data[3];
    let mut i = 10;
    if bits & 4 != 0 {
        // FEXTRA
        i += 2 + (usize::from(*data.get(i)?) | usize::from(*data.get(i + 1)?) << 8);
    }
    for bit in [8u8, 16] {
        // FNAME, FCOMMENT: zero-terminated strings
        if bits & bit != 0 {
            i += data.get(i..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if bits & 2 != 0 {
        i += 2; // FHCRC
    }
    (i <= data.len()).then_some(i)
}

const CRC: [u32; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u32, 0);
        while k < 8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ c >> 1 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

pub(super) fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |c, &b| CRC[(c as u8 ^ b) as usize] ^ c >> 8)
}

/// Gives the brotli decoder memory from the heap.
struct Heap;

#[derive(Default)]
struct Cells<T>(Vec<T>);

impl<T> SliceWrapper<T> for Cells<T> {
    fn slice(&self) -> &[T] {
        &self.0
    }
}

impl<T> SliceWrapperMut<T> for Cells<T> {
    fn slice_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

impl<T: Clone + Default> Allocator<T> for Heap {
    type AllocatedMemory = Cells<T>;
    fn alloc_cell(&mut self, len: usize) -> Cells<T> {
        Cells(vec![T::default(); len])
    }
    fn free_cell(&mut self, _: Cells<T>) {}
}

fn brotli(data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    // Strict: without the windows of up to 1 GiB, which HTTP does not have.
    let mut state = Box::new(BrotliState::new_strict(Heap, Heap, Heap));
    let mut out = Vec::new();
    let mut part = vec![0u8; 64 * 1024];
    let (mut left, mut at, mut total) = (data.len(), 0, 0);
    loop {
        let (mut room, mut made) = (part.len(), 0);
        let r = BrotliDecompressStream(&mut left, &mut at, data, &mut room, &mut made, &mut part, &mut total, &mut state);
        if out.len() + made > limit {
            return Err(Error::TooLarge);
        }
        out.extend_from_slice(&part[..made]);
        match r {
            BrotliResult::ResultSuccess => return Ok(out),
            BrotliResult::NeedsMoreOutput => {}
            BrotliResult::NeedsMoreInput | BrotliResult::ResultFailure => return Err(Error::BadResponse("bad brotli data")),
        }
    }
}
