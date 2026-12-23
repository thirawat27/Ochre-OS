//! The cards, face down in pairs.

const SHAPE_NAMES: [&str; 6] = ["circle", "square", "ring", "plus", "triangle", "diamond"];
fn face_name(k: usize) -> String {
    format!("{}-{}", ["red", "blue"][k / 6], SHAPE_NAMES[k % 6])
}

pub const SIZES: [(usize, usize); 3] = [(4, 3), (4, 4), (6, 4)];

pub fn deal(cols: usize, rows: usize, mut seed: u64) -> Vec<usize> {
    let pairs = cols * rows / 2;
    let mut v: Vec<usize> = (0..pairs).flat_map(|i| [i, i]).collect();
    for i in (1..v.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        v.swap(i, (seed % (i as u64 + 1)) as usize);
    }
    v
}

pub fn run(args: &[String]) -> i32 {
    if args.first().map(|s| s.as_str()) != Some("--deal") || args.len() != 3 {
        println!("usage: memory --deal 0|1|2 SEED");
        return 2;
    }
    let (Some(size), Some(seed)) = (args[1].parse::<usize>().ok().filter(|&s| s < 3), args[2].parse::<u64>().ok()) else {
        crate::log("refused: the size is 0, 1 or 2 and the seed a number");
        return 1;
    };
    let (c, r) = SIZES[size];
    let d = deal(c, r, seed | 1);
    for row in d.chunks(c) {
        let s: Vec<String> = row.iter().map(|&i| face_name(i)).collect();
        println!("{}", s.join(" "));
    }
    let ok = (0..c * r / 2).all(|i| d.iter().filter(|&&x| x == i).count() == 2);
    crate::log(&format!("dealt {}x{}: every symbol twice: {ok}", c, r));
    0
}

/// A game: which cards are up, and which pairs are found.
pub struct Game {
    pub size: usize,
    pub cards: Vec<usize>,
    pub found: Vec<bool>,
    /// One or two cards that are up and not found.
    pub up: Vec<usize>,
    pub turns: u32,
}

impl Game {
    pub fn new(size: usize, seed: u64) -> Self {
        let cards = deal(SIZES[size].0, SIZES[size].1, seed | 1);
        Self { size, found: vec![false; cards.len()], cards, up: Vec::new(), turns: 0 }
    }

    /// Turns a card up. Two that do not match go down first. Returns whether it is up now.
    pub fn turn(&mut self, i: usize) -> bool {
        if self.up.len() == 2 {
            self.up.clear();
        }
        if self.found[i] || self.up.contains(&i) {
            return false;
        }
        self.up.push(i);
        if let [a, b] = self.up[..] {
            self.turns += 1;
            if self.cards[a] == self.cards[b] {
                (self.found[a], self.found[b]) = (true, true);
                self.up.clear();
            }
        }
        true
    }

    pub fn pairs(&self) -> usize {
        self.found.iter().filter(|f| **f).count() / 2
    }

    pub fn is_over(&self) -> bool {
        self.found.iter().all(|f| *f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_stay_and_others_go_down() {
        let mut g = Game::new(0, 9);
        let mate = (1..12).find(|&i| g.cards[i] == g.cards[0]).expect("a pair");
        let wrong = (1..12).find(|&i| i != mate).expect("another card");
        assert!(g.turn(0) && !g.turn(0) && g.turn(wrong));
        assert_eq!((g.up.len(), g.turns), (2, 1));
        assert!(g.turn(0) && g.turn(mate));
        assert_eq!((g.up.len(), g.turns, g.pairs()), (0, 2, 1));
        assert!(!g.turn(mate));
    }

    #[test]
    fn every_size_has_pairs() {
        for (size, (w, h)) in SIZES.into_iter().enumerate() {
            let g = Game::new(size, 77);
            assert!((0..w * h / 2).all(|k| g.cards.iter().filter(|c| **c == k).count() == 2));
        }
    }
}
