//! The rules of the mine field: what lies where, and what a click opens.

use crate::table::Rng;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub mine: bool,
    pub open: bool,
    pub flag: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Nothing is open yet, and the mines have no place yet.
    Ready,
    Playing,
    Won,
    /// The cell with the mine that was opened.
    Lost(usize),
}

pub struct Field {
    pub width: usize,
    pub height: usize,
    pub mines: usize,
    pub cells: Vec<Cell>,
    pub state: State,
    rng: Rng,
}

impl Field {
    pub fn new(width: usize, height: usize, mines: usize, seed: u64) -> Self {
        Self { width, height, mines, cells: vec![Cell::default(); width * height], state: State::Ready, rng: Rng(seed | 1) }
    }

    /// The cells around one, without itself.
    pub fn around(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let (w, h, x, y) = (self.width as i32, self.height as i32, (i % self.width) as i32, (i / self.width) as i32);
        (-1..=1)
            .flat_map(move |dy| (-1..=1).map(move |dx| (x + dx, y + dy)))
            .filter(move |&p| p != (x, y) && (0..w).contains(&p.0) && (0..h).contains(&p.1))
            .map(move |(x, y)| (y * w + x) as usize)
    }

    /// Mines around a cell.
    pub fn count(&self, i: usize) -> usize {
        self.around(i).filter(|&j| self.cells[j].mine).count()
    }

    pub fn flags(&self) -> usize {
        self.cells.iter().filter(|c| c.flag).count()
    }

    /// Hides the mines, but not at the first click or beside it.
    fn place(&mut self, first: usize) {
        let near: Vec<usize> = self.around(first).chain([first]).collect();
        let mut free: Vec<usize> = (0..self.cells.len()).filter(|i| !near.contains(i)).collect();
        self.rng.shuffle(&mut free);
        for &i in free.iter().take(self.mines) {
            self.cells[i].mine = true;
        }
    }

    pub fn is_over(&self) -> bool {
        matches!(self.state, State::Won | State::Lost(_))
    }

    /// A click: opens a cell, or everything around an open number that has all its flags.
    pub fn click(&mut self, i: usize) {
        if self.is_over() || self.cells[i].flag {
            return;
        }
        if self.state == State::Ready {
            self.place(i);
            self.state = State::Playing;
        }
        if !self.cells[i].open {
            self.open(i);
        } else if self.count(i) == self.around(i).filter(|&j| self.cells[j].flag).count() {
            for j in self.around(i) {
                self.open(j);
            }
        }
        let closed = self.cells.iter().filter(|c| !c.open).count();
        if self.state == State::Playing && closed == self.mines {
            self.state = State::Won;
            for c in &mut self.cells {
                c.flag = c.mine;
            }
        }
    }

    /// Opens a cell, and all around it as long as there is no mine near.
    fn open(&mut self, i: usize) {
        let mut todo = vec![i];
        while let Some(i) = todo.pop() {
            let c = &mut self.cells[i];
            if c.open || c.flag {
                continue;
            }
            c.open = true;
            if c.mine {
                self.state = State::Lost(i);
                return;
            }
            if self.count(i) == 0 {
                todo.extend(self.around(i));
            }
        }
    }

    pub fn flag(&mut self, i: usize) {
        if !self.is_over() && !self.cells[i].open {
            self.cells[i].flag ^= true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field with mines at these places, as if the first click was made.
    fn field(width: usize, height: usize, mines: &[usize]) -> Field {
        let mut f = Field::new(width, height, mines.len(), 1);
        mines.iter().for_each(|&i| f.cells[i].mine = true);
        f.state = State::Playing;
        f
    }

    #[test]
    fn the_first_click_is_safe_and_opens_more() {
        for seed in 0..200 {
            let mut f = Field::new(9, 9, 10, seed);
            let first = (seed as usize * 7) % 81;
            f.click(first);
            assert_eq!(f.cells.iter().filter(|c| c.mine).count(), 10);
            assert!(f.count(first) == 0 && f.cells[first].open && !matches!(f.state, State::Lost(_)), "{seed}");
        }
    }

    #[test]
    fn empty_places_open_up_to_the_numbers() {
        let mut f = field(5, 1, &[4]);
        f.click(0);
        assert_eq!(f.cells.iter().map(|c| c.open).collect::<Vec<_>>(), [true, true, true, true, false]);
        assert_eq!((f.state, f.cells[4].flag), (State::Won, true));
    }

    #[test]
    fn a_number_with_its_flags_opens_the_rest() {
        let mut f = field(3, 3, &[0, 8]);
        f.click(4);
        f.flag(0);
        f.click(4);
        assert!(!f.cells[1].open, "one flag is missing");
        f.flag(8);
        f.click(4);
        assert_eq!(f.state, State::Won);
        // A flag at the wrong place is dangerous.
        let mut f = field(3, 3, &[0]);
        f.click(4);
        f.flag(1);
        f.click(4);
        assert_eq!(f.state, State::Lost(0));
        f.click(2);
        assert!(!f.cells[2].open || f.is_over());
    }

    #[test]
    fn flags_protect_and_can_go_before_the_first_click() {
        let mut f = Field::new(9, 9, 10, 3);
        f.flag(40);
        f.click(40);
        assert_eq!((f.state, f.flags()), (State::Ready, 1));
        f.flag(40);
        f.click(40);
        assert_eq!(f.state, State::Playing);
    }

    #[test]
    fn a_large_field_opens_at_once() {
        let mut f = field(30, 16, &[0]);
        f.click(479);
        assert_eq!(f.state, State::Won);
    }
}
