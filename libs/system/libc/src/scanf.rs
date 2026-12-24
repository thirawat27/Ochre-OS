//! The `scanf` family (C11 7.21.6.2) and `wscanf` (7.29.2): white space, literal characters and
//! the conversions `d i u o x X p f F e E g G a A s c [ n %`, with `*`,
//! widths and the length modifiers `hh h l ll j z t L q`.
//!
//! Both read units: bytes in the one, characters in the other, which are also what widths, `%n`
//! and the sets of `%[` count and have. `%s`, `%c` and `%[` store bytes, and with `l` characters.
//!
//! Like every `scanf`, a stream can give back only one character that did
//! not fit, so a failed match may have used up input before it.

use alloc::vec::Vec;
use core::ffi::{VaList, c_char, c_int, c_void};

use crate::stdio::{EOF, FILE, stdin, stream};
use crate::stdlib::{parse_float, parse_int};
use crate::wide::{WEOF, encode, get_char, iswspace, wchar, wide};
use crate::{EINVAL, cstr, set_errno};

const EILSEQ: c_int = 84;

trait Input {
    /// Whether the units are characters.
    const WIDE: bool;
    fn peek(&mut self) -> Option<u32>;
    fn bump(&mut self);
    fn used(&self) -> usize;
    fn is_space(c: u32) -> bool {
        if Self::WIDE { iswspace(c) != 0 } else { u8::try_from(c).is_ok_and(crate::ctype::space) }
    }
}

struct Str<'a> {
    s: &'a [u8],
    i: usize,
}

impl Input for Str<'_> {
    const WIDE: bool = false;
    fn peek(&mut self) -> Option<u32> {
        self.s.get(self.i).map(|&b| b as u32)
    }
    fn bump(&mut self) {
        self.i += 1;
    }
    fn used(&self) -> usize {
        self.i
    }
}

struct WideStr<'a> {
    s: &'a [wchar],
    i: usize,
}

impl Input for WideStr<'_> {
    const WIDE: bool = true;
    fn peek(&mut self) -> Option<u32> {
        self.s.get(self.i).copied()
    }
    fn bump(&mut self) {
        self.i += 1;
    }
    fn used(&self) -> usize {
        self.i
    }
}

struct Stream<'a> {
    f: &'a mut FILE,
    n: usize,
}

impl Input for Stream<'_> {
    const WIDE: bool = false;
    fn peek(&mut self) -> Option<u32> {
        let c = self.f.getc();
        if c == EOF {
            return None;
        }
        self.f.ungetc(c);
        Some(c as u32)
    }
    fn bump(&mut self) {
        self.f.getc();
        self.n += 1;
    }
    fn used(&self) -> usize {
        self.n
    }
}

struct WideStream<'a> {
    f: &'a mut FILE,
    n: usize,
    /// Read from the stream and not used yet.
    next: Option<u32>,
}

impl Input for WideStream<'_> {
    const WIDE: bool = true;
    fn peek(&mut self) -> Option<u32> {
        if self.next.is_none() {
            self.next = Some(get_char(self.f)).filter(|&c| c != WEOF);
        }
        self.next
    }
    fn bump(&mut self) {
        self.next = None;
        self.n += 1;
    }
    fn used(&self) -> usize {
        self.n
    }
}

impl Drop for WideStream<'_> {
    fn drop(&mut self) {
        let mut b = [0; 4];
        if let Some(n) = self.next.and_then(|c| encode(c, &mut b)) {
            b[..n].iter().rev().for_each(|&b| {
                self.f.ungetc(b as c_int);
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Len {
    None,
    Hh,
    H,
    L,
    Ll,
    Z,
    BigL,
}

fn skip_space<I: Input>(inp: &mut I) {
    while inp.peek().is_some_and(I::is_space) {
        inp.bump();
    }
}

/// Take the next unit if it is ASCII, `ok` accepts it and the width allows.
fn take<I: Input>(inp: &mut I, tok: &mut Vec<u8>, width: usize, ok: impl Fn(u8) -> bool) -> bool {
    if tok.len() >= width {
        return false;
    }
    match inp.peek().and_then(|c| u8::try_from(c).ok()) {
        Some(b) if b < 0x80 && ok(b) => {
            tok.push(b);
            inp.bump();
            true
        }
        _ => false,
    }
}

fn digit_of(b: u8, base: u32) -> bool {
    (b as char).is_digit(base)
}

fn int_token<I: Input>(inp: &mut I, width: usize, base: u32) -> Vec<u8> {
    let mut t = Vec::new();
    take(inp, &mut t, width, |b| b == b'+' || b == b'-');
    let mut base = base;
    if (base == 0 || base == 16) && take(inp, &mut t, width, |b| b == b'0') {
        if take(inp, &mut t, width, |b| b == b'x' || b == b'X') {
            base = 16;
        } else if base == 0 {
            base = 8;
        }
    } else if base == 0 {
        base = 10;
    }
    while take(inp, &mut t, width, |b| digit_of(b, base)) {}
    t
}

fn float_token<I: Input>(inp: &mut I, width: usize) -> Vec<u8> {
    let mut t = Vec::new();
    take(inp, &mut t, width, |b| b == b'+' || b == b'-');
    let first = inp.peek().and_then(char::from_u32);
    if matches!(first, Some('i' | 'I' | 'n' | 'N')) {
        let word: &[u8] = if matches!(first, Some('i' | 'I')) { b"infinity" } else { b"nan" };
        for (k, &w) in word.iter().enumerate() {
            if !take(inp, &mut t, width, |b| b.eq_ignore_ascii_case(&w)) {
                // "inf" is complete on its own.
                if k == 3 && word.len() == 8 {
                    break;
                }
                break;
            }
        }
        return t;
    }
    let mut hex = false;
    if take(inp, &mut t, width, |b| b == b'0') && take(inp, &mut t, width, |b| b == b'x' || b == b'X') {
        hex = true;
    }
    let base = if hex { 16 } else { 10 };
    while take(inp, &mut t, width, |b| digit_of(b, base)) {}
    if take(inp, &mut t, width, |b| b == b'.') {
        while take(inp, &mut t, width, |b| digit_of(b, base)) {}
    }
    let e = if hex { *b"pP" } else { *b"eE" };
    if take(inp, &mut t, width, |b| e.contains(&b)) {
        take(inp, &mut t, width, |b| b == b'+' || b == b'-');
        while take(inp, &mut t, width, |b| b.is_ascii_digit()) {}
    }
    t
}

/// The set of a `%[...]` conversion: ranges, and whether it is all but those.
struct Set {
    ranges: Vec<(u32, u32)>,
    not: bool,
}

impl Set {
    fn has(&self, c: u32) -> bool {
        self.ranges.iter().any(|&(a, b)| (a..=b).contains(&c)) != self.not
    }
}

/// Returns (set, index after `]`).
fn scanset(f: &[u32], mut i: usize) -> Option<(Set, usize)> {
    const END: u32 = b']' as u32;
    let mut set = Set { ranges: Vec::new(), not: f.get(i) == Some(&(b'^' as u32)) };
    if set.not {
        i += 1;
    }
    let mut first = true;
    loop {
        let c = *f.get(i)?;
        if c == END && !first {
            return Some((set, i + 1));
        }
        first = false;
        if f.get(i + 1) == Some(&(b'-' as u32)) && f.get(i + 2).is_some_and(|&e| e != END) {
            let e = f[i + 2];
            set.ranges.push((c.min(e), c.max(e)));
            i += 3;
        } else {
            set.ranges.push((c, c));
            i += 1;
        }
    }
}

/// Where `%s`, `%c` and `%[` store what they read.
struct Text {
    /// NULL with `*`.
    to: *mut u8,
    /// `wchar_t` rather than bytes.
    chars: bool,
    n: usize,
}

impl Text {
    unsafe fn put(&mut self, b: &[u8]) {
        if !self.to.is_null() {
            unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), self.to.add(self.n), b.len()) };
        }
        self.n += b.len();
    }
    /// The next unit, which has been looked at. False: it is no character.
    unsafe fn store<I: Input>(&mut self, inp: &mut I, c: u32) -> bool {
        inp.bump();
        if I::WIDE == self.chars {
            unsafe { if self.chars { self.put(&c.to_ne_bytes()) } else { self.put(&[c as u8]) } };
            return true;
        }
        let mut b = [c as u8, 0, 0, 0];
        if I::WIDE {
            let Some(n) = encode(c, &mut b) else { return false };
            unsafe { self.put(&b[..n]) };
            return true;
        }
        // The other bytes of the character.
        let mut n = 1;
        loop {
            match core::str::from_utf8(&b[..n]) {
                Ok(t) => {
                    unsafe { self.put(&t.chars().next().map_or(0, |c| c as u32).to_ne_bytes()) };
                    return true;
                }
                Err(e) if e.error_len().is_none() && n < 4 => {}
                Err(_) => break,
            }
            let Some(c) = inp.peek() else { break };
            b[n] = c as u8;
            inp.bump();
            n += 1;
        }
        set_errno(EILSEQ);
        false
    }
}

unsafe fn store_int(p: *mut c_void, len: Len, v: i64) {
    unsafe {
        match len {
            Len::Hh => *(p as *mut i8) = v as i8,
            Len::H => *(p as *mut i16) = v as i16,
            Len::L | Len::Ll | Len::Z => *(p as *mut i64) = v,
            _ => *(p as *mut c_int) = v as c_int,
        }
    }
}

unsafe fn store_float(p: *mut c_void, len: Len, v: f64) {
    unsafe {
        match len {
            Len::L => *(p as *mut f64) = v,
            Len::BigL => crate::math::store_long_double(p, v),
            _ => *(p as *mut f32) = v as f32,
        }
    }
}

/// Returns the number of assignments, or EOF if the input ended before the
/// first conversion.
unsafe fn scan<I: Input>(inp: &mut I, f: &[u32], ap: &mut VaList) -> c_int {
    // What the format has at `i` if that is ASCII, which all but text and sets is.
    let at = |i: usize| f.get(i).map(|&c| if c < 0x80 { c as u8 } else { 0xff });
    let mut assigned = 0;
    let mut converted = false;
    let mut i = 0;
    // EOF if input runs out before anything was converted.
    let input_end = |converted: bool, assigned: c_int| if converted { assigned } else { EOF };
    while i < f.len() {
        let c = f[i];
        if I::is_space(c) {
            skip_space(inp);
            i += 1;
            continue;
        }
        if c != b'%' as u32 {
            match inp.peek() {
                Some(b) if b == c => {
                    inp.bump();
                    i += 1;
                    continue;
                }
                Some(_) => return assigned,
                None => return input_end(converted, assigned),
            }
        }
        i += 1;
        let suppress = at(i) == Some(b'*');
        if suppress {
            i += 1;
        }
        let mut width = 0usize;
        while let Some(d) = at(i).filter(u8::is_ascii_digit) {
            width = width.saturating_mul(10).saturating_add((d - b'0') as usize);
            i += 1;
        }
        let len = match (at(i), at(i + 1)) {
            (Some(b'h'), Some(b'h')) => {
                i += 2;
                Len::Hh
            }
            (Some(b'l'), Some(b'l')) => {
                i += 2;
                Len::Ll
            }
            (Some(b'h'), _) => {
                i += 1;
                Len::H
            }
            (Some(b'l'), _) => {
                i += 1;
                Len::L
            }
            (Some(b'q' | b'j'), _) => {
                i += 1;
                Len::Ll
            }
            (Some(b'z' | b't'), _) => {
                i += 1;
                Len::Z
            }
            (Some(b'L'), _) => {
                i += 1;
                Len::BigL
            }
            _ => Len::None,
        };
        let Some(conv) = at(i) else {
            set_errno(EINVAL);
            return if converted { assigned } else { EOF };
        };
        i += 1;
        let w = if width == 0 { usize::MAX } else { width };
        if !matches!(conv, b'[' | b'c' | b'n') {
            skip_space(inp);
        }
        match conv {
            b'%' => match inp.peek() {
                Some(c) if c == b'%' as u32 => inp.bump(),
                Some(_) => return assigned,
                None => return input_end(converted, assigned),
            },
            b'n' => {
                if !suppress {
                    unsafe { store_int(ap.next_arg::<*mut c_void>(), len, inp.used() as i64) };
                }
            }
            b'd' | b'i' | b'u' | b'o' | b'x' | b'X' | b'p' => {
                if inp.peek().is_none() {
                    return input_end(converted, assigned);
                }
                let base = match conv {
                    b'd' | b'u' => 10,
                    b'i' => 0,
                    b'o' => 8,
                    _ => 16,
                };
                let tok = int_token(inp, w, base);
                let r = parse_int(&tok, base);
                if r.len == 0 {
                    return assigned;
                }
                converted = true;
                if !suppress {
                    let v = if r.neg { (r.mag as i64).wrapping_neg() } else { r.mag as i64 };
                    let p = unsafe { ap.next_arg::<*mut c_void>() };
                    if conv == b'p' {
                        unsafe { *(p as *mut usize) = v as usize };
                    } else {
                        unsafe { store_int(p, len, v) };
                    }
                    assigned += 1;
                }
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                if inp.peek().is_none() {
                    return input_end(converted, assigned);
                }
                let tok = float_token(inp, w);
                let (n, v) = parse_float(&tok);
                if n == 0 {
                    return assigned;
                }
                converted = true;
                if !suppress {
                    unsafe { store_float(ap.next_arg::<*mut c_void>(), len, v) };
                    assigned += 1;
                }
            }
            b's' | b'c' | b'[' => {
                let set = if conv == b'[' {
                    match scanset(f, i) {
                        Some((s, next)) => {
                            i = next;
                            Some(s)
                        }
                        None => {
                            set_errno(EINVAL);
                            return assigned;
                        }
                    }
                } else {
                    None
                };
                let w = if conv == b'c' && width == 0 { 1 } else { w };
                if inp.peek().is_none() {
                    return input_end(converted, assigned);
                }
                let to = if suppress { core::ptr::null_mut() } else { unsafe { ap.next_arg::<*mut u8>() } };
                let mut text = Text { to, chars: len == Len::L, n: 0 };
                let mut n = 0;
                while n < w {
                    let Some(c) = inp.peek() else { break };
                    let ok = match conv {
                        b's' => !I::is_space(c),
                        b'c' => true,
                        _ => set.as_ref().is_some_and(|s| s.has(c)),
                    };
                    if !ok {
                        break;
                    }
                    if !unsafe { text.store(inp, c) } {
                        return input_end(converted, assigned);
                    }
                    n += 1;
                }
                if n == 0 || (conv == b'c' && n < w) {
                    return if n == 0 && inp.peek().is_none() { input_end(converted, assigned) } else { assigned };
                }
                converted = true;
                if !suppress {
                    if conv != b'c' {
                        unsafe { text.put(if text.chars { &[0; 4] } else { &[0] }) };
                    }
                    assigned += 1;
                }
            }
            _ => {
                set_errno(EINVAL);
                return assigned;
            }
        }
    }
    assigned
}

/// The format of a `scanf` as units.
unsafe fn format(f: *const c_char) -> Option<Vec<u32>> {
    if f.is_null() {
        set_errno(EINVAL);
        return None;
    }
    Some(unsafe { cstr(f) }.iter().map(|&b| b as u32).collect())
}

unsafe fn wide_format<'a>(f: *const wchar) -> Option<&'a [u32]> {
    if f.is_null() {
        set_errno(EINVAL);
        return None;
    }
    Some(unsafe { wide(f) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsscanf(s: *const c_char, fmt: *const c_char, mut ap: VaList) -> c_int {
    if s.is_null() {
        set_errno(EINVAL);
        return EOF;
    }
    let Some(f) = (unsafe { format(fmt) }) else { return EOF };
    unsafe { scan(&mut Str { s: cstr(s), i: 0 }, &f, &mut ap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sscanf(s: *const c_char, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vsscanf(s, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfscanf(f: *mut FILE, fmt: *const c_char, mut ap: VaList) -> c_int {
    let (Some(fmt), Some(mut st)) = (unsafe { format(fmt) }, stream(f)) else { return EOF };
    unsafe { scan(&mut Stream { f: &mut st, n: 0 }, &fmt, &mut ap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fscanf(f: *mut FILE, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vfscanf(f, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vscanf(fmt: *const c_char, ap: VaList) -> c_int {
    unsafe { vfscanf(stdin, fmt, ap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn scanf(fmt: *const c_char, args: ...) -> c_int {
    unsafe { vfscanf(stdin, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vswscanf(s: *const wchar, fmt: *const wchar, mut ap: VaList) -> c_int {
    if s.is_null() {
        set_errno(EINVAL);
        return EOF;
    }
    let Some(f) = (unsafe { wide_format(fmt) }) else { return EOF };
    unsafe { scan(&mut WideStr { s: wide(s), i: 0 }, f, &mut ap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn swscanf(s: *const wchar, fmt: *const wchar, args: ...) -> c_int {
    unsafe { vswscanf(s, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfwscanf(f: *mut FILE, fmt: *const wchar, mut ap: VaList) -> c_int {
    let (Some(fmt), Some(mut st)) = (unsafe { wide_format(fmt) }, stream(f)) else { return EOF };
    unsafe { scan(&mut WideStream { f: &mut st, n: 0, next: None }, fmt, &mut ap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fwscanf(f: *mut FILE, fmt: *const wchar, args: ...) -> c_int {
    unsafe { vfwscanf(f, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vwscanf(fmt: *const wchar, ap: VaList) -> c_int {
    unsafe { vfwscanf(stdin, fmt, ap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wscanf(fmt: *const wchar, args: ...) -> c_int {
    unsafe { vfwscanf(stdin, fmt, args) }
}
