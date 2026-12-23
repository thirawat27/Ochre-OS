//! `cal`

use crate::tool::{Ended, Options, Out, Stop, misuse, run, width_of};

const CAL: &str = "cal [-13y] [[month] year]
Shows a month, or a whole year. Weeks begin on Monday, and today stands out.
  -1 one month (if nothing is said)   -3 the months before and after as well   -y the whole year
  A month is a number or an English name: cal 2 2026, cal feb 2026
  Where years are of the Buddhist era (Thai, see Settings), one from 2300 on is a year of that era.";

type Day = (i32, u32, u32);

/// How it is written.
#[derive(Debug, Clone, Copy)]
struct Look {
    thai: bool,
    buddhist: bool,
    today: Day,
    color: bool,
}

pub fn cal() {
    run("cal", CAL, "13y", |o, out| {
        let (y, m, d, ..) = rt::time::civil(rt::time::local_secs());
        let thai = rt::config_get(abi::config::LANGUAGE) == 1;
        let buddhist = thai && rt::config_get(abi::config::ERA_CE) != 1;
        cal_with(&o, Look { thai, buddhist, today: (y, m, d), color: rt::pty::is_terminal(1) }, out)
    });
}

fn read_month(s: &str) -> Result<u32, Stop> {
    let name = s.to_lowercase();
    let named = MONTHS.iter().position(|m| name.len() >= 3 && m.to_lowercase().starts_with(&name)).map(|i| i as u32 + 1);
    named.or_else(|| s.parse().ok().filter(|m| (1..=12).contains(m))).map_or_else(|| misuse(format!("'{s}' is no month")), Ok)
}

fn cal_with(o: &Options, look: Look, out: Out) -> Ended {
    let year = |s: &str| {
        let y = s.parse::<i32>().ok().map(|y| if look.buddhist && y >= 2300 { y - 543 } else { y });
        y.filter(|y| (1..=9999).contains(y)).map_or_else(|| misuse(format!("'{s}' is no year from 1 to 9999")), Ok)
    };
    let (y, m, whole) = match &o.rest[..] {
        [] => (look.today.0, look.today.1, false),
        [y] => (year(y)?, 1, true),
        [m, y] => (year(y)?, read_month(m)?, false),
        _ => return misuse("a month and a year are enough. Try cal --help"),
    };
    let months: Vec<(i32, u32)> = if whole || o.has('y') {
        (1..=12).map(|m| (y, m)).collect()
    } else if o.has('3') {
        vec![if m == 1 { (y - 1, 12) } else { (y, m - 1) }, (y, m), if m == 12 { (y + 1, 1) } else { (y, m + 1) }]
    } else {
        vec![(y, m)]
    };
    for (i, row) in months.chunks(3).enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        let row: Vec<Vec<String>> = row.iter().map(|(y, m)| month(*y, *m, look)).collect();
        for l in 0..row.iter().map(Vec::len).max().unwrap_or(0) {
            let line: Vec<&str> = row.iter().map(|m| m.get(l).map_or("                    ", String::as_str)).collect();
            writeln!(out, "{}", line.join("   ").trim_end())?;
        }
    }
    Ok(0)
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const THAI_MONTHS: [&str; 12] = ["มกราคม", "กุมภาพันธ์", "มีนาคม", "เมษายน", "พฤษภาคม", "มิถุนายน", "กรกฎาคม", "สิงหาคม", "กันยายน", "ตุลาคม", "พฤศจิกายน", "ธันวาคม"];

/// The lines of a month. Each of them is 20 columns wide.
fn month(y: i32, m: u32, look: Look) -> Vec<String> {
    let name = if look.thai { THAI_MONTHS } else { MONTHS }[m as usize - 1];
    let title = format!("{name} {}", if look.buddhist { y + 543 } else { y });
    let room = 20usize.saturating_sub(title.chars().map(width_of).sum());
    let mut all = vec![format!("{}{title}{}", " ".repeat(room / 2), " ".repeat(room - room / 2))];
    all.push(if look.thai { " จ  อ  พ พฤ  ศ  ส อา" } else { "Mo Tu We Th Fr Sa Su" }.into());
    let mut cells = vec!["  ".to_owned(); weekday(y, m)];
    for d in 1..=length(y, m) {
        cells.push(if look.color && look.today == (y, m, d) { format!("\x1b[7m{d:>2}\x1b[0m") } else { format!("{d:>2}") });
    }
    cells.resize(cells.len().next_multiple_of(7), "  ".into());
    all.extend(cells.chunks(7).map(|w| w.join(" ")));
    all
}

fn length(y: i32, m: u32) -> u32 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The weekday of the first of a month; Monday is 0.
fn weekday(y: i32, m: u32) -> usize {
    // The year is counted from March, so that the 29th of February is its last day.
    let (y, m) = if m < 3 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m as i32 + 2) / 5;
    // The first of March of the year 0 was a Wednesday.
    (days + 2).rem_euclid(7) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::tried;

    const LOOK: Look = Look { thai: false, buddhist: false, today: (2026, 12, 23), color: false };

    fn cal(a: &[&str], look: Look) -> (String, i32) {
        tried(a, "13y", |o, out| cal_with(&o, look, out))
    }

    #[test]
    fn weekdays_are_right() {
        // Saturday, Thursday, Tuesday, Thursday, Sunday
        assert_eq!([(2000, 1), (2024, 2), (2026, 12), (1970, 1), (2023, 10)].map(|(y, m)| weekday(y, m)), [5, 3, 1, 3, 6]);
        assert_eq!([2000, 1900, 2024, 2026].map(|y| length(y, 2)), [29, 28, 29, 28]);
        // Every month begins where the one before it ends.
        for i in 12..12 * 3000 {
            let (y, m) = (i / 12, i as u32 % 12 + 1);
            let next = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            assert_eq!(weekday(next.0, next.1), (weekday(y, m) + length(y, m) as usize) % 7);
        }
    }

    #[test]
    fn a_month_is_shown() {
        let t = cal(&[], LOOK).0;
        assert_eq!(t.lines().take(3).collect::<Vec<_>>(), ["   December 2026", "Mo Tu We Th Fr Sa Su", "    1  2  3  4  5  6"]);
        assert_eq!(t.lines().last().unwrap(), "28 29 30 31");
        assert!(cal(&[], Look { color: true, ..LOOK }).0.contains("\x1b[7m23\x1b[0m"));
        assert_eq!(cal(&["feb", "2026"], LOOK), cal(&["2", "2026"], LOOK));
    }

    #[test]
    fn thai_years() {
        let thai = Look { thai: true, buddhist: true, ..LOOK };
        assert!(cal(&["2", "2569"], thai).0.contains("กุมภาพันธ์ 2569"));
        assert_eq!(cal(&["2", "2569"], thai), cal(&["2", "2026"], thai));
        assert!(cal(&["2", "2026"], Look { buddhist: false, ..thai }).0.contains("กุมภาพันธ์ 2026"));
        for m in 1..=12 {
            assert!(month(2026, m, thai).iter().all(|l| l.chars().map(width_of).sum::<usize>() == 20));
        }
    }

    #[test]
    fn years_and_mistakes() {
        let y = cal(&["2024"], LOOK).0;
        assert!(y.contains("January 2024") && y.contains("December 2024"));
        assert!(cal(&["-3", "1", "2026"], LOOK).0.lines().next().unwrap().contains("December 2025"));
        for bad in [&["0"][..], &["13", "2026"], &["ju", "2026"], &["x"], &["1", "2", "3"], &["10000"], &["", "2026"]] {
            assert_eq!(cal(bad, LOOK).1, 2, "{bad:?}");
        }
    }
}
