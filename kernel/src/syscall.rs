//! System call dispatch.

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering::Relaxed;

use crate::hal::TrapFrame;
use crate::mm::user::{self, Fault};
use crate::mm::vmm::VmError;
use crate::proc::{self, FdObj};
use crate::users::Cred;
use crate::{fs, permission, sched};
use abi::permission::{POWER, SETTINGS};
use abi::{err, sys};

pub type SysResult = Result<isize, isize>;

impl From<Fault> for isize {
    fn from(_: Fault) -> isize {
        -err::EFAULT
    }
}

fn fault() -> isize {
    // A bad pointer passed to the kernel: the design kills the process.
    -err::EFAULT
}

/// Sleepers (`SLEEP`), woken early only by a signal.
static SLEEP_WQ: sched::WaitQueue = sched::WaitQueue::new();

pub fn dispatch(num: usize, a: [usize; 6], f: &mut TrapFrame) -> isize {
    let r = match num {
        _ if let Err(e) = crate::sandbox::check_call(num) => Err(e),
        // ---- process
        sys::EXIT => proc::exit_current(a[0] as i32),
        sys::THREAD_EXIT => sched::exit_thread(),
        sys::SPAWN => sys_spawn(a[0], a[1], a[2], a[3]),
        sys::SPAWN_EX => sys_spawn_ex(a[0], a[1], a[2], a[3], a[4]),
        sys::PIPE => sys_pipe(a[0], a[1]),
        sys::DUP2 => sys_dup2(a[0], a[1]),
        sys::POLL => crate::poll::sys_poll(a[0], a[1], a[2]),
        sys::DUP => cur().get_fd(a[0]).and_then(|o| cur().alloc_fd_from(0, o)).map(|n| n as isize),
        sys::FCNTL => sys_fcntl(a[0], a[1], a[2]),
        sys::FTRUNCATE => sys_ftruncate(a[0], a[1] as u64),
        sys::FSTAT => sys_fstat(a[0], a[1]),
        sys::CHDIR => sys_chdir(a[0], a[1]),
        sys::GETCWD => sys_getcwd(a[0], a[1]),
        sys::SYMLINK => sys_symlink(a[0], a[1], a[2], a[3]),
        sys::READLINK => sys_readlink(a[0], a[1], a[2], a[3]),
        sys::SHM_CREATE => crate::shm::sys_create(a[0]),
        sys::MMAP_FD => crate::shm::sys_mmap_fd(a[0], a[1], a[2], a[3]),
        sys::LOCAL_LISTEN => crate::local::sys_listen(a[0], a[1], a[2]),
        sys::LOCAL_CONNECT => crate::local::sys_connect(a[0], a[1], a[2]),
        sys::LOCAL_ACCEPT => crate::local::sys_accept(a[0], a[1]),
        sys::SOCKETPAIR => crate::local::sys_socketpair(a[0], a[1]),
        sys::LOCAL_PEER => crate::local::sys_peer(a[0], a[1]),
        sys::PTY_OPEN => crate::pty::sys_open(a[0], a[1]),
        sys::PTY_CTL => crate::pty::sys_ctl(a[0], a[1], a[2]),
        sys::GETUID => Ok(cred().uid as isize),
        sys::GETGID => Ok(cred().gid as isize),
        sys::SETUID => crate::users::sys_setid(a[0], false),
        sys::SETGID => crate::users::sys_setid(a[0], true),
        sys::CHMOD => path_arg(a[0], a[1]).and_then(|p| fs::chmod_as(cred(), &p, a[2])).map(|_| 0),
        sys::CHOWN => path_arg(a[0], a[1]).and_then(|p| fs::chown_as(cred(), &p, a[2] as u32, a[3] as u32)).map(|_| 0),
        sys::ELEVATE => crate::users::sys_elevate(a[0], a[1]),
        sys::LOGIN => crate::users::sys_login(a[0], a[1], a[2], a[3]),
        sys::PASSWD => crate::users::sys_passwd(a[0], a[1], a[2], a[3]),
        sys::USER_NAME => crate::users::sys_user_name(a[0], a[1], a[2]),
        sys::GROUP_NAME => crate::users::sys_group_name(a[0], a[1], a[2]),
        sys::SANDBOX => crate::sandbox::sys_sandbox(a[0], a[1], a[2]),
        sys::ACT_FOR => permission::sys_act_for(a),
        sys::PERMISSION => permission::syscall(a),
        sys::POWER_INFO => user::write_val(a[0], &crate::acpi_ns::power_info()).map(|_| 0).map_err(|f| f.into()),
        sys::LSTAT => path_arg(a[0], a[1]).and_then(|p| fs::lookup_nofollow_as(cred(), &p)).and_then(|i| {
            user::write_val(a[2], &i.stat())?;
            Ok(0)
        }),
        sys::KILL => proc::may_end(a[0] as u32).and_then(|_| proc::kill(a[0] as u32)).map(|_| 0),
        sys::SIG_ACTION => crate::signal::action(a[0] as u32, a[1], a[2]).map(|h| h as isize),
        sys::SIG_MASK => crate::signal::mask(a[0], a[1] as u64).map(|m| m as isize),
        // Signal 0 only looks whether there is such a process.
        sys::SIG_SEND => if a[1] == 0 { proc::may_signal(a[0] as u32) } else { proc::may_end(a[0] as u32) }
            .and_then(|_| crate::signal::send(a[0] as u32, a[1] as u32))
            .map(|_| 0),
        sys::SIG_RETURN => match crate::signal::sigreturn(f) {
            Ok(v) => Ok(v as isize),
            Err(code) => proc::exit_current(code),
        },
        sys::WAIT => proc::wait(a[0] as u32, if a[1] == usize::MAX { None } else { Some(a[1] as u64) }).and_then(|c| {
            if a[2] != 0 {
                user::write_val(a[2], &c)?;
            }
            Ok(0)
        }),
        sys::GETPID => Ok(proc::current_pid() as isize),
        sys::GETTID => Ok(sched::current_tid() as isize),
        sys::PROC_FLAGS => {
            cur().quiet.store(a[0] & 1 != 0, core::sync::atomic::Ordering::Relaxed);
            Ok(0)
        }
        sys::YIELD => {
            sched::yield_now();
            Ok(0)
        }
        // A signal for this thread cuts the sleep short with EINTR.
        sys::SLEEP => {
            let deadline = crate::hal::now_ns().saturating_add((a[0] as u64).saturating_mul(1_000_000));
            SLEEP_WQ.wait_until_timeout(Some(deadline), crate::signal::deliverable);
            if crate::signal::deliverable() { Err(-err::EINTR) } else { Ok(0) }
        }
        sys::THREAD_CREATE => proc::thread_create(a[0], a[1], a[2]).map(|t| t as isize),
        sys::PS => sys_ps(a[0], a[1]),
        sys::GETARGS => sys_getargs(a[0], a[1]),
        sys::GETENV => sys_getenv(a[0], a[1]),
        sys::PROGRAM_FILE => sys_program_file(a[0], a[1], a[2]),
        sys::ITIMER => crate::itimer::sys_itimer(a[0], a[1]),
        sys::FUTEX_WAIT => crate::futex::wait(a[0], a[1] as u32, a[2]),
        sys::FUTEX_WAKE => crate::futex::wake(a[0], a[1]),
        // ---- memory
        sys::MMAP => sys_mmap(a[0], a[1]),
        sys::MUNMAP => sys_munmap(a[0], a[1]),
        sys::MPROTECT => sys_mprotect(a[0], a[1], a[2]),
        // ---- files
        sys::OPEN => sys_open(a[0], a[1], a[2]),
        sys::READ => sys_read(a[0], a[1], a[2]),
        sys::WRITE => sys_write(a[0], a[1], a[2]),
        sys::CLOSE => sys_close(a[0]),
        sys::SEEK => sys_seek(a[0], a[1] as i64, a[2]),
        sys::READDIR => sys_readdir(a[0], a[1], a[2]),
        sys::MKDIR => path_arg(a[0], a[1]).and_then(|p| fs::mkdir_as(cred(), &p).map(|_| 0)),
        sys::UNLINK => path_arg(a[0], a[1]).and_then(|p| fs::unlink_as(cred(), &p).map(|_| 0)),
        sys::RENAME => sys_rename(a[0], a[1], a[2], a[3]),
        sys::STAT => sys_stat(a[0], a[1], a[2]),
        sys::FSYNC => sys_fsync(a[0]),
        sys::MOUNTS => sys_mounts(a[0], a[1]),
        sys::DISK_SPACE => sys_disk_space(a[0], a[1], a[2]),
        sys::FILE_INFO => sys_file_info(a[0], a[1], a[2], a[3]),
        sys::FD_INFO => sys_fd_info(a[0], a[1]),
        sys::SET_TIMES => sys_set_times(a[0], a[1], a[2], a[3]),
        sys::FD_SET_TIMES => sys_fd_set_times(a[0], a[1]),
        sys::LINK => sys_link(a[0], a[1], a[2], a[3]),
        sys::FILE_LOCK => crate::filelock::sys_lock(a[0], a[1], a[2]),
        // ---- windows
        sys::WIN_CREATE..=sys::LOCK_SCREEN | sys::WIN_GLASS..=sys::WIN_HEADER | sys::SCREENS | sys::SCREEN_PART | sys::DRAG_START..=sys::PRESS_KEY => {
            crate::wm::syscall(num, a)
        }
        // ---- network
        sys::SOCKET..=sys::NET_INFO6 | sys::NET_BIND..=sys::NET_SHUTDOWN => crate::net::syscall(num, a),
        // ---- audio
        sys::AUDIO_OPEN..=sys::AUDIO_VOLUME => crate::audio::syscall(num, a),
        // ---- graphics card
        sys::GPU_OPEN..=sys::GPU_COPY => crate::drivers::virtio::gpu3d::syscall(num, a),
        // ---- system
        sys::TIME => Ok(crate::time::unix_ms() as isize),
        sys::UPTIME => Ok(crate::hal::now_ns() as isize),
        sys::SYSINFO => sys_sysinfo(a[0]),
        sys::CPU_STATS => sys_cpu_stats(a[0], a[1]),
        sys::GETRANDOM => sys_getrandom(a[0], a[1]),
        sys::DISK_CHECK => sys_disk_check(a[0], a[1], a[2], a[3], a[4]),
        sys::BOOT_MODE => Ok(if crate::recovery::active() {
            abi::boot_mode::RECOVERY
        } else if crate::recovery::install_mode() {
            abi::boot_mode::INSTALL
        } else {
            abi::boot_mode::NORMAL
        }),
        sys::DISK_LIST => sys_disk_list(a[0], a[1]),
        sys::DISK_OPEN => sys_disk_open(a[0], a[1], a[2]),
        sys::BOOT_FILE => sys_boot_file(a[0], a[1], a[2], a[3]),
        sys::SHUTDOWN | sys::REBOOT if let Err(e) = permission::check(POWER) => Err(e),
        sys::SHUTDOWN => {
            klog!("system: shutdown requested by pid {}", proc::current_pid());
            crate::services::stop();
            fs::shutdown_all();
            crate::wm::power_screen(false);
            crate::power::shutdown()
        }
        sys::REBOOT => {
            klog!("system: reboot requested by pid {}", proc::current_pid());
            crate::services::stop();
            fs::shutdown_all();
            crate::wm::power_screen(true);
            crate::power::reboot()
        }
        sys::RESET => crate::users::sys_reset(a[0], a[1]),
        sys::DMESG => sys_dmesg(a[0], a[1]),
        sys::LOG => sys_log(a[0], a[1]),
        sys::SET_TIME => permission::check(SETTINGS).map(|()| {
            permission::clock_moves(a[0] as i64);
            crate::time::set_unix(a[0] as i64);
            0
        }),
        sys::CONFIG_GET => Ok(crate::config::get(a[0]) as isize),
        // How loud the sound is belongs to what every program may do that makes some.
        sys::CONFIG_SET
            if a[0] != abi::config::VOLUME
                && let Err(e) = permission::check(SETTINGS) =>
        {
            Err(e)
        }
        sys::CONFIG_SET => crate::config::set(a[0], a[1] as i64).map(|_| 0),
        _ => Err(-err::ENOSYS),
    };
    match r {
        Ok(v) => v,
        Err(e) => {
            if e == fault() {
                // Passing a bad pointer is treated like a fault in the app.
                proc::user_fault(abi::fault::BAD_SYSCALL_POINTER, 0, 0);
            }
            e
        }
    }
}

fn cur() -> alloc::sync::Arc<proc::Process> {
    proc::current_process().expect("syscall without process")
}

/// The caller's credentials.
fn cred() -> Cred {
    cur().cred()
}

/// Read a path argument and make it absolute relative to the cwd.
pub fn path_arg(ptr: usize, len: usize) -> Result<String, isize> {
    if len > abi::MAX_PATH {
        return Err(-err::ENAMETOOLONG);
    }
    let s = user::read_str(ptr, len)?;
    let cwd = cur().cwd.lock().clone();
    Ok(fs::normalize(&cwd, &s))
}

/// The file of a program with a bare name: one of the system, or an app of the user.
pub fn program_named(name: &str) -> Option<String> {
    let ending = archive::app::ENDING;
    let places = [alloc::format!("/sys/apps/{name}"), alloc::format!("/home/apps/{name}"), alloc::format!("/home/apps/{name}.{ending}")];
    places.into_iter().find(|c| fs::stat(c).is_ok_and(|s| s.is_dir == 0))
}

/// Whether a user can reach a program and may start it.
pub fn may_start(c: crate::users::Cred, path: &str) -> Result<(), isize> {
    let st = fs::lookup_as(c, path)?.stat();
    if st.is_dir != 0 || !crate::users::may(c, &st, crate::users::X) {
        return Err(-err::EACCES);
    }
    Ok(())
}

/// Program path and arguments of `SPAWN` / `SPAWN_EX`. Bare names are
/// searched in /sys/apps and /home/apps, there also as an app file (`NAME.oapp`).
fn spawn_args(c: Cred, path: usize, plen: usize, args: usize, alen: usize) -> Result<(String, Vec<String>), isize> {
    let p = path_arg(path, plen)?;
    if alen > user::MAX_STR {
        return Err(-err::E2BIG); // never pass a silently truncated argument list
    }
    let argv: Vec<String> = if alen > 0 {
        let s = user::read_str(args, alen)?;
        // Each one ends with a NUL; an empty one is an argument as well.
        s.strip_suffix('\0').unwrap_or(&s).split('\0').map(String::from).collect()
    } else {
        Vec::new()
    };
    let resolved = if fs::stat(&p).is_ok_and(|s| s.is_dir == 0) { p } else { program_named(p.rsplit('/').next().unwrap_or("")).ok_or(-err::ENOENT)? };
    // The program must be reachable and executable for the one that it runs as.
    may_start(c, &resolved)?;
    Ok((resolved, argv))
}

fn sys_spawn(path: usize, plen: usize, args: usize, alen: usize) -> SysResult {
    let (resolved, argv) = spawn_args(cred(), path, plen, args, alen)?;
    proc::spawn(&resolved, &argv, proc::current_pid()).map(|pid| pid as isize)
}

fn sys_spawn_ex(path: usize, plen: usize, args: usize, alen: usize, exp: usize) -> SysResult {
    let ex: abi::SpawnEx = user::read_val(exp)?;
    let p = cur();
    let mut opts = proc::SpawnOpts::default();
    if ex.flags & !(abi::spawn::ENV | abi::spawn::AS | abi::spawn::TYPED) != 0 {
        return Err(-err::EINVAL);
    }
    opts.typed = ex.flags & abi::spawn::TYPED != 0;
    if ex.flags & abi::spawn::AS != 0 {
        opts.cred = Some(other_user(&user::read_val(exp)?)?);
    }
    let (resolved, argv) = spawn_args(opts.cred.unwrap_or(p.cred()), path, plen, args, alen)?;
    for (i, &fd) in ex.stdio.iter().enumerate() {
        if fd >= 0 {
            opts.stdio[i] = Some(p.get_fd(fd as usize)?);
        }
    }
    if ex.cwd_len > 0 {
        let c = path_arg(ex.cwd_ptr as usize, ex.cwd_len as usize)?;
        if fs::stat(&c)?.is_dir == 0 {
            return Err(-err::ENOTDIR);
        }
        opts.cwd = Some(c);
    }
    if ex.flags & abi::spawn::ENV != 0 {
        opts.env = Some(spawn_env(&user::read_val(exp)?)?);
    }
    proc::spawn_ex(&resolved, &argv, p.pid, opts).map(|pid| pid as isize)
}

/// Whom a program of root starts another one as. A sandbox forbids it like `SETUID`.
fn other_user(ex: &abi::SpawnAs) -> Result<Cred, isize> {
    crate::sandbox::check_call(sys::SETUID)?;
    if !cred().is_root() {
        return Err(-err::EPERM);
    }
    if ex.uid == abi::user::KEEP || ex.gid == abi::user::KEEP {
        return Err(-err::EINVAL);
    }
    Ok(Cred { uid: ex.uid, gid: ex.gid })
}

/// The environment variables of `SPAWN_EX`, checked: `GETENV` gives them to the program as they are.
fn spawn_env(ex: &abi::SpawnEnv) -> Result<String, isize> {
    if ex.env_len > abi::env::MAX as u64 {
        return Err(-err::E2BIG);
    }
    let bytes = user::read_bytes(ex.env_ptr as usize, ex.env_len as usize)?;
    String::from_utf8(bytes).ok().filter(|s| abi::env::is_valid(s)).ok_or(-err::EINVAL)
}

fn sys_pipe(out: usize, flags: usize) -> SysResult {
    use abi::pipe::*;
    let (r, w) = crate::pipe::new(flags & NONBLOCK_READ != 0, flags & NONBLOCK_WRITE != 0);
    let p = cur();
    let rfd = p.alloc_fd(FdObj::Pipe(r))?;
    let wfd = match p.alloc_fd(FdObj::Pipe(w)) {
        Ok(f) => f,
        Err(e) => {
            let _ = p.take_fd(rfd);
            return Err(e);
        }
    };
    user::write_val(out, &[rfd as u32, wfd as u32])?;
    Ok(0)
}

fn sys_dup2(old: usize, new: usize) -> SysResult {
    let p = cur();
    let o = p.get_fd(old)?;
    if old != new {
        p.set_fd(new, o)?;
    }
    Ok(new as isize)
}

fn sys_getargs(buf: usize, len: usize) -> SysResult {
    let p = cur();
    let mut s = String::new();
    for a in &p.args {
        s.push_str(a);
        s.push('\0');
    }
    let b = s.as_bytes();
    let n = b.len().min(len);
    user::copy_to_user(buf, &b[..n])?;
    Ok(b.len() as isize)
}

fn sys_getenv(buf: usize, len: usize) -> SysResult {
    let p = cur();
    let b = p.env.as_ref().ok_or(-err::ENOENT)?.as_bytes();
    user::copy_to_user(buf, &b[..b.len().min(len)])?;
    Ok(b.len() as isize)
}

fn sys_program_file(pid: usize, buf: usize, len: usize) -> SysResult {
    let p = if pid == 0 { cur() } else { proc::get(pid as u32).ok_or(-err::ESRCH)? };
    let c = cred();
    if c.uid != 0 && c.uid != p.cred().uid {
        return Err(-err::EPERM);
    }
    let b = p.path.as_bytes();
    user::copy_to_user(buf, &b[..b.len().min(len)])?;
    Ok(b.len() as isize)
}

fn sys_ps(buf: usize, max: usize) -> SysResult {
    let infos: Vec<_> = proc::infos().into_iter().filter(|i| proc::get(i.pid).is_some_and(|p| crate::sandbox::sees(&p))).collect();
    let n = infos.len().min(max);
    user::write_slice(buf, &infos[..n])?;
    Ok(infos.len() as isize)
}

fn sys_mmap(len: usize, prot: usize) -> SysResult {
    if len == 0 || len > (1usize << 40) {
        return Err(-err::EINVAL);
    }
    let fl = crate::mm::prot_flags(prot)?;
    let p = cur();
    let mut a = p.aspace.lock();
    a.mmap_anon(len, fl).map(|v| v as isize).map_err(|_| -err::ENOMEM)
}

fn sys_mprotect(addr: usize, len: usize, prot: usize) -> SysResult {
    let fl = crate::mm::prot_flags(prot)?;
    let p = cur();
    let mut a = p.aspace.lock();
    a.protect(addr, len, fl).map(|_| 0).map_err(|_| -err::EINVAL)
}

fn sys_getrandom(buf: usize, len: usize) -> SysResult {
    let mut tmp = [0u8; 256];
    let mut done = 0;
    while done < len {
        let n = (len - done).min(tmp.len());
        crate::random::fill(&mut tmp[..n]);
        user::copy_to_user(buf + done, &tmp[..n])?;
        done += n;
    }
    Ok(len as isize)
}

fn sys_munmap(addr: usize, len: usize) -> SysResult {
    let p = cur();
    let mut a = p.aspace.lock();
    // Window buffers (shared areas) are released with WIN_DESTROY only.
    match a.unmap_anon(addr, len) {
        // Gone for the program in any case.
        Ok(()) | Err(VmError::Busy) => Ok(0),
        Err(_) => Err(-err::EINVAL),
    }
}

fn sys_open(path: usize, len: usize, flags: usize) -> SysResult {
    let p = path_arg(path, len)?;
    let f = fs::open_as(cred(), &p, flags)?;
    cur().alloc_fd(FdObj::File(f)).map(|fd| fd as isize)
}

const CHUNK: usize = 64 * 1024;

fn sys_read(fd: usize, buf: usize, len: usize) -> SysResult {
    match cur().get_fd(fd)? {
        FdObj::File(f) => {
            let mut tmp = alloc::vec![0u8; len.min(CHUNK)];
            let n = f.read(&mut tmp)?;
            user::copy_to_user(buf, &tmp[..n])?;
            Ok(n as isize)
        }
        // By its number: a wait does not hold it open against a close in another thread.
        FdObj::Socket(s) => {
            let id = s.id();
            drop(s);
            crate::net::recv(id, buf, len, None)
        }
        FdObj::Audio(_) | FdObj::Shm(_) | FdObj::Gpu(_) => Err(-err::EINVAL),
        // A listener carries no data: LOCAL_ACCEPT gives the connections.
        FdObj::Listener(_) => Err(-err::ENOTCONN),
        FdObj::Pipe(e) => e.read_user(buf, len),
        FdObj::Local(c) => c.read_user(buf, len),
        FdObj::Pty(e) => e.read_user(buf, len),
    }
}

fn sys_write(fd: usize, buf: usize, len: usize) -> SysResult {
    match cur().get_fd(fd)? {
        FdObj::File(f) => {
            let mut done = 0;
            while done < len {
                let n = (len - done).min(CHUNK);
                let data = user::read_bytes(buf + done, n)?;
                // An error after earlier chunks were written (the disk filled
                // up) reports what was written, as POSIX asks.
                let w = match f.write(&data) {
                    Ok(w) => w,
                    Err(_) if done > 0 => break,
                    Err(e) => return Err(e),
                };
                done += w;
                if w < n {
                    break;
                }
            }
            Ok(done as isize)
        }
        FdObj::Socket(s) => {
            let id = s.id();
            drop(s);
            crate::net::send(id, buf, len)
        }
        FdObj::Audio(s) => {
            let id = s.id();
            drop(s);
            crate::audio::write(id, buf, len)
        }
        FdObj::Pipe(e) => e.write_user(buf, len),
        FdObj::Local(c) => c.write_user(buf, len),
        FdObj::Pty(e) => e.write_user(buf, len),
        // Shared memory is used through MMAP_FD.
        FdObj::Shm(_) | FdObj::Gpu(_) => Err(-err::EINVAL),
        FdObj::Listener(_) => Err(-err::ENOTCONN),
    }
}

fn sys_close(fd: usize) -> SysResult {
    let p = cur();
    let o = p.take_fd(fd)?;
    crate::filelock::closed(&p, &o);
    if let FdObj::File(f) = &o
        && f.flags & abi::open::WRITE != 0
    {
        let _ = f.inode.sync();
    }
    let gpu = matches!(o, FdObj::Gpu(_));
    drop(o);
    if gpu {
        crate::drivers::virtio::gpu3d::tidy();
    }
    Ok(0)
}

fn sys_seek(fd: usize, off: i64, whence: usize) -> SysResult {
    match cur().get_fd(fd)? {
        FdObj::File(f) => f.seek(off, whence).map(|o| o as isize),
        _ => Err(-err::ESPIPE),
    }
}

fn sys_readdir(fd: usize, buf: usize, max: usize) -> SysResult {
    match cur().get_fd(fd)? {
        FdObj::File(f) => {
            let ents = f.readdir(max.min(256))?;
            user::write_slice(buf, &ents)?;
            Ok(ents.len() as isize)
        }
        _ => Err(-err::ENOTDIR),
    }
}

fn sys_rename(a: usize, al: usize, b: usize, bl: usize) -> SysResult {
    let pa = path_arg(a, al)?;
    let pb = path_arg(b, bl)?;
    fs::rename_as(cred(), &pa, &pb).map(|_| 0)
}

fn sys_stat(path: usize, len: usize, out: usize) -> SysResult {
    let p = path_arg(path, len)?;
    let st = fs::lookup_as(cred(), &p)?.stat();
    user::write_val(out, &st)?;
    Ok(0)
}

fn sys_fcntl(fd: usize, cmd: usize, arg: usize) -> SysResult {
    use abi::open::{NONBLOCK, READ, WRITE};
    let p = cur();
    let o = p.get_fd(fd)?;
    let waits = |nonblock: bool| if nonblock { NONBLOCK } else { 0 };
    match cmd {
        abi::fcntl::DUPFD => p.alloc_fd_from(arg, o).map(|n| n as isize),
        abi::fcntl::GETFL => Ok(match o {
            FdObj::File(f) => f.status(),
            FdObj::Pipe(e) => waits(e.nonblock()) | if e.is_write_end() { WRITE } else { READ },
            FdObj::Socket(s) => READ | WRITE | waits(crate::net::nonblock(s.id())),
            FdObj::Local(c) => READ | WRITE | waits(c.nonblock()),
            FdObj::Listener(l) => READ | WRITE | waits(l.nonblock.load(Relaxed)),
            FdObj::Pty(e) => READ | WRITE | waits(e.nonblock.load(Relaxed)),
            FdObj::Shm(_) | FdObj::Gpu(_) => READ | WRITE,
            FdObj::Audio(_) => WRITE,
        } as isize),
        abi::fcntl::SETFL => {
            let on = arg & NONBLOCK != 0;
            match o {
                FdObj::File(f) => f.set_status(arg),
                FdObj::Pipe(e) => e.set_nonblock(on),
                FdObj::Socket(s) => crate::net::set_nonblock(s.id(), on)?,
                FdObj::Local(c) => c.set_nonblock(on),
                FdObj::Listener(l) => l.nonblock.store(on, Relaxed),
                FdObj::Pty(e) => e.nonblock.store(on, Relaxed),
                FdObj::Shm(_) | FdObj::Gpu(_) | FdObj::Audio(_) if on => return Err(-err::EINVAL),
                FdObj::Shm(_) | FdObj::Gpu(_) | FdObj::Audio(_) => {}
            }
            Ok(0)
        }
        _ => Err(-err::EINVAL),
    }
}

fn sys_ftruncate(fd: usize, size: u64) -> SysResult {
    match cur().get_fd(fd)? {
        FdObj::File(f) if f.flags & abi::open::WRITE == 0 => Err(-err::EBADF),
        FdObj::File(f) => f.inode.truncate(size).map(|_| 0),
        _ => Err(-err::EINVAL),
    }
}

fn sys_fstat(fd: usize, out: usize) -> SysResult {
    let st = match cur().get_fd(fd)? {
        FdObj::File(f) => f.inode.stat(),
        FdObj::Shm(o) => abi::Stat { size: o.len() as u64, ..Default::default() },
        _ => abi::Stat::default(),
    };
    user::write_val(out, &st)?;
    Ok(0)
}

/// A file without a number gets one from its path, so that programs can tell files apart.
fn numbered(mut i: abi::FileInfo, path: &str) -> abi::FileInfo {
    if i.ino == 0 {
        // FNV-1a.
        i.ino = path.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)) | 1;
    }
    i
}

fn sys_file_info(path: usize, len: usize, follow: usize, out: usize) -> SysResult {
    let p = path_arg(path, len)?;
    let i = if follow != 0 { fs::lookup_as(cred(), &p) } else { fs::lookup_nofollow_as(cred(), &p) }?;
    user::write_val(out, &numbered(i.info(), &p))?;
    Ok(0)
}

fn sys_fd_info(fd: usize, out: usize) -> SysResult {
    use abi::kind::*;
    let c = cred();
    let of = |kind: u8| abi::FileInfo { kind, uid: c.uid, gid: c.gid, mode: 0o600, links: 1, ..Default::default() };
    let i = match cur().get_fd(fd)? {
        FdObj::File(f) => numbered(f.inode.info(), &f.path),
        FdObj::Shm(o) => abi::FileInfo { size: o.len() as u64, ..of(FILE) },
        FdObj::Pipe(_) => of(PIPE),
        FdObj::Socket(_) | FdObj::Local(_) | FdObj::Listener(_) => of(SOCKET),
        FdObj::Pty(_) => of(TERMINAL),
        FdObj::Audio(_) | FdObj::Gpu(_) => of(DEVICE),
    };
    user::write_val(out, &i)?;
    Ok(0)
}

fn sys_set_times(path: usize, len: usize, follow: usize, times: usize) -> SysResult {
    let t: abi::FileTimes = user::read_val(times)?;
    let i = fs::lookup_change_as(cred(), &path_arg(path, len)?, follow != 0)?;
    fs::set_times_as(cred(), &i, &t).map(|_| 0)
}

fn sys_fd_set_times(fd: usize, times: usize) -> SysResult {
    let t: abi::FileTimes = user::read_val(times)?;
    let FdObj::File(f) = cur().get_fd(fd)? else { return Err(-err::EINVAL) };
    // In a sandbox a file that may only be read can be open.
    if f.flags & abi::open::WRITE == 0 && cur().sandbox.lock().is_some() {
        return Err(-err::EACCES);
    }
    fs::set_times_as(cred(), &f.inode, &t).map(|_| 0)
}

fn sys_link(old: usize, olen: usize, new: usize, nlen: usize) -> SysResult {
    let (a, b) = (path_arg(old, olen)?, path_arg(new, nlen)?);
    fs::link_as(cred(), &a, &b).map(|_| 0)
}

fn sys_chdir(path: usize, len: usize) -> SysResult {
    let p = path_arg(path, len)?;
    let c = cred();
    let st = fs::lookup_as(c, &p)?.stat();
    if st.is_dir == 0 {
        return Err(-err::ENOTDIR);
    }
    if !crate::users::may(c, &st, crate::users::X) {
        return Err(-err::EACCES);
    }
    *cur().cwd.lock() = p;
    Ok(0)
}

fn sys_getcwd(buf: usize, len: usize) -> SysResult {
    let cwd = cur().cwd.lock().clone();
    if len < cwd.len() {
        return Err(-err::ERANGE);
    }
    user::copy_to_user(buf, cwd.as_bytes())?;
    Ok(cwd.len() as isize)
}

fn sys_symlink(target: usize, tlen: usize, link: usize, llen: usize) -> SysResult {
    // The target is stored as written (relative targets stay relative).
    if tlen > abi::MAX_PATH {
        return Err(-err::ENAMETOOLONG);
    }
    let t = user::read_str(target, tlen)?;
    let l = path_arg(link, llen)?;
    fs::symlink_as(cred(), &t, &l).map(|_| 0)
}

fn sys_readlink(path: usize, plen: usize, buf: usize, len: usize) -> SysResult {
    let p = path_arg(path, plen)?;
    let t = fs::lookup_nofollow_as(cred(), &p)?.readlink()?;
    if len < t.len() {
        return Err(-err::ERANGE);
    }
    user::copy_to_user(buf, t.as_bytes())?;
    Ok(t.len() as isize)
}

fn sys_fsync(fd: usize) -> SysResult {
    match cur().get_fd(fd)? {
        FdObj::File(f) => f.inode.sync().map(|_| 0),
        _ => Ok(0),
    }
}

fn sys_mounts(buf: usize, len: usize) -> SysResult {
    let mut s = String::new();
    for (path, src, kind) in fs::mounts() {
        s.push_str(&alloc::format!("{} {} {}\n", path, src, kind));
    }
    let b = s.as_bytes();
    let n = b.len().min(len);
    user::copy_to_user(buf, &b[..n])?;
    Ok(n as isize)
}

fn sys_disk_space(path: usize, len: usize, out: usize) -> SysResult {
    let p = path_arg(path, len)?;
    let (total, free) = fs::lookup_as(cred(), &p)?.space()?;
    // The free count comes from the disk and may be damaged.
    user::write_val(out, &abi::DiskSpace { total, free: free.min(total) })?;
    Ok(0)
}

fn sys_sysinfo(out: usize) -> SysResult {
    let (total, free) = crate::mm::frame::stats();
    let mut i = abi::SysInfo {
        total_mem: total as u64,
        free_mem: free as u64,
        kernel_heap: crate::mm::heap::used_bytes() as u64,
        uptime_ms: crate::hal::now_ms(),
        ncpu: crate::percpu::online_count() as u32,
        nproc: proc::all().len() as u32,
        arch: crate::arch::ABI_ARCH,
        ..Default::default()
    };
    let v = abi::VERSION.as_bytes();
    i.version[..v.len()].copy_from_slice(v);
    user::write_val(out, &i)?;
    Ok(0)
}

fn sys_cpu_stats(buf: usize, max: usize) -> SysResult {
    let v = proc::cpu_times();
    user::write_slice(buf, &v[..v.len().min(max)])?;
    Ok(v.len() as isize)
}

/// DISK_CHECK: check / repair the FAT or ext4 volume mounted at a path and copy the
/// report text out (truncated to `len`); returns the full report length.
fn sys_disk_check(path: usize, plen: usize, flags: usize, buf: usize, len: usize) -> SysResult {
    let p = path_arg(path, plen)?;
    let report = match fs::ext4::check_mounted(&p, flags & abi::disk_check::REPAIR != 0) {
        Some(r) => r?,
        None => fs::fat::check_mounted(&p, &fs::fat::check_options(flags))?,
    };
    let b = report.as_bytes();
    user::copy_to_user(buf, &b[..b.len().min(len)])?;
    Ok(b.len() as isize)
}

fn sys_disk_list(buf: usize, len: usize) -> SysResult {
    let mut s = String::new();
    let mounts = fs::mounts();
    for d in crate::drivers::block::disks() {
        let name = d.name();
        let mut flags = String::new();
        if d.removable() {
            flags.push(abi::disk::REMOVABLE);
        }
        if crate::drivers::block::is_boot_disk(&name) {
            flags.push(abi::disk::BOOT);
        }
        if crate::drivers::block::has_mounted_volume(&name, &mounts) {
            flags.push(abi::disk::MOUNTED);
        }
        if flags.is_empty() {
            flags.push('-');
        }
        let model: String = d.model().chars().filter(|c| *c != '\t' && *c != '\n').collect();
        s.push_str(&alloc::format!("{}\t{}\t{}\t{}\n", name, d.sectors(), flags, model));
    }
    let b = s.as_bytes();
    user::copy_to_user(buf, &b[..b.len().min(len)])?;
    Ok(b.len() as isize)
}

/// DISK_OPEN: raw access to a whole disk, for the installer.
fn sys_disk_open(name: usize, nlen: usize, flags: usize) -> SysResult {
    if nlen == 0 || nlen > 64 {
        return Err(-err::EINVAL);
    }
    let n = user::read_bytes(name, nlen)?;
    let name = core::str::from_utf8(&n).map_err(|_| -err::EINVAL)?;
    let rw = abi::open::READ | abi::open::WRITE;
    if flags & !rw != 0 || flags & rw == 0 {
        return Err(-err::EINVAL);
    }
    if cred().uid != abi::user::ROOT {
        return Err(-err::EPERM);
    }
    let inode = crate::drivers::block::open_raw(name, flags & abi::open::WRITE != 0)?;
    let f = alloc::sync::Arc::new(fs::OpenFile::new(inode, flags));
    cur().alloc_fd(FdObj::File(f)).map(|fd| fd as isize)
}

fn sys_boot_file(which: usize, off: usize, buf: usize, len: usize) -> SysResult {
    let data = crate::drivers::block::boot_file(which)?;
    if len == 0 {
        return Ok(data.len() as isize);
    }
    let start = off.min(data.len());
    let end = start + len.min(data.len() - start).min(CHUNK);
    user::copy_to_user(buf, &data[start..end])?;
    Ok((end - start) as isize)
}

fn sys_dmesg(buf: usize, len: usize) -> SysResult {
    let mut tmp = alloc::vec![0u8; len.min(128 * 1024)];
    let n = crate::log::read(&mut tmp);
    user::copy_to_user(buf, &tmp[..n])?;
    Ok(n as isize)
}

fn sys_log(buf: usize, len: usize) -> SysResult {
    let s = user::read_bytes(buf, len.min(4096))?;
    let p = cur();
    let text = core::str::from_utf8(&s).unwrap_or("<invalid utf-8>");
    klog!("[{}:{}] {}", p.name, p.pid, text.trim_end());
    Ok(len as isize)
}
