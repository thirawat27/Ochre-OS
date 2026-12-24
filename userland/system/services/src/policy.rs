//! When a service that ended is started again.

use crate::file::Restart;
use std::time::Duration;

/// One that ran for a shorter time ended quickly.
const QUICK: Duration = Duration::from_secs(10);
/// After so many quick ends in a row it is given up.
pub const MOST_QUICK: u32 = 5;
const FIRST_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// It is done.
    Stay,
    Again(Duration),
    GiveUp,
}

/// Counts the quick ends of a service.
#[derive(Clone, Copy, Debug, Default)]
pub struct Policy {
    quick: u32,
}

impl Policy {
    /// It ended with `code` after it ran for so long.
    pub fn ended(&mut self, restart: Restart, code: i32, ran: Duration) -> Next {
        if restart == Restart::Never || (restart == Restart::OnFailure && code == 0) {
            return Next::Stay;
        }
        if ran >= QUICK {
            self.quick = 0;
            return Next::Again(FIRST_WAIT);
        }
        self.quick += 1;
        if self.quick >= MOST_QUICK {
            return Next::GiveUp;
        }
        // 1, 2, 4 and 8 seconds.
        Next::Again(FIRST_WAIT * (1 << (self.quick - 1)))
    }
}

/// What the end of a program means.
pub fn why(code: i32) -> String {
    match code {
        0 => "it is done".into(),
        ..=-100 => format!("it crashed: {}", abi::fault::name(-(code + 100))),
        -99..=-1 => format!("it was ended by {}", abi::sig::name(code.unsigned_abs())),
        _ => format!("it failed with {code}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(5);

    #[test]
    fn waits_grow_until_it_is_given_up() {
        let mut p = Policy::default();
        for seconds in [1, 2, 4, 8] {
            assert_eq!(p.ended(Restart::OnFailure, -101, SHORT), Next::Again(Duration::from_secs(seconds)));
        }
        assert_eq!(p.ended(Restart::OnFailure, 1, SHORT), Next::GiveUp);
    }

    #[test]
    fn a_long_run_forgets_the_crashes() {
        let mut p = Policy::default();
        for _ in 0..3 {
            p.ended(Restart::Always, 1, SHORT);
        }
        assert_eq!(p.ended(Restart::Always, 1, QUICK), Next::Again(FIRST_WAIT));
        assert_eq!(p.ended(Restart::Always, 1, SHORT), Next::Again(FIRST_WAIT));
        assert_eq!(p.ended(Restart::Always, 1, SHORT), Next::Again(FIRST_WAIT * 2));
    }

    #[test]
    fn what_the_file_wants() {
        let mut p = Policy::default();
        assert_eq!(p.ended(Restart::Never, -101, SHORT), Next::Stay);
        assert_eq!(p.ended(Restart::OnFailure, 0, SHORT), Next::Stay);
        assert_eq!(p.ended(Restart::Always, 0, SHORT), Next::Again(FIRST_WAIT));
        // Even one that says it is fine is given up if it never stays.
        for _ in 0..3 {
            p.ended(Restart::Always, 0, SHORT);
        }
        assert_eq!(p.ended(Restart::Always, 0, SHORT), Next::GiveUp);
    }

    #[test]
    fn ends_have_words() {
        assert_eq!(why(3), "it failed with 3");
        assert!(why(-9).contains("KILL") && why(-101).starts_with("it crashed"));
        // Whatever a program may end with.
        for code in [i32::MIN, i32::MAX, -100, -99, -1] {
            assert!(!why(code).is_empty());
        }
    }
}
