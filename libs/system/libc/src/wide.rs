//! `wchar.h`, `wctype.h` and `uchar.h`: a `wchar_t` is a Unicode character, and
//! multibyte text is UTF-8 (whatever `setlocale` was called with).
//!
//! Classes and case come from Rust's tables, so Thai letters are letters
//! here, while `ctype.h` knows only ASCII.

use alloc::vec::Vec;
use core::ffi::{VaList, c_char, c_double, c_float, c_int, c_long, c_longlong, c_uint, c_ulong, c_ulonglong, c_void};
use core::ptr::null_mut;

use crate::stdio::{FILE, put_stream, stdin, stdout, stream};
use crate::{EINVAL, Global, cstr, set_errno};

const EILSEQ: c_int = 84;
const EOVERFLOW: c_int = 75;

/// `wint_t` for the end of a file.
pub(crate) const WEOF: c_uint = u32::MAX;
/// What `mbrtowc` gives for bytes that are no character, and for the start of one.
const BAD: usize = usize::MAX;
const MORE: usize = usize::MAX - 1;

/// `wchar_t` is signed on one architecture and unsigned on the other: here it is the character.
pub(crate) type wchar = u32;

/// The start of a character whose other bytes have not come yet.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct mbstate_t {
    bytes: [u8; 4],
    len: u32,
}

const START: mbstate_t = mbstate_t { bytes: [0; 4], len: 0 };

pub(crate) unsafe fn wide<'a>(p: *const wchar) -> &'a [wchar] {
    if p.is_null() { &[] } else { unsafe { core::slice::from_raw_parts(p, wcslen(p)) } }
}

/// The character as UTF-8, or `EILSEQ` for a number that is none.
pub(crate) fn encode(c: wchar, out: &mut [u8; 4]) -> Option<usize> {
    let r = char::from_u32(c).map(|c| c.encode_utf8(out).len());
    if r.is_none() {
        set_errno(EILSEQ);
    }
    r
}

fn narrow(s: &[wchar]) -> Option<Vec<u8>> {
    let mut v = Vec::with_capacity(s.len());
    for &c in s {
        let mut b = [0; 4];
        let n = encode(c, &mut b)?;
        v.extend_from_slice(&b[..n]);
    }
    Some(v)
}

// ---- characters and bytes -----------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrtowc(out: *mut wchar, s: *const c_char, n: usize, state: *mut mbstate_t) -> usize {
    static OWN: Global<mbstate_t> = Global::new(START);
    let st = unsafe { state.as_mut() }.unwrap_or(OWN.get());
    if s.is_null() {
        let clean = st.len == 0;
        *st = START;
        if !clean {
            set_errno(EILSEQ);
            return BAD;
        }
        return 0;
    }
    for used in 1..=n {
        let at = st.len.min(3) as usize;
        st.bytes[at] = unsafe { *s.add(used - 1) } as u8;
        st.len = at as u32 + 1;
        match core::str::from_utf8(&st.bytes[..=at]) {
            Ok(t) => {
                let c = t.chars().next().unwrap_or('\0');
                *st = START;
                if !out.is_null() {
                    unsafe { *out = c as wchar };
                }
                return if c == '\0' { 0 } else { used };
            }
            Err(e) if e.error_len().is_none() => {}
            Err(_) => {
                *st = START;
                set_errno(EILSEQ);
                return BAD;
            }
        }
    }
    MORE
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrlen(s: *const c_char, n: usize, state: *mut mbstate_t) -> usize {
    unsafe { mbrtowc(null_mut(), s, n, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbsinit(state: *const mbstate_t) -> c_int {
    unsafe { state.as_ref() }.is_none_or(|s| s.len == 0) as c_int
}

/// UTF-8 has no shift states, so a NULL `s` gives 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbtowc(out: *mut wchar, s: *const c_char, n: usize) -> c_int {
    if s.is_null() {
        return 0;
    }
    match unsafe { mbrtowc(out, s, n, &mut START.clone()) } {
        BAD => -1,
        MORE => {
            set_errno(EILSEQ);
            -1
        }
        n => n as c_int,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mblen(s: *const c_char, n: usize) -> c_int {
    unsafe { mbtowc(null_mut(), s, n) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcrtomb(out: *mut c_char, c: wchar, _state: *mut mbstate_t) -> usize {
    if out.is_null() {
        return 1;
    }
    let mut b = [0; 4];
    let Some(n) = encode(c, &mut b) else { return BAD };
    unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), out as *mut u8, n) };
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctomb(out: *mut c_char, c: wchar) -> c_int {
    if out.is_null() { 0 } else { unsafe { wcrtomb(out, c, null_mut()) as isize as c_int } }
}

/// `*src` becomes where the reading stopped: NULL at the end of the string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbsrtowcs(out: *mut wchar, src: *mut *const c_char, room: usize, state: *mut mbstate_t) -> usize {
    let mut own = START;
    let st = if state.is_null() { &raw mut own } else { state };
    let mut s = unsafe { *src };
    let mut n = 0;
    while out.is_null() || n < room {
        let mut c = 0;
        let used = unsafe { mbrtowc(&mut c, s, 4, st) };
        if used >= MORE {
            set_errno(EILSEQ);
            return BAD;
        }
        if !out.is_null() {
            unsafe { *out.add(n) = c };
        }
        if c == 0 {
            s = core::ptr::null();
            break;
        }
        s = unsafe { s.add(used) };
        n += 1;
    }
    if !out.is_null() {
        unsafe { *src = s };
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbstowcs(out: *mut wchar, mut s: *const c_char, room: usize) -> usize {
    unsafe { mbsrtowcs(out, &mut s, room, null_mut()) }
}

/// Whole characters only: one that does not fit in `room` stays for the next call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsrtombs(out: *mut c_char, src: *mut *const wchar, room: usize, _state: *mut mbstate_t) -> usize {
    let mut s = unsafe { *src };
    let mut n = 0;
    loop {
        let c = unsafe { *s };
        let mut b = [0; 4];
        let Some(len) = encode(c, &mut b) else { return BAD };
        if !out.is_null() {
            if n + len > room {
                break;
            }
            unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), out.add(n) as *mut u8, len) };
        }
        if c == 0 {
            s = core::ptr::null();
            break;
        }
        n += len;
        s = unsafe { s.add(1) };
    }
    if !out.is_null() {
        unsafe { *src = s };
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstombs(out: *mut c_char, mut s: *const wchar, room: usize) -> usize {
    unsafe { wcsrtombs(out, &mut s, room, null_mut()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn btowc(c: c_int) -> c_uint {
    if (0..0x80).contains(&c) { c as c_uint } else { WEOF }
}

#[unsafe(no_mangle)]
pub extern "C" fn wctob(c: c_uint) -> c_int {
    if c < 0x80 { c as c_int } else { -1 }
}

// ---- uchar.h -------------------------------------------------------------------------------

/// `len` while half of a pair of UTF-16 waits in the first two bytes: for `mbrtoc16` the second
/// one, which it still has to give, and for `c16rtomb` the first.
const HALF: u32 = 16;
/// What `mbrtoc16` gives with a character that needed no more bytes.
const NO_MORE: usize = usize::MAX - 2;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrtoc32(out: *mut wchar, s: *const c_char, n: usize, state: *mut mbstate_t) -> usize {
    static OWN: Global<mbstate_t> = Global::new(START);
    unsafe { mbrtowc(out, s, n, if state.is_null() { OWN.get() } else { state }) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn c32rtomb(out: *mut c_char, c: wchar, state: *mut mbstate_t) -> usize {
    unsafe { wcrtomb(out, c, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrtoc16(out: *mut u16, s: *const c_char, n: usize, state: *mut mbstate_t) -> usize {
    static OWN: Global<mbstate_t> = Global::new(START);
    let st = unsafe { state.as_mut() }.unwrap_or(OWN.get());
    let put = |unit: u16| {
        if !out.is_null() {
            unsafe { *out = unit };
        }
    };
    if st.len == HALF && !s.is_null() {
        put(u16::from_ne_bytes([st.bytes[0], st.bytes[1]]));
        *st = START;
        return NO_MORE;
    }
    let mut c = 0;
    let used = unsafe { mbrtowc(&mut c, s, n, st) };
    // Nothing was read, or only a part of a character.
    if s.is_null() || used >= MORE {
        return used;
    }
    let mut units = [0; 2];
    if char::from_u32(c).unwrap_or('\0').encode_utf16(&mut units).len() == 2 {
        let [a, b] = units[1].to_ne_bytes();
        *st = mbstate_t { bytes: [a, b, 0, 0], len: HALF };
    }
    put(units[0]);
    used
}

/// The first half of a pair gives 0 bytes, and the second all of them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn c16rtomb(out: *mut c_char, c: u16, state: *mut mbstate_t) -> usize {
    static OWN: Global<mbstate_t> = Global::new(START);
    let st = unsafe { state.as_mut() }.unwrap_or(OWN.get());
    if out.is_null() {
        *st = START;
        return 1;
    }
    let before = core::mem::replace(st, START);
    let first = (before.len == HALF).then(|| u16::from_ne_bytes([before.bytes[0], before.bytes[1]]));
    if first.is_none() && (0xd800..0xdc00).contains(&c) {
        let [a, b] = c.to_ne_bytes();
        *st = mbstate_t { bytes: [a, b, 0, 0], len: HALF };
        return 0;
    }
    match char::decode_utf16(first.into_iter().chain([c])).next() {
        Some(Ok(c)) => unsafe { wcrtomb(out, c as wchar, null_mut()) },
        _ => {
            set_errno(EILSEQ);
            BAD
        }
    }
}

// ---- strings -------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcslen(s: *const wchar) -> usize {
    unsafe { wcsnlen(s, usize::MAX) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsnlen(s: *const wchar, max: usize) -> usize {
    let mut n = 0;
    // Read as volatile: the compiler would otherwise make a call of `wcslen` of this.
    while n < max && unsafe { s.add(n).read_volatile() } != 0 {
        n += 1;
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemcpy(d: *mut wchar, s: *const wchar, n: usize) -> *mut wchar {
    unsafe { core::ptr::copy(s, d, n) };
    d
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemmove(d: *mut wchar, s: *const wchar, n: usize) -> *mut wchar {
    unsafe { wmemcpy(d, s, n) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemset(d: *mut wchar, c: wchar, n: usize) -> *mut wchar {
    unsafe { core::slice::from_raw_parts_mut(d, n) }.fill(c);
    d
}

/// The order of two characters, as `wchar_t` compares.
fn order(a: wchar, b: wchar) -> c_int {
    let o = if cfg!(target_arch = "x86_64") { (a as i32).cmp(&(b as i32)) } else { a.cmp(&b) };
    o as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemcmp(a: *const wchar, b: *const wchar, n: usize) -> c_int {
    (0..n).map(|i| unsafe { order(*a.add(i), *b.add(i)) }).find(|&o| o != 0).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemchr(s: *const wchar, c: wchar, n: usize) -> *mut wchar {
    (0..n).map(|i| unsafe { s.add(i) }).find(|&p| unsafe { *p } == c).map_or(null_mut(), |p| p as *mut wchar)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscpy(d: *mut wchar, s: *const wchar) -> *mut wchar {
    unsafe { wmemcpy(d, s, wcslen(s) + 1) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncpy(d: *mut wchar, s: *const wchar, n: usize) -> *mut wchar {
    unsafe {
        let k = wcsnlen(s, n);
        wmemcpy(d, s, k);
        wmemset(d.add(k), 0, n - k);
    }
    d
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscat(d: *mut wchar, s: *const wchar) -> *mut wchar {
    unsafe { wcscpy(d.add(wcslen(d)), s) };
    d
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncat(d: *mut wchar, s: *const wchar, n: usize) -> *mut wchar {
    unsafe {
        let (end, k) = (d.add(wcslen(d)), wcsnlen(s, n));
        wmemcpy(end, s, k);
        *end.add(k) = 0;
    }
    d
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsdup(s: *const wchar) -> *mut wchar {
    let p = unsafe { crate::stdlib::malloc((wcslen(s) + 1) * 4) } as *mut wchar;
    if p.is_null() { p } else { unsafe { wcscpy(p, s) } }
}

fn compare(a: *const wchar, b: *const wchar, n: usize, same: impl Fn(wchar) -> wchar) -> c_int {
    for i in 0..n {
        let (x, y) = unsafe { (*a.add(i), *b.add(i)) };
        let o = order(same(x), same(y));
        if o != 0 || x == 0 {
            return o;
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscmp(a: *const wchar, b: *const wchar) -> c_int {
    compare(a, b, usize::MAX, |c| c)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncmp(a: *const wchar, b: *const wchar, n: usize) -> c_int {
    compare(a, b, n, |c| c)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscasecmp(a: *const wchar, b: *const wchar) -> c_int {
    compare(a, b, usize::MAX, |c| towlower(c))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncasecmp(a: *const wchar, b: *const wchar, n: usize) -> c_int {
    compare(a, b, n, |c| towlower(c))
}

/// By the numbers of the characters, as in the "C" locale.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscoll(a: *const wchar, b: *const wchar) -> c_int {
    unsafe { wcscmp(a, b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsxfrm(d: *mut wchar, s: *const wchar, n: usize) -> usize {
    let len = unsafe { wcslen(s) };
    if len < n {
        unsafe { wcscpy(d, s) };
    }
    len
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcschr(s: *const wchar, c: wchar) -> *mut wchar {
    unsafe { wmemchr(s, c, wcslen(s) + 1) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsrchr(s: *const wchar, c: wchar) -> *mut wchar {
    let at = (0..=unsafe { wcslen(s) }).rev().find(|&i| unsafe { *s.add(i) } == c);
    at.map_or(null_mut(), |i| unsafe { s.add(i) as *mut wchar })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsstr(s: *const wchar, what: *const wchar) -> *mut wchar {
    let (h, n) = unsafe { (wide(s), wide(what)) };
    let at = if n.is_empty() { Some(0) } else { h.windows(n.len()).position(|w| w == n) };
    at.map_or(null_mut(), |i| unsafe { s.add(i) as *mut wchar })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsspn(s: *const wchar, set: *const wchar) -> usize {
    let (s, set) = unsafe { (wide(s), wide(set)) };
    s.iter().take_while(|c| set.contains(c)).count()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscspn(s: *const wchar, set: *const wchar) -> usize {
    let (s, set) = unsafe { (wide(s), wide(set)) };
    s.iter().take_while(|c| !set.contains(c)).count()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcspbrk(s: *const wchar, set: *const wchar) -> *mut wchar {
    unsafe {
        let p = s.add(wcscspn(s, set));
        if *p == 0 { null_mut() } else { p as *mut wchar }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstok(s: *mut wchar, set: *const wchar, rest: *mut *mut wchar) -> *mut wchar {
    unsafe {
        let s = if s.is_null() { *rest } else { s };
        if s.is_null() {
            return s;
        }
        let s = s.add(wcsspn(s, set));
        if *s == 0 {
            *rest = null_mut();
            return null_mut();
        }
        let end = s.add(wcscspn(s, set));
        *rest = if *end == 0 { null_mut() } else { end.add(1) };
        *end = 0;
        s
    }
}

// ---- numbers ------------------------------------------------------------------------------------

/// Read a number with the function for bytes: everything in a number is ASCII, so the places agree.
unsafe fn number<R>(s: *const wchar, end: *mut *mut wchar, read: impl FnOnce(*const c_char, *mut *mut c_char) -> R) -> R {
    let mut b: Vec<u8> = unsafe { wide(s) }.iter().map_while(|&c| u8::try_from(c).ok().filter(u8::is_ascii)).collect();
    b.push(0);
    let p = b.as_ptr() as *const c_char;
    let mut stop = null_mut();
    let r = read(p, &mut stop);
    if !end.is_null() {
        unsafe { *end = s.add(stop as usize - p as usize) as *mut wchar };
    }
    r
}

macro_rules! numbers {
    ($($name:ident, $of:ident => $t:ty),*) => {
        $(
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name(s: *const wchar, end: *mut *mut wchar, base: c_int) -> $t {
                unsafe { number(s, end, |p, e| crate::stdlib::$of(p, e, base)) }
            }
        )*
    };
}

numbers!(wcstol, strtol => c_long, wcstoll, strtoll => c_longlong, wcstoul, strtoul => c_ulong, wcstoull, strtoull => c_ulonglong);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstod(s: *const wchar, end: *mut *mut wchar) -> c_double {
    unsafe { number(s, end, |p, e| crate::stdlib::strtod(p, e)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstof(s: *const wchar, end: *mut *mut wchar) -> c_float {
    unsafe { number(s, end, |p, e| crate::stdlib::strtof(p, e)) }
}

// ---- wctype.h -----------------------------------------------------------------------------------

/// In the order of the numbers `wctype` gives, from 1.
type Class = (&'static [u8], fn(char) -> bool);

const CLASSES: [Class; 12] = [
    (b"alnum", char::is_alphanumeric),
    (b"alpha", char::is_alphabetic),
    (b"blank", |c| c == '\t' || (c.is_whitespace() && !c.is_control() && !matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}' | '\u{2028}' | '\u{2029}'))),
    (b"cntrl", |c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
    (b"digit", |c| c.is_ascii_digit()),
    (b"graph", |c| !c.is_control() && !c.is_whitespace()),
    (b"lower", char::is_lowercase),
    (b"print", |c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')),
    (b"punct", |c| !c.is_control() && !c.is_whitespace() && !c.is_alphanumeric()),
    (b"space", |c| c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}')),
    (b"upper", char::is_uppercase),
    (b"xdigit", |c| c.is_ascii_hexdigit()),
];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctype(name: *const c_char) -> c_ulong {
    let name = unsafe { cstr(name) };
    CLASSES.iter().position(|c| c.0 == name).map_or(0, |i| i as c_ulong + 1)
}

#[unsafe(no_mangle)]
pub extern "C" fn iswctype(c: c_uint, class: c_ulong) -> c_int {
    let class = (class as usize).checked_sub(1).and_then(|i| CLASSES.get(i));
    class.zip(char::from_u32(c)).is_some_and(|(k, c)| k.1(c)) as c_int
}

macro_rules! classes {
    ($($name:ident $n:literal),*) => {
        $(
            #[unsafe(no_mangle)]
            pub extern "C" fn $name(c: c_uint) -> c_int {
                iswctype(c, $n)
            }
        )*
    };
}

classes!(iswalnum 1, iswalpha 2, iswblank 3, iswcntrl 4, iswdigit 5, iswgraph 6, iswlower 7, iswprint 8, iswpunct 9, iswspace 10, iswupper 11, iswxdigit 12);

/// The other case of a character, if that is one character.
fn cased(c: c_uint, f: impl Fn(char) -> Option<char>) -> c_uint {
    char::from_u32(c).and_then(f).map_or(c, |c| c as c_uint)
}

#[unsafe(no_mangle)]
pub extern "C" fn towlower(c: c_uint) -> c_uint {
    cased(c, |c| Some(c.to_lowercase()).filter(|l| l.len() == 1)?.next())
}

#[unsafe(no_mangle)]
pub extern "C" fn towupper(c: c_uint) -> c_uint {
    cased(c, |c| Some(c.to_uppercase()).filter(|u| u.len() == 1)?.next())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctrans(name: *const c_char) -> c_int {
    match unsafe { cstr(name) } {
        b"tolower" => 1,
        b"toupper" => 2,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn towctrans(c: c_uint, how: c_int) -> c_uint {
    match how {
        1 => towlower(c),
        2 => towupper(c),
        _ => c,
    }
}

/// Columns in a terminal: 0 for marks that stand on another letter, 2 for
/// Chinese, Japanese, Korean and pictures, -1 for control characters.
#[unsafe(no_mangle)]
pub extern "C" fn wcwidth(c: wchar) -> c_int {
    let Some(ch) = char::from_u32(c) else { return -1 };
    match c {
        0 => 0,
        _ if ch.is_control() => -1,
        0x300..=0x36f | 0x200b..=0x200f | 0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f => 0,
        _ if text::thai::is_mark(ch) => 0,
        0x1f300..=0x1f64f | 0x1f680..=0x1f6ff | 0x1f900..=0x1faff => 2,
        _ if text::is_cjk(ch) && !matches!(c, 0xff61..=0xffdc | 0xffe8..=0xffee) => 2,
        _ => 1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcswidth(s: *const wchar, n: usize) -> c_int {
    let s = unsafe { core::slice::from_raw_parts(s, wcsnlen(s, n)) };
    s.iter().try_fold(0, |all, &c| Some(all + Some(wcwidth(c)).filter(|&w| w >= 0)?)).unwrap_or(-1)
}

// ---- streams --------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetwc(f: *mut FILE) -> c_uint {
    stream(f).map_or(WEOF, |mut s| get_char(&mut s))
}

/// The next character of a stream, or `WEOF`.
pub(crate) fn get_char(s: &mut FILE) -> c_uint {
    let (mut c, mut st) = (0, START);
    loop {
        let b = s.getc();
        if b < 0 {
            if st.len > 0 {
                set_errno(EILSEQ);
            }
            return WEOF;
        }
        match unsafe { mbrtowc(&mut c, &(b as c_char), 1, &mut st) } {
            MORE => {}
            BAD => return WEOF,
            _ => return c,
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getwc(f: *mut FILE) -> c_uint {
    unsafe { fgetwc(f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getwchar() -> c_uint {
    unsafe { fgetwc(stdin) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ungetwc(c: c_uint, f: *mut FILE) -> c_uint {
    let mut b = [0; 4];
    if c == WEOF {
        return WEOF;
    }
    let (Some(n), Some(mut s)) = (encode(c, &mut b), stream(f)) else { return WEOF };
    b[..n].iter().rev().for_each(|&b| {
        s.ungetc(b as c_int);
    });
    c
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetws(out: *mut wchar, n: c_int, f: *mut FILE) -> *mut wchar {
    if out.is_null() || n <= 0 {
        set_errno(EINVAL);
        return null_mut();
    }
    let mut i = 0;
    while i + 1 < n as usize {
        let c = unsafe { fgetwc(f) };
        if c == WEOF {
            break;
        }
        unsafe { *out.add(i) = c };
        i += 1;
        if c == '\n' as wchar {
            break;
        }
    }
    if i == 0 && n > 1 {
        return null_mut();
    }
    unsafe { *out.add(i) = 0 };
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fputwc(c: wchar, f: *mut FILE) -> c_uint {
    let mut b = [0; 4];
    match encode(c, &mut b) {
        Some(n) if put_stream(f, &b[..n]) => c,
        _ => WEOF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putwc(c: wchar, f: *mut FILE) -> c_uint {
    unsafe { fputwc(c, f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putwchar(c: wchar) -> c_uint {
    unsafe { fputwc(c, stdout) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fputws(s: *const wchar, f: *mut FILE) -> c_int {
    if narrow(unsafe { wide(s) }).is_some_and(|b| put_stream(f, &b)) { 0 } else { -1 }
}

/// Bytes and characters can be mixed on a stream here, so it has no direction.
#[unsafe(no_mangle)]
pub extern "C" fn fwide(_f: *mut FILE, _mode: c_int) -> c_int {
    0
}

/// `printf` with a format of characters: the text, and how many characters it has.
unsafe fn formatted(fmt: *const wchar, ap: &mut VaList) -> Option<(Vec<u8>, usize)> {
    let mut f = narrow(unsafe { wide(fmt) })?;
    f.push(0);
    match unsafe { crate::printf::render(f.as_ptr() as *const c_char, ap) } {
        Ok(v) => {
            let n = v.iter().filter(|&&b| b & 0xc0 != 0x80).count();
            Some((v, n))
        }
        Err(e) => {
            set_errno(e);
            None
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfwprintf(f: *mut FILE, fmt: *const wchar, mut ap: VaList) -> c_int {
    match unsafe { formatted(fmt, &mut ap) } {
        Some((v, n)) if put_stream(f, &v) => n as c_int,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fwprintf(f: *mut FILE, fmt: *const wchar, args: ...) -> c_int {
    unsafe { vfwprintf(f, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vwprintf(fmt: *const wchar, ap: VaList) -> c_int {
    unsafe { vfwprintf(stdout, fmt, ap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wprintf(fmt: *const wchar, args: ...) -> c_int {
    unsafe { vfwprintf(stdout, fmt, args) }
}

/// Fails when the text does not fit, as the standard says (unlike `vsnprintf`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vswprintf(out: *mut wchar, room: usize, fmt: *const wchar, mut ap: VaList) -> c_int {
    let Some((v, n)) = (unsafe { formatted(fmt, &mut ap) }) else { return -1 };
    let text = alloc::string::String::from_utf8_lossy(&v);
    let mut at = 0;
    if room > 0 {
        for c in text.chars().take(room - 1) {
            unsafe { *out.add(at) = c as wchar };
            at += 1;
        }
        unsafe { *out.add(at) = 0 };
    }
    if n >= room {
        set_errno(EOVERFLOW);
        return -1;
    }
    at as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn swprintf(out: *mut wchar, room: usize, fmt: *const wchar, args: ...) -> c_int {
    unsafe { vswprintf(out, room, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsftime(out: *mut wchar, room: usize, fmt: *const wchar, m: *const c_void) -> usize {
    let Some(mut f) = narrow(unsafe { wide(fmt) }) else { return 0 };
    f.push(0);
    let mut b = alloc::vec![0u8; room.saturating_mul(4).min(1 << 16)];
    let n = unsafe { crate::time::strftime(b.as_mut_ptr() as *mut c_char, b.len(), f.as_ptr() as *const c_char, m as *const _) };
    let n = core::str::from_utf8(&b[..n]).map_or(0, |t| t.chars().count());
    if n == 0 || n >= room {
        return 0;
    }
    unsafe { mbstowcs(out, b.as_ptr() as *const c_char, room) }
}
