//! Asking the user before a program does something that concerns the whole computer.
//!
//! The rules and the answers are in `permit` (`libs/system/permit`), which has the tests. This is
//! what they need of the kernel: for whom a thread acts, what is in the file of a program, the
//! question, and the file with the answers.
//!
//! Every thread acts for a chain of programs that are not of the system ([`Who`]). What it starts
//! inherits the chain, and a file outside of `/sys` adds itself. The kernel decides; the desktop only
//! shows the question. Nothing here holds a lock while the user thinks.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use abi::permission::{self as names, COUNT, op};
use abi::{err, user::DEFAULT_UID};
use permit::{Book, Desk, Program, Seat, State, Verdict};

use crate::fs::{self, Inode, private};
use crate::mm::user;
use crate::proc::{self, Process};
use crate::sched::{self, Mutex, WaitQueue};
use crate::sync::SpinLock;

/// The file in the system folder.
const FILE: &str = "permissions";
/// For the log.
const KINDS: [&str; COUNT] = ["pictures of the screen", "settings", "power", "other programs", "notifications", "typing"];

static BOOK: SpinLock<Book> = SpinLock::named("permissions", Book::new());
/// Taken before [`BOOK`] where both are needed, and never while waiting.
static DESK: SpinLock<Desk> = SpinLock::named("question", Desk::new());
static ANSWERED: WaitQueue = WaitQueue::new();
/// So that an older list never overwrites a newer one.
static SAVING: Mutex<()> = Mutex::new(());

// ---- who ----

/// A file that somebody acts for.
pub struct Actor {
    path: String,
    sum: SpinLock<Option<[u8; 32]>>,
    /// Where the content can still be read, if `sum` is not known.
    file: Option<Unread>,
    /// What the log has said about it already, one bit for each kind.
    told: AtomicU32,
    /// Who started it.
    outer: Option<Arc<Actor>>,
}

/// The file as it was when it was started.
#[derive(Clone)]
pub struct Unread {
    inode: Arc<dyn Inode>,
    size: u64,
    mtime: u64,
    set_back: u64,
}

/// What is known about a file at its start: what is in it, or where to read that.
pub enum Content {
    Read([u8; 32]),
    Unread(Unread),
}

/// Where the user is who could be asked.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Nowhere,
    /// The user typed the command that became this process. It counts while that one runs.
    Typed(u32),
    /// The desktop of this user.
    Desktop(u32),
}

/// For whom something runs.
#[derive(Clone, Default)]
pub struct Who {
    /// Nobody: the system itself, or the user in person.
    actor: Option<Arc<Actor>>,
    place: Place,
}

/// What a thread acts for, and what it did before each script that it began.
#[derive(Default)]
pub struct Standing {
    now: Who,
    before: Vec<Who>,
}

impl Standing {
    pub fn new(now: Who) -> Standing {
        Standing { now, before: Vec::new() }
    }
}

/// Whether a file belongs to the system. Nobody can write there.
pub fn is_system(real_path: &str) -> bool {
    real_path.starts_with("/sys/")
}

/// How far the clock was set back by programs, in seconds. The times of files say nothing then.
static SET_BACK: AtomicU64 = AtomicU64::new(0);

/// The clock is set by a program.
pub fn clock_moves(to: i64) {
    let back = crate::time::unix_time().saturating_sub(to.max(0) as u64);
    SET_BACK.fetch_add(back, Ordering::Relaxed);
}

impl Unread {
    /// To read `inode` later, when somebody wants to know. That is not possible if a change from now
    /// on might leave no trace: the time of a file is in seconds (FAT: two), and not every file
    /// system keeps it.
    pub fn later(inode: &Arc<dyn Inode>) -> Option<Unread> {
        const LONG_AGO: u64 = 5;
        let st = inode.stat();
        let old = inode.keeps_time() && st.mtime + LONG_AGO < crate::time::unix_time();
        old.then(|| Unread { inode: inode.clone(), size: st.size, mtime: st.mtime, set_back: SET_BACK.load(Ordering::Relaxed) })
    }

    fn is_same(&self) -> bool {
        let st = self.inode.stat();
        (st.size, st.mtime) == (self.size, self.mtime) && SET_BACK.load(Ordering::Relaxed) == self.set_back
    }

    /// What was in the file when it was started, unless somebody has changed it since.
    fn sum(&self) -> Option<[u8; 32]> {
        let mut hash = sha256::Sha256::new();
        let mut part = alloc::vec![0u8; 64 << 10];
        let mut at = 0;
        while at < self.size {
            let n = self.inode.read_at(at, &mut part).ok().filter(|n| *n > 0)?;
            hash.update(&part[..n]);
            at += n as u64;
        }
        self.is_same().then(|| hash.finish())
    }
}

impl Actor {
    fn new(path: String, content: Content, outer: Option<Arc<Actor>>) -> Arc<Actor> {
        let (sum, file) = match content {
            Content::Read(sum) => (Some(sum), None),
            Content::Unread(f) => (None, Some(f)),
        };
        Arc::new(Actor { path, sum: SpinLock::new(sum), file, told: AtomicU32::new(0), outer })
    }

    /// The same program again: one that starts itself for its work acts for itself.
    fn is(&self, path: &str, content: &Content) -> bool {
        self.path == path
            && match (content, &self.file) {
                (Content::Read(sum), _) => *self.sum.lock() == Some(*sum),
                (Content::Unread(a), Some(b)) => (a.size, a.mtime, a.set_back) == (b.size, b.mtime, b.set_back),
                _ => false,
            }
    }

    /// Reads the file if that was not done yet.
    fn sum(&self) -> [u8; 32] {
        static READING: Mutex<()> = Mutex::new(());
        let known = || *self.sum.lock();
        if let Some(sum) = known() {
            return sum;
        }
        let _reading = READING.lock();
        if let Some(sum) = known() {
            return sum;
        }
        let sum = self.file.as_ref().and_then(Unread::sum).unwrap_or_else(|| {
            klog!("permission: {} was changed while it runs", self.path);
            // One that no file has: no answer about another file counts for it.
            let mut none = [0; 32];
            crate::random::fill(&mut none);
            none
        });
        *self.sum.lock() = Some(sum);
        sum
    }
}

impl Who {
    /// The user at the desktop.
    pub fn at_desktop() -> Who {
        Who { actor: None, place: Place::Desktop(DEFAULT_UID) }
    }

    fn chain(&self) -> impl Iterator<Item = &Arc<Actor>> {
        core::iter::successors(self.actor.as_ref(), |a| a.outer.as_ref())
    }

    fn with(&self, path: String, content: Content) -> Who {
        if self.actor.as_ref().is_some_and(|a| a.is(&path, &content)) {
            return self.clone();
        }
        Who { actor: Some(Actor::new(path, content, self.actor.clone())), place: self.place }
    }

    /// The same at a console where the user has just typed something, if this can know.
    fn typed(&self, pid: u32) -> Who {
        if self.actor.is_none() && self.place == Place::Nowhere { Who { actor: None, place: Place::Typed(pid) } } else { self.clone() }
    }

    /// Whom a program acts for that this one starts as process `pid`. `content` is for one that is
    /// not of the system.
    pub fn starting(&self, pid: u32, typed: bool, program: Option<(String, Content)>) -> Result<Who, isize> {
        let who = if typed { self.typed(pid) } else { self.clone() };
        let Some((path, content)) = program else { return Ok(who) };
        if who.chain().count() >= names::DEPTH {
            return Err(-err::EAGAIN);
        }
        Ok(who.with(path, content))
    }

    /// Whether nobody else than the user or the system wants this.
    pub fn is_user(&self) -> bool {
        self.actor.is_none()
    }

    /// Whether `other` runs because this program started it, or is itself.
    fn started(&self, other: &Who) -> bool {
        self.actor.as_ref().is_some_and(|me| other.chain().any(|a| Arc::ptr_eq(a, me)))
    }

    /// Whose answers count, and where that user is.
    fn seat(&self) -> (u32, Seat) {
        let own = || proc::current_process().map_or(0, |p| p.cred().uid);
        match self.place {
            Place::Desktop(uid) => (uid, Seat::Desktop),
            Place::Typed(pid) if proc::get(pid).is_some() => (own(), Seat::Console),
            _ => (own(), Seat::Nobody),
        }
    }
}

/// For whom the calling thread acts.
pub fn who() -> Who {
    sched::current().map(|t| t.standing.lock().now.clone()).unwrap_or_default()
}

/// `ACT_FOR(path, path_len, text, text_len, flags)`.
pub fn sys_act_for(a: [usize; 6]) -> Result<isize, isize> {
    let t = sched::current().ok_or(-err::ESRCH)?;
    let [path, path_len, text, len, flags, _] = a;
    if path_len == 0 {
        let mut s = t.standing.lock();
        let before = s.before.pop().ok_or(-err::EINVAL)?;
        let ended = core::mem::replace(&mut s.now, before);
        drop(s);
        drop(ended);
        return Ok(0);
    }
    if flags & !names::TYPED != 0 {
        return Err(-err::EINVAL);
    }
    let path = crate::syscall::path_arg(path, path_len)?;
    let path = fs::locate(&path).map(|(_, real)| real).unwrap_or(path);
    let mut hash = sha256::Sha256::new();
    let mut part = alloc::vec![0u8; len.min(64 << 10)];
    let mut at = 0;
    while at < len {
        let n = part.len().min(len - at);
        user::copy_from_user(text.checked_add(at).ok_or(-err::EFAULT)?, &mut part[..n])?;
        hash.update(&part[..n]);
        at += n;
    }
    let before = who();
    let mut now = if flags & names::TYPED != 0 { before.typed(proc::current_pid()) } else { before.clone() };
    if !is_system(&path) {
        now = now.with(path, Content::Read(hash.finish()));
    }
    let mut s = t.standing.lock();
    if s.before.len() >= names::DEPTH || now.chain().count() > 2 * names::DEPTH {
        return Err(-err::EAGAIN);
    }
    s.now = now;
    s.before.push(before);
    Ok(0)
}

// ---- deciding ----

/// Says something in the log once for each program and kind.
fn tell(actor: &Actor, kind: usize, what: &str) {
    if actor.told.fetch_or(1 << kind, Ordering::Relaxed) & 1 << kind == 0 {
        klog!("permission: {} ({}): {}", actor.path, KINDS[kind], what);
    }
}

/// Whether the calling thread may do something of this kind. Asks the user if need be, which takes
/// as long as it takes: not to be called with a lock. `EPERM`: no. `EINTR`: a signal came first.
pub fn check(kind: usize) -> Result<(), isize> {
    let who = who();
    let Some(actor) = &who.actor else { return Ok(()) };
    let (uid, seat) = who.seat();
    loop {
        if !BOOK.lock().asks {
            return Ok(());
        }
        // Files are only read if there is an answer that may be about them, or will be.
        let is_needed = |a: &Actor| seat == Seat::Desktop || BOOK.lock().knows(uid, &a.path);
        let chain: Vec<Program> = who.chain().map(|a| Program { path: a.path.clone(), sum: if is_needed(a) { a.sum() } else { [0; 32] } }).collect();
        let verdict = permit::decide(&BOOK.lock(), uid, chain.iter(), kind, seat);
        match verdict {
            Verdict::Allow => return Ok(()),
            Verdict::Refuse => {
                tell(actor, kind, "refused, as the user said");
                return Err(-err::EPERM);
            }
            Verdict::Alone => {
                tell(actor, kind, "refused, there is nobody to ask");
                return Err(-err::EPERM);
            }
            Verdict::Ask(i) => ask(uid, &chain[i], kind)?,
        }
    }
}

/// Asks the user and waits for the answer, or for the end of another question. `Ok`: look again.
fn ask(uid: u32, program: &Program, kind: usize) -> Result<(), isize> {
    let wait = |id: u32| {
        ANSWERED.wait_until_timeout(None, || !DESK.lock().is_open(id) || crate::signal::deliverable());
        if DESK.lock().is_open(id) { Err(-err::EINTR) } else { Ok(()) }
    };
    let is_answered = || BOOK.lock().state(uid, program, kind) != State::Ask;
    let mut desk = DESK.lock();
    if let Some(other) = desk.open().map(|q| q.id) {
        drop(desk);
        return wait(other);
    }
    // Somebody else may have asked the same meanwhile.
    if is_answered() {
        return Ok(());
    }
    let changed = BOOK.lock().has_changed(uid, program);
    let Some(id) = desk.ask(uid, program, kind, changed) else { return Ok(()) };
    drop(desk);
    klog!("permission: {} ({}): the user is asked{}", program.path, KINDS[kind], if changed { ", the program has changed" } else { "" });
    let answered = if crate::wm::tell_question(uid, id) { wait(id) } else { Ok(()) };
    if close(id) {
        crate::wm::tell_question(uid, 0);
    }
    answered?;
    if !is_answered() {
        klog!("permission: {} ({}): refused, nobody answered", program.path, KINDS[kind]);
        return Err(-err::EPERM);
    }
    Ok(())
}

/// Ends a question without an answer. False if it had ended already.
fn close(id: u32) -> bool {
    let ended = DESK.lock().close(id).is_some();
    if ended {
        ANSWERED.wake_all();
    }
    ended
}

/// Whether the user is being asked something.
pub fn is_asking() -> bool {
    DESK.lock().open().is_some()
}

/// The desktop is gone, and with it the question.
pub fn desktop_ended() {
    let open = DESK.lock().open().map(|q| q.id);
    if let Some(id) = open {
        close(id);
    }
}

/// Whether the caller may end `p` or send it signals: what a program started itself, or it asks.
pub fn check_process(p: &Process) -> Result<(), isize> {
    if is_own_process(p) { Ok(()) } else { check(names::PROGRAMS) }
}

/// Whether `p` runs because of the caller, which may be the user.
pub fn is_own_process(p: &Process) -> bool {
    let who = who();
    who.is_user() || p.pid == proc::current_pid() || who.started(&p.who)
}

/// Whether what `poster` left behind belongs to the caller.
pub fn is_from_caller(poster: &Who) -> bool {
    let who = who();
    who.is_user() || who.started(poster)
}

// ---- answers ----

/// Reads the answers. Before the first program runs.
pub fn load() {
    if let Ok(b) = private::read(FILE) {
        *BOOK.lock() = Book::read(&String::from_utf8_lossy(&b));
    }
}

fn save() {
    let _saving = SAVING.lock();
    let text = BOOK.lock().text();
    if let Err(e) = private::write(FILE, text.as_bytes()) {
        klog!("permission: the answers last until the restart ({})", err::name(e));
    }
}

fn copy_text(s: &str, buf: usize, len: usize) -> Result<isize, isize> {
    user::copy_to_user(buf, &s.as_bytes()[..s.len().min(len)])?;
    Ok(s.len() as isize)
}

/// `PERMISSION(op, …)`.
pub fn syscall(a: [usize; 6]) -> Result<isize, isize> {
    if matches!(a[0], op::ASKED | op::ANSWER) {
        crate::wm::check_is_desktop()?;
    } else {
        // Whoever acts for a program would answer in place of the user.
        let who = who();
        let cred = proc::current_process().map_or(crate::users::Cred::USER, |p| p.cred());
        if !who.is_user() || !(cred.is_root() || matches!(who.place, Place::Desktop(_))) {
            return Err(-err::EPERM);
        }
    }
    let uid = proc::current_process().map_or(DEFAULT_UID, |p| p.cred().uid);
    let changed = match a[0] {
        op::LIST => {
            let text = BOOK.lock().list(uid);
            return copy_text(&text, a[1], a[2]);
        }
        op::SET => {
            let path = user::read_str(a[1], a[2])?;
            let state = State::from_number(a[4]).filter(|_| a[3] < COUNT).ok_or(-err::EINVAL)?;
            let changed = BOOK.lock().change(uid, &path, a[3], state);
            if changed {
                klog!("permission: {} ({}): {} from now on", path, KINDS[a[3]], ["ask", "yes", "no"][state.number()]);
            }
            changed
        }
        op::FORGET => {
            let path = user::read_str(a[1], a[2])?;
            BOOK.lock().forget(uid, &path)
        }
        op::SWITCH => {
            if a[1] > 1 {
                return Err(-err::EINVAL);
            }
            klog!("permission: {}", if a[1] == 1 { "programs have to ask" } else { "everything is allowed" });
            BOOK.lock().asks = a[1] == 1;
            true
        }
        op::ASKED => {
            let text = DESK.lock().open().map(|q| q.text()).ok_or(-err::ENOENT)?;
            return copy_text(&text, a[1], a[2]);
        }
        op::ANSWER => {
            let state = State::from_number(a[2]).ok_or(-err::EINVAL)?;
            let q = {
                let mut desk = DESK.lock();
                let q = desk.close(a[1] as u32).ok_or(-err::ENOENT)?;
                BOOK.lock().answer(q.uid, &q.program, q.kind, state);
                q
            };
            ANSWERED.wake_all();
            klog!("permission: {} ({}): the user said {}", q.program.path, KINDS[q.kind], ["nothing", "yes", "no"][state.number()]);
            state != State::Ask
        }
        _ => return Err(-err::EINVAL),
    };
    if !changed {
        return if a[0] == op::ANSWER { Ok(0) } else { Err(-err::ENOENT) };
    }
    save();
    Ok(0)
}
