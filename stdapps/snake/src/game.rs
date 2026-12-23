//! The rules of snake: a field with walls, food that makes the snake longer and faster.

use std::collections::VecDeque;

use crate::table::Rng;

pub const WIDTH: i32 = 24;
pub const HEIGHT: i32 = 18;

/// Column and row.
pub type Place = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Moved,
    Ate,
    /// It ran into a wall or into itself.
    Died,
    /// There is no room for more food.
    Full,
}

pub struct Game {
    /// From the head to the tail.
    pub body: VecDeque<Place>,
    /// Where the tail was before the last step.
    pub left: Place,
    pub dir: (i32, i32),
    /// Turns that were asked for, one for each of the next steps.
    turns: VecDeque<(i32, i32)>,
    pub food: Place,
    pub score: u64,
    pub over: bool,
    /// Milliseconds per step.
    pub pace: u64,
    rng: Rng,
}

impl Game {
    pub fn new(seed: u64) -> Self {
        let body: VecDeque<Place> = (0..4).map(|i| (8 - i, HEIGHT / 2)).collect();
        let left = (4, HEIGHT / 2);
        let mut g = Self { body, left, dir: (1, 0), turns: VecDeque::new(), food: (0, 0), score: 0, over: false, pace: 120, rng: Rng(seed | 1) };
        g.feed();
        g
    }

    /// Puts food on a free place. Returns whether there is one.
    fn feed(&mut self) -> bool {
        let free: Vec<Place> = (0..WIDTH * HEIGHT).map(|i| (i % WIDTH, i / WIDTH)).filter(|p| !self.body.contains(p)).collect();
        if !free.is_empty() {
            self.food = free[self.rng.below(free.len())];
        }
        !free.is_empty()
    }

    /// Where it goes after the turns that wait.
    pub fn heading(&self) -> (i32, i32) {
        *self.turns.back().unwrap_or(&self.dir)
    }

    pub fn turn(&mut self, d: (i32, i32)) {
        let last = self.heading();
        // Not back into itself, and not more than somebody can plan.
        if last != d && last != (-d.0, -d.1) && self.turns.len() < 3 {
            self.turns.push_back(d);
        }
    }

    pub fn step(&mut self) -> Step {
        self.dir = self.turns.pop_front().unwrap_or(self.dir);
        let head = (self.body[0].0 + self.dir.0, self.body[0].1 + self.dir.1);
        let inside = (0..WIDTH).contains(&head.0) && (0..HEIGHT).contains(&head.1);
        // The tail makes room in the same moment.
        let tail = self.body.back().copied();
        if !inside || (self.body.contains(&head) && Some(head) != tail) {
            self.over = true;
            return Step::Died;
        }
        self.body.push_front(head);
        if head != self.food {
            self.left = self.body.pop_back().unwrap_or(head);
            return Step::Moved;
        }
        self.left = tail.unwrap_or(head);
        self.score += 10;
        self.pace = (self.pace - 3).max(60);
        if self.feed() {
            Step::Ate
        } else {
            self.over = true;
            Step::Full
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_runs_into_the_wall() {
        let mut g = Game::new(1);
        g.food = (0, 0);
        assert!((9..WIDTH).all(|_| g.step() == Step::Moved));
        assert_eq!((g.step(), g.over, g.body.len()), (Step::Died, true, 4));
    }

    #[test]
    fn food_makes_it_longer_and_faster() {
        let mut g = Game::new(1);
        g.food = (9, 9);
        assert_eq!((g.step(), g.body.len(), g.score, g.pace), (Step::Ate, 5, 10, 117));
        assert!(!g.body.contains(&g.food));
        for _ in 0..100 {
            g.food = (g.body[0].0 + 1, g.body[0].1);
            if g.food.0 >= WIDTH {
                break;
            }
            g.step();
        }
        assert!(g.pace >= 60);
    }

    #[test]
    fn turns_wait_for_their_step_and_never_go_back() {
        let mut g = Game::new(1);
        g.food = (0, 0);
        g.turn((-1, 0));
        assert_eq!(g.heading(), (1, 0));
        g.turn((0, -1));
        g.turn((0, 1));
        g.turn((-1, 0));
        g.step();
        g.step();
        assert_eq!((g.body[0], g.dir), ((7, 8), (-1, 0)));
    }

    #[test]
    fn it_may_follow_its_own_tail_but_not_bite_itself() {
        let mut g = Game::new(1);
        g.food = (0, 0);
        g.body = [(5, 5), (5, 6), (6, 6), (6, 5)].into();
        g.dir = (1, 0);
        assert_eq!(g.step(), Step::Moved);
        g.body = [(5, 5), (5, 6), (6, 6), (6, 5), (6, 4)].into();
        assert_eq!(g.step(), Step::Died);
    }

    #[test]
    fn a_full_field_ends_the_game() {
        let mut g = Game::new(1);
        // Everything but the first place, which has the food. The head is beside it.
        g.body = (1..WIDTH * HEIGHT).map(|i| (i % WIDTH, i / WIDTH)).collect();
        (g.food, g.dir) = ((0, 0), (-1, 0));
        assert_eq!((g.step(), g.over), (Step::Full, true));
    }
}
