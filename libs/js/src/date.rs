//! Date. Local time is UTC plus [`Interp::tz_minutes`], as the embedding
//! program sets it (there is no time zone database, so no summer time).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::builtins::*;
use crate::heap::*;
use crate::interp::*;
use crate::names::sym;
use crate::value::*;

type R<T> = Result<T, Ctl>;

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MAX_TIME: f64 = 8.64e15;

/// Days from 1970-01-01 to a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// Year, month (from 0), day, hours, minutes, seconds, milliseconds, weekday.
pub fn date_parts(t: f64) -> [i64; 8] {
    let ms = t as i64;
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    [y, m - 1, d, rem / 3_600_000, rem / 60_000 % 60, rem / 1000 % 60, rem % 1000, (days + 4).rem_euclid(7)]
}

/// Milliseconds from parts that may be out of range; NaN if there is no such time.
fn make_time(p: &[f64; 7]) -> f64 {
    if !p.iter().all(|x| x.is_finite() && x.abs() < 1e17) {
        return f64::NAN;
    }
    let p = p.map(trunc);
    let years = cmath::floor(p[1] / 12.0);
    let y = p[0] + years;
    if y.abs() > 400_000.0 {
        return f64::NAN;
    }
    let days = days_from_civil(y as i64, (p[1] - years * 12.0) as i64 + 1, 1) as f64 + p[2] - 1.0;
    days * 86_400_000.0 + p[3] * 3_600_000.0 + p[4] * 60_000.0 + p[5] * 1000.0 + p[6]
}
fn clip(t: f64) -> f64 {
    // Adding 0 turns -0 into 0.
    if t.abs() <= MAX_TIME { trunc(t) + 0.0 } else { f64::NAN }
}

/// ISO 8601, `None` if the text has another form.
fn parse_iso(s: &str, tz: f64) -> Option<f64> {
    let b = s.as_bytes();
    let num = |a: usize, n: usize| -> Option<f64> { s.get(a..a + n).filter(|t| t.bytes().all(|c| c.is_ascii_digit()))?.parse().ok() };
    let mut p = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    let mut i = 4;
    if let Some(sign @ (b'+' | b'-')) = b.first() {
        p[0] = num(1, 6)? * if *sign == b'-' { -1.0 } else { 1.0 };
        i = 7;
    } else {
        p[0] = num(0, 4)?;
    }
    if b.get(i) == Some(&b'-') {
        p[1] = num(i + 1, 2)? - 1.0;
        i += 3;
        if b.get(i) == Some(&b'-') {
            p[2] = num(i + 1, 2)?;
            i += 3;
        }
    }
    let mut off = 0.0;
    if matches!(b.get(i), Some(b'T' | b't' | b' ')) {
        (p[3], p[4]) = (num(i + 1, 2)?, num(i + 4, 2)?);
        if b[i + 3] != b':' {
            return None;
        }
        i += 6;
        if b.get(i) == Some(&b':') {
            p[5] = num(i + 1, 2)?;
            i += 3;
            if matches!(b.get(i), Some(b'.' | b',')) {
                let n = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
                if n == 0 {
                    return None;
                }
                p[6] = num(i + 1, n.min(3))? * [0.0, 100.0, 10.0, 1.0][n.min(3)];
                i += 1 + n;
            }
        }
        off = tz;
        match b.get(i) {
            Some(b'Z' | b'z') => {
                off = 0.0;
                i += 1;
            }
            Some(c @ (b'+' | b'-')) => {
                let colon = (b.get(i + 3) == Some(&b':')) as usize;
                off = (num(i + 1, 2)? * 60.0 + num(i + 3 + colon, 2)?) * if *c == b'+' { 1.0 } else { -1.0 };
                i += 5 + colon;
            }
            _ => {}
        }
    }
    let late = p[3] == 24.0 && (p[4], p[5], p[6]) != (0.0, 0.0, 0.0);
    if i != b.len() || !(0.0..12.0).contains(&p[1]) || !(1.0..=31.0).contains(&p[2]) || p[3] > 24.0 || late || p[4] > 59.0 || p[5] > 59.0 {
        return None;
    }
    // A day the month does not have.
    let t = make_time(&p);
    if date_parts(t - (p[3] * 3_600_000.0))[2] != p[2] as i64 {
        return None;
    }
    Some(t - off * 60_000.0)
}

/// Other forms browsers read: "Jan 2, 2024 10:00", "2 January 2024",
/// "1/2/2024 3:04 PM", and what `toString` and `toUTCString` give.
fn parse_loose(s: &str, tz: f64) -> Option<f64> {
    let b = s.as_bytes();
    let mut nums: Vec<f64> = Vec::new();
    let (mut month, mut time, mut off, mut pm) = (None, None, tz, None);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'(' {
            // A comment.
            i += b[i..].iter().position(|c| *c == b')')? + 1;
            continue;
        }
        if c.is_ascii_digit() {
            let run = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
            let n = run(i);
            if n > 6 {
                return None;
            }
            let v: f64 = s[i..i + n].parse().ok()?;
            i += n;
            if b.get(i) != Some(&b':') {
                nums.push(v);
                continue;
            }
            let mut t = [v, 0.0, 0.0];
            for x in t.iter_mut().skip(1) {
                if b.get(i) == Some(&b':') {
                    let n = run(i + 1);
                    *x = s[i + 1..i + 1 + n].parse().ok()?;
                    i += 1 + n;
                }
            }
            if b.get(i) == Some(&b'.') {
                i += 1 + run(i + 1);
            }
            time = Some(t);
        } else if c.is_ascii_alphabetic() {
            let n = b[i..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
            let w = s[i..i + n].to_ascii_lowercase();
            i += n;
            match w.as_str() {
                "am" => pm = Some(false),
                "pm" => pm = Some(true),
                "gmt" | "utc" | "z" => off = 0.0,
                "at" | "of" | "th" | "st" | "nd" | "rd" | "t" => {}
                _ => {
                    let k = |l: &[&str]| w.get(..3).and_then(|p| l.iter().position(|m| m.eq_ignore_ascii_case(p)));
                    if let Some(m) = k(&MONTHS) {
                        month = Some(m as f64);
                    } else {
                        k(&DAYS)?;
                    }
                }
            }
        } else if matches!(c, b'+' | b'-') && time.is_some() {
            let d: Vec<f64> = b[i + 1..].iter().take_while(|c| c.is_ascii_digit() || **c == b':').filter(|c| **c != b':').map(|c| (c - 48) as f64).collect();
            if d.len() != 4 {
                return None;
            }
            off = ((d[0] * 10.0 + d[1]) * 60.0 + d[2] * 10.0 + d[3]) * if c == b'+' { 1.0 } else { -1.0 };
            i += 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_digit() || **c == b':').count();
        } else if matches!(c, b' ' | b',' | b'/' | b'-' | b'.') {
            i += 1;
        } else {
            return None;
        }
    }
    let (y, m, d) = match (month, nums.as_slice()) {
        (Some(m), [a, b]) if *a > 31.0 => (*a, m, *b),
        (Some(m), [a, b]) => (*b, m, *a),
        (Some(m), [y]) if *y > 31.0 => (*y, m, 1.0),
        (None, [y, m, d]) if *y > 31.0 => (*y, m - 1.0, *d),
        (None, [m, d, y]) => (*y, m - 1.0, *d),
        _ => return None,
    };
    let y = match y {
        _ if y < 50.0 => y + 2000.0,
        _ if y < 100.0 => y + 1900.0,
        _ => y,
    };
    let mut t = time.unwrap_or([0.0; 3]);
    if let Some(pm) = pm {
        if !(1.0..=12.0).contains(&t[0]) {
            return None;
        }
        t[0] = t[0] % 12.0 + if pm { 12.0 } else { 0.0 };
    }
    if !(0.0..12.0).contains(&m) || !(1.0..=31.0).contains(&d) || t[0] > 24.0 || t[1] > 59.0 || t[2] > 59.0 {
        return None;
    }
    Some(make_time(&[y, m, d, t[0], t[1], t[2], 0.0]) - off * 60_000.0)
}

fn parse_date(s: &str, tz: f64) -> f64 {
    let s = s.trim();
    clip(parse_iso(s, tz).or_else(|| parse_loose(s, tz)).unwrap_or(f64::NAN))
}

fn this_time(it: &mut Interp, this: &Value) -> R<f64> {
    if let Value::Obj(id) = this
        && let Kind::Date(t) = it.obj(*id).kind
    {
        return Ok(t);
    }
    Err(it.type_error("this is not a Date object"))
}

fn year(y: i64) -> String {
    if y < 0 { format!("-{:06}", -y) } else { format!("{y:04}") }
}

fn iso(t: f64) -> String {
    let p = date_parts(t);
    let y = if (0..10_000).contains(&p[0]) { year(p[0]) } else { format!("{}{:06}", if p[0] < 0 { '-' } else { '+' }, p[0].abs()) };
    format!("{y}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", p[1] + 1, p[2], p[3], p[4], p[5], p[6])
}

/// The date half, the time half, or both of `toString`.
fn date_string(t: f64, tz: i32, date: bool, time: bool) -> String {
    if t.is_nan() {
        return String::from("Invalid Date");
    }
    let p = date_parts(t + tz as f64 * 60_000.0);
    let mut s = String::new();
    if date {
        s = format!("{} {} {:02} {}", DAYS[p[7] as usize], MONTHS[p[1] as usize], p[2], year(p[0]));
    }
    if date && time {
        s.push(' ');
    }
    if time {
        let (sign, m) = (if tz < 0 { '-' } else { '+' }, tz.abs());
        let zone = match tz {
            0 => String::from("Coordinated Universal Time"),
            420 => String::from("Indochina Time"),
            _ => format!("GMT{sign}{:02}:{:02}", m / 60, m % 60),
        };
        s.push_str(&format!("{:02}:{:02}:{:02} GMT{sign}{:02}{:02} ({zone})", p[3], p[4], p[5], m / 60, m % 60));
    }
    s
}

/// Numbers of the arguments as parts of a time, years 0 to 99 being 19xx.
fn parts_arg(it: &mut Interp, a: &[Value]) -> R<f64> {
    let mut p = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, x) in a.iter().take(7).enumerate() {
        p[i] = it.to_number(x)?;
    }
    if (0.0..100.0).contains(&trunc(p[0])) {
        p[0] = trunc(p[0]) + 1900.0;
    }
    Ok(make_time(&p))
}

pub fn install(it: &mut Interp) {
    let dp = it.protos.date;
    let c = it.class(
        "Date",
        7,
        |it, _, a, nc| {
            let tz = it.tz_minutes as f64;
            if !nc.is_new {
                return Ok(Value::str(&date_string(it.now_ms, it.tz_minutes, true, true)));
            }
            let t = match a.as_slice() {
                [] => it.now_ms,
                [Value::Obj(o)] if matches!(it.obj(*o).kind, Kind::Date(_)) => this_time(it, &a[0])?,
                [v] => match it.to_primitive(v, "default")? {
                    Value::Str(s) => parse_date(&s, tz),
                    v => it.to_number(&v)?,
                },
                _ => parts_arg(it, &a)? - tz * 60_000.0,
            };
            it.instance(nc, Kind::Date(clip(t)), it.protos.date)
        },
        dp,
    );
    it.method(c, "now", 0, |it, _, _, _| Ok(Value::Num(trunc(it.now_ms))));
    it.method(c, "parse", 1, |it, _, mut a, _| {
        let s = it.to_string(&arg(&mut a, 0))?;
        Ok(Value::Num(parse_date(&s, it.tz_minutes as f64)))
    });
    it.method(c, "UTC", 7, |it, _, a, _| Ok(Value::Num(clip(parts_arg(it, &a)?))));
    for n in ["getTime", "valueOf"] {
        it.method(dp, n, 0, |it, this, _, _| Ok(Value::Num(this_time(it, &this)?)));
    }
    // The data of these: which part, plus 16 for UTC.
    let get: NativeFn = |it, this, _, nc| {
        let t = this_time(it, &this)?;
        let i = if let Value::Num(i) = nc.data { i as usize } else { 0 };
        let tz = if i & 16 == 0 { it.tz_minutes as f64 } else { 0.0 };
        Ok(Value::Num(if t.is_nan() { t } else { date_parts(t + tz * 60_000.0)[i & 7] as f64 }))
    };
    let set: NativeFn = |it, this, a, nc| {
        let t = this_time(it, &this)?;
        let i = if let Value::Num(i) = nc.data { i as usize } else { 0 };
        let tz = if i & 16 == 0 { it.tz_minutes as f64 * 60_000.0 } else { 0.0 };
        let i = i & 7;
        // The year of an invalid date may be set; it starts from 1970-01-01.
        let known = if t.is_nan() && i == 0 { 0.0 } else { t + tz };
        let mut p = [0.0; 7];
        if !known.is_nan() {
            let d = date_parts(known);
            (0..7).for_each(|k| p[k] = d[k] as f64);
        }
        // Following arguments set the smaller parts of the date or the time.
        let last = if i < 3 { 3 } else { 7 };
        if a.is_empty() {
            p[i] = f64::NAN;
        }
        for (k, x) in a.iter().enumerate().take(last - i) {
            p[i + k] = it.to_number(x)?;
        }
        let r = if known.is_nan() { f64::NAN } else { clip(make_time(&p) - tz) };
        if let Value::Obj(o) = this {
            it.obj_mut(o).kind = Kind::Date(r);
        }
        Ok(Value::Num(r))
    };
    for (i, n) in ["FullYear", "Month", "Date", "Hours", "Minutes", "Seconds", "Milliseconds", "Day"].iter().enumerate() {
        for (utc, bit) in [("", 0), ("UTC", 16)] {
            for (verb, f) in [("get", get), ("set", set)] {
                if verb == "set" && i == 7 {
                    continue;
                }
                let name = format!("{verb}{utc}{n}");
                if let Ok(f) = it.native(&name, (verb == "set") as usize, f, Value::Num((i + bit) as f64)) {
                    it.define(dp, &name, Value::Obj(f));
                }
            }
        }
    }
    it.method(dp, "getYear", 0, |it, this, _, _| {
        let t = this_time(it, &this)?;
        Ok(Value::Num(if t.is_nan() { t } else { date_parts(t + it.tz_minutes as f64 * 60_000.0)[0] as f64 - 1900.0 }))
    });
    it.method(dp, "setTime", 1, |it, this, mut a, _| {
        this_time(it, &this)?;
        let t = clip(it.to_number(&arg(&mut a, 0))?);
        if let Value::Obj(o) = this {
            it.obj_mut(o).kind = Kind::Date(t);
        }
        Ok(Value::Num(t))
    });
    it.method(dp, "getTimezoneOffset", 0, |it, this, _, _| {
        let t = this_time(it, &this)?;
        Ok(Value::Num(if t.is_nan() { t } else { 0.0 - it.tz_minutes as f64 }))
    });
    it.method(dp, "toISOString", 0, |it, this, _, _| {
        let t = this_time(it, &this)?;
        if t.is_nan() { Err(it.range_error("invalid time value")) } else { Ok(Value::str(&iso(t))) }
    });
    it.method(dp, "toJSON", 1, |it, this, _, _| {
        if let Value::Num(n) = it.to_primitive(&this, "number")?
            && !n.is_finite()
        {
            return Ok(Value::Null);
        }
        let f = it.get(&this, "toISOString")?;
        it.call(&f, this, Vec::new())
    });
    it.method(dp, "toString", 0, |it, this, _, _| Ok(Value::str(&date_string(this_time(it, &this)?, it.tz_minutes, true, true))));
    it.method(dp, "toDateString", 0, |it, this, _, _| Ok(Value::str(&date_string(this_time(it, &this)?, it.tz_minutes, true, false))));
    it.method(dp, "toTimeString", 0, |it, this, _, _| Ok(Value::str(&date_string(this_time(it, &this)?, it.tz_minutes, false, true))));
    for n in ["toUTCString", "toGMTString"] {
        it.method(dp, n, 0, |it, this, _, _| {
            let t = this_time(it, &this)?;
            if t.is_nan() {
                return Ok(Value::str("Invalid Date"));
            }
            let p = date_parts(t);
            let (d, m) = (DAYS[p[7] as usize], MONTHS[p[1] as usize]);
            Ok(Value::str(&format!("{d}, {:02} {m} {} {:02}:{:02}:{:02} GMT", p[2], year(p[0]), p[3], p[4], p[5])))
        });
    }
    let prim: NativeFn = |it, this, mut a, _| {
        let Value::Obj(o) = this else { return Err(it.type_error("this is not an object")) };
        let hint = it.to_string(&arg(&mut a, 0))?;
        let names = match hint.as_str() {
            "string" | "default" => ["toString", "valueOf"],
            "number" => ["valueOf", "toString"],
            _ => return Err(it.type_error("invalid hint")),
        };
        for n in names {
            let f = it.get(&Value::Obj(o), n)?;
            if it.is_callable(&f) {
                let v = it.call(&f, Value::Obj(o), Vec::new())?;
                if !matches!(v, Value::Obj(_)) {
                    return Ok(v);
                }
            }
        }
        Err(it.type_error("cannot convert object to primitive value"))
    };
    if let Ok(f) = it.native("[Symbol.toPrimitive]", 1, prim, undef()) {
        it.obj_mut(dp).props.set(PropKey::sym(sym::TO_PRIMITIVE), Value::Obj(f), CONF);
    }
}
