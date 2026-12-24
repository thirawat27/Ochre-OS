//! Copying, moving and deleting, with progress, a way to stop, and what is needed to undo it.
//!
//! Nothing that exists is ever overwritten: what is replaced goes to the trash first. A file gets
//! its name when it is complete, so an interrupted copy never looks like a whole one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use abi::err;
use rt::fs;

use crate::names::{copy_name, free_name, is_in, name_of, parent};
use crate::trash::Trash;

/// The error of work that was stopped. No error of the system has this number.
pub const STOPPED: isize = -100_000;

/// Folders deeper than this are not followed: each takes a part of the stack.
const DEEPEST: usize = 200;

/// Lets others watch and stop work.
#[derive(Default)]
pub struct Control {
    pub stop: Arc<AtomicBool>,
    /// Bytes that were copied.
    pub done: u64,
    /// Gets the bytes so far and the name of the file.
    pub tell: Option<Box<dyn FnMut(u64, &str) + Send>>,
}

impl Control {
    fn step(&mut self, bytes: u64, name: &str) -> Result<(), isize> {
        self.done += bytes;
        if let Some(tell) = &mut self.tell {
            tell(self.done, name);
        }
        if self.stop.load(Ordering::Relaxed) { Err(STOPPED) } else { Ok(()) }
    }
}

/// Whether something has this path, also a link that leads nowhere.
pub fn exists(path: &str) -> bool {
    fs::lstat(path).is_ok()
}

fn is_folder(path: &str) -> bool {
    fs::lstat(path).is_ok_and(|s| s.is_dir != 0 && s.is_link == 0)
}

/// Makes a folder and those above it.
pub fn make_folders(path: &str) -> Result<(), isize> {
    if fs::stat(path).is_ok_and(|s| s.is_dir != 0) {
        return Ok(());
    }
    let above = parent(path);
    if above != path && above != "/" {
        make_folders(above)?;
    }
    match fs::mkdir(path) {
        // Another program was faster.
        Err(e) if e == -err::EEXIST && fs::stat(path).is_ok_and(|s| s.is_dir != 0) => Ok(()),
        r => r,
    }
}

/// The names in a folder.
fn names(folder: &str) -> Result<Vec<String>, isize> {
    Ok(fs::read_dir(folder)?.iter().map(|d| d.name().to_owned()).filter(|n| n != "." && n != "..").collect())
}

/// Bytes and number of the files in something. Links are not followed.
pub fn measure(path: &str, stop: &AtomicBool) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    let mut open = vec![path.to_owned()];
    while let Some(p) = open.pop().filter(|_| !stop.load(Ordering::Relaxed)) {
        match fs::lstat(&p) {
            Ok(s) if s.is_link != 0 => files += 1,
            Ok(s) if s.is_dir != 0 => open.extend(names(&p).unwrap_or_default().iter().map(|n| fs::join(&p, n))),
            Ok(s) => (bytes, files) = (bytes + s.size, files + 1),
            Err(_) => {}
        }
    }
    (bytes, files)
}

/// Deletes something for good. A link goes itself, and not what it leads to.
pub fn remove(path: &str, control: &mut Control) -> Result<(), isize> {
    remove_at(path, control, 0)
}

fn remove_at(path: &str, control: &mut Control, depth: usize) -> Result<(), isize> {
    control.step(0, name_of(path))?;
    if is_folder(path) {
        if depth > DEEPEST {
            return Err(-err::ELOOP);
        }
        for n in names(path)? {
            remove_at(&fs::join(path, &n), control, depth + 1)?;
        }
    }
    fs::remove(path)
}

/// Copies something to a path that is free. Nothing of it stays when that fails.
pub fn copy(from: &str, to: &str, control: &mut Control) -> Result<(), isize> {
    if is_in(to, from) {
        return Err(-err::EINVAL);
    }
    let done = copy_at(from, to, control, 0);
    if done.is_err() {
        // This has to work after a stop as well.
        _ = remove(to, &mut Control::default());
    }
    done
}

fn copy_at(from: &str, to: &str, control: &mut Control, depth: usize) -> Result<(), isize> {
    let s = fs::lstat(from)?;
    control.step(0, name_of(from))?;
    if s.is_link != 0 {
        return fs::symlink(&fs::read_link(from)?, to);
    }
    if s.is_dir == 0 {
        return copy_file(from, to, control, s.mode);
    }
    if depth > DEEPEST {
        return Err(-err::ELOOP);
    }
    fs::mkdir(to)?;
    for n in names(from)? {
        copy_at(&fs::join(from, &n), &fs::join(to, &n), control, depth + 1)?;
    }
    keep_mode(to, s.mode);
    Ok(())
}

fn copy_file(from: &str, to: &str, control: &mut Control, mode: u16) -> Result<(), isize> {
    let part = fs::join(parent(to), &free_name(".copying", false, |n| exists(&fs::join(parent(to), n))));
    let write = |control: &mut Control| {
        let (source, target) = (fs::File::open_read(from)?, fs::File::create(&part)?);
        let mut buffer = vec![0u8; 256 << 10];
        loop {
            let n = source.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            target.write_all(&buffer[..n])?;
            control.step(n as u64, name_of(from))?;
        }
        target.sync()
    };
    let done = write(control).and_then(|()| {
        keep_mode(&part, mode);
        fs::rename(&part, to)
    });
    if done.is_err() {
        _ = fs::remove(&part);
    }
    done
}

/// A copy of a program can still be started. Some file systems know no permissions.
fn keep_mode(path: &str, mode: u16) {
    if mode != 0 && fs::stat(path).is_ok_and(|s| s.mode != mode) {
        _ = rt::user::chmod(path, mode & 0o777);
    }
}

/// Moves something to a path that is free: by its name, or as a copy when it is another disk.
pub fn relocate(from: &str, to: &str, control: &mut Control) -> Result<(), isize> {
    if is_in(to, from) {
        return Err(-err::EINVAL);
    }
    match fs::rename(from, to) {
        Err(e) if e == -err::EXDEV => {
            copy(from, to, control)?;
            remove(from, &mut Control::default())
        }
        r => r,
    }
}

/// One change, and so also what takes it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Moved {
        from: String,
        to: String,
    },
    /// Something went to the trash, where it has this name.
    Trashed {
        id: String,
    },
    /// Something new is at this path.
    Placed(String),
}

/// What there is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    Copy {
        from: Vec<String>,
        to: String,
    },
    Move {
        from: Vec<String>,
        to: String,
    },
    /// Copies next to the originals.
    Duplicate(Vec<String>),
    Trash(Vec<String>),
    /// For good.
    Delete(Vec<String>),
    /// Out of the trash, by the names there.
    PutBack(Vec<String>),
    /// Out of the trash for good.
    Drop(Vec<String>),
    EmptyTrash,
    /// These steps, the last one first.
    Undo(Vec<Step>),
}

/// Something is there already.
#[derive(Clone, Debug)]
pub struct Question {
    pub name: String,
    pub folder: String,
    /// Both are folders, so that one can go into the other.
    pub merges: bool,
    /// Size and time of what is there, and of what comes.
    pub old: (u64, u64),
    pub new: (u64, u64),
    /// Others may follow.
    pub more: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Replace,
    KeepBoth,
    Skip,
    Stop,
}

/// What was done.
#[derive(Debug, Default)]
pub struct Outcome {
    pub steps: Vec<Step>,
    /// What did not work: paths and errors.
    pub errors: Vec<(String, isize)>,
    /// How many of the things that were asked for.
    pub count: usize,
    pub stopped: bool,
}

/// Asks what to do, and whether the answer counts for all that follows.
pub type Ask<'a> = &'a mut dyn FnMut(Question) -> (Answer, bool);

struct Worker<'a> {
    trash: &'a Trash,
    control: &'a mut Control,
    ask: Ask<'a>,
    /// The answer for everything else.
    always: Option<Answer>,
    out: Outcome,
}

/// Does all of it. Errors do not end it, a stop does.
pub fn run(work: &Work, trash: &Trash, control: &mut Control, ask: Ask) -> Outcome {
    let mut w = Worker { trash, control, ask, always: None, out: Outcome::default() };
    match work {
        Work::Copy { from, to } => w.each(from, |w, p| w.bring(p, to, false, from.len() > 1)),
        Work::Move { from, to } => w.each(from, |w, p| w.bring(p, to, true, from.len() > 1)),
        Work::Duplicate(all) => w.each(all, Worker::duplicate),
        Work::Trash(all) => w.each(all, |w, p| {
            let id = w.trash.put(p, w.control)?;
            w.out.steps.push(Step::Trashed { id });
            Ok(true)
        }),
        Work::Delete(all) => w.each(all, |w, p| remove(p, w.control).map(|()| true)),
        Work::PutBack(all) => w.each(all, |w, id| {
            let path = w.trash.put_back(id, w.control)?;
            w.out.steps.push(Step::Placed(path));
            Ok(true)
        }),
        Work::Drop(all) => w.each(all, |w, id| w.trash.delete(id, w.control).map(|()| true)),
        Work::EmptyTrash => w.each(&[String::new()], |w, _| w.trash.empty(w.control).map(|()| true)),
        Work::Undo(steps) => {
            for s in steps.iter().rev() {
                let name = match s {
                    Step::Moved { to, .. } => to,
                    Step::Trashed { id } => id,
                    Step::Placed(path) => path,
                };
                match w.take_back(s) {
                    Ok(new) => {
                        w.out.steps.push(new);
                        w.out.count += 1;
                    }
                    Err(STOPPED) => {
                        w.out.stopped = true;
                        break;
                    }
                    Err(e) => w.out.errors.push((name.clone(), e)),
                }
            }
        }
    }
    w.out
}

impl Worker<'_> {
    fn each(&mut self, all: &[String], mut f: impl FnMut(&mut Self, &str) -> Result<bool, isize>) {
        for p in all {
            match f(self, p) {
                Ok(done) => self.out.count += usize::from(done),
                Err(STOPPED) => {
                    self.out.stopped = true;
                    return;
                }
                Err(e) => self.out.errors.push((p.clone(), e)),
            }
        }
    }

    fn duplicate(&mut self, path: &str) -> Result<bool, isize> {
        let folder = parent(path);
        let to = fs::join(folder, &copy_name(name_of(path), is_folder(path), |n| exists(&fs::join(folder, n))));
        copy(path, &to, self.control)?;
        self.out.steps.push(Step::Placed(to));
        Ok(true)
    }

    /// Copies or moves something into a folder. Returns whether that happened.
    fn bring(&mut self, from: &str, folder: &str, moves: bool, more: bool) -> Result<bool, isize> {
        let to = fs::join(folder, name_of(from));
        if to == from {
            return if moves { Ok(false) } else { self.duplicate(from) };
        }
        if is_in(folder, from) {
            return Err(-err::EINVAL);
        }
        let new = fs::lstat(from)?;
        let Ok(old) = fs::lstat(&to) else {
            self.put(from, to, moves)?;
            return Ok(true);
        };
        // On a disk that knows no capitals this is the thing itself.
        let is_dir = new.is_dir != 0 && new.is_link == 0;
        let merges = is_dir && old.is_dir != 0 && old.is_link == 0;
        let answer = match self.always {
            Some(a) => a,
            None => {
                let q = Question {
                    name: name_of(from).into(),
                    folder: folder.into(),
                    merges,
                    old: (old.size, old.mtime),
                    new: (new.size, new.mtime),
                    more: more || merges,
                };
                let (answer, always) = (self.ask)(q);
                self.always = always.then_some(answer);
                answer
            }
        };
        match answer {
            Answer::Stop => Err(STOPPED),
            Answer::Skip => Ok(false),
            Answer::KeepBoth => {
                let to = fs::join(folder, &free_name(name_of(from), is_dir, |n| exists(&fs::join(folder, n))));
                self.put(from, to, moves)?;
                Ok(true)
            }
            Answer::Replace if merges => self.merge(from, &to, moves),
            Answer::Replace => {
                if is_in(from, &to) {
                    // It would go to the trash together with the old one.
                    return Err(-err::EINVAL);
                }
                let id = self.trash.put(&to, self.control)?;
                match self.put(from, to, moves) {
                    Ok(()) => {
                        let at = self.out.steps.len() - 1;
                        self.out.steps.insert(at, Step::Trashed { id });
                        Ok(true)
                    }
                    Err(e) => {
                        // The old one is better than none.
                        _ = self.trash.put_back(&id, &mut Control::default());
                        Err(e)
                    }
                }
            }
        }
    }

    fn put(&mut self, from: &str, to: String, moves: bool) -> Result<(), isize> {
        if moves {
            relocate(from, &to, self.control)?;
            self.out.steps.push(Step::Moved { from: from.into(), to });
        } else {
            copy(from, &to, self.control)?;
            self.out.steps.push(Step::Placed(to));
        }
        Ok(())
    }

    /// Brings what is in a folder into another one.
    fn merge(&mut self, from: &str, to: &str, moves: bool) -> Result<bool, isize> {
        for n in names(from)? {
            let one = fs::join(from, &n);
            match self.bring(&one, to, moves, true) {
                Err(STOPPED) => return Err(STOPPED),
                Err(e) => self.out.errors.push((one, e)),
                Ok(_) => {}
            }
        }
        if moves {
            // Something that was left out keeps it alive.
            _ = fs::remove(from);
        }
        Ok(true)
    }

    fn take_back(&mut self, s: &Step) -> Result<Step, isize> {
        match s {
            Step::Moved { from, to } => {
                let folder = parent(from);
                make_folders(folder)?;
                let back = fs::join(folder, &free_name(name_of(from), is_folder(to), |n| exists(&fs::join(folder, n))));
                relocate(to, &back, self.control)?;
                Ok(Step::Moved { from: to.clone(), to: back })
            }
            Step::Trashed { id } => self.trash.put_back(id, self.control).map(Step::Placed),
            Step::Placed(path) => self.trash.put(path, self.control).map(|id| Step::Trashed { id }),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A folder for a test, which goes away with it.
    pub struct Folder(String);

    impl Folder {
        pub fn new(name: &str) -> Self {
            let all = std::env::temp_dir();
            // Paths have to begin with a slash, so the drive has to be the current one.
            std::env::set_current_dir(&all).unwrap();
            let all = all.to_string_lossy().replace('\\', "/");
            let all = all.split_once(':').map_or(all.as_str(), |(_, rest)| rest).trim_end_matches('/').to_owned();
            let path = format!("{all}/ochre-files-{}-{name}", std::process::id());
            _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        pub fn path(&self, name: &str) -> String {
            format!("{}/{name}", self.0)
        }

        pub fn write(&self, name: &str, text: &str) {
            let path = self.path(name);
            std::fs::create_dir_all(parent(&path)).unwrap();
            std::fs::write(path, text).unwrap();
        }

        pub fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.path(name)).unwrap_or_else(|_| "-".into())
        }

        /// Everything in it, apart from the trash.
        fn all(&self) -> Vec<String> {
            let mut open = vec![String::new()];
            let mut out = Vec::new();
            while let Some(p) = open.pop() {
                for d in std::fs::read_dir(self.path(&p)).unwrap().flatten() {
                    let name = format!("{p}{}", d.file_name().to_string_lossy());
                    if name == ".trash" {
                        continue;
                    }
                    if d.path().is_dir() {
                        open.push(format!("{name}/"));
                        out.push(format!("{name}/"));
                    } else {
                        out.push(name);
                    }
                }
            }
            out.sort();
            out
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn work(t: &Folder, w: &Work, answer: Answer, always: bool) -> (Outcome, usize) {
        let mut asked = 0;
        let out = run(w, &Trash::at(&t.path(".trash")), &mut Control::default(), &mut |_| {
            asked += 1;
            (answer, always)
        });
        (out, asked)
    }

    fn paths(t: &Folder, names: &[&str]) -> Vec<String> {
        names.iter().map(|n| t.path(n)).collect()
    }

    #[test]
    fn everything_can_be_undone_and_done_again() {
        let t = Folder::new("undo");
        t.write("a", "a");
        t.write("d/x", "x");
        t.write("to/a", "old");
        let before = t.all();
        for w in [
            Work::Copy { from: paths(&t, &["a", "d"]), to: t.path("to") },
            Work::Move { from: paths(&t, &["a", "d"]), to: t.path("to") },
            Work::Trash(paths(&t, &["a", "d"])),
            Work::Duplicate(paths(&t, &["a", "d"])),
        ] {
            for answer in [Answer::Replace, Answer::KeepBoth] {
                let (out, _) = work(&t, &w, answer, false);
                assert_eq!((out.count, out.errors.len()), (2, 0), "{w:?}");
                let after = t.all();
                assert_ne!(after, before);
                let (back, _) = work(&t, &Work::Undo(out.steps), answer, false);
                assert_eq!((t.all(), back.errors.len()), (before.clone(), 0), "{w:?} {answer:?}");
                assert_eq!([t.read("a"), t.read("to/a")], ["a", "old"]);
                let (again, _) = work(&t, &Work::Undo(back.steps), answer, false);
                assert_eq!(t.all(), after);
                work(&t, &Work::Undo(again.steps), answer, false);
                assert_eq!(t.all(), before);
            }
        }
    }

    #[test]
    fn nothing_is_overwritten_without_a_question() {
        let t = Folder::new("ask");
        t.write("a", "new");
        t.write("b", "new");
        t.write("to/a", "old");
        t.write("to/b", "old");
        let all = Work::Copy { from: paths(&t, &["a", "b"]), to: t.path("to") };
        assert_eq!(work(&t, &all, Answer::Skip, false).1, 2);
        assert_eq!(work(&t, &all, Answer::Skip, true).1, 1, "one answer for all");
        let (out, asked) = work(&t, &all, Answer::Stop, false);
        assert!(out.stopped && asked == 1 && out.steps.is_empty());
        assert_eq!([t.read("to/a"), t.read("to/b")], ["old", "old"]);
        work(&t, &all, Answer::KeepBoth, true);
        assert_eq!([t.read("to/a"), t.read("to/a (2)")], ["old", "new"]);
        work(&t, &all, Answer::Replace, true);
        assert_eq!(t.read("to/a"), "new");
        let trash = Trash::at(&t.path(".trash"));
        assert_eq!(trash.list().len(), 2, "the old ones can still be found");
    }

    #[test]
    fn folders_go_into_each_other() {
        let t = Folder::new("merge");
        t.write("d/one", "1");
        t.write("d/sub/two", "2");
        t.write("to/d/sub/three", "3");
        let before = t.all();
        let (out, asked) = work(&t, &Work::Move { from: paths(&t, &["d"]), to: t.path("to") }, Answer::Replace, false);
        assert_eq!((asked, out.errors.len()), (2, 0), "for d and for sub");
        assert_eq!(t.all(), ["to/", "to/d/", "to/d/one", "to/d/sub/", "to/d/sub/three", "to/d/sub/two"]);
        work(&t, &Work::Undo(out.steps), Answer::Stop, false);
        assert_eq!(t.all(), before);
    }

    #[test]
    fn a_folder_does_not_go_into_itself() {
        let t = Folder::new("itself");
        t.write("d/e/x", "x");
        for to in ["d", "d/e"] {
            for w in [Work::Copy { from: paths(&t, &["d"]), to: t.path(to) }, Work::Move { from: paths(&t, &["d"]), to: t.path(to) }] {
                let (out, _) = work(&t, &w, Answer::Replace, false);
                assert_eq!(out.errors, [(t.path("d"), -err::EINVAL)]);
            }
        }
        // The old folder `e` holds what would replace it.
        t.write("d/e/e", "x");
        let (out, _) = work(&t, &Work::Move { from: paths(&t, &["d/e/e"]), to: t.path("d") }, Answer::Replace, false);
        assert_eq!((out.errors.len(), t.read("d/e/e")), (1, "x".into()));
        let (out, _) = work(&t, &Work::Move { from: paths(&t, &["d/e"]), to: t.path("d") }, Answer::Replace, false);
        assert_eq!((out.count, out.errors.len(), out.steps.len()), (0, 0, 0), "it is there already");
    }

    #[test]
    fn stopped_and_failed_work_leaves_nothing_half_done() {
        let t = Folder::new("stop");
        t.write("d/1", &"x".repeat(1 << 20));
        t.write("d/2", "y");
        t.write("to/keep", "");
        let mut control = Control::default();
        let stop = control.stop.clone();
        control.tell = Some(Box::new(move |done, _| stop.store(done > 300_000, Ordering::Relaxed)));
        let all = Work::Copy { from: paths(&t, &["d", "missing"]), to: t.path("to") };
        let out = run(&all, &Trash::at(&t.path(".trash")), &mut control, &mut |_| (Answer::Stop, true));
        assert!(out.stopped && out.steps.is_empty());
        assert_eq!(t.all(), ["d/", "d/1", "d/2", "to/", "to/keep"]);
        let (out, _) = work(&t, &all, Answer::Stop, false);
        assert_eq!((out.count, out.errors), (1, vec![(t.path("missing"), -err::ENOENT)]), "one error does not end it");
        assert_eq!(measure(&t.path("to/d"), &AtomicBool::new(false)), ((1 << 20) + 1, 2));
    }

    #[test]
    fn deleting_for_good_leaves_nothing() {
        let t = Folder::new("delete");
        t.write("d/e/x", "x");
        t.write("a", "a");
        let (out, _) = work(&t, &Work::Delete(paths(&t, &["d"])), Answer::Stop, false);
        assert!(out.steps.is_empty() && out.errors.is_empty());
        assert_eq!(t.all(), ["a"]);
        work(&t, &Work::Trash(paths(&t, &["a"])), Answer::Stop, false);
        let (out, _) = work(&t, &Work::EmptyTrash, Answer::Stop, false);
        assert!(out.errors.is_empty() && Trash::at(&t.path(".trash")).is_empty() && t.all().is_empty());
    }
}
