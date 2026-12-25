//! What the files of the user need of the disk, by their kind. It is counted a little with each
//! frame, so that the page is there at once also with many files.

use alovira::files;
use alovira::prelude::*;

/// Kinds with their colors. The last one is everything else.
pub const KINDS: [(&str, u32); 6] =
    [("Pictures", 0xc77a1f), ("Sound", 0x1b8a86), ("Documents", 0x4f5bc4), ("Apps", 0x5e8c3a), ("Archives", 0xb8493f), ("Other files", 0x8a7f74)];
/// Folders that are read for one frame, and all that are read at most.
const AT_ONCE: usize = 24;
const MOST: usize = 50_000;

pub struct Space {
    /// Folders that are still to be read.
    left: Vec<String>,
    read: usize,
    pub sums: [u64; KINDS.len()],
}

impl Space {
    pub fn of(folder: &str) -> Self {
        Self { left: vec![folder.into()], read: 0, sums: [0; KINDS.len()] }
    }

    pub fn is_done(&self) -> bool {
        self.left.is_empty()
    }

    pub fn all(&self) -> u64 {
        self.sums.iter().sum()
    }

    /// Reads some more folders.
    pub fn go_on(&mut self) {
        for _ in 0..AT_ONCE {
            let Some(folder) = self.left.pop() else { return };
            self.read += 1;
            for e in rt::fs::read_dir(&folder).unwrap_or_default() {
                let name = e.name();
                if name == "." || name == ".." {
                    continue;
                }
                if e.is_dir == 0 {
                    self.sums[kind(&folder, name)] += e.size;
                } else if self.read + self.left.len() < MOST {
                    self.left.push(rt::fs::join(&folder, name));
                }
            }
        }
    }
}

fn kind(folder: &str, name: &str) -> usize {
    if folder.starts_with("/home/apps") || name.ends_with(".oapp") {
        return 3;
    }
    match files::kind(name) {
        Some("image") => 0,
        Some("audio") => 1,
        Some("archive") => 4,
        Some(_) => 2,
        None => 5,
    }
}

/// A bar with a part for each color, as long as its share of `all`.
pub fn bar(ui: &mut Ui, parts: &[(Color, u64)], all: u64) {
    let r = ui.allocate(vec2(ui.available_width(), 14.0));
    let ground = ui.surface.fill();
    let outline = alovira::Outline::new(r, 5.0);
    let mut p = ui.painter().inside(outline);
    p.fill(r, 0.0, ground);
    let mut x = r.min.x;
    for (color, bytes) in parts.iter().filter(|p| p.1 > 0) {
        // What is there at all can be seen.
        let width = (r.width() * (*bytes as f64 / all.max(1) as f64) as f32).max(3.0);
        p.fill(rect(x, r.min.y, width - 1.0, r.height()), 0.0, *color);
        x += width;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_told_apart_by_kind() {
        let name = |folder: &str, file: &str| KINDS[kind(folder, file)].0;
        assert_eq!(name("/home/Pictures", "a.PNG"), "Pictures");
        assert_eq!(name("/home", "song.wav"), "Sound");
        assert_eq!(name("/home", "notes.txt"), "Documents");
        assert_eq!(name("/home/apps/.pkg/paint", "icon.png"), "Apps");
        assert_eq!(name("/home/Downloads", "game.oapp"), "Apps");
        assert_eq!(name("/home", "all.tar.gz"), "Archives");
        assert_eq!(name("/home", "nothing"), "Other files");
    }
}
