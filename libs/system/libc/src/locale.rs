//! `locale.h` (C11 7.11) and `langinfo.h` (POSIX): the locales "C" (also called "POSIX") and
//! "C.UTF-8", which "" stands for if no variable of the environment says otherwise. They differ
//! only in name: multibyte text is UTF-8 in both, and everything else is as in "C".

use alloc::vec::Vec;
use core::ffi::{c_char, c_int};
use core::ptr::null_mut;

use crate::thread::LIB;
use crate::{Global, cstr, with_nul};

static DOT: &[u8] = b".\0";
static NONE: &[u8] = b"\0";

/// `LC_CTYPE` to `LC_MESSAGES`, and the variables with their names.
const KINDS: usize = 6;
const LC_ALL: c_int = KINDS as c_int;
const VARIABLES: [&core::ffi::CStr; KINDS] = [c"LC_CTYPE", c"LC_NUMERIC", c"LC_TIME", c"LC_COLLATE", c"LC_MONETARY", c"LC_MESSAGES"];
const NAMES: [&[u8]; 2] = [b"C", b"C.UTF-8"];

/// Which of [`NAMES`] each kind has.
static NOW: Global<[usize; KINDS]> = Global::new([0; KINDS]);
/// What `setlocale` gave: good until it is called again.
static ANSWER: Global<Vec<u8>> = Global::new(Vec::new());

fn find(name: &[u8]) -> Option<usize> {
    match name {
        b"C" | b"POSIX" => Some(0),
        b"C.UTF-8" | b"C.utf8" => Some(1),
        _ => None,
    }
}

/// What the environment asks for in the place of "".
fn preferred(kind: usize) -> Option<usize> {
    let set = [c"LC_ALL", VARIABLES[kind], c"LANG"].into_iter().map(|v| unsafe { cstr(crate::env::getenv(v.as_ptr())) });
    set.into_iter().find(|v| !v.is_empty()).map_or(Some(1), find)
}

/// With `LC_ALL` and kinds that differ, the name is that of each, with `;` between them; it can be
/// given back to `setlocale`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn setlocale(kind: c_int, name: *const c_char) -> *mut c_char {
    let kinds = match kind {
        LC_ALL => 0..KINDS,
        0..LC_ALL => kind as usize..kind as usize + 1,
        _ => return null_mut(),
    };
    let mut new = [0; KINDS];
    if !name.is_null() {
        let name = unsafe { cstr(name) };
        let several: Vec<&[u8]> = name.split(|&b| b == b';').collect();
        for k in kinds.clone() {
            let found = match name {
                b"" => preferred(k),
                _ if kind == LC_ALL && several.len() == KINDS => find(several[k]),
                _ => find(name),
            };
            let Some(n) = found else { return null_mut() };
            new[k] = n;
        }
    }
    let _g = LIB.hold();
    let now = NOW.get();
    if !name.is_null() {
        now[kinds.clone()].copy_from_slice(&new[kinds.clone()]);
    }
    let of = &now[kinds];
    let text = if of.iter().all(|n| *n == of[0]) { NAMES[of[0]].to_vec() } else { of.iter().map(|&n| NAMES[n]).collect::<Vec<_>>().join(&b';') };
    let answer = ANSWER.get();
    *answer = with_nul(&text);
    answer.as_mut_ptr() as *mut c_char
}

/// In the order of the numbers in `langinfo.h`.
static INFO: [&core::ffi::CStr; 55] = [
    c"UTF-8",
    c".",
    c"",
    c"%a %b %e %H:%M:%S %Y",
    c"%m/%d/%y",
    c"%H:%M:%S",
    c"%I:%M:%S %p",
    c"AM",
    c"PM",
    c"^[yY]",
    c"^[nN]",
    c"-",
    c"",
    c"",
    c"",
    c"",
    c"",
    c"Sunday",
    c"Monday",
    c"Tuesday",
    c"Wednesday",
    c"Thursday",
    c"Friday",
    c"Saturday",
    c"Sun",
    c"Mon",
    c"Tue",
    c"Wed",
    c"Thu",
    c"Fri",
    c"Sat",
    c"January",
    c"February",
    c"March",
    c"April",
    c"May",
    c"June",
    c"July",
    c"August",
    c"September",
    c"October",
    c"November",
    c"December",
    c"Jan",
    c"Feb",
    c"Mar",
    c"Apr",
    c"May",
    c"Jun",
    c"Jul",
    c"Aug",
    c"Sep",
    c"Oct",
    c"Nov",
    c"Dec",
];

/// An empty text for a number that is none.
#[unsafe(no_mangle)]
pub extern "C" fn nl_langinfo(item: c_int) -> *mut c_char {
    usize::try_from(item).ok().and_then(|i| INFO.get(i)).unwrap_or(&c"").as_ptr() as *mut c_char
}

#[repr(C)]
pub struct lconv {
    decimal_point: *const c_char,
    thousands_sep: *const c_char,
    grouping: *const c_char,
    int_curr_symbol: *const c_char,
    currency_symbol: *const c_char,
    mon_decimal_point: *const c_char,
    mon_thousands_sep: *const c_char,
    mon_grouping: *const c_char,
    positive_sign: *const c_char,
    negative_sign: *const c_char,
    int_frac_digits: c_char,
    frac_digits: c_char,
    p_cs_precedes: c_char,
    p_sep_by_space: c_char,
    n_cs_precedes: c_char,
    n_sep_by_space: c_char,
    p_sign_posn: c_char,
    n_sign_posn: c_char,
    int_p_cs_precedes: c_char,
    int_p_sep_by_space: c_char,
    int_n_cs_precedes: c_char,
    int_n_sep_by_space: c_char,
    int_p_sign_posn: c_char,
    int_n_sign_posn: c_char,
}

static LCONV: crate::Global<Option<lconv>> = crate::Global::new(None);

#[unsafe(no_mangle)]
pub extern "C" fn localeconv() -> *mut lconv {
    let e = NONE.as_ptr() as *const c_char;
    let m = c_char::MAX;
    LCONV.get().get_or_insert(lconv {
        decimal_point: DOT.as_ptr() as *const c_char,
        thousands_sep: e,
        grouping: e,
        int_curr_symbol: e,
        currency_symbol: e,
        mon_decimal_point: e,
        mon_thousands_sep: e,
        mon_grouping: e,
        positive_sign: e,
        negative_sign: e,
        int_frac_digits: m,
        frac_digits: m,
        p_cs_precedes: m,
        p_sep_by_space: m,
        n_cs_precedes: m,
        n_sep_by_space: m,
        p_sign_posn: m,
        n_sign_posn: m,
        int_p_cs_precedes: m,
        int_p_sep_by_space: m,
        int_n_cs_precedes: m,
        int_n_sep_by_space: m,
        int_p_sign_posn: m,
        int_n_sign_posn: m,
    })
}

/// `assert` failures (`assert.h`): the message, then `abort`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __assert_fail(expr: *const c_char, file: *const c_char, line: c_int, func: *const c_char) -> ! {
    let l = alloc::format!("{}", line);
    unsafe {
        crate::stdio::err_line(&[b"Assertion failed: ", cstr(expr), b" (", cstr(file), b":", l.as_bytes(), b": ", cstr(func), b")"]);
    }
    crate::stdlib::abort()
}
