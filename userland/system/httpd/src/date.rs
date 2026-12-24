//! The dates of HTTP: `Sun, 06 Nov 1994 08:49:37 GMT`.

const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// `t` in seconds since 1970.
pub fn show(t: u64) -> String {
    let (y, mo, d, h, mi, s) = rt::time::civil(t);
    format!("{}, {d:02} {} {y:04} {h:02}:{mi:02}:{s:02} GMT", DAYS[(t / 86400 % 7) as usize], MONTHS[mo as usize - 1])
}

/// Only this one form, which every client has written for decades.
pub fn read(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() != 29 || !s.is_ascii() {
        return None;
    }
    let number = |from: usize, to: usize| b[from..to].iter().all(u8::is_ascii_digit).then(|| s[from..to].parse::<u64>().ok()).flatten();
    let (d, y) = (number(5, 7)?, number(12, 16)?);
    let mo = MONTHS.iter().position(|m| *m == &s[8..11])? as u64 + 1;
    let (h, mi, sec) = (number(17, 19)?, number(20, 22)?, number(23, 25)?);
    if y < 1970 || d == 0 || d > 31 || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    // Days since 1970, with years that begin in March, so that the odd day is at their end.
    let (y, m) = if mo > 2 { (y, mo - 3) } else { (y - 1, mo + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1 - 719_468;
    let t = days * 86400 + h * 3600 + mi * 60 + sec;
    // The marks between the numbers and the day of the week, unless a second was added to a minute.
    (sec == 60 || show(t) == s).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        assert_eq!(show(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(show(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        for t in (0..4_200_000_000).step_by(86_399 * 37) {
            assert_eq!(read(&show(t)), Some(t));
        }
        assert_eq!(read(&show(951_782_400)), Some(951_782_400)); // 29 February 2000
    }

    #[test]
    fn what_is_no_date() {
        for bad in [
            "",
            "yesterday",
            "Sun, 06 Nov 1994 08:49:37 CET",
            "Mon, 06 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 25:49:37 GMT",
            "Fri, 31 Feb 2020 00:00:00 GMT",
            "Sun, 00 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 0000 08:49:37 GMT",
            "Sun, +6 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 GM\u{e9}",
        ] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }
}
