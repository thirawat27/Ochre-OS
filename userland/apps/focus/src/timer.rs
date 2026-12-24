//! Blocks of work with breaks between them.

use alovira::tr;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Focus,
    Short,
    Long,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Focus => tr("Focus"),
            Phase::Short => tr("Short break"),
            Phase::Long => tr("Long break"),
        }
    }
}

/// The phase after `p`, given how many focus blocks were finished.
pub fn next(p: Phase, finished: u32) -> Phase {
    match p {
        Phase::Focus if finished.is_multiple_of(4) => Phase::Long,
        Phase::Focus => Phase::Short,
        _ => Phase::Focus,
    }
}

pub fn mmss(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    format!("{:02}:{:02}", s / 60, s % 60)
}

pub fn run(args: &[String]) -> i32 {
    match (args.first().map(|s| s.as_str()), args.get(1).and_then(|s| s.parse::<u32>().ok())) {
        (Some("--plan"), Some(n)) if (1..=50).contains(&n) => {
            let (mut p, mut done) = (Phase::Focus, 0);
            let mut parts = Vec::new();
            while done < n {
                let mins = match p {
                    Phase::Focus => 25,
                    Phase::Short => 5,
                    Phase::Long => 15,
                };
                parts.push(format!("{mins}"));
                if p == Phase::Focus {
                    done += 1;
                }
                p = next(p, done);
            }
            crate::log(&format!("plan for {n} blocks: {}", parts.join(" ")));
            0
        }
        (Some("--run"), Some(s)) if (1..=3600).contains(&s) => {
            let end = rt::time::uptime_ms() + s as u64 * 1000;
            crate::log(&format!("counting down {s} s"));
            while rt::time::uptime_ms() < end {
                rt::time::sleep_ms((end - rt::time::uptime_ms()).min(200));
            }
            crate::log("time is up");
            0
        }
        _ => {
            crate::log("refused: use --plan 1-50 or --run 1-3600");
            println!("usage: focus [--plan BLOCKS | --run SECONDS]");
            2
        }
    }
}

/// The timer. It goes by the clock, so it is right even when nobody draws it.
pub struct Timer {
    pub phase: Phase,
    /// Blocks of work that are done.
    pub finished: u32,
    /// Length of the phase, and what was left when it stopped last.
    pub total: u64,
    left: u64,
    since: Option<u64>,
    /// Minutes of focus, of a short break and of a long one.
    pub minutes: [i32; 3],
}

impl Timer {
    pub fn new() -> Self {
        let mut t = Self { phase: Phase::Focus, finished: 0, total: 0, left: 0, since: None, minutes: [25, 5, 15] };
        t.set(Phase::Focus, 0);
        t
    }

    pub fn left(&self, now: u64) -> u64 {
        self.left.saturating_sub(self.since.map_or(0, |s| now.saturating_sub(s)))
    }

    pub fn is_running(&self) -> bool {
        self.since.is_some()
    }

    pub fn set(&mut self, p: Phase, now: u64) {
        self.phase = p;
        self.total = self.minutes[p as usize].max(1) as u64 * 60_000;
        self.left = self.total;
        self.since = self.since.map(|_| now);
    }

    pub fn advance(&mut self, now: u64) {
        self.finished += u32::from(self.phase == Phase::Focus);
        self.set(next(self.phase, self.finished), now);
    }

    pub fn toggle(&mut self, now: u64) {
        self.left = self.left(now);
        self.since = if self.since.is_some() { None } else { Some(now) };
    }

    pub fn reset(&mut self, now: u64) {
        (self.since, self.finished) = (None, 0);
        self.set(Phase::Focus, now);
    }

    /// Other lengths count at once while the phase has not begun.
    pub fn lengths_changed(&mut self, now: u64) {
        if self.since.is_none() && self.left == self.total {
            self.set(self.phase, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fourth_break_is_long() {
        let mut t = Timer::new();
        let mut seen = Vec::new();
        for _ in 0..9 {
            seen.push(t.total / 60_000);
            t.advance(0);
        }
        assert_eq!(seen, [25, 5, 25, 5, 25, 5, 25, 15, 25]);
    }

    #[test]
    fn a_pause_keeps_what_is_left() {
        let mut t = Timer::new();
        t.toggle(1000);
        assert_eq!(mmss(t.left(61_000)), "24:00");
        t.toggle(61_000);
        assert_eq!((mmss(t.left(900_000)), t.is_running()), ("24:00".into(), false));
        t.minutes[0] = 50;
        t.lengths_changed(0);
        assert_eq!(mmss(t.left(0)), "24:00", "a phase that began keeps its length");
        t.reset(0);
        assert_eq!(mmss(t.left(0)), "50:00");
    }
}
