//! Reading `.xz` (`lzma-rust2`), `.zst` (`ruzstd`) and `.7z` (`sevenz-rust2`),
//! with the refusals of the other formats. These need the standard library, so
//! they are behind the feature `more` and never in the kernel.
//!
//! Such a file says itself how much memory its reader needs. That is limited
//! too, else a file of a few bytes could ask for gigabytes.

use alloc::string::ToString;
use alloc::vec::Vec;
use std::io::{Cursor, ErrorKind, Read};

use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};
use sevenz_rust2::{BlockDecoder, Password};

use crate::{Archive, Entry, Error, Kind, Limits, Opened, Result, Source, safe_path};

/// The largest dictionary or window. The strongest usual presets need 64 MB
/// (xz, 7z) and 128 MB (zstd).
const MAX_MEMORY: u64 = 256 << 20;
/// How much is unpacked at once.
const STEP: usize = 64 << 10;

const XZ: [u8; 6] = [0xfd, b'7', b'z', b'X', b'Z', 0];
const SEVEN_Z: [u8; 6] = [b'7', b'z', 0xbc, 0xaf, 0x27, 0x1c];
const ZST: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

pub fn detect(data: &[u8]) -> Option<Kind> {
    if data.starts_with(&XZ) {
        Some(Kind::Xz)
    } else if data.starts_with(&SEVEN_Z) {
        Some(Kind::SevenZ)
    } else if data.starts_with(&ZST) || skipped(data) {
        Some(Kind::Zst)
    } else {
        None
    }
}

/// Whether zstd data begins with a frame for others, which tools for several
/// processors at once write.
fn skipped(data: &[u8]) -> bool {
    let next = |d: &[u8]| {
        let magic = crate::le32(d, 0).ok()?;
        if magic & !15 != 0x184d_2a50 { None } else { usize::try_from(crate::le32(d, 4).ok()?).ok()?.checked_add(8) }
    };
    next(data).and_then(|n| data.get(n..)).is_some_and(|rest| rest.starts_with(&ZST))
}

/// All that `from` gives, but never more than `limit` bytes. Memory grows with
/// what is really there and not with a size that somebody wrote.
fn read_all(from: &mut dyn Read, limit: u64, to: &mut Vec<u8>) -> std::io::Result<Result<()>> {
    let mut part = alloc::vec![0; STEP];
    let mut left = limit;
    loop {
        let n = match from.read(&mut part) {
            Ok(0) => return Ok(Ok(())),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n as u64 > left || to.try_reserve(n).is_err() {
            return Ok(Err(Error::TooLarge));
        }
        left -= n as u64;
        to.extend_from_slice(&part[..n]);
    }
}

/// What an error of the readers of xz and 7z is here. They tell a wrong
/// checksum from other damage only in words.
fn wrong(e: &std::io::Error) -> Error {
    let text = e.to_string();
    match e.kind() {
        ErrorKind::UnexpectedEof => Error::Truncated,
        ErrorKind::OutOfMemory => Error::TooLarge,
        ErrorKind::Unsupported => Error::Unsupported("compression method"),
        _ if text.contains("mem_limit") => Error::TooLarge,
        _ if text.contains("checksum") || text.contains("CRC32") || text.contains("Checksum") => Error::Checksum,
        _ => Error::Corrupt,
    }
}

/// Unpacks an xz file with all its streams and checks its checksums.
pub fn unxz(d: &[u8], limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut from = lzma_rust2::XzReader::new_mem_limit(d, true, (MAX_MEMORY >> 10) as u32);
    read_all(&mut from, limit, &mut out).map_err(|e| wrong(&e))??;
    Ok(out)
}

/// Unpacks a zstd file with all its frames and checks their checksums.
pub fn unzstd(mut d: &[u8], limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut frame = FrameDecoder::new();
    frame.set_max_window_size(MAX_MEMORY);
    while !d.is_empty() {
        match frame.init(&mut d) {
            Ok(()) => {}
            Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame { length, .. })) => {
                d = usize::try_from(length).ok().and_then(|n| d.get(n..)).ok_or(Error::Truncated)?;
                continue;
            }
            Err(FrameDecoderError::WindowSizeTooBig { .. }) => return Err(Error::TooLarge),
            Err(FrameDecoderError::DictNotProvided { .. }) => return Err(Error::Unsupported("a dictionary of its own")),
            Err(_) if d.is_empty() => return Err(Error::Truncated),
            Err(_) => return Err(Error::Corrupt),
        }
        let (before, size) = (out.len(), frame.content_size());
        if size > limit - before as u64 {
            return Err(Error::TooLarge);
        }
        loop {
            let done = frame
                .decode_blocks(&mut d, BlockDecodingStrategy::UptoBytes(STEP))
                .map_err(|_| if d.is_empty() { Error::Truncated } else { Error::Corrupt })?;
            read_all(&mut frame, limit - out.len() as u64, &mut out).map_err(|_| Error::Corrupt)??;
            if done {
                break;
            }
        }
        // The size is in the frame or it is 0, which an empty frame has as well.
        if size != 0 && size != (out.len() - before) as u64 {
            return Err(Error::Corrupt);
        }
        if frame.get_checksum_from_data().is_some_and(|sum| Some(sum) != frame.get_calculated_checksum()) {
            return Err(Error::Checksum);
        }
    }
    Ok(out)
}

fn wrong_7z(e: sevenz_rust2::Error) -> Error {
    use sevenz_rust2::Error as E;
    match e {
        E::BadSignature(_) => Error::UnknownFormat,
        E::ChecksumVerificationFailed | E::NextHeaderCrcMismatch => Error::Checksum,
        E::MaxMemLimited { .. } | E::EntryLimitExceeded { .. } | E::TotalSizeLimitExceeded { .. } => Error::TooLarge,
        E::PasswordRequired | E::MaybeBadPassword(_) => Error::Unsupported("encrypted entries"),
        E::UnsupportedCompressionMethod(name) if name.contains("AES") => Error::Unsupported("encrypted entries"),
        E::UnsupportedCompressionMethod(_) => Error::Unsupported("compression method"),
        E::UnsupportedVersion { .. } | E::Unsupported(_) | E::ExternalUnsupported => Error::Unsupported("this kind of 7z archive"),
        E::Io(e, _) | E::FileOpen(e, _) => wrong(&e),
        _ => Error::Corrupt,
    }
}

/// Reads a 7z archive. Its files are packed together, so all of them are
/// unpacked here, once, and checked against their checksums.
pub fn read_7z<'a>(d: &[u8], limits: Limits) -> Result<Opened<'a>> {
    let mut from = Cursor::new(d);
    let password = Password::empty();
    let memory = (MAX_MEMORY >> 10) as usize;
    let found = sevenz_rust2::Archive::read_with_memory_limit(&mut from, &password, memory).map_err(wrong_7z)?;
    if found.files.len() > limits.max_entries {
        return Err(Error::TooLarge);
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    for f in &found.files {
        // The high half holds Unix permissions if this bit says so.
        let mode = if f.has_windows_attributes && f.windows_attributes & 0x8000 != 0 { f.windows_attributes >> 16 } else { 0 };
        let link = mode & 0o170000 == 0o120000 || f.has_windows_attributes && f.windows_attributes & 0x400 != 0;
        let mtime = if f.has_last_modified_date { (u64::from(f.last_modified_date) / 10_000_000).saturating_sub(11_644_473_600) } else { 0 };
        let special = link || f.is_anti_item;
        total = total.saturating_add(f.size);
        if total > limits.max_total {
            return Err(Error::TooLarge);
        }
        let size = if f.is_directory || special { 0 } else { f.size };
        entries.push(Entry { name: safe_path(&f.name)?, is_dir: f.is_directory, size, mtime, mode: mode & 0o7777, special });
    }
    let mut data: Vec<Source> = entries.iter().map(|_| Source::None).collect();
    let mut owned = Vec::new();
    for block in 0..found.blocks.len() {
        let mut at = found.stream_map.block_first_file_index.get(block).copied().unwrap_or(usize::MAX);
        let mut failed = None;
        BlockDecoder::new_with_memory_limit(1, memory, block, &found, &password, &mut from)
            .for_each_entries(&mut |_, contents| {
                let start = owned.len();
                if let Err(e) = read_all(contents, limits.max_total - start as u64, &mut owned)? {
                    failed = Some(e);
                    return Ok(false);
                }
                if let (Some(to), Some(e)) = (data.get_mut(at), entries.get(at)) {
                    if e.is_dir || e.special {
                        owned.truncate(start);
                    } else {
                        *to = Source::Owned(start, owned.len() - start);
                    }
                }
                at += 1;
                Ok(true)
            })
            .map_err(wrong_7z)?;
        if let Some(e) = failed {
            return Err(e);
        }
    }
    Ok(Opened { archive: Archive { kind: Kind::SevenZ, entries, data, limits }, owned })
}
