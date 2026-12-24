//! Dates of HTTP and of cookies.

/// Seconds since 1970 of a date in any of the forms servers use, read as loosely as RFC 6265
/// (5.1.1) asks for: the parts may come in any order.
pub(super) fn parse(s: &str) -> Option<u64> {
    const MONTHS: &str = "janfebmaraprmayjunjulaugsepoctnovdec";
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    let apart = |c: char| !(c.is_ascii_alphanumeric() || c == ':');
    for t in s.split(apart).filter(|t| !t.is_empty()).take(16) {
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if time.is_none() && t.contains(':') {
            let mut p = t.splitn(3, ':').map(|p| p.parse::<u64>().ok());
            if let (Some(Some(h)), Some(Some(m)), Some(Some(s))) = (p.next(), p.next(), p.next()) {
                time = Some((h, m, s));
            }
        } else if month.is_none() && digits == 0 && t.len() >= 3 && t.is_ascii() {
            let i = MONTHS.find(&t[..3].to_ascii_lowercase()).filter(|i| i % 3 == 0);
            month = i.map(|i| i as i64 / 3 + 1);
        } else if day.is_none() && matches!(digits, 1 | 2) {
            day = t[..digits].parse::<i64>().ok();
        } else if year.is_none() && matches!(digits, 2..=4) {
            year = t[..digits].parse::<i64>().ok();
        }
    }
    let ((h, min, sec), d, m) = (time?, day?, month?);
    let y = match year? {
        y @ 70..=99 => y + 1900,
        y @ 0..=69 => y + 2000,
        y => y,
    };
    if !(1..=31).contains(&d) || y < 1601 || h > 23 || min > 59 || sec > 60 {
        return None;
    }
    // Days since 1970 (the other way round of `time::civil`).
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let (era, of_era) = (y.div_euclid(400), y.rem_euclid(400));
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + (153 * m + 2) / 5 + d - 1 - 719_468;
    // Before 1970 is as long over as 1970.
    Some(u64::try_from(days).map_or(0, |d| d * 86_400 + h * 3600 + min * 60 + sec))
}
