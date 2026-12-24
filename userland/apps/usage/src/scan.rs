//! Counts what is in a folder, and lays it out as a map in which the area is the size.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use ::files::trash;
use alovira::{Rect, rect};
use rt::fs;

/// Folders deeper than this are not followed: each takes a part of the stack.
const DEEPEST: usize = 200;
/// More are only counted, and not kept one by one.
const MOST: u64 = 400_000;

/// A file or a folder with all that is in it, the largest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    pub size: u64,
    pub files: u64,
    pub is_dir: bool,
    pub kids: Vec<Node>,
}

/// How far a scan is, and a way to stop it.
#[derive(Default)]
pub struct Watch {
    pub stop: AtomicBool,
    /// Bytes and files so far, and the folder it is at.
    pub at: Mutex<(u64, u64, String)>,
}

/// What a scan found.
pub struct Found {
    pub root: Node,
    /// Folders that could not be read.
    pub closed: u64,
    pub stopped: bool,
}

struct Scan<'a> {
    watch: &'a Watch,
    /// Other disks, which are not a part of this one.
    others: Vec<String>,
    kept: u64,
    closed: u64,
}

/// Looks into a folder and everything below it. Links are not followed, and other disks only when
/// all of the computer is looked at.
pub fn scan(path: &str, watch: &Watch) -> Result<Found, isize> {
    let mounts = fs::mounts();
    let others = if path == "/" { Vec::new() } else { mounts.lines().filter_map(|l| l.split(' ').next()).filter(|m| *m != path).map(str::to_owned).collect() };
    fs::read_dir(path)?;
    let mut s = Scan { watch, others, kept: 0, closed: 0 };
    let mut root = s.folder(path, 0);
    root.name = path.into();
    Ok(Found { root, closed: s.closed, stopped: watch.stop.load(Ordering::Relaxed) })
}

impl Scan<'_> {
    fn folder(&mut self, path: &str, depth: usize) -> Node {
        let mut n = Node { is_dir: true, ..Node::default() };
        let Ok(all) = fs::read_dir(path) else {
            self.closed += 1;
            return n;
        };
        let (bytes, files) = all.iter().filter(|d| d.is_dir == 0).fold((0u64, 0), |a, d| (a.0.saturating_add(d.size), a.1 + 1));
        if let Ok(mut at) = self.watch.at.lock() {
            *at = (at.0.saturating_add(bytes), at.1 + files, path.into());
        }
        for d in all.iter().filter(|d| !matches!(d.name(), "." | "..")) {
            if self.watch.stop.load(Ordering::Relaxed) {
                break;
            }
            let full = fs::join(path, d.name());
            let mut kid = if d.is_dir == 0 {
                Node { size: d.size, files: 1, ..Node::default() }
            } else if depth >= DEEPEST || self.others.contains(&full) || fs::lstat(&full).is_ok_and(|s| s.is_link != 0) {
                continue;
            } else {
                self.folder(&full, depth + 1)
            };
            if full == trash::FOLDER {
                // What was thrown away is one thing here: Files is the place to look into it.
                kid.kids.clear();
            }
            (n.size, n.files) = (n.size.saturating_add(kid.size), n.files + kid.files);
            self.kept += 1;
            if self.kept <= MOST {
                n.kids.push(Node { name: d.name().into(), ..kid });
            }
        }
        n.kids.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        n
    }
}

impl Node {
    /// The node at the end of a way of names.
    pub fn at(&self, way: &[String]) -> Option<&Node> {
        way.iter().try_fold(self, |n, name| n.kids.iter().find(|k| k.name == *name))
    }

    /// Takes a node out, so that the folders above it become smaller.
    pub fn take(&mut self, way: &[String]) -> Option<Node> {
        let (first, rest) = way.split_first()?;
        let i = self.kids.iter().position(|k| k.name == *first)?;
        let out = if rest.is_empty() { self.kids.remove(i) } else { self.kids[i].take(rest)? };
        (self.size, self.files) = (self.size.saturating_sub(out.size), self.files.saturating_sub(out.files));
        self.kids.sort_by_key(|k| std::cmp::Reverse(k.size));
        Some(out)
    }

    /// Puts what was taken out into the trash, if that is below this node: it still takes its space.
    pub fn throw(&mut self, path: &str, size: u64, files: u64) {
        let Some(rest) = trash::FOLDER.strip_prefix(path.trim_end_matches('/')).and_then(|r| r.strip_prefix('/')) else { return };
        (self.size, self.files) = (self.size.saturating_add(size), self.files + files);
        let name = rest.split('/').next().unwrap_or_default();
        let i = self.kids.iter().position(|k| k.name == name).unwrap_or_else(|| {
            self.kids.push(Node { name: name.into(), is_dir: true, ..Node::default() });
            self.kids.len() - 1
        });
        let full = fs::join(path, name);
        if full == trash::FOLDER {
            let k = &mut self.kids[i];
            (k.size, k.files) = (k.size.saturating_add(size), k.files + files);
        } else {
            self.kids[i].throw(&full, size, files);
        }
        self.kids.sort_by_key(|k| std::cmp::Reverse(k.size));
    }

    /// The largest files with the way to each.
    pub fn largest(&self, most: usize) -> Vec<(Vec<String>, u64)> {
        let mut all: Vec<(Vec<&str>, u64)> = Vec::new();
        let mut open: Vec<(Vec<&str>, &Node)> = vec![(Vec::new(), self)];
        while let Some((way, n)) = open.pop() {
            // Nothing in it can be large enough any more.
            if all.len() >= most && n.size <= all[most - 1].1 {
                continue;
            }
            for k in &n.kids {
                let mut to = way.clone();
                to.push(&k.name);
                if k.is_dir { open.push((to, k)) } else { all.push((to, k.size)) }
            }
            all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            all.truncate(most);
        }
        all.into_iter().map(|(w, s)| (w.into_iter().map(str::to_owned).collect(), s)).collect()
    }
}

/// Divides an area among sizes that go down, in pieces that are as square as possible.
pub fn tiles(sizes: &[u64], area: Rect) -> Vec<Rect> {
    let mut out = Vec::with_capacity(sizes.len());
    let (mut left, mut sum) = (area, sizes.iter().map(|s| *s as f64).sum::<f64>());
    let mut i = 0;
    while i < sizes.len() && sum > 0.0 && left.width() > 0.0 && left.height() > 0.0 {
        let (w, h) = (f64::from(left.width()), f64::from(left.height()));
        let (short, scale) = (w.min(h), w * h / sum);
        // The worst shape in a row with these areas.
        let worst = |row: f64, first: f64, last: f64| (short * short * first / (row * row)).max(row * row / (short * short * last.max(1e-9)));
        let first = sizes[i] as f64 * scale;
        let (mut row, mut end) = (first, i + 1);
        while end < sizes.len() {
            let next = sizes[end] as f64 * scale;
            if worst(row + next, first, next) > worst(row, first, sizes[end - 1] as f64 * scale) {
                break;
            }
            row += next;
            end += 1;
        }
        let thick = (row / short) as f32;
        let mut along = 0.0;
        for s in &sizes[i..end] {
            let long = if row > 0.0 { (*s as f64 * scale / row * short) as f32 } else { 0.0 };
            out.push(if w >= h { rect(left.min.x, left.min.y + along, thick, long) } else { rect(left.min.x + along, left.min.y, long, thick) });
            along += long;
        }
        if w >= h {
            left.min.x += thick
        } else {
            left.min.y += thick
        }
        sum -= sizes[i..end].iter().map(|s| *s as f64).sum::<f64>();
        i = end;
    }
    out.resize(sizes.len(), rect(left.min.x, left.min.y, 0.0, 0.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64) -> Node {
        Node { name: name.into(), size, files: 1, ..Node::default() }
    }

    fn folder(name: &str, kids: Vec<Node>) -> Node {
        Node { name: name.into(), size: kids.iter().map(|k| k.size).sum(), files: kids.iter().map(|k| k.files).sum(), is_dir: true, kids }
    }

    fn way(w: &str) -> Vec<String> {
        w.split('/').map(str::to_owned).collect()
    }

    #[test]
    fn taking_something_out_makes_all_above_smaller() {
        let mut root = folder("/", vec![folder("a", vec![file("x", 50), file("y", 5)]), file("z", 20)]);
        assert_eq!(root.take(&way("a/x")).unwrap().size, 50);
        assert_eq!((root.size, root.files, root.at(&way("a")).unwrap().size), (25, 2, 5));
        assert_eq!(root.kids[0].name, "z", "still the largest first");
        assert!(root.take(&way("a/x")).is_none() && root.take(&[]).is_none() && root.at(&way("no/x")).is_none());
        assert_eq!(root.size, 25);
    }

    #[test]
    fn the_trash_still_takes_space() {
        let mut root = folder("/", vec![folder("home", vec![file("x", 50)]), file("z", 20)]);
        let x = root.take(&way("home/x")).unwrap();
        root.throw("/", x.size, x.files);
        assert_eq!((root.size, root.files), (70, 2));
        assert_eq!(root.at(&way("home/.trash")).unwrap().size, 50);
        root.kids[0].throw("/home", 5, 1);
        assert_eq!(root.at(&way("home/.trash")).unwrap().size, 55);
        let mut other = folder("/usb", vec![]);
        other.throw("/usb", 9, 1);
        assert_eq!(other, folder("/usb", vec![]));
    }

    #[test]
    fn the_largest_files_come_from_everywhere() {
        let root = folder("/", vec![folder("a", vec![file("x", 50), folder("b", vec![file("y", 40)])]), file("z", 45), file("w", 1)]);
        let names: Vec<_> = root.largest(3).into_iter().map(|f| f.0.join("/")).collect();
        assert_eq!(names, ["a/x", "z", "a/b/y"]);
        assert!(root.largest(9).len() == 4 && folder("", vec![]).largest(3).is_empty());
    }

    #[test]
    fn tiles_fill_the_area_by_size() {
        let area = rect(10.0, 20.0, 300.0, 200.0);
        let sizes = [600, 300, 200, 80, 20, 0];
        let all = tiles(&sizes, area);
        assert_eq!(all.len(), sizes.len());
        for (s, r) in sizes.iter().zip(&all) {
            assert!((r.width() * r.height() - *s as f32 * 50.0).abs() < 1.0, "{s}: {r:?}");
            assert!(r.min.x >= 9.9 && r.min.y >= 19.9 && r.max.x <= 310.1 && r.max.y <= 220.1, "{r:?}");
        }
        assert!(all[..4].iter().all(|r| r.width() / r.height() < 4.0 && r.height() / r.width() < 4.0));
        assert!(tiles(&[0, 0], area).iter().all(|r| r.width() == 0.0));
        assert!(tiles(&[], area).is_empty() && tiles(&[u64::MAX, 1], rect(0.0, 0.0, 0.0, 9.0)).len() == 2);
    }

    #[test]
    fn a_folder_is_counted() {
        let all = std::env::temp_dir();
        std::env::set_current_dir(&all).unwrap();
        let base = all.join(format!("ochre-usage-{}", std::process::id()));
        std::fs::create_dir_all(base.join("in/deep")).unwrap();
        std::fs::write(base.join("in/deep/a"), [0; 100]).unwrap();
        std::fs::write(base.join("b"), [0; 7]).unwrap();
        // Paths begin with a slash, on the drive that is the current one.
        let path = base.to_string_lossy().replace('\\', "/");
        let path = path.split_once(':').map_or(path.as_str(), |p| p.1);
        let f = scan(path, &Watch::default()).unwrap();
        assert_eq!((f.root.size, f.root.files, f.stopped, f.closed), (107, 2, false, 0));
        assert_eq!(f.root.kids[0].name, "in");
        let stopped = Watch::default();
        stopped.stop.store(true, Ordering::Relaxed);
        assert!(scan(path, &stopped).unwrap().stopped);
        assert!(scan("/nowhere/at/all", &Watch::default()).is_err());
        _ = std::fs::remove_dir_all(base);
    }
}
