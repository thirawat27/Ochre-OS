//! Processes: address space, threads, file descriptors and event queue.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};

use crate::fs::OpenFile;
use crate::hal::{Arch, Context};
use crate::mm::frame;
use crate::mm::paging::flags;
use crate::mm::vmm::{AddressSpace, VmaKind};
use crate::permission::{self, Content, Unread, Who};
use crate::sched::{self, Thread, WaitQueue};
use crate::sync::SpinLock;
use abi::{Event, err, layout};

#[derive(Clone)]
pub enum FdObj {
    File(Arc<OpenFile>),
    /// A socket, closed with the last descriptor that refers to it.
    Socket(Arc<crate::net::Open>),
    /// A sound stream, closed with the last descriptor that refers to it.
    Audio(Arc<crate::audio::Open>),
    /// One end of a pipe (shared by every descriptor that refers to it).
    Pipe(Arc<crate::pipe::PipeEnd>),
    /// A shared memory object.
    Shm(Arc<crate::shm::ShmObj>),
    /// One end of a local stream connection.
    Local(Arc<crate::local::Conn>),
    /// A listening local socket name.
    Listener(Arc<crate::local::Listener>),
    /// One end of a pseudo-terminal.
    Pty(Arc<crate::pty::PtyEnd>),
    /// Drawing on the graphics card.
    Gpu(Arc<crate::drivers::virtio::gpu3d::Context>),
}

/// Options for [`spawn_ex`].
#[derive(Default)]
pub struct SpawnOpts {
    /// Descriptors 0, 1 and 2 of the new process.
    pub stdio: [Option<FdObj>; 3],
    /// Initial working directory (default: `/home` for programs in /home, else `/`).
    pub cwd: Option<String>,
    /// Environment variables in the form of [`abi::env`].
    pub env: Option<String>,
    /// Who it runs as (default: the parent's credentials, or the desktop's
    /// account for programs the kernel starts).
    pub cred: Option<crate::users::Cred>,
    /// For whom it acts (default: as whoever starts it).
    pub who: Option<Who>,
    /// The user typed the command.
    pub typed: bool,
}

pub const MAX_FDS: usize = abi::MAX_OPEN;
const MAX_EVENTS: usize = 512;

pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    /// The file it runs.
    pub path: String,
    pub args: Vec<String>,
    /// What `GETENV` gives (`None`: the program uses its defaults).
    pub env: Option<String>,
    pub aspace: SpinLock<AddressSpace>,
    pub fds: SpinLock<Vec<Option<FdObj>>>,
    pub cwd: SpinLock<String>,
    pub live_threads: AtomicU32,
    pub threads: SpinLock<Vec<Arc<Thread>>>,
    pub killed: AtomicBool,
    pub exit_code: AtomicI32,
    pub crashed: AtomicI32,
    pub quiet: AtomicBool,
    pub cpu_ns: AtomicU64,
    pub events: SpinLock<VecDeque<Event>>,
    pub event_wq: WaitQueue,
    /// Signal handlers and pending signals.
    pub sig: crate::signal::ProcSignals,
    /// User and group (`users::Cred`, packed).
    cred: AtomicU64,
    /// What it may see and do, if not everything.
    pub sandbox: SpinLock<Option<Arc<crate::sandbox::Sandbox>>>,
    /// For whom it was started.
    pub who: Who,
}

impl Process {
    pub fn cred(&self) -> crate::users::Cred {
        crate::users::Cred::unpack(self.cred.load(Ordering::Acquire))
    }
    pub fn set_cred(&self, c: crate::users::Cred) {
        self.cred.store(c.pack(), Ordering::Release);
    }

    pub fn push_event(&self, e: Event) {
        {
            let mut q = self.events.lock();
            // Coalesce consecutive mouse moves for the same window.
            if matches!(e.kind, abi::ev::MOUSE_MOVE | abi::ev::DRAG_OVER)
                && let Some(last) = q.back_mut()
                && last.kind == e.kind
                && last.window == e.window
            {
                *last = e;
                drop(q);
                self.event_wq.wake_all();
                return;
            }
            if q.len() >= MAX_EVENTS {
                q.pop_front();
            }
            q.push_back(e);
        }
        self.event_wq.wake_all();
    }

    pub fn alloc_fd(&self, obj: FdObj) -> Result<usize, isize> {
        let mut f = self.fds.lock();
        if let Some(i) = f.iter().position(|x| x.is_none()) {
            f[i] = Some(obj);
            return Ok(i);
        }
        if f.len() >= MAX_FDS {
            return Err(-err::EMFILE);
        }
        f.push(Some(obj));
        Ok(f.len() - 1)
    }

    /// Install `obj` at the lowest free descriptor >= `min`.
    pub fn alloc_fd_from(&self, min: usize, obj: FdObj) -> Result<usize, isize> {
        if min >= MAX_FDS {
            return Err(-err::EINVAL);
        }
        let mut f = self.fds.lock();
        while f.len() < min {
            f.push(None);
        }
        if let Some(i) = (min..f.len()).find(|&i| f[i].is_none()) {
            f[i] = Some(obj);
            return Ok(i);
        }
        if f.len() >= MAX_FDS {
            return Err(-err::EMFILE);
        }
        f.push(Some(obj));
        Ok(f.len() - 1)
    }

    pub fn get_fd(&self, fd: usize) -> Result<FdObj, isize> {
        self.fds.lock().get(fd).cloned().flatten().ok_or(-err::EBADF)
    }

    pub fn take_fd(&self, fd: usize) -> Result<FdObj, isize> {
        let mut f = self.fds.lock();
        f.get_mut(fd).and_then(|x| x.take()).ok_or(-err::EBADF)
    }

    /// Put `obj` at descriptor `fd` (closing what was there), growing the table.
    pub fn set_fd(&self, fd: usize, obj: FdObj) -> Result<(), isize> {
        if fd >= MAX_FDS {
            return Err(-err::EBADF);
        }
        let old = {
            let mut f = self.fds.lock();
            while f.len() <= fd {
                f.push(None);
            }
            f[fd].replace(obj)
        };
        // With the table unlocked: this may be the last reference.
        if let Some(o) = &old {
            crate::filelock::closed(self, o);
        }
        drop(old);
        Ok(())
    }
}

static PROCS: SpinLock<BTreeMap<u32, Arc<Process>>> = SpinLock::named("procs", BTreeMap::new());
static NEXT_PID: AtomicU32 = AtomicU32::new(1);
/// Recently exited processes: pid -> exit code.
static EXITED: SpinLock<VecDeque<(u32, i32)>> = SpinLock::named("exited", VecDeque::new());
pub static EXIT_WQ: WaitQueue = WaitQueue::new();

static REAP: SpinLock<Vec<Arc<Process>>> = SpinLock::named("reap", Vec::new());
static REAP_WQ: WaitQueue = WaitQueue::new();

pub fn current_process() -> Option<Arc<Process>> {
    sched::current().and_then(|t| t.process.clone())
}

pub fn current_pid() -> u32 {
    current_process().map(|p| p.pid).unwrap_or(0)
}

pub fn current_killed() -> bool {
    current_process().is_some_and(|p| p.killed.load(Ordering::Relaxed))
}

pub fn get(pid: u32) -> Option<Arc<Process>> {
    PROCS.lock().get(&pid).cloned()
}

pub fn all() -> Vec<Arc<Process>> {
    PROCS.lock().values().cloned().collect()
}

/// The parts of a file that [`archive::app`] asks for.
struct Parts(Arc<dyn crate::fs::Inode>);

impl archive::app::Source for Parts {
    fn size(&self) -> u64 {
        self.0.stat().size
    }

    fn read(&self, offset: u64, mut to: &mut [u8]) -> bool {
        let mut at = offset;
        while !to.is_empty() {
            match self.0.read_at(at, to) {
                Ok(n) if n > 0 => {
                    at += n as u64;
                    to = &mut to[n..];
                }
                _ => return false,
            }
        }
        true
    }
}

/// The ELF image in a file, all of it or the one for this processor in an app file, and for one that
/// is not of the system where it is and what is in it.
fn read_program(path: &str) -> Result<(crate::elf::Image, Option<(String, Content)>), isize> {
    use crate::elf::Image;
    use archive::app::{MAGIC, Source};
    let (inode, real) = crate::fs::locate(path)?;
    let mut content = None;
    if !permission::is_system(&real) {
        let Some(later) = Unread::later(&inode) else {
            // It can be changed without a trace: what runs has to come from the same reading.
            let all = crate::fs::read_all(&inode)?;
            let content = Some((real, Content::Read(sha256::digest(&all))));
            let image = if all.starts_with(&MAGIC) { program_in(path, &all[..])? } else { Image::Read(all) };
            return Ok((image, content));
        };
        content = Some((real, Content::Unread(later)));
    }
    let file = Parts(inode);
    if let Some(b) = file.0.bytes().filter(|b| !b.starts_with(&MAGIC)) {
        return Ok((Image::Kept(b), content));
    }
    let mut first = [0u8; 4];
    let image = if file.0.stat().is_dir != 0 || !file.read(0, &mut first) || first != MAGIC {
        Image::Read(crate::fs::read_all(&file.0)?)
    } else {
        program_in(path, &file)?
    };
    Ok((image, content))
}

/// The program for this processor in an app file.
fn program_in(path: &str, file: &(impl archive::app::Source + ?Sized)) -> Result<crate::elf::Image, isize> {
    use archive::app::{App, MAX_PROGRAM, PROGRAMS};
    let refuse = |why: &dyn core::fmt::Display| {
        klog!("proc: cannot start {}: {}", path, why);
        -err::ENOEXEC
    };
    let app = App::open(file).map_err(|e| refuse(&e))?;
    if app.is_basic() {
        // The system has what runs it.
        return read_program("/sys/apps/qb").map(|(image, _)| image);
    }
    let wanted = alloc::format!("{}{}", PROGRAMS, crate::arch::NAME);
    let program = app.part(&wanted).ok_or_else(|| refuse(&"it has no program for this processor"))?;
    app.read(file, program, MAX_PROGRAM).map(crate::elf::Image::Read).map_err(|e| refuse(&e))
}

/// Load a program from the VFS and start it.
pub fn spawn(path: &str, args: &[String], ppid: u32) -> Result<u32, isize> {
    spawn_ex(path, args, ppid, SpawnOpts::default())
}

/// Like [`spawn`] with stdio descriptors and a working directory.
pub fn spawn_ex(path: &str, args: &[String], ppid: u32, opts: SpawnOpts) -> Result<u32, isize> {
    let (image, program) = read_program(path)?;
    // Those of the kernel have no parent (a notification may open an app of the user this way).
    let of = if ppid == 0 && program.is_none() { frame::For::System } else { frame::For::Program };
    let mut aspace = AddressSpace::new(of).ok_or(-err::ENOMEM)?;
    let cwd = opts.cwd.unwrap_or_else(|| if path.starts_with("/home") { String::from("/home") } else { String::from("/") });
    let entry = crate::elf::load(&image, &mut aspace)?;
    // Main thread stack (guard page below is simply left unmapped).
    let stack_base = layout::STACK_TOP - layout::STACK_SIZE;
    aspace.add_vma(stack_base, layout::STACK_SIZE, flags::WRITE, VmaKind::Anon).map_err(|_| -err::ENOMEM)?;
    let frame = <Arch as Context>::new_user_frame(entry, layout::STACK_TOP - 64, 0, 0);
    let stdio = opts.stdio;
    let fds: Vec<Option<FdObj>> = if stdio.iter().any(|s| s.is_some()) { stdio.into_iter().collect() } else { Vec::new() };

    let cred = opts.cred.or_else(|| get(ppid).map(|pp| pp.cred())).unwrap_or(crate::users::Cred::USER);
    let sandbox = get(ppid).and_then(|pp| pp.sandbox.lock().clone());
    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    let parent = opts.who.unwrap_or_else(|| if ppid != 0 { permission::who() } else { Who::default() });
    let who = parent.starting(pid, opts.typed, program)?;
    let file = path.rsplit('/').next().unwrap_or(path);
    let name = String::from(archive::app::stem(file).unwrap_or(file));
    let p = Arc::new(Process {
        pid,
        ppid,
        name: name.clone(),
        path: path.into(),
        args: args.to_vec(),
        env: opts.env,
        aspace: SpinLock::named("aspace", aspace),
        fds: SpinLock::new(fds),
        cwd: SpinLock::new(cwd),
        live_threads: AtomicU32::new(1),
        threads: SpinLock::new(Vec::new()),
        killed: AtomicBool::new(false),
        exit_code: AtomicI32::new(0),
        crashed: AtomicI32::new(0),
        quiet: AtomicBool::new(false),
        cpu_ns: AtomicU64::new(0),
        events: SpinLock::new(VecDeque::new()),
        event_wq: WaitQueue::new(),
        sig: crate::signal::ProcSignals::new(),
        cred: AtomicU64::new(cred.pack()),
        sandbox: SpinLock::new(sandbox),
        who: who.clone(),
    });
    let t = sched::spawn_user(p.clone(), who, &name, frame).ok_or(-err::ENOMEM)?;
    p.threads.lock().push(t.clone());
    PROCS.lock().insert(pid, p);
    klog!("proc: started pid {} {}", pid, path);
    sched::start(t);
    Ok(pid)
}

/// Create an extra thread in the current process.
pub fn thread_create(entry: usize, stack_top: usize, arg: usize) -> Result<u32, isize> {
    // The end of a stack is the address behind it.
    let stack = stack_top & !0xf;
    if !crate::mm::user::is_addr(entry) || !stack.checked_sub(16).is_some_and(crate::mm::user::is_addr) {
        return Err(-err::EINVAL);
    }
    let p = current_process().ok_or(-err::EINVAL)?;
    if p.killed.load(Ordering::Relaxed) {
        return Err(-err::ESRCH);
    }
    let frame = <Arch as Context>::new_user_frame(entry, stack, arg, 0);
    p.live_threads.fetch_add(1, Ordering::AcqRel);
    let t = match sched::spawn_user(p.clone(), permission::who(), &p.name, frame) {
        Some(t) => t,
        None => {
            p.live_threads.fetch_sub(1, Ordering::AcqRel);
            return Err(-err::ENOMEM);
        }
    };
    let tid = t.tid;
    p.threads.lock().push(t.clone());
    sched::start(t);
    Ok(tid)
}

/// Called (with interrupts disabled) by the scheduler when a dead thread has
/// been switched out for the last time.
pub fn thread_reaped(t: &Arc<Thread>) {
    if let Some(p) = &t.process {
        p.threads.lock().retain(|x| !Arc::ptr_eq(x, t));
        if p.live_threads.fetch_sub(1, Ordering::AcqRel) == 1 {
            REAP.lock().push(p.clone());
            REAP_WQ.wake_all();
        }
    }
}

/// Kernel thread that cleans up processes whose last thread died.
pub fn reaper_main() {
    loop {
        REAP_WQ.wait_until(|| !REAP.lock().is_empty());
        let list: Vec<Arc<Process>> = core::mem::take(&mut *REAP.lock());
        for p in list {
            finalize(p);
        }
        crate::drivers::virtio::gpu3d::tidy();
    }
}

fn finalize(p: Arc<Process>) {
    let code = p.exit_code.load(Ordering::Relaxed);
    // Close descriptors (with the table unlocked).
    let fds: Vec<Option<FdObj>> = core::mem::take(&mut *p.fds.lock());
    drop(fds);
    crate::wm::process_exited(p.pid);
    crate::audio::process_exited(p.pid);
    crate::futex::process_exited(p.pid);
    crate::filelock::process_exited(p.pid);
    crate::itimer::process_exited(p.pid);
    // Before `wait` returns, so that the next program can have the memory.
    p.aspace.lock().clear();
    // Tell the parent first: once `wait` can see the exit code (on another
    // CPU it may look at any moment), `SIGCHLD` must already be pending.
    if let Some(parent) = get(p.ppid) {
        parent.push_event(Event { kind: abi::ev::CHILD_EXIT, code: p.pid, x: code, ..Default::default() });
        crate::signal::raise(&parent, abi::sig::CHLD);
    }
    // Record the exit code before the process leaves the table: `wait` treats
    // "not in the table and no exit code" as "no such child".
    {
        let mut e = EXITED.lock();
        if e.len() > 128 {
            e.pop_front();
        }
        e.push_back((p.pid, code));
    }
    PROCS.lock().remove(&p.pid);
    klog!("proc: pid {} ({}) exited with {}", p.pid, p.name, code);
    let crash = p.crashed.load(Ordering::Relaxed);
    if crash != 0 && !p.quiet.load(Ordering::Relaxed) {
        crate::wm::notify_crash(p.pid, &p.name, crash);
    }
    EXIT_WQ.wake_all();
    // `p` (and with it the page tables) is dropped here.
}

/// Exit the current process.
pub fn exit_current(code: i32) -> ! {
    if let Some(p) = current_process() {
        // rt's panic handler exits with -(100 + fault::PANIC).
        if code == -(100 + abi::fault::PANIC) && p.crashed.load(Ordering::Relaxed) == 0 {
            p.crashed.store(abi::fault::PANIC, Ordering::Relaxed);
        }
        if !p.killed.swap(true, Ordering::AcqRel) {
            p.exit_code.store(code, Ordering::Relaxed);
        }
        // Wake the other threads so they notice.
        let others: Vec<Arc<Thread>> = p.threads.lock().clone();
        for t in others {
            sched::wake(&t);
        }
        p.event_wq.wake_all();
    }
    sched::exit_thread()
}

/// Whether the calling process may signal (or kill) `pid`: root may signal
/// anyone, others only processes of their own user. `ESRCH` if it does not
/// exist, `EPERM` if it belongs to someone else.
/// Time of every CPU so far, and what waits for it.
pub fn cpu_times() -> Vec<abi::CpuStat> {
    let one = |c: usize| {
        let p = crate::percpu::get(c);
        // Include the time since the last switch on that CPU (see sched::uncharged).
        let (idle, _, extra) = if p.online.load(Ordering::Relaxed) { sched::uncharged(c) } else { (true, 0, 0) };
        let (bx, ix) = if idle { (0, extra) } else { (extra, 0) };
        let ms = |ns: u64| ns / 1_000_000;
        abi::CpuStat {
            busy_ms: ms(p.busy_ns.load(Ordering::Relaxed) + bx),
            idle_ms: ms(p.idle_ns.load(Ordering::Relaxed) + ix),
            runnable: sched::runnable_on(c) as u32,
            _pad: 0,
        }
    };
    (0..crate::percpu::count()).map(one).collect()
}

pub fn may_signal(pid: u32) -> Result<(), isize> {
    let me = current_process().map(|p| p.cred()).unwrap_or(crate::users::Cred::ROOT);
    let target = get(pid).filter(|p| crate::sandbox::sees(p)).ok_or(-err::ESRCH)?;
    if me.is_root() || me.uid == target.cred().uid { Ok(()) } else { Err(-err::EPERM) }
}

/// Like [`may_signal`], and a program asks the user about one that it did not start.
pub fn may_end(pid: u32) -> Result<(), isize> {
    may_signal(pid)?;
    permission::check_process(&*get(pid).ok_or(-err::ESRCH)?)
}

/// Whether the caller may make `pid` the foreground process of a terminal, which gets the signals of
/// its keys: one that it may signal, or that it started and that runs as somebody else now (`admin`).
pub fn may_put_in_front(pid: u32) -> Result<(), isize> {
    let me = current_pid();
    let p = get(pid).ok_or(-err::ESRCH)?;
    let is_child = core::iter::successors(Some(p.clone()), |p| get(p.ppid)).take(64).any(|p| p.pid == me);
    if (is_child || may_signal(pid).is_ok()) && permission::is_own_process(&p) { Ok(()) } else { Err(-err::EPERM) }
}

pub fn kill(pid: u32) -> Result<(), isize> {
    let p = get(pid).ok_or(-err::ESRCH)?;
    if p.killed.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    p.exit_code.store(-9, Ordering::Relaxed);
    klog!("proc: killing pid {} ({})", pid, p.name);
    let ts: Vec<Arc<Thread>> = p.threads.lock().clone();
    for t in ts {
        sched::wake(&t);
    }
    p.event_wq.wake_all();
    crate::sched::set_need_resched();
    Ok(())
}

pub fn wait(pid: u32, timeout_ms: Option<u64>) -> Result<i32, isize> {
    let deadline = timeout_ms.map(|ms| crate::hal::now_ns().saturating_add(ms.saturating_mul(1_000_000)));
    let mut code = None;
    let ok = EXIT_WQ.wait_until_timeout(deadline, || {
        // Look at the table first: `finalize` records the exit code before it
        // removes the process, so a process gone from the table has its code
        // recorded (checking in the other order races with `finalize`).
        let alive = get(pid).is_some();
        if let Some(&(_, c)) = EXITED.lock().iter().rev().find(|(p, _)| *p == pid) {
            code = Some(c);
            return true;
        }
        if !alive {
            code = None;
            return true;
        }
        crate::signal::deliverable()
    });
    match (ok, code) {
        (true, Some(c)) => Ok(c),
        (true, None) if crate::signal::deliverable() => Err(-err::EINTR),
        (true, None) => Err(-err::ECHILD),
        (false, _) => Err(if current_killed() { -err::EINTR } else { -err::ETIMEDOUT }),
    }
}

/// Hook run before every return to user mode: end a killed process, or
/// deliver a pending signal (which may redirect `f` to a handler).
pub fn on_return_to_user(f: &mut crate::hal::TrapFrame) {
    let Some(t) = sched::current() else { return };
    let Some(p) = &t.process else { return };
    if p.killed.load(Ordering::Relaxed) {
        let code = p.exit_code.load(Ordering::Relaxed);
        drop(t);
        crate::hal::irq_enable();
        exit_current(code);
    }
    if p.sig.pending() == 0 {
        return;
    }
    drop(t);
    crate::hal::irq_enable();
    let end = crate::signal::deliver(f);
    crate::hal::irq_disable();
    if let Some(code) = end {
        crate::hal::irq_enable();
        exit_current(code);
    }
}

pub fn handle_page_fault(addr: usize, write: bool, exec: bool) -> bool {
    match current_process() {
        Some(p) => p.aspace.lock().handle_fault(addr, write, exec),
        None => false,
    }
}

/// A user thread faulted: log, flag the crash and terminate the process.
pub fn user_fault(kind: i32, addr: usize, pc: usize) -> ! {
    crate::hal::irq_enable();
    if let Some(p) = current_process() {
        klog!("proc: pid {} ({}) killed: {} at {:#x} (pc {:#x})", p.pid, p.name, abi::fault::name(kind), addr, pc);
        p.crashed.store(kind, Ordering::Relaxed);
        // `exit_current` never returns: what is held here would keep the process and its memory.
        drop(p);
        exit_current(-(100 + kind));
    }
    panic!("user fault without a process");
}

/// Snapshot for `ps` / Task Manager.
pub fn infos() -> Vec<abi::ProcInfo> {
    let mut out = Vec::new();
    for p in all() {
        let mut i = abi::ProcInfo { pid: p.pid, ppid: p.ppid, ..Default::default() };
        let n = p.name.as_bytes();
        let k = n.len().min(31);
        i.name[..k].copy_from_slice(&n[..k]);
        let ts = p.threads.lock().clone();
        i.threads = ts.len() as u32;
        i.state = if p.killed.load(Ordering::Relaxed) {
            3
        } else if ts.iter().any(|t| t.state() == sched::State::Running) {
            0
        } else if ts.iter().any(|t| t.state() == sched::State::Ready) {
            1
        } else {
            2
        };
        i.cpu = ts.first().map(|t| t.cpu.load(Ordering::Relaxed) as u32).unwrap_or(0);
        i.mem_kb = p.aspace.lock().resident_kb() as u64;
        // Plus what its threads ran since their last switch.
        let running: u64 = (0..crate::percpu::count())
            .filter(|&c| crate::percpu::get(c).online.load(Ordering::Relaxed))
            .map(sched::uncharged)
            .filter(|&(idle, pid, _)| !idle && pid == p.pid)
            .map(|(_, _, ns)| ns)
            .sum();
        i.cpu_ms = (p.cpu_ns.load(Ordering::Relaxed) + running) / 1_000_000;
        i.windows = crate::wm::window_count(p.pid) as u32;
        out.push(i);
    }
    out
}
