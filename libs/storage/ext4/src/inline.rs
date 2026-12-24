//! Data stored inside the inode (`inline_data`) and the extended attributes
//! that live there.
//!
//! The first 60 bytes of an inline file are in `i_block`, the rest is the
//! value of the attribute `system.data` in the space after the inode's
//! fields. An inline directory keeps its parent's inode number in the first
//! four bytes, then entries as in a directory block; no entry crosses from
//! `i_block` into the attribute.
//!
//! The attributes of an inode are always rewritten as a whole: it is one
//! small area, so there is nothing to gain from moving values about.

use alloc::vec::Vec;

use crate::bytes::*;
use crate::extent::init_root;
use crate::fs::Ext4Fs;
use crate::inode::{FL_EXTENTS, FL_INLINE_DATA, Inode};
use crate::sb::{INCOMPAT_EXTENTS, INCOMPAT_INLINE_DATA};
use crate::{BlockDev, Error, FileKind};

/// Bytes of inline data in `i_block`.
pub const INLINE_MIN: usize = 60;
/// Magic number before the attributes of an inode (and of a block).
const XATTR_MAGIC: u32 = 0xEA02_0000;
/// An attribute entry without its name.
const ENTRY: usize = 16;
/// Attribute name index of `system.*`.
const INDEX_SYSTEM: u8 = 7;
const DATA_NAME: &[u8] = b"data";
/// End of the classic inode; the extra fields start here.
const EXTRA: usize = 128;

/// An extended attribute stored in an inode.
#[derive(Clone)]
pub struct Attr {
    index: u8,
    name: Vec<u8>,
    hash: u32,
    /// The inode holding the value (`ea_inode`), 0 if it is here.
    inum: u32,
    size: u32,
    value: Vec<u8>,
}

impl Attr {
    fn is_data(&self) -> bool {
        self.index == INDEX_SYSTEM && self.name == DATA_NAME
    }
    /// Whether the stored hash fits the name and value. Names were once
    /// hashed as signed characters; both ways are in use.
    pub fn hash_ok(&self) -> bool {
        self.inum != 0 || self.hash == self.compute_hash(false) || self.hash == self.compute_hash(true)
    }
    fn compute_hash(&self, signed: bool) -> u32 {
        let name = self.name.iter().map(|&b| if signed { b as i8 as u32 } else { b as u32 });
        let h = name.fold(0u32, |h, b| h.rotate_left(5) ^ b);
        self.value.chunks(4).fold(h, |h, c| {
            let mut w = [0; 4];
            w[..c.len()].copy_from_slice(c);
            h.rotate_left(16) ^ u32::from_le_bytes(w)
        })
    }
    fn space(&self) -> usize {
        pad4(ENTRY + self.name.len()) + pad4(self.value.len())
    }
}

fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

/// The entries of an attribute area whose value offsets count from `base`;
/// stops at the first damaged one. Returns whether all of them were valid.
pub fn parse_attrs(b: &[u8], base: usize, first: usize) -> (Vec<Attr>, bool) {
    let mut v: Vec<Attr> = Vec::new();
    // Where each value lies, to refuse values on top of entries.
    let mut lowest = b.len();
    let mut ok = true;
    let mut off = first;
    loop {
        if off + 4 > b.len() {
            return (v, false);
        }
        if le32(b, off) == 0 {
            break;
        }
        if off + ENTRY > b.len() {
            return (v, false);
        }
        let (nl, offs) = (b[off] as usize, le16(b, off + 2) as usize);
        let (inum, size, hash) = (le32(b, off + 4), le32(b, off + 8), le32(b, off + 12));
        let next = off + pad4(ENTRY + nl);
        if nl == 0 && b[off + 1] == 0 || next + 4 > b.len() {
            return (v, false);
        }
        let mut value = Vec::new();
        if inum == 0 && size > 0 {
            let start = base + offs;
            if size as usize > b.len() || start + size as usize > b.len() || start < next + 4 {
                return (v, false);
            }
            value = b[start..start + size as usize].to_vec();
            lowest = lowest.min(start);
        }
        // An empty value outside the area loses nothing: the entry is kept.
        ok &= size > 0 || base + offs <= b.len();
        v.push(Attr { index: b[off + 1], name: b[off + ENTRY..off + ENTRY + nl].to_vec(), hash, inum, size, value });
        off = next;
    }
    (v, ok && off + 4 <= lowest)
}

impl Inode {
    /// Start of the attribute area (its magic number), if the inode has one.
    fn attr_area(&self) -> Option<usize> {
        let extra = self.extra_isize();
        let at = EXTRA + extra;
        (extra != 0 && extra.is_multiple_of(4) && at + 8 <= self.raw.len()).then_some(at)
    }

    /// The attributes stored in the inode, and whether the list is intact.
    pub fn attrs(&self) -> (Vec<Attr>, bool) {
        match self.attr_area() {
            Some(at) if le32(&self.raw, at) == XATTR_MAGIC => parse_attrs(&self.raw, at + 4, at + 4),
            _ => (Vec::new(), true),
        }
    }

    /// Make the attribute list right: only the first valid entries, no values
    /// in other inodes if the volume has none (`ea_inode`), and no wrong
    /// hashes (an inode's attributes may go without). Returns whether it was
    /// already.
    pub fn repair_attrs(&mut self, ea_inode: bool) -> bool {
        let (mut attrs, ok) = self.attrs();
        let n = attrs.len();
        attrs.retain(|a| a.inum == 0 || ea_inode);
        let mut good = ok && n == attrs.len();
        for a in attrs.iter_mut().filter(|a| a.hash != 0 && !a.hash_ok()) {
            a.hash = 0;
            good = false;
        }
        if !good {
            self.set_attrs(&attrs);
        }
        good
    }

    /// Store `attrs` as the inode's attributes; false (and no change) if
    /// they do not fit.
    pub fn set_attrs(&mut self, attrs: &[Attr]) -> bool {
        let Some(at) = self.attr_area() else { return attrs.is_empty() };
        let end = self.raw.len();
        if at + 8 + attrs.iter().map(Attr::space).sum::<usize>() > end {
            return false;
        }
        self.raw[at..].fill(0);
        if attrs.is_empty() {
            return true;
        }
        set_le32(&mut self.raw, at, XATTR_MAGIC);
        let (mut off, mut top) = (at + 4, end);
        for a in attrs {
            let b = &mut self.raw;
            b[off] = a.name.len() as u8;
            b[off + 1] = a.index;
            if !a.value.is_empty() {
                top -= pad4(a.value.len());
                b[top..top + a.value.len()].copy_from_slice(&a.value);
                set_le16(b, off + 2, (top - at - 4) as u16);
            }
            set_le32(b, off + 4, a.inum);
            set_le32(b, off + 8, a.size);
            set_le32(b, off + 12, a.hash);
            b[off + ENTRY..off + ENTRY + a.name.len()].copy_from_slice(&a.name);
            off += pad4(ENTRY + a.name.len());
        }
        true
    }

    /// Whether the file's data is in the inode itself.
    pub fn is_inline(&self) -> bool {
        self.flags() & FL_INLINE_DATA != 0
    }

    /// The bytes of an inline file: all there is room for, so the file may
    /// be shorter.
    pub fn inline_data(&self) -> Result<Vec<u8>, Error> {
        let (attrs, ok) = self.attrs();
        let a = attrs.into_iter().find(|a| a.is_data()).filter(|a| ok && a.inum == 0).ok_or(Error::Corrupt)?;
        let mut v = self.i_block().to_vec();
        v.extend_from_slice(&a.value);
        Ok(v)
    }

    /// Most bytes the inode can hold beside its other attributes; 0 if it
    /// cannot hold inline data.
    pub fn max_inline(&self) -> usize {
        let (attrs, ok) = self.attrs();
        let Some(at) = self.attr_area().filter(|_| ok) else { return 0 };
        let others: usize = attrs.iter().filter(|a| !a.is_data()).map(Attr::space).sum();
        (self.raw.len() & !3).checked_sub(at + 8 + others + ENTRY + DATA_NAME.len()).map_or(0, |room| INLINE_MIN + room)
    }

    /// Make `data` the inode's inline data; false (and no change) if it does
    /// not fit.
    pub fn set_inline_data(&mut self, data: &[u8]) -> bool {
        let (head, value) = data.split_at(data.len().min(INLINE_MIN));
        let mut attrs = self.attrs().0;
        attrs.retain(|a| !a.is_data());
        attrs.push(Attr { index: INDEX_SYSTEM, name: DATA_NAME.to_vec(), hash: 0, inum: 0, size: value.len() as u32, value: value.to_vec() });
        if self.attr_area().is_none() || !self.set_attrs(&attrs) {
            return false;
        }
        let ib = self.i_block_mut();
        ib.fill(0);
        ib[..head.len()].copy_from_slice(head);
        self.set_flags(self.flags() & !FL_EXTENTS | FL_INLINE_DATA);
        true
    }

    /// Drop the inline data: the inode becomes an empty file with an extent
    /// tree.
    pub fn clear_inline(&mut self) {
        let mut attrs = self.attrs().0;
        attrs.retain(|a| !a.is_data());
        self.set_attrs(&attrs);
        self.set_flags(self.flags() & !FL_INLINE_DATA | FL_EXTENTS);
        init_root(self);
    }
}

impl<D: BlockDev> Ext4Fs<D> {
    /// Whether a new file or directory may start with its data in `ind`: the
    /// volume has the feature and nothing is mapped yet.
    pub(crate) fn may_inline(&self, ind: &Inode) -> bool {
        self.sb.has_incompat(INCOMPAT_INLINE_DATA)
            && matches!(ind.kind(), FileKind::File | FileKind::Dir)
            && ind.flags() == FL_EXTENTS
            && ind.size() == 0
            && le16(ind.i_block(), 2) == 0
            && ind.max_inline() >= INLINE_MIN
    }

    /// Move an inline file's data to blocks (it outgrew the inode). On an
    /// error the inode is as it was.
    pub(crate) fn inline_to_blocks(&mut self, ind: &mut Inode) -> Result<(), Error> {
        if !self.sb.has_incompat(INCOMPAT_EXTENTS) {
            return Err(Error::Unsupported);
        }
        let mut data = ind.inline_data()?;
        data.truncate(ind.size().min(data.len() as u64) as usize);
        let mut out = ind.clone();
        out.clear_inline();
        if !data.is_empty()
            && let Err(e) = self.write_inner(&mut out, 0, &data)
        {
            let _ = self.extent_truncate(&mut out, 0);
            return Err(e);
        }
        *ind = out;
        Ok(())
    }
}
