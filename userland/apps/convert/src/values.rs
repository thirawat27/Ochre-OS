//! Numbers in other bases, and the seconds since 1970 as a date.

/// The bases that numbers are shown in.
pub const BASES: [(u32, &str); 4] = [(10, "Decimal"), (16, "Hexadecimal"), (2, "Binary"), (8, "Octal")];

/// Reads a whole number in a base. Spaces and `_` may stand between digits, and `0x`, `0b` or `0o`
/// before them.
pub fn number(text: &str, base: u32) -> Option<i128> {
    let t: String = text.chars().filter(|c| !c.is_whitespace() && !matches!(c, '_' | ',')).collect::<String>().to_ascii_lowercase();
    let (minus, t) = t.strip_prefix('-').map_or((false, &*t), |t| (true, t));
    let sign = match base {
        16 => "0x",
        2 => "0b",
        8 => "0o",
        _ => "",
    };
    let t = t.strip_prefix(sign).unwrap_or(t);
    // A second sign is none that belongs there.
    let n = Some(t).filter(|t| !t.starts_with(['+', '-'])).and_then(|t| i128::from_str_radix(t, base).ok())?;
    Some(if minus { -n } else { n })
}

/// Writes a number in a base, with its digits in groups so that long ones can be read.
pub fn digits(n: i128, base: u32) -> String {
    let mut rest = n.unsigned_abs();
    let (group, between) = match base {
        2 | 16 => (4, ' '),
        _ => (3, ' '),
    };
    let mut out = Vec::new();
    loop {
        if out.len() % (group + 1) == group {
            out.push(between);
        }
        out.extend(char::from_digit((rest % u128::from(base)) as u32, base).map(|c| c.to_ascii_uppercase()));
        rest /= u128::from(base);
        if rest == 0 {
            break;
        }
    }
    if n < 0 {
        out.push('-');
    }
    out.iter().rev().collect()
}

/// The first second of the year 10000.
pub const END: u64 = 253_402_300_800;

/// Reads seconds since 1970, or milliseconds if there are so many that seconds make no sense.
/// Returns the seconds, and whether they were milliseconds.
pub fn seconds(text: &str) -> Option<(u64, bool)> {
    let n: u64 = text.trim().parse().ok()?;
    if n < 100_000_000_000 { Some((n, false)) } else { Some((n / 1000, true)).filter(|n| n.0 < END) }
}

/// Days from 1970 to a day of the calendar.
fn days(y: i64, m: i64, d: i64) -> i64 {
    // Years begin in March, so that the day more of leap years comes last.
    let y = if m <= 2 { y - 1 } else { y };
    let (era, month) = (y.div_euclid(400), (m + 9) % 12);
    let of_era = y.rem_euclid(400);
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + (153 * month + 2) / 5 + d - 1 - 719_468
}

/// Reads "2026-12-24 07:30:00", also without the seconds or the time, as seconds since 1970 at the
/// same place.
pub fn date(text: &str) -> Option<u64> {
    let text = text.trim().replace('T', " ");
    let (day, time) = text.split_once(' ').unwrap_or((&text, "0:0"));
    let parts = |t: &str, by: char| t.trim().split(by).map(|p| p.parse::<u32>().ok().filter(|_| p.len() <= 4).map(i64::from)).collect::<Option<Vec<i64>>>();
    let (day, time) = (parts(day, '-')?, parts(time, ':')?);
    let ([y, m, d], [h, min, sec @ ..]) = (&day[..], &time[..]) else { return None };
    let sec = match sec {
        [] => 0,
        [s] => *s,
        _ => return None,
    };
    let good = (1970..10_000).contains(y) && (1..=12).contains(m) && (0..24).contains(h) && (0..60).contains(min) && (0..60).contains(&sec);
    let next = if *m == 12 { days(y + 1, 1, 1) } else { days(*y, m + 1, 1) };
    let first = days(*y, *m, 1);
    (good && (1..=next - first).contains(d)).then(|| ((first + d - 1) * 86400 + h * 3600 + min * 60 + sec) as u64)
}

/// A date and a time as [`date`] reads them.
pub fn written(secs: u64) -> String {
    let (y, m, d, h, min, s) = rt::time::civil(secs);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_through_all_bases() {
        for n in [0, 1, -1, 255, 1_000_000, -65536, i128::MAX, -i128::MAX] {
            assert!(BASES.iter().all(|(b, _)| number(&digits(n, *b), *b) == Some(n)), "{n}");
        }
        assert_eq!((digits(255, 16), digits(1023, 2), digits(1_234_567, 10)), ("FF".into(), "11 1111 1111".into(), "1 234 567".into()));
        assert_eq!((number("0xFF", 16), number("-0b1_01", 2), number("1,000", 10), number("0o17", 8)), (Some(255), Some(-5), Some(1000), Some(15)));
        for (t, base) in [("", 10), ("-", 10), ("--5", 10), ("+5", 10), ("12", 2), ("0x5", 10), ("9", 8), ("99999999999999999999999999999999999999999", 10)] {
            assert_eq!(number(t, base), None, "{t}");
        }
        assert_eq!(digits(i128::MIN, 16), "-8000 0000 0000 0000 0000 0000 0000 0000");
    }

    #[test]
    fn dates_and_seconds_are_the_same() {
        for (t, s) in
            [("1970-01-01 00:00:00", 0), ("2000-02-29 12:34:56", 951_827_696), ("2024-12-31 23:59:59", 1_735_689_599), ("9999-12-31 23:59:59", END - 1)]
        {
            assert_eq!((date(t), written(s).as_str()), (Some(s), t));
        }
        assert_eq!((date("2001-09-09T01:46"), date(" 2001-9-9 "), date("2001-9-9 1:46:40")), (Some(999_999_960), Some(999_993_600), Some(1_000_000_000)));
        for t in [
            "",
            "2023-02-29",
            "2023-13-01",
            "2023-00-01",
            "2023-01-00",
            "1969-12-31",
            "2023-01-01 24:00",
            "2023-01-01 1",
            "2023-01-01 1:2:3:4",
            "x-1-1",
            "2023-1",
            "99999-1-1",
        ] {
            assert_eq!(date(t), None, "{t}");
        }
    }

    #[test]
    fn many_seconds_are_milliseconds() {
        assert_eq!(seconds(" 1735689599 "), Some((1_735_689_599, false)));
        assert_eq!(seconds("1735689599123"), Some((1_735_689_599, true)));
        assert_eq!((seconds("-1"), seconds("x"), seconds("99999999999999999")), (None, None, None));
    }
}
