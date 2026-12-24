//! Amounts of money: whole numbers of hundredths, so that nothing is ever rounded.

/// Hundredths of the currency, such as satang.
pub type Money = i64;

/// The largest amount of one entry: a hundred thousand millions.
pub const MOST: Money = 10_000_000_000_000;

/// Code and sign of the currencies to choose from. All of them have a hundred parts.
pub const CURRENCIES: [(&str, &str); 6] = [("THB", "฿"), ("USD", "$"), ("EUR", "€"), ("GBP", "£"), ("CNY", "¥"), ("INR", "₹")];

/// Whether a letter may be typed into a field for an amount.
pub fn is_part(c: char) -> bool {
    c.is_ascii_digit() || ('๐'..='๙').contains(&c) || matches!(c, '.' | ',' | '-')
}

/// "1,234.5" as hundredths. Nothing for what is no amount, has more than two digits after the
/// point, or is too large.
pub fn parse(s: &str) -> Option<Money> {
    let digit = |c: char| if ('๐'..='๙').contains(&c) { char::from(b'0' + (c as u32 - '๐' as u32) as u8) } else { c };
    let s: String = s.trim().chars().map(digit).collect();
    let (minus, s) = s.strip_prefix('-').map_or((false, s.as_str()), |rest| (true, rest));
    let (whole, part) = s.split_once('.').unwrap_or((s, ""));
    // Commas are only for the eyes, but "1,5" is not fifteen.
    let groups: Vec<&str> = whole.split(',').collect();
    if groups.len() > 1 && (groups[0].is_empty() || groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3)) {
        return None;
    }
    let whole = groups.concat();
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && part.is_empty()) || part.len() > 2 || !digits(&whole) || !digits(part) {
        return None;
    }
    let whole: Money = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let part: Money = format!("{part:0<2}").parse().ok()?;
    let all = whole.checked_mul(100)?.checked_add(part).filter(|m| *m <= MOST)?;
    Some(if minus { -all } else { all })
}

/// "-1234.50", for files.
pub fn plain(m: Money) -> String {
    let all = m.unsigned_abs();
    format!("{}{}.{:02}", if m < 0 { "-" } else { "" }, all / 100, all % 100)
}

/// "-฿1,234.50".
pub fn text(m: Money, sign: &str) -> String {
    let whole = (m.unsigned_abs() / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{}{sign}{grouped}.{:02}", if m < 0 { "-" } else { "" }, m.unsigned_abs() % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_exact() {
        for (s, m) in [
            ("0.1", 10),
            ("0.07", 7),
            ("1,234.50", 123_450),
            ("12", 1200),
            (".5", 50),
            ("5.", 500),
            (" -3.21 ", -321),
            ("๑๒.๕๐", 1250),
            ("1,000,000", 100_000_000),
        ] {
            assert_eq!(parse(s), Some(m), "{s}");
        }
        assert_eq!(parse("100000000000"), Some(MOST));
        // Tenths of which binary fractions would lose a part.
        assert_eq!((0..1000).filter_map(|_| parse("0.1")).sum::<Money>(), 10_000);
    }

    #[test]
    fn what_is_no_amount_is_refused() {
        for s in ["", ".", "-", "1.234", "1,5", "1,2345", ",500", "1..2", "--1", "1-2", "1e5", "+1", "100000000000.01", "99999999999999999999"] {
            assert_eq!(parse(s), None, "{s}");
        }
    }

    #[test]
    fn amounts_are_easy_to_read() {
        assert_eq!([0, 5, 123_456, -100_000_000, 99_999].map(|m| text(m, "฿")), ["฿0.00", "฿0.05", "฿1,234.56", "-฿1,000,000.00", "฿999.99"]);
        for m in [0, 7, -7, 123_450, MOST] {
            assert_eq!((parse(&plain(m)), parse(&text(m, ""))), (Some(m), Some(m)));
        }
    }
}
