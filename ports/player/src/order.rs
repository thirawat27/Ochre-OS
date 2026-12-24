//! What plays after a song.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// What comes `by` places after `now`, in an order of `len` files. `ended`: nobody asked for it,
/// the file came to its end.
pub fn following(now: usize, by: isize, len: usize, repeat: Repeat, ended: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if ended && repeat == Repeat::One {
        return Some(now);
    }
    let next = now as isize + by;
    let is_there = (0..len as isize).contains(&next);
    (is_there || !ended || repeat == Repeat::All).then(|| next.rem_euclid(len as isize) as usize)
}

/// The numbers below `len`, mixed, with `first` in front.
pub fn mixed(len: usize, first: usize, mut seed: u64) -> Vec<usize> {
    let mut all: Vec<usize> = (0..len).filter(|i| *i != first).collect();
    seed |= 1;
    for i in (1..all.len()).rev() {
        // Xorshift is random enough for music.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        all.swap(i, (seed % (i as u64 + 1)) as usize);
    }
    if first < len {
        all.insert(0, first);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_ends_unless_it_repeats() {
        assert_eq!(following(1, 1, 3, Repeat::Off, true), Some(2));
        assert_eq!(following(2, 1, 3, Repeat::Off, true), None);
        assert_eq!(following(2, 1, 3, Repeat::All, true), Some(0));
        assert_eq!(following(2, 1, 3, Repeat::One, true), Some(2));
        assert_eq!(
            [following(2, 1, 3, Repeat::Off, false), following(0, -1, 3, Repeat::One, false), following(0, 1, 0, Repeat::All, true)],
            [Some(0), Some(2), None]
        );
    }

    #[test]
    fn mixing_loses_nothing() {
        let m = mixed(20, 7, 12345);
        assert_eq!(m[0], 7);
        assert_ne!(m, (0..20).collect::<Vec<_>>());
        let mut s = m;
        s.sort_unstable();
        assert_eq!(s, (0..20).collect::<Vec<_>>());
        assert!(mixed(0, 0, 0).is_empty());
    }
}
