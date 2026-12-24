//! JavaScript strings: immutable UTF-16, kept as ASCII bytes when possible.
//! Concatenation builds a rope that is flattened on first use, so building a
//! long string piece by piece takes linear time.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, OnceCell, RefCell};
use core::sync::atomic::{AtomicUsize, Ordering};

/// Bytes of all strings made so far (it wraps). Interpreters watch how fast it
/// grows to know when to collect; what is alive is counted by the collector.
static MADE: AtomicUsize = AtomicUsize::new(0);
/// What a string takes besides its text.
const NODE: usize = 96;

pub(crate) fn made() -> usize {
    MADE.load(Ordering::Relaxed)
}

pub enum Flat {
    /// Only units below 128.
    Ascii(Box<str>),
    /// At least one unit of 128 or more.
    Wide(Box<[u16]>),
}

impl Flat {
    fn bytes(&self) -> usize {
        match self {
            Flat::Ascii(s) => s.len(),
            Flat::Wide(w) => w.len() * 2,
        }
    }
}

struct Data {
    len: u32,
    flat: OnceCell<Flat>,
    rope: RefCell<Option<(JsStr, JsStr)>>,
    /// UTF-8 form of a wide string, made when Rust code asks for it.
    utf8: OnceCell<Box<str>>,
    /// Interned id and the collection it is valid for (see `atoms`).
    atom: Cell<(u32, u32)>,
    /// The collection that counted this string last.
    seen: Cell<u32>,
}

#[derive(Clone)]
pub struct JsStr(Rc<Data>);

/// Shorter results are copied at once: a rope node would cost more.
const ROPE_MIN: usize = 32;

impl Drop for Data {
    // A rope can be as deep as it is long: take it apart without recursion.
    fn drop(&mut self) {
        let mut todo = Vec::new();
        todo.extend(self.rope.get_mut().take());
        while let Some((a, b)) = todo.pop() {
            for s in [a, b] {
                if let Ok(d) = Rc::try_unwrap(s.0) {
                    todo.extend(d.rope.borrow_mut().take());
                }
            }
        }
    }
}

impl JsStr {
    fn make(len: usize, flat: Flat) -> JsStr {
        MADE.fetch_add(flat.bytes(), Ordering::Relaxed);
        JsStr::node(len, OnceCell::from(flat), None)
    }
    fn node(len: usize, flat: OnceCell<Flat>, rope: Option<(JsStr, JsStr)>) -> JsStr {
        MADE.fetch_add(NODE, Ordering::Relaxed);
        JsStr(Rc::new(Data { len: len as u32, flat, rope: RefCell::new(rope), utf8: OnceCell::new(), atom: Cell::new((0, 0)), seen: Cell::new(0) }))
    }
    pub fn from_string(s: String) -> JsStr {
        if s.is_ascii() {
            return JsStr::make(s.len(), Flat::Ascii(s.into_boxed_str()));
        }
        let u: Vec<u16> = s.encode_utf16().collect();
        JsStr::make(u.len(), Flat::Wide(u.into_boxed_slice()))
    }
    pub fn from_units(u: &[u16]) -> JsStr {
        if u.iter().all(|&c| c < 128) {
            return JsStr::make(u.len(), Flat::Ascii(u.iter().map(|&c| c as u8 as char).collect::<String>().into_boxed_str()));
        }
        JsStr::make(u.len(), Flat::Wide(u.into()))
    }
    pub fn from_unit(c: u16) -> JsStr {
        JsStr::from_units(&[c])
    }

    pub fn concat(a: &JsStr, b: &JsStr) -> JsStr {
        if a.is_empty() {
            return b.clone();
        }
        if b.is_empty() {
            return a.clone();
        }
        let len = a.units() + b.units();
        if len >= ROPE_MIN {
            return JsStr::node(len, OnceCell::new(), Some((a.clone(), b.clone())));
        }
        let mut w = StrBuf::default();
        w.push(a);
        w.push(b);
        w.finish()
    }

    pub fn repeat(&self, n: usize) -> JsStr {
        match self.flat() {
            Flat::Ascii(s) => JsStr::make(s.len() * n, Flat::Ascii(s.repeat(n).into_boxed_str())),
            Flat::Wide(w) => JsStr::from_units(&w.repeat(n)),
        }
    }

    /// Length in UTF-16 units.
    pub fn units(&self) -> usize {
        self.0.len as usize
    }
    pub fn is_empty(&self) -> bool {
        self.0.len == 0
    }

    pub fn flat(&self) -> &Flat {
        self.0.flat.get_or_init(|| {
            let mut out = StrBuf::default();
            let mut todo = Vec::new();
            if let Some((a, b)) = self.0.rope.borrow_mut().take() {
                todo.push(b);
                todo.push(a);
            }
            while let Some(s) = todo.pop() {
                if let Some(f) = s.0.flat.get() {
                    out.push_flat(f);
                } else if let Some((a, b)) = &*s.0.rope.borrow() {
                    todo.push(b.clone());
                    todo.push(a.clone());
                }
            }
            let f = out.into_flat();
            MADE.fetch_add(f.bytes(), Ordering::Relaxed);
            f
        })
    }

    pub fn unit(&self, i: usize) -> Option<u16> {
        match self.flat() {
            Flat::Ascii(s) => s.as_bytes().get(i).map(|&b| b as u16),
            Flat::Wide(w) => w.get(i).copied(),
        }
    }
    pub fn to_units(&self) -> Vec<u16> {
        match self.flat() {
            Flat::Ascii(s) => s.bytes().map(|b| b as u16).collect(),
            Flat::Wide(w) => w.to_vec(),
        }
    }
    /// The units from `start` to `end` (clamped).
    pub fn slice(&self, start: usize, end: usize) -> JsStr {
        let end = end.min(self.units());
        let start = start.min(end);
        if start == 0 && end == self.units() {
            return self.clone();
        }
        match self.flat() {
            Flat::Ascii(s) => JsStr::make(end - start, Flat::Ascii(s[start..end].into())),
            Flat::Wide(w) => JsStr::from_units(&w[start..end]),
        }
    }
    /// First position of `t` at or after `from`.
    pub fn find(&self, t: &JsStr, from: usize) -> Option<usize> {
        let (n, m) = (self.units(), t.units());
        if from > n || m > n - from {
            return None;
        }
        match (self.flat(), t.flat()) {
            (Flat::Ascii(a), Flat::Ascii(b)) => a[from..].find(&**b).map(|i| i + from),
            (Flat::Ascii(_), Flat::Wide(_)) => None,
            (Flat::Wide(a), _) => {
                let b = t.to_units();
                let Some(&first) = b.first() else { return Some(from) };
                (from..=n - m).find(|&i| a[i] == first && a[i..i + m] == b[..])
            }
        }
    }
    pub fn as_str(&self) -> &str {
        match self.flat() {
            Flat::Ascii(s) => s,
            Flat::Wide(w) => self.0.utf8.get_or_init(|| String::from_utf16_lossy(w).into_boxed_str()),
        }
    }
    /// Bytes of memory behind this string that collection `now` has not counted yet.
    pub(crate) fn count_bytes(&self, now: u32) -> usize {
        if self.0.seen.replace(now) == now {
            return 0;
        }
        let own = |s: &JsStr| NODE + s.0.flat.get().map_or(0, Flat::bytes) + s.0.utf8.get().map_or(0, |t| t.len());
        let mut n = own(self);
        let mut todo = Vec::new();
        todo.extend(self.0.rope.borrow().clone());
        while let Some((a, b)) = todo.pop() {
            for s in [a, b] {
                if s.0.seen.replace(now) != now {
                    n += own(&s);
                    todo.extend(s.0.rope.borrow().clone());
                }
            }
        }
        n
    }
    pub(crate) fn atom_cell(&self) -> &Cell<(u32, u32)> {
        &self.0.atom
    }
    pub fn hash(&self) -> u32 {
        let step = |h: u32, c: u32| (h.rotate_left(5) ^ c).wrapping_mul(0x9e37_79b9);
        match self.flat() {
            Flat::Ascii(s) => s.bytes().fold(self.0.len, |h, b| step(h, b as u32)),
            Flat::Wide(w) => w.iter().fold(self.0.len, |h, &c| step(h, c as u32)),
        }
    }
}

impl core::ops::Deref for JsStr {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl From<&str> for JsStr {
    fn from(s: &str) -> JsStr {
        JsStr::from_string(String::from(s))
    }
}
impl PartialEq for JsStr {
    fn eq(&self, o: &JsStr) -> bool {
        if Rc::ptr_eq(&self.0, &o.0) {
            return true;
        }
        self.0.len == o.0.len
            && match (self.flat(), o.flat()) {
                (Flat::Ascii(a), Flat::Ascii(b)) => a == b,
                (Flat::Wide(a), Flat::Wide(b)) => a == b,
                _ => false,
            }
    }
}
impl Eq for JsStr {}
impl Ord for JsStr {
    fn cmp(&self, o: &JsStr) -> core::cmp::Ordering {
        match (self.flat(), o.flat()) {
            (Flat::Ascii(a), Flat::Ascii(b)) => a.cmp(b),
            (Flat::Wide(a), Flat::Wide(b)) => a.cmp(b),
            (Flat::Ascii(a), Flat::Wide(b)) => a.bytes().map(u16::from).cmp(b.iter().copied()),
            (Flat::Wide(a), Flat::Ascii(b)) => a.iter().copied().cmp(b.bytes().map(u16::from)),
        }
    }
}
impl PartialOrd for JsStr {
    fn partial_cmp(&self, o: &JsStr) -> Option<core::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl core::fmt::Debug for JsStr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self.as_str(), f)
    }
}
impl core::fmt::Display for JsStr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Collects pieces of a string; widens to UTF-16 when it must.
#[derive(Default)]
pub struct StrBuf {
    ascii: String,
    wide: Option<Vec<u16>>,
}

impl StrBuf {
    pub fn len(&self) -> usize {
        self.wide.as_ref().map_or(self.ascii.len(), |w| w.len())
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn widen(&mut self) -> &mut Vec<u16> {
        self.wide.get_or_insert_with(|| core::mem::take(&mut self.ascii).bytes().map(u16::from).collect())
    }
    fn push_flat(&mut self, f: &Flat) {
        match f {
            Flat::Ascii(s) => self.push_ascii(s),
            Flat::Wide(w) => self.widen().extend_from_slice(w),
        }
    }
    fn push_ascii(&mut self, s: &str) {
        match &mut self.wide {
            Some(w) => w.extend(s.bytes().map(u16::from)),
            None => self.ascii.push_str(s),
        }
    }
    pub fn push(&mut self, s: &JsStr) {
        self.push_flat(s.flat());
    }
    pub fn push_str(&mut self, s: &str) {
        if s.is_ascii() { self.push_ascii(s) } else { self.widen().extend(s.encode_utf16()) }
    }
    pub fn push_unit(&mut self, c: u16) {
        match &mut self.wide {
            Some(w) => w.push(c),
            None if c < 128 => self.ascii.push(c as u8 as char),
            None => self.widen().push(c),
        }
    }
    pub fn push_code(&mut self, c: u32) {
        if c >= 0x10000 {
            let v = c - 0x10000;
            self.push_unit(0xd800 + (v >> 10) as u16);
            self.push_unit(0xdc00 + (v & 0x3ff) as u16);
        } else {
            self.push_unit(c as u16);
        }
    }
    fn into_flat(self) -> Flat {
        match self.wide {
            Some(w) => Flat::Wide(w.into_boxed_slice()),
            None => Flat::Ascii(self.ascii.into_boxed_str()),
        }
    }
    pub fn finish(self) -> JsStr {
        match self.wide {
            // Units pushed one by one may turn out to be ASCII only.
            Some(w) => JsStr::from_units(&w),
            None => JsStr::make(self.ascii.len(), Flat::Ascii(self.ascii.into_boxed_str())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ropes_and_units() {
        let mut s = JsStr::from("");
        for _ in 0..200_000 {
            s = JsStr::concat(&s, &JsStr::from("aก"));
        }
        assert_eq!(s.units(), 400_000);
        assert_eq!(s.unit(399_999), Some('ก' as u16));
        assert_eq!(s.slice(0, 2).as_str(), "aก");
        // A deep rope that was never read is dropped without deep recursion.
        let mut r = JsStr::from("x");
        for _ in 0..300_000 {
            r = JsStr::concat(&r, &JsStr::from("0123456789012345678901234567890123456789"));
        }
        drop(r);
        let lone = JsStr::from_units(&[0xd83d]);
        assert_eq!(lone.unit(0), Some(0xd83d));
        assert_eq!(JsStr::concat(&lone, &JsStr::from_units(&[0xde00])).as_str(), "😀");
        assert_eq!(JsStr::from("abcก").slice(0, 3), JsStr::from("abc"));
        assert_eq!(JsStr::from("กขคข").find(&JsStr::from("ข"), 2), Some(3));
        assert!(JsStr::from("b") > JsStr::from("a") && JsStr::from("ก") > JsStr::from("z"));
    }
}
