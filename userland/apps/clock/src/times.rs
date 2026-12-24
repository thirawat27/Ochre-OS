//! Reads and writes times, and knows when the next alarm is due.

/// Seconds of a day.
pub const DAY: u64 = 86400;
/// The longest timer.
pub const LONGEST: u64 = 99 * 3600;
const MOST_ALARMS: usize = 50;

fn digits(s: &str) -> Option<u64> {
    ((1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// "HH:MM" (also "H:MM") to minutes after midnight.
pub fn parse_hm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (hour, minute) = (digits(h)?, digits(m).filter(|_| m.len() == 2)?);
    (hour < 24 && minute < 60).then_some((hour * 60 + minute) as u32)
}

/// "SS", "MM:SS" or "HH:MM:SS" to seconds.
pub fn parse_duration(s: &str) -> Option<u64> {
    let v: Vec<u64> = s.trim().split(':').map(digits).collect::<Option<_>>()?;
    if v.len() > 3 || v[1..].iter().any(|n| *n >= 60) {
        return None;
    }
    Some(v.iter().fold(0, |a, x| a * 60 + x)).filter(|s| (1..=LONGEST).contains(s))
}

/// A time in milliseconds as "MM:SS" or "H:MM:SS".
pub fn hms(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

/// The same with hundredths.
pub fn fine(ms: u64) -> String {
    format!("{}.{:02}", hms(ms), ms / 10 % 100)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alarm {
    /// Minutes after midnight.
    pub at: u32,
    pub on: bool,
}

impl Alarm {
    pub fn text(self) -> String {
        format!("{:02}:{:02}", self.at / 60, self.at % 60)
    }
}

/// Alarms from their file: "07:00,08:30-", where the line is for those that are off.
pub fn read_alarms(s: &str) -> Vec<Alarm> {
    let one = |a: &str| parse_hm(a.trim_end_matches('-')).map(|at| Alarm { at, on: !a.ends_with('-') });
    let mut all: Vec<Alarm> = s.trim().split(',').filter_map(one).take(MOST_ALARMS).collect();
    tidy(&mut all);
    all
}

pub fn write_alarms(all: &[Alarm]) -> String {
    all.iter().map(|a| a.text() + if a.on { "" } else { "-" }).collect::<Vec<_>>().join(",")
}

fn tidy(all: &mut Vec<Alarm>) {
    all.sort_by_key(|a| (a.at, !a.on));
    all.dedup_by_key(|a| a.at);
}

/// Adds an alarm, or turns it on again. Returns whether there was room.
pub fn add_alarm(all: &mut Vec<Alarm>, at: u32) -> bool {
    if all.len() >= MOST_ALARMS && !all.iter().any(|a| a.at == at) {
        return false;
    }
    all.push(Alarm { at, on: true });
    tidy(all);
    true
}

/// The alarms that became due after `from`, up to and with `to`, in seconds of local time.
pub fn due(all: &[Alarm], from: u64, to: u64) -> Option<Alarm> {
    // After a long sleep, or when the clock was set, only what is new counts.
    let from = from.max(to.saturating_sub(120));
    all.iter().copied().find(|a| a.on && next(*a, from) <= to)
}

/// When an alarm rings the next time after `now`.
pub fn next(a: Alarm, now: u64) -> u64 {
    let today = now / DAY * DAY + u64::from(a.at) * 60;
    if today > now { today } else { today + DAY }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_have_to_be_real() {
        assert_eq!((parse_hm("07:30"), parse_hm("7:05"), parse_hm(" 23:59 ")), (Some(450), Some(425), Some(1439)));
        for bad in ["25:61", "24:00", "7", "7:5", "", ":", "+1:00", "007:00", "๗:๐๐"] {
            assert_eq!(parse_hm(bad), None, "{bad}");
        }
    }

    #[test]
    fn durations() {
        assert_eq!(
            (parse_duration("2"), parse_duration("05:00"), parse_duration("1:00:01"), parse_duration("90:00")),
            (Some(2), Some(300), Some(3601), Some(5400))
        );
        for bad in ["0", "", "1:60", "1:2:3:4", "100", "99:00:01", "-1", "1:"] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
        assert_eq!((hms(61_999), hms(3_600_000), fine(1_239)), ("01:01".into(), "1:00:00".into(), "00:01.23".into()));
    }

    #[test]
    fn alarms_come_back_from_the_file() {
        let all = read_alarms("08:30-,07:00,junk,07:00-,99:99");
        assert_eq!(write_alarms(&all), "07:00,08:30-");
        let mut all = all;
        assert!(add_alarm(&mut all, 510));
        assert_eq!(write_alarms(&all), "07:00,08:30");
        assert!(read_alarms("").is_empty());
    }

    #[test]
    fn an_alarm_rings_once() {
        let all = [Alarm { at: 420, on: true }, Alarm { at: 421, on: false }];
        let seven = 10 * DAY + 420 * 60;
        assert_eq!(due(&all, seven - 1, seven), Some(all[0]));
        assert_eq!(due(&all, seven, seven + 90), None);
        // The computer slept over it.
        assert_eq!(due(&all, seven - 5000, seven + 5000), None);
        assert_eq!(next(all[0], seven), seven + DAY);
        // At midnight.
        assert_eq!(due(&[Alarm { at: 0, on: true }], 11 * DAY - 1, 11 * DAY), Some(Alarm { at: 0, on: true }));
    }
}
