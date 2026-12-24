//! Ochre kernel <-> userspace ABI.
//!
//! Everything here is `#[repr(C)]` and shared verbatim by the kernel and by
//! applications (through `rt`). Syscall convention:
//!
//! * x86_64:  `syscall`, number in `rax`, args in `rdi rsi rdx r10 r8 r9`, result in `rax`.
//! * aarch64: `svc #0`,  number in `x8`,  args in `x0..x5`,               result in `x0`.
//!
//! Results are `isize`; negative values are `-errno` (see [`err`]).
#![no_std]

/// Syscall numbers.
pub mod sys {
    // process
    pub const EXIT: usize = 1;
    pub const SPAWN: usize = 2;
    pub const KILL: usize = 3;
    pub const WAIT: usize = 4;
    pub const GETPID: usize = 5;
    pub const YIELD: usize = 6;
    pub const SLEEP: usize = 7;
    pub const THREAD_CREATE: usize = 8;
    pub const THREAD_EXIT: usize = 9;
    pub const PS: usize = 10;
    pub const FUTEX_WAIT: usize = 11;
    pub const FUTEX_WAKE: usize = 12;
    pub const GETARGS: usize = 13;
    pub const GETTID: usize = 14;
    /// Set process flags (bit 0: do not show a crash dialog for this process).
    pub const PROC_FLAGS: usize = 15;
    /// Spawn with stdio descriptors and a working directory:
    /// (path, path_len, args, args_len, *const [`SpawnEx`](crate::SpawnEx)) -> pid.
    /// With [`spawn::ENV`](crate::spawn::ENV) also environment variables.
    pub const SPAWN_EX: usize = 16;
    /// Install a signal handler: `(signal, handler, restorer)` -> previous handler.
    /// `handler` is [`sig::DFL`](crate::sig::DFL), [`sig::IGN`](crate::sig::IGN) or a user
    /// address; `restorer` (called when the handler returns) must issue `SIG_RETURN`.
    pub const SIG_ACTION: usize = 17;
    /// Change the calling thread's blocked signals: `(how, set)` -> previous set
    /// (`how` from [`sig`](crate::sig): `BLOCK`, `UNBLOCK`, `SETMASK`).
    pub const SIG_MASK: usize = 18;
    /// Return from a signal handler (only valid from the restorer).
    pub const SIG_RETURN: usize = 19;
    // memory
    pub const MMAP: usize = 20;
    pub const MUNMAP: usize = 21;
    /// Change the permissions of mapped memory (W^X still enforced).
    pub const MPROTECT: usize = 22;
    // files
    pub const OPEN: usize = 30;
    pub const READ: usize = 31;
    pub const WRITE: usize = 32;
    pub const CLOSE: usize = 33;
    pub const SEEK: usize = 34;
    pub const READDIR: usize = 35;
    pub const MKDIR: usize = 36;
    pub const UNLINK: usize = 37;
    pub const RENAME: usize = 38;
    pub const STAT: usize = 39;
    pub const FSYNC: usize = 40;
    pub const MOUNTS: usize = 41;
    /// Create a pipe: (*mut [u32; 2] (read fd, write fd), flags: [`pipe`](crate::pipe)).
    pub const PIPE: usize = 42;
    /// Make descriptor `new` refer to what `old` refers to: (old, new) -> new.
    pub const DUP2: usize = 43;
    /// Wait until descriptors are ready: `(*mut [PollFd](crate::PollFd), count, timeout_ms)`
    /// -> number of entries with events (`timeout_ms` = `usize::MAX` waits forever, 0 never
    /// waits). At most [`poll::MAX_FDS`](crate::poll::MAX_FDS) entries.
    pub const POLL: usize = 44;
    /// Duplicate a descriptor onto the lowest free number: `(fd)` -> new fd.
    pub const DUP: usize = 45;
    /// Descriptor control: `(fd, cmd, arg)`, `cmd` from [`fcntl`](crate::fcntl).
    pub const FCNTL: usize = 46;
    /// Set the size of an open file: `(fd, size)`. Growing fills with zeros.
    pub const FTRUNCATE: usize = 47;
    /// [`Stat`](crate::Stat) of an open file: `(fd, *mut Stat)`.
    pub const FSTAT: usize = 48;
    /// Change the working directory: `(path, path_len)`.
    pub const CHDIR: usize = 49;
    // windows
    pub const WIN_CREATE: usize = 50;
    pub const WIN_PRESENT: usize = 51;
    pub const WIN_DESTROY: usize = 52;
    pub const EVENT_WAIT: usize = 53;
    pub const WIN_SET_TITLE: usize = 54;
    pub const WIN_MOVE: usize = 55;
    /// `(text, len, flags)`: [`crate::clip::SECRET`], or 0.
    pub const CLIP_SET: usize = 56;
    /// `(buf, len, flags)` -> bytes. [`crate::clip::SHOWN`]: `EPERM` if it is a secret.
    pub const CLIP_GET: usize = 57;
    pub const SCREEN_INFO: usize = 58;
    pub const SCREEN_CAPTURE: usize = 59;
    pub const WIN_RESIZE: usize = 60;
    pub const WM_CONFIG: usize = 61;
    pub const WIN_INFO: usize = 62;
    pub const TIMER_SET: usize = 63;
    /// Compositor statistics: `(*mut WmStats)` -> 0.
    pub const WM_STATS: usize = 64;
    /// `win_set_cursor(id, shape)`: the pointer shape ([`crate::cursor`]) over
    /// the window's client area. Unknown shapes: `EINVAL`.
    pub const WIN_SET_CURSOR: usize = 65;
    /// `NOTIFY(title, title_len, body, body_len, action, action_len)` -> id.
    /// Shown as a toast (unless Do Not Disturb is on) and kept in the list;
    /// clicking the toast starts the action (`program [argument]`). Title
    /// ≤ 100 characters, body ≤ 500, action ≤ 256 bytes; more than 10 posts
    /// a minute from one process: `EAGAIN`. From a sandbox the action is left out.
    pub const NOTIFY: usize = 66;
    /// `NOTIFY_LIST(buf, len)` -> full length of the list as text, newest
    /// first: `id \t unix time \t app \t title \t body` lines (line breaks
    /// in the body as `\r`).
    pub const NOTIFY_LIST: usize = 67;
    /// `NOTIFY_CLEAR(id)`: remove one notification, or all with 0.
    pub const NOTIFY_CLEAR: usize = 68;
    /// `LOCK_SCREEN()`: lock the screen (as Win+L does).
    pub const LOCK_SCREEN: usize = 69;
    // network
    pub const SOCKET: usize = 70;
    pub const CONNECT: usize = 71;
    pub const SEND: usize = 72;
    pub const RECV: usize = 73;
    pub const RESOLVE: usize = 74;
    pub const NET_INFO: usize = 75;
    pub const PING: usize = 76;
    /// PING6(addr: *const [u8; 16], seq, timeout_ms) -> RTT in µs (ICMPv6 echo).
    pub const PING6: usize = 77;
    /// NET_INFO6(out: *mut NetInfo6): the interface's IPv6 addresses and router.
    pub const NET_INFO6: usize = 78;
    // audio
    pub const AUDIO_OPEN: usize = 80;
    pub const AUDIO_WRITE: usize = 81;
    pub const AUDIO_INFO: usize = 82;
    pub const AUDIO_VOLUME: usize = 83;
    // system
    pub const TIME: usize = 90;
    pub const UPTIME: usize = 91;
    pub const SYSINFO: usize = 92;
    pub const SHUTDOWN: usize = 93;
    pub const REBOOT: usize = 94;
    pub const DMESG: usize = 95;
    pub const LOG: usize = 96;
    pub const SET_TIME: usize = 97;
    pub const CONFIG_GET: usize = 98;
    pub const CONFIG_SET: usize = 99;
    pub const CPU_STATS: usize = 100;
    /// Fill a buffer with cryptographically secure random bytes.
    pub const GETRANDOM: usize = 101;
    /// Check (and optionally repair) the FAT or ext4 volume mounted at a path:
    /// `(path, path_len, flags, out, out_len)`, flags from [`disk_check`](super::disk_check).
    /// Writes the report text to `out` (truncated) and returns its full length.
    pub const DISK_CHECK: usize = 102;
    /// Boot mode: 0 = normal, 1 = recovery (kernel command line `recovery`).
    pub const BOOT_MODE: usize = 103;
    /// Send a signal to a process: `(pid, signal)`. Signal 0 only checks that it exists.
    pub const SIG_SEND: usize = 104;
    /// The working directory: `(buf, len)` -> its length (`ERANGE` if `len` is too small).
    pub const GETCWD: usize = 105;
    /// Create a symbolic link: `(target, target_len, link_path, link_path_len)`.
    pub const SYMLINK: usize = 106;
    /// A link's target: `(path, path_len, buf, len)` -> its length (`ERANGE` if `len` is too small).
    pub const READLINK: usize = 107;
    /// Like `STAT`, but a symbolic link as the last component is described itself
    /// (`is_link` set): `(path, path_len, *mut Stat)`.
    pub const LSTAT: usize = 108;
    /// New shared memory object of `len` bytes (zero-filled): `(len)` -> descriptor.
    /// Pass the descriptor to a child at spawn to share it.
    pub const SHM_CREATE: usize = 109;
    /// Map a descriptor: `(fd, len, prot, offset)` -> address. Shared memory is
    /// mapped shared; a regular file is copied into a private area.
    pub const MMAP_FD: usize = 110;
    /// Listen for local connections under a name: `(name, name_len, backlog)`
    /// -> descriptor. Names are their own space (not files), at most
    /// [`local::MAX_NAME`](crate::local::MAX_NAME) bytes; `EADDRINUSE` if taken.
    pub const LOCAL_LISTEN: usize = 111;
    /// Connect to a listening name: `(name, name_len, flags)` -> descriptor of
    /// a two-way byte stream. `ECONNREFUSED` if nobody listens, `EAGAIN` if its
    /// queue is full.
    pub const LOCAL_CONNECT: usize = 112;
    /// Take the next connection of a listener: `(fd, flags)` -> descriptor.
    /// Waits unless `local::NONBLOCK` (`EAGAIN`); a signal ends the wait (`EINTR`).
    pub const LOCAL_ACCEPT: usize = 113;
    /// A connected pair of local sockets: `(*mut [u32; 2], flags)`.
    pub const SOCKETPAIR: usize = 114;
    /// Who has the other end of a connected local socket: `(fd, what)`, see
    /// [`local::PEER_PID`](crate::local::PEER_PID).
    pub const LOCAL_PEER: usize = 115;
    /// New pseudo-terminal: `(*mut [u32; 2], flags)` <- (master, slave);
    /// `flags`: [`pty::MASTER_NONBLOCK`](crate::pty::MASTER_NONBLOCK). The program
    /// that shows the terminal keeps the master; the slave becomes the
    /// standard I/O of the programs running in it.
    pub const PTY_OPEN: usize = 116;
    /// Pseudo-terminal control on either end: `(fd, pty::cmd, arg)`. `ENOTTY`
    /// on anything else, which is also how a program learns it is not on a terminal.
    pub const PTY_CTL: usize = 117;
    /// `()` -> the caller's user id.
    pub const GETUID: usize = 118;
    /// `()` -> the caller's group id.
    pub const GETGID: usize = 119;
    /// `(uid)`: only root may change it (to anything); others only to itself.
    /// Children spawned afterwards inherit it.
    pub const SETUID: usize = 120;
    /// `(gid)`: as `SETUID`.
    pub const SETGID: usize = 121;
    /// `(path, path_len, mode)`: permission bits (`0o7777` at most); owner or root.
    pub const CHMOD: usize = 122;
    /// `(path, path_len, uid, gid)`: root only; [`user::KEEP`](crate::user::KEEP)
    /// leaves one unchanged.
    pub const CHOWN: usize = 123;
    /// `(password, len)`: become root, for programs like `admin`. The password
    /// is the caller's own, and its account must be an administrator.
    /// `EACCES` when wrong or when no password is set; every failure waits a
    /// moment so passwords cannot be tried quickly.
    pub const ELEVATE: usize = 124;
    /// `(old, old_len, new, new_len)`: change the caller's own password
    /// (`old` empty when none is set yet; `new` empty removes it).
    pub const PASSWD: usize = 125;
    /// `(rules, len, allow)`: from now on this process and what it starts see only some
    /// files and may do only some things, see [`sandbox`](crate::sandbox). A second call
    /// can only take more away (`EPERM`).
    pub const SANDBOX: usize = 159;
    /// (name, len, password, len): root becomes this account. Returns its uid.
    pub const LOGIN: usize = 165;
    /// `SCREENS(*mut ScreenPlace, n)` -> how many screens there are: the place of each on the
    /// desktop ([`crate::ScreenPlace`]), the main one first. `SCREEN_INFO` and `SCREEN_CAPTURE`
    /// know only that one, which begins at (0, 0).
    pub const SCREENS: usize = 170;
    /// `SCREEN_PART(*const Rect, *mut u64, n)` -> pixels: a picture of a part of the desktop, over
    /// several screens if it is so large. What no screen shows is 0.
    pub const SCREEN_PART: usize = 171;
    /// `ACT_FOR(path, path_len, text, text_len, flags)`: from now on this thread, and the threads and
    /// programs that it starts, act for the script `path`, whose content is `text`: the user is asked
    /// about the script and not about the program that reads it ([`permission`](crate::permission)).
    /// This only ever takes rights away. With `path_len` 0 the last one ends (`EINVAL`: there is none).
    /// `EAGAIN` for more than [`permission::DEPTH`](crate::permission::DEPTH) in each other. `flags`:
    /// [`permission::TYPED`](crate::permission::TYPED).
    pub const ACT_FOR: usize = 180;
    /// `PERMISSION(op, …)`: what programs may do, `op` from [`permission::op`](crate::permission::op).
    pub const PERMISSION: usize = 181;
    /// `DRAG_START(window, kind, ptr, len)`: what the pressed button drags out of a window of the
    /// caller may go to other programs from now on ([`crate::drag`]). `EACCES` while that window
    /// does not hold the pressed button, or for a file that a sandboxed program may not read;
    /// `EBUSY` while something is dragged already. The window gets `ev::DRAG_END` in the end,
    /// except when it is let go over that window itself.
    pub const DRAG_START: usize = 230;
    /// `DRAG_ANSWER(window, effect)`: what a window would do with what is over it.
    pub const DRAG_ANSWER: usize = 231;
    /// `DRAG_TAKE(window, *mut u8, len)` -> length of what was dropped on a window. The data is
    /// copied and forgotten only when all of it fits; `ENOENT` when there is none.
    pub const DRAG_TAKE: usize = 232;
    /// `PRESS_KEY(code, ch, mods)`: press and let go of a key ([`crate::key`]) in the window that has
    /// the focus, for a keyboard on the screen. `ch` is the character that it types, or 0; `mods` are
    /// Shift, Ctrl and Alt. The window gets it as from the keyboard, but no shortcut of the system
    /// starts. The user is asked first ([`permission::INPUT`](crate::permission::INPUT)). `EBUSY`
    /// while the screen is locked or the user is asked something: a program never answers for the
    /// user. `ENOENT` if no window has the focus, `EPERM` if the window is of another account.
    pub const PRESS_KEY: usize = 233;
    /// `RESET(password, len)`: with the next start `/home` is emptied, so that the system is as
    /// after its installation; only the language stays. For root, or for an administrator in person:
    /// `EPERM` for a program that acts for itself, `EACCES` for a wrong password (empty if the
    /// account has none). `EPERM` also if `/home` cannot keep the wish (FAT).
    pub const RESET: usize = 240;
    /// `(uid, *mut u8, len)` -> length of the account name of `uid`
    /// (`ENOENT` for an unknown id).
    pub const USER_NAME: usize = 126;
    /// `(gid, *mut u8, len)` -> length of the name of group `gid` (`ENOENT` for an unknown one).
    pub const GROUP_NAME: usize = 127;
    /// `(*mut PowerInfo)`: power button, batteries, AC adapter and lid as
    /// ACPI reports them.
    pub const POWER_INFO: usize = 130;
    /// `(*mut u8, len)` -> length of a text list of the whole disks, one per
    /// line: `name\tsectors\tflags\tmodel`, flags letters from
    /// [`crate::disk`] (`-` for none).
    pub const DISK_LIST: usize = 131;
    /// `(name, name_len, flags)` -> descriptor for raw access to a whole disk
    /// (`open::READ`/`open::WRITE`); offsets and lengths must be multiples of
    /// 512 (`EINVAL`). Root only (`EPERM`); `ENOENT` for an unknown disk;
    /// `EBUSY` for the disk the system was started from, a disk with a
    /// mounted volume, or one already open for writing.
    pub const DISK_OPEN: usize = 132;
    /// `(which, offset, *mut u8, len)` -> bytes copied from a file the boot
    /// loader loaded ([`crate::boot_file`]); `len` 0 gives its size.
    /// `EINVAL` for an unknown `which`, `ENOENT` if it was not loaded.
    pub const BOOT_FILE: usize = 133;
    /// `(fd, port)` -> the port: give a socket its local port (0: a free one).
    /// `EADDRINUSE` if a bound socket of the same kind has it; `EINVAL` if the
    /// socket is already bound or connected.
    pub const NET_BIND: usize = 140;
    /// `(fd, backlog)`: a bound TCP socket waits for connections; `backlog`
    /// (1..=[`crate::sock::MAX_BACKLOG`]) connections may wait to be accepted.
    pub const NET_LISTEN: usize = 141;
    /// `(fd, *mut SockAddr or 0, timeout_ms)` -> descriptor of the next
    /// connection to a listening socket (its peer written to the address).
    /// `timeout_ms` 0: `EAGAIN` when none is waiting; `usize::MAX`: no limit.
    pub const NET_ACCEPT: usize = 142;
    /// `(fd, *const u8, len, *const SockAddr)` -> bytes sent: one UDP datagram
    /// (at most [`crate::sock::MAX_DATAGRAM`] bytes) to an address; binds a free
    /// port first if the socket has none.
    pub const NET_SENDTO: usize = 143;
    /// `(fd, *mut u8, len, *mut SockAddr or 0, timeout_ms)` -> bytes received:
    /// the next datagram on a bound UDP socket (a longer one is cut to `len`;
    /// a connected socket takes only its peer's). Timeout as `NET_ACCEPT`.
    pub const NET_RECVFROM: usize = 144;
    /// `(fd, *mut SockAddr)`: the socket's local address and port.
    pub const NET_SOCKNAME: usize = 145;
    /// `(fd, option, value)`: [`crate::sock::OPT_RECV_TIMEOUT`] /
    /// [`crate::sock::OPT_SEND_TIMEOUT`] in ms (`usize::MAX`: none; 0 is
    /// `EINVAL`; sockets start with 30 s), or [`crate::sock::OPT_NONBLOCK`]
    /// 0/1 (reads, sends and accepts give `EAGAIN` instead of waiting).
    pub const NET_SETOPT: usize = 146;
    /// `(fd, how)`: [`crate::sock::SHUT_READ`], [`crate::sock::SHUT_WRITE`]
    /// or [`crate::sock::SHUT_BOTH`] on a connected TCP socket (`ENOTCONN`
    /// if not connected).
    pub const NET_SHUTDOWN: usize = 147;
    // windows, continued
    /// `WIN_GLASS(id, *const Rect, radius)`: only this part of a `GLASS`
    /// window (in the window's coordinates) is frosted, has a shadow and
    /// takes clicks; elsewhere clicks reach the window only where it drew
    /// something.
    pub const WIN_GLASS: usize = 150;
    /// `WIN_ICON(id, *const Rect)`: where on the screen window `id` goes when
    /// it is minimized (desktop only).
    pub const WIN_ICON: usize = 151;
    /// `WIN_SNAPSHOT(id, buf, w, h)` -> `width << 16 | height` of a picture of
    /// window `id` that fits in `w` x `h` pixels (desktop only).
    pub const WIN_SNAPSHOT: usize = 152;
    /// `WIN_HEADER(id, *const [i32; 2], n)`: from where to where (x, in the
    /// window's coordinates) the title bar holds something of the program.
    /// Clicks there go to the program, elsewhere they move the window.
    pub const WIN_HEADER: usize = 155;
    /// `UNLOCK(password, len)`: check the password of the locked session; the
    /// answer is an `ev::LOCKED` (desktop only).
    pub const UNLOCK: usize = 153;
    /// `NOTIFY_OPEN(id)`: start the action of a notification as the user who
    /// posted it, and remove it (desktop only).
    pub const NOTIFY_OPEN: usize = 154;
    /// `PROGRAM_FILE(pid, buf, len)`: the path of the file that a process runs, 0 for the caller.
    /// Returns its length. That of other users is for root only (`EPERM`).
    pub const PROGRAM_FILE: usize = 156;
    /// `DISK_SPACE(path, path_len, *mut DiskSpace)`: how large the file system is that holds
    /// `path`, and how much of it is free ([`DiskSpace`](crate::DiskSpace)). `EINVAL` for one that
    /// is not on a disk (`/`, `/sys`, `/tmp`).
    pub const DISK_SPACE: usize = 157;
    /// `GETENV(buf, len)`: the environment variables that the caller was started with, in the form
    /// of [`env`](crate::env), cut at `len`. Returns their full length; `ENOENT` if it was given
    /// none, which is not the same as an empty list.
    pub const GETENV: usize = 158;

    /// `GPU_OPEN(caps, len)`: a context for drawing on the graphics card; writes what the card can
    /// do (`struct virgl_caps_v2`, cut at `len`) and returns a descriptor. `ENODEV` without a card
    /// that can.
    pub const GPU_OPEN: usize = 160;
    /// `GPU_CREATE(fd, &GpuResource, shm)`: a texture or buffer on the card, with a shared memory
    /// object behind it (or `usize::MAX`). Returns its number, which commands use.
    pub const GPU_CREATE: usize = 161;
    /// `GPU_FREE(fd, resource)`.
    pub const GPU_FREE: usize = 162;
    /// `GPU_SUBMIT(fd, commands, bytes)`: virgl commands, at most 2 MiB at a time.
    pub const GPU_SUBMIT: usize = 163;
    /// `GPU_COPY(fd, &GpuCopy)`: copies between a resource and the memory behind it. What was
    /// submitted before is done when it returns.
    pub const GPU_COPY: usize = 164;

    // Files, as POSIX has them.
    /// `FILE_INFO(path, path_len, follow, *mut FileInfo)`: [`FileInfo`](crate::FileInfo) of
    /// `path`; with `follow` 0, of the link itself.
    pub const FILE_INFO: usize = 200;
    /// `FD_INFO(fd, *mut FileInfo)`: the same of a descriptor of any kind.
    pub const FD_INFO: usize = 201;
    /// `SET_TIMES(path, path_len, follow, *const FileTimes)`: for the owner and root; with both
    /// [`times::NOW`](crate::times::NOW), for all who may write to it.
    pub const SET_TIMES: usize = 202;
    /// `FD_SET_TIMES(fd, *const FileTimes)`.
    pub const FD_SET_TIMES: usize = 203;
    /// `LINK(old, old_len, new, new_len)`: a second name for a file (a link is not followed).
    /// `EPERM` for a directory, for a file of others that the caller cannot read and write, and
    /// on a file system without such links.
    pub const LINK: usize = 204;
    /// `FILE_LOCK(fd, command, *mut FileLock)`: see [`lock`](crate::lock).
    pub const FILE_LOCK: usize = 205;
    /// `ITIMER(*const Timer, *mut Timer)`: starts, changes or stops (`value` 0) the process's
    /// timer, which raises `SIGALRM`, and writes what it was before. Either may be 0.
    pub const ITIMER: usize = 206;
}

/// Flags in [`sys::DISK_LIST`] lines.
pub mod disk {
    /// Removable (USB).
    pub const REMOVABLE: char = 'r';
    /// The system was started from it.
    pub const BOOT: char = 'b';
    /// A volume on it is mounted.
    pub const MOUNTED: char = 'm';
}

/// Files for [`sys::BOOT_FILE`].
pub mod boot_file {
    /// The kernel executable.
    pub const KERNEL: usize = 0;
    /// The initial RAM disk (`initrd.tar`).
    pub const INITRD: usize = 1;
}

/// Values of [`sys::BOOT_MODE`].
pub mod boot_mode {
    pub const NORMAL: isize = 0;
    /// Boot menu entry "recovery".
    pub const RECOVERY: isize = 1;
    /// Boot menu entry "install".
    pub const INSTALL: isize = 2;
}

/// Users and permissions.
pub mod user {
    /// The administrator account.
    pub const ROOT: u32 = 0;
    /// The account the desktop runs as (`user`, an administrator).
    pub const DEFAULT_UID: u32 = 1000;
    pub const DEFAULT_GID: u32 = 1000;
    /// `CHOWN`: leave this id unchanged.
    pub const KEEP: u32 = u32::MAX;
    /// Longest password accepted.
    pub const MAX_PASSWORD: usize = 256;
    /// Permission bits: read, write, execute (search for directories) for
    /// the owner, the group and others, then set-id and sticky bits.
    pub const S_IRUSR: u16 = 0o400;
    pub const S_IWUSR: u16 = 0o200;
    pub const S_IXUSR: u16 = 0o100;
    /// In a directory: only a file's owner (or root) may remove or rename it.
    pub const S_ISVTX: u16 = 0o1000;
}

/// Pseudo-terminals (`PTY_OPEN`, `PTY_CTL`).
///
/// Bytes written to the master are the keyboard: in canonical mode they are
/// collected into lines (Backspace erases, Ctrl+U clears the line, Enter or
/// Ctrl+D hands the line over, Ctrl+D on an empty line is end of file), echoed
/// back if `ECHO`, and Ctrl+C / Ctrl+\ send `SIGINT` / `SIGQUIT` to the
/// foreground process if `ISIG`. Bytes written to the slave are the screen:
/// a newline becomes carriage return + newline if `ONLCR`.
pub mod pty {
    /// Mode bits.
    pub const ECHO: usize = 1;
    pub const ICANON: usize = 2;
    pub const ISIG: usize = 4;
    pub const ONLCR: usize = 8;
    /// Carriage return typed becomes a newline.
    pub const ICRNL: usize = 16;
    /// A new terminal's mode, as a Unix terminal starts.
    pub const DEFAULT_MODE: usize = ECHO | ICANON | ISIG | ONLCR | ICRNL;
    /// Longest line being typed in canonical mode; further characters are dropped.
    pub const MAX_LINE: usize = 4096;
    /// `PTY_OPEN` flag: reading the master returns `EAGAIN` instead of waiting.
    pub const MASTER_NONBLOCK: usize = 1;

    /// `PTY_CTL` commands.
    pub mod cmd {
        /// -> mode bits.
        pub const GET_MODE: usize = 1;
        /// `arg` = mode bits (unknown bits: `EINVAL`).
        pub const SET_MODE: usize = 2;
        /// -> `rows << 16 | cols`.
        pub const GET_SIZE: usize = 3;
        /// `arg` = `rows << 16 | cols` (each 1..=4096); sends `SIGWINCH` to the
        /// foreground process when it changes.
        pub const SET_SIZE: usize = 4;
        /// -> process that gets the terminal's signals (0: none).
        pub const GET_FG: usize = 5;
        /// `arg` = pid (0 for none; `ESRCH` if it does not exist).
        pub const SET_FG: usize = 6;
    }
}

/// Local (same machine) stream sockets: `LOCAL_*` calls and `SOCKETPAIR`.
pub mod local {
    /// Longest name (as a Unix-domain socket path).
    pub const MAX_NAME: usize = 108;
    /// Names that begin like this can only be taken by root (`EPERM`), so that who connects to
    /// one knows that a program of the system answers.
    pub const SYSTEM: &str = "ochre.";
    /// Where the service manager listens.
    pub const SERVICES: &str = "ochre.services";
    /// Longest queue of connections waiting for `LOCAL_ACCEPT`.
    pub const MAX_BACKLOG: usize = 128;
    /// `LOCAL_PEER`: the process id (0 until it was accepted).
    pub const PEER_PID: usize = 0;
    /// `LOCAL_PEER`: the user that it ran as when it connected (`ENOTCONN` until it was accepted).
    pub const PEER_USER: usize = 1;
    /// Flag: reads, writes and accepts return `EAGAIN` instead of waiting.
    pub const NONBLOCK: usize = 1;
}

/// What a program in a sandbox (`SANDBOX`) may use besides its files, which are
/// given as one rule per line: `r PATH` to read a file or everything in a
/// folder, `w PATH` to change it too.
pub mod sandbox {
    pub const NETWORK: usize = 1;
    /// Windows, the clipboard, dragging, notifications, sound, the graphics card.
    pub const WINDOWS: usize = 2;
}

/// `FCNTL` commands (the usual values).
pub mod fcntl {
    /// Duplicate onto the lowest free descriptor >= `arg`.
    pub const DUPFD: usize = 0;
    /// The descriptor's access flags ([`open`](crate::open) `READ`/`WRITE`/`APPEND`).
    pub const GETFL: usize = 3;
    /// Sets `APPEND` and `NONBLOCK` as they are in `arg`; its other bits do not count. `EINVAL`
    /// for `NONBLOCK` on what cannot wait less.
    pub const SETFL: usize = 4;
}

/// Commands of `FILE_LOCK`, for the bytes of [`FileLock`](crate::FileLock).
///
/// The locks of a process: it has a lock once, replaces it with the next one for the same bytes,
/// and loses all on a file when it closes any descriptor of that file. `WHOLE` instead locks the
/// file for the open file that `fd` is, until its last descriptor is closed; the two kinds do not
/// see each other. No lock stops a read or write. Waiting ends with `EINTR` at a signal, and is
/// refused with `EDEADLK` where it would never end; `ENOLCK`: there are too many locks.
pub mod lock {
    /// Takes the lock, or lets go of it with `UNLOCK`; `EAGAIN` if somebody else has one.
    pub const SET: usize = 0;
    /// The same, and waits.
    pub const SET_WAIT: usize = 1;
    /// Writes a lock that is in the way, or `UNLOCK` as the kind.
    pub const GET: usize = 2;
    /// Added to `SET` and `SET_WAIT`.
    pub const WHOLE: usize = 4;

    /// Kinds. `SHARED` needs a descriptor to read from and `EXCLUSIVE` one to write to, but not
    /// with `WHOLE`.
    pub const SHARED: u32 = 0;
    pub const EXCLUSIVE: u32 = 1;
    pub const UNLOCK: u32 = 2;
}

/// Instead of a time in [`FileTimes`](crate::FileTimes).
pub mod times {
    /// The time stays.
    pub const KEEP: i64 = i64::MIN;
    pub const NOW: i64 = i64::MIN + 1;
}

/// What a file is ([`FileInfo`](crate::FileInfo)).
pub mod kind {
    pub const FILE: u8 = 0;
    pub const DIR: u8 = 1;
    pub const LINK: u8 = 2;
    pub const DEVICE: u8 = 3;
    pub const PIPE: u8 = 4;
    pub const SOCKET: u8 = 5;
    pub const TERMINAL: u8 = 6;
}

/// POSIX signals (the usual numbers, so a C library maps them one to one).
///
/// Default actions: `CHLD`, `CONT`, `URG` and `WINCH` are ignored; every other
/// signal ends the process (exit code `-signal`). `KILL` cannot be caught,
/// blocked or ignored. Stopping (`STOP`, `TSTP`, `TTIN`, `TTOU`) is not
/// supported: sending them gives `ENOSYS`.
pub mod sig {
    pub const HUP: u32 = 1;
    pub const INT: u32 = 2;
    pub const QUIT: u32 = 3;
    pub const ILL: u32 = 4;
    pub const TRAP: u32 = 5;
    pub const ABRT: u32 = 6;
    pub const BUS: u32 = 7;
    pub const FPE: u32 = 8;
    pub const KILL: u32 = 9;
    pub const USR1: u32 = 10;
    pub const SEGV: u32 = 11;
    pub const USR2: u32 = 12;
    pub const PIPE: u32 = 13;
    pub const ALRM: u32 = 14;
    pub const TERM: u32 = 15;
    pub const CHLD: u32 = 17;
    pub const CONT: u32 = 18;
    pub const STOP: u32 = 19;
    pub const TSTP: u32 = 20;
    pub const TTIN: u32 = 21;
    pub const TTOU: u32 = 22;
    pub const URG: u32 = 23;
    pub const WINCH: u32 = 28;
    /// Highest signal number.
    pub const MAX: u32 = 31;

    /// Handler values with a special meaning.
    pub const DFL: usize = 0;
    pub const IGN: usize = 1;

    /// `SIG_MASK` operations.
    pub const BLOCK: usize = 0;
    pub const UNBLOCK: usize = 1;
    pub const SETMASK: usize = 2;

    /// Bit of `s` in a signal set.
    pub const fn bit(s: u32) -> u64 {
        1 << s
    }

    /// Ignored when no handler is installed.
    pub const fn default_ignored(s: u32) -> bool {
        matches!(s, CHLD | CONT | URG | WINCH)
    }

    /// Stop signals (not supported).
    pub const fn is_stop(s: u32) -> bool {
        matches!(s, STOP | TSTP | TTIN | TTOU)
    }

    pub fn name(s: u32) -> &'static str {
        match s {
            HUP => "SIGHUP",
            INT => "SIGINT",
            QUIT => "SIGQUIT",
            ILL => "SIGILL",
            TRAP => "SIGTRAP",
            ABRT => "SIGABRT",
            BUS => "SIGBUS",
            FPE => "SIGFPE",
            KILL => "SIGKILL",
            USR1 => "SIGUSR1",
            SEGV => "SIGSEGV",
            USR2 => "SIGUSR2",
            PIPE => "SIGPIPE",
            ALRM => "SIGALRM",
            TERM => "SIGTERM",
            CHLD => "SIGCHLD",
            CONT => "SIGCONT",
            STOP => "SIGSTOP",
            TSTP => "SIGTSTP",
            TTIN => "SIGTTIN",
            TTOU => "SIGTTOU",
            URG => "SIGURG",
            WINCH => "SIGWINCH",
            _ => "signal",
        }
    }

    /// The signal a CPU fault raises (`fault` kinds from [`crate::fault`]).
    pub fn for_fault(kind: i32) -> Option<u32> {
        match kind {
            crate::fault::PAGE_FAULT | crate::fault::PROTECTION => Some(SEGV),
            crate::fault::ILLEGAL_INSTRUCTION => Some(ILL),
            crate::fault::DIVIDE => Some(FPE),
            _ => None,
        }
    }
}

/// `DISK_CHECK` flags. The report is text: a `volume` line
/// (`volume\t<mount>\t<device 'label'>\t<reason>\ttime=<unix>`), a `summary`
/// line of tab-separated `key=value` fields (mode, files, dirs, clusters,
/// free, bad, lost, cluster_size, dirty, problems, fixed; ext4 volumes add
/// `fs=ext4`, inodes, free_inodes, journal, errors and report blocks as
/// clusters and files moved to lost+found as lost), then one
/// `issue\t<kind>\t<fixed 0/1>\t<path>\t<detail>` line per problem.
pub mod disk_check {
    /// Repair the problems found (otherwise only check).
    pub const REPAIR: usize = 1;
    /// Free lost clusters instead of saving them as `/FOUND.000/FILEnnnn.CHK`
    /// (FAT only; ext4 always moves lost files to `/lost+found`).
    pub const FREE_LOST: usize = 2;
}

/// Error numbers (returned negated).
pub mod err {
    pub const EPERM: isize = 1;
    /// Permission denied (e.g. mapping a file not opened for reading).
    pub const EACCES: isize = 13;
    pub const ENOENT: isize = 2;
    pub const ESRCH: isize = 3;
    pub const EINTR: isize = 4;
    pub const EIO: isize = 5;
    pub const E2BIG: isize = 7;
    pub const ENOEXEC: isize = 8;
    pub const EBADF: isize = 9;
    pub const ECHILD: isize = 10;
    pub const EAGAIN: isize = 11;
    pub const ENOMEM: isize = 12;
    pub const EFAULT: isize = 14;
    pub const EBUSY: isize = 16;
    pub const EEXIST: isize = 17;
    pub const EXDEV: isize = 18;
    pub const ENODEV: isize = 19;
    pub const ENOTDIR: isize = 20;
    pub const EISDIR: isize = 21;
    pub const EINVAL: isize = 22;
    pub const ENFILE: isize = 23;
    pub const EMFILE: isize = 24;
    pub const ENOSPC: isize = 28;
    pub const ESPIPE: isize = 29;
    pub const EROFS: isize = 30;
    pub const EMLINK: isize = 31;
    pub const EPIPE: isize = 32;
    pub const ERANGE: isize = 34;
    pub const EDEADLK: isize = 35;
    pub const ENAMETOOLONG: isize = 36;
    pub const ENOLCK: isize = 37;
    /// Too many symbolic links in a path (a loop).
    pub const ELOOP: isize = 40;
    pub const ENOSYS: isize = 38;
    pub const ENOTEMPTY: isize = 39;
    pub const ETIMEDOUT: isize = 110;
    pub const ECONNREFUSED: isize = 111;
    pub const EHOSTUNREACH: isize = 113;
    pub const ENOTCONN: isize = 107;
    /// Not a socket (or not the kind of socket the call needs).
    pub const ENOTSOCK: isize = 88;
    /// The local socket name is already listened on.
    pub const EADDRINUSE: isize = 98;
    /// Not a terminal (`PTY_CTL` on another kind of descriptor).
    pub const ENOTTY: isize = 25;
    pub const ENETDOWN: isize = 100;

    pub fn name(e: isize) -> &'static str {
        match e.unsigned_abs() as isize {
            EPERM => "operation not permitted",
            EACCES => "permission denied",
            ENOENT => "no such file or directory",
            ESRCH => "no such process",
            EINTR => "interrupted",
            EIO => "I/O error",
            E2BIG => "argument list too long",
            ENOEXEC => "exec format error",
            EBADF => "bad file descriptor",
            ECHILD => "no child process",
            EAGAIN => "try again",
            ENOMEM => "out of memory",
            EFAULT => "bad address",
            EBUSY => "device busy",
            EEXIST => "file exists",
            EXDEV => "cross-device link",
            ENODEV => "no such device",
            ENOTDIR => "not a directory",
            EISDIR => "is a directory",
            EINVAL => "invalid argument",
            EMFILE => "too many open files",
            ENOSPC => "no space left on device",
            ESPIPE => "illegal seek",
            EROFS => "read-only file system",
            EMLINK => "too many links",
            EPIPE => "broken pipe",
            EDEADLK => "deadlock avoided",
            ENOLCK => "too many locks",
            ENAMETOOLONG => "name too long",
            ELOOP => "too many levels of symbolic links",
            ENOSYS => "not implemented",
            ENOTEMPTY => "directory not empty",
            ETIMEDOUT => "timed out",
            ECONNREFUSED => "connection refused",
            EHOSTUNREACH => "host unreachable",
            ENOTCONN => "not connected",
            ENOTSOCK => "not a socket",
            EADDRINUSE => "address in use",
            ENOTTY => "not a terminal",
            ENETDOWN => "network is down",
            _ => "unknown error",
        }
    }
}

/// Flags for `open`.
pub mod open {
    pub const READ: usize = 1;
    pub const WRITE: usize = 2;
    pub const CREATE: usize = 4;
    pub const TRUNCATE: usize = 8;
    pub const APPEND: usize = 16;
    pub const DIRECTORY: usize = 32;
    /// With `CREATE`: `EEXIST` if there is anything with that name, also a link.
    pub const EXCLUSIVE: usize = 64;
    /// `EAGAIN` instead of waiting (no difference for a file).
    pub const NONBLOCK: usize = 128;
}

/// Flags for `PIPE`.
pub mod pipe {
    /// Reads from the read end return `EAGAIN` instead of waiting.
    pub const NONBLOCK_READ: usize = 1;
    /// Writes to the write end return `EAGAIN` (or a short count) instead of waiting.
    pub const NONBLOCK_WRITE: usize = 2;
}

/// `POLL` events (the usual values).
pub mod poll {
    /// Data to read (or end of file: reading will not block).
    pub const IN: u16 = 0x001;
    /// Writing will not block.
    pub const OUT: u16 = 0x004;
    /// Error condition (always reported).
    pub const ERR: u16 = 0x008;
    /// The other end is gone (always reported).
    pub const HUP: u16 = 0x010;
    /// Not an open descriptor (always reported).
    pub const NVAL: u16 = 0x020;
    /// Largest number of entries per call.
    pub const MAX_FDS: usize = 256;
}

/// One `POLL` entry. A negative `fd` is skipped (`revents` 0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PollFd {
    pub fd: i32,
    pub events: u16,
    pub revents: u16,
}

/// Parameters of `SPAWN_EX`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SpawnEx {
    /// Descriptors of the caller that become 0, 1 and 2 of the new process
    /// (-1: none).
    pub stdio: [i32; 3],
    /// Bits of [`spawn`]; others are `EINVAL`.
    pub flags: u32,
    /// Working directory of the new process (UTF-8, not NUL-terminated);
    /// length 0 for the default.
    pub cwd_ptr: u64,
    pub cwd_len: u64,
}

/// Bits of [`SpawnEx::flags`].
pub mod spawn {
    /// The block is a [`SpawnEnv`](crate::SpawnEnv).
    pub const ENV: u32 = 1;
    /// The block is a [`SpawnAs`](crate::SpawnAs): the new process runs as another user. Only for
    /// root (`EPERM`).
    pub const AS: u32 = 2;
    /// The user typed this command and waits for its end. It says something only where there is no
    /// desktop ([`permission`](crate::permission)), and only from a program that acts for nobody.
    pub const TYPED: u32 = 4;
}

/// Parameters of `SPAWN_EX` with [`spawn::ENV`]. What stands behind [`SpawnEx`] is only read with
/// that bit, so programs that do not know it go on working.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SpawnEnv {
    pub ex: SpawnEx,
    /// The variables in the form of [`env`], at most [`env::MAX`] bytes (`E2BIG`). They replace
    /// all that the new process would have by itself.
    pub env_ptr: u64,
    pub env_len: u64,
}

/// Parameters of `SPAWN_EX` with [`spawn::AS`]. The variables count only with [`spawn::ENV`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SpawnAs {
    pub env: SpawnEnv,
    pub uid: u32,
    pub gid: u32,
}

/// Environment variables between programs: UTF-8, `NAME=value` with a NUL after each. A name is
/// not empty; a value may be, and may contain `=`.
pub mod env {
    /// Most bytes of all variables together.
    pub const MAX: usize = 32 * 1024;

    /// Whether every part of it is a variable.
    pub fn is_valid(all: &str) -> bool {
        all.is_empty() || all.strip_suffix('\0').is_some_and(|a| a.split('\0').all(|v| v.find('=').is_some_and(|at| at > 0)))
    }

    /// Whether a name and a value can be handed over: nothing in them ends them early.
    pub fn is_variable(name: &str, value: &str) -> bool {
        !name.is_empty() && !name.contains(['=', '\0']) && !value.contains('\0')
    }

    /// The names and values.
    pub fn entries(all: &str) -> impl Iterator<Item = (&str, &str)> {
        all.split_terminator('\0').filter_map(|v| v.split_once('='))
    }
}

/// What `DISK_SPACE` tells, in bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskSpace {
    pub total: u64,
    /// Never more than `total`.
    pub free: u64,
}

/// `whence` for `seek`.
pub mod seek {
    pub const SET: usize = 0;
    pub const CUR: usize = 1;
    pub const END: usize = 2;
}

/// Flags for `mmap`.
pub mod mmap {
    pub const READ: usize = 1;
    pub const WRITE: usize = 2;
    pub const EXEC: usize = 4;
}

/// Memory layout constants of a user address space.
pub mod layout {
    /// Lowest address an ELF may be linked at.
    pub const USER_MIN: usize = 0x0000_0000_0040_0000;
    /// Start of the region used by `mmap` and window buffers.
    pub const MMAP_BASE: usize = 0x0000_1000_0000_0000;
    /// Top of the main thread's stack (exclusive).
    pub const STACK_TOP: usize = 0x0000_7fff_ff00_0000;
    /// Size of the main thread's stack (filled lazily: unused pages cost nothing).
    /// Interpreters such as the Browser's JavaScript recurse deeply.
    pub const STACK_SIZE: usize = 8 * 1024 * 1024;
    /// Exclusive upper bound of user addresses.
    pub const USER_MAX: usize = 0x0000_8000_0000_0000;
}

/// What a program does only if the user allows it. Programs of the system (`/sys`) are not asked
/// about, unless another program started them.
pub mod permission {
    /// Pictures of the screen, and so of the windows of others.
    pub const SCREEN: usize = 0;
    /// The settings of the system, and its clock.
    pub const SETTINGS: usize = 1;
    /// Turning the computer off or starting it again.
    pub const POWER: usize = 2;
    /// Ending programs that it did not start, or sending signals to them.
    pub const PROGRAMS: usize = 3;
    /// Reading and removing the notifications of others.
    pub const NOTICES: usize = 4;
    /// Typing into the windows of others.
    pub const INPUT: usize = 5;
    /// How many kinds there are.
    pub const COUNT: usize = 6;

    /// The answers: none yet, yes, no.
    pub const ASK: usize = 0;
    pub const ALLOW: usize = 1;
    pub const REFUSE: usize = 2;

    /// Most scripts and programs in each other that a thread acts for.
    pub const DEPTH: usize = 32;

    /// `ACT_FOR`: the user typed the name of the script. It says something only where there is no
    /// desktop, and only from a program that acts for nobody.
    pub const TYPED: usize = 1;

    /// What `PERMISSION` does. All but `ASKED` and `ANSWER` are for programs that act for nobody
    /// (`EPERM`), and are about the answers of the caller's user.
    pub mod op {
        /// `(LIST, buf, len)` -> full length of the list: the word `ask` or `allow` (everything), then
        /// a line for each program with a sign for each kind (`?`, `+`, `-`) and the path, in which
        /// `%XX` stands for a byte.
        pub const LIST: usize = 0;
        /// `(SET, path, path_len, kind, answer)`. `ENOENT` for a program without answers.
        pub const SET: usize = 1;
        /// `(FORGET, path, path_len)`: it is asked about again.
        pub const FORGET: usize = 2;
        /// `(SWITCH, on)`: whether the user is asked (1) or everything is allowed (0).
        pub const SWITCH: usize = 3;
        /// `(ASKED, buf, len)` -> length of `ID KIND CHANGED PATH`, what the user is asked now
        /// (desktop only). `CHANGED` is 1 if the last answers were about another file at that path.
        /// `ENOENT` if there is no question.
        pub const ASKED: usize = 4;
        /// `(ANSWER, id, answer)`: what the user said (desktop only). `ENOENT` for an old question.
        pub const ANSWER: usize = 5;
    }
}

/// Window flags for `win_create`.
pub mod win {
    /// No frame: the window's buffer has no title bar above the client area.
    pub const BORDERLESS: u32 = 1;
    /// Bottom-most full screen window (the desktop). Only one may exist.
    pub const DESKTOP: u32 = 2;
    /// Always above normal windows.
    pub const TOPMOST: u32 = 4;
    /// No taskbar button.
    pub const NO_TASKBAR: u32 = 8;
    /// User may resize it.
    pub const RESIZABLE: u32 = 16;
    /// Popup: destroyed by the server (with a CLOSE event) when it loses focus.
    pub const POPUP: u32 = 32;
    /// Ignore x/y and centre the window on screen.
    pub const CENTER: u32 = 64;
    /// Window does not accept focus (e.g. tooltips).
    pub const NO_FOCUS: u32 = 128;
    /// Minimize button hidden; dialog-style frame.
    pub const DIALOG: u32 = 256;
    /// Frosted glass: the server draws the blurred wallpaper behind the
    /// window and blends the client's (translucent) pixels on top.
    pub const GLASS: u32 = 512;
    /// Above normal windows, below popups (the desktop's bar).
    pub const DOCK: u32 = 1024;
    /// Shown while the screen is locked, and the only thing that is (desktop only).
    pub const LOCK: u32 = 2048;
    /// Over everything but a locked screen, and the only one that gets keys and the mouse: a question
    /// of the system ([`super::permission`]). For the desktop only, and while there is a question.
    pub const ASK: u32 = 4096;

    /// Height of the title bar. It is the top of the window's buffer: the
    /// program draws it, and the window server moves the window by it and
    /// reacts to the buttons in it.
    pub const TITLE_H: i32 = 44;
    /// Width of the window frame border.
    pub const BORDER: i32 = 0;
    /// Height of the desktop's bar at the bottom of the screen. Windows stay
    /// clear of it while there is one (a window with `DOCK`).
    pub const BAR_H: i32 = 56;
    /// Height of the bar for [`super::config::BAR_SIZE`].
    pub const fn bar_height(size: i64) -> i32 {
        match size {
            0 => 44,
            2 => 68,
            _ => BAR_H,
        }
    }
    /// Corner radius of normal windows.
    pub const RADIUS: i32 = 14;
    /// The same for [`super::config::ROUNDNESS`].
    pub const fn radius(roundness: i64) -> i32 {
        RADIUS * roundness as i32 / 100
    }
    /// Places in a title bar that `WIN_HEADER` takes.
    pub const MAX_HEADER: usize = 16;
}

/// Argument block for `win_create`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WinCreate {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub flags: u32,
    pub _pad: u32,
    pub title_ptr: usize,
    pub title_len: usize,
    /// out: window id
    pub out_id: u32,
    /// out: pixels per row of the buffer
    pub out_stride: u32,
    /// out: address of the shared pixel buffer: one `u64` per pixel,
    /// 0xAAAA_RRRR_GGGG_BBBB (16 bits per channel, straight alpha).
    pub out_buf: usize,
    /// out: capacity of the buffer in bytes (allows resizing up to that)
    pub out_cap: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    // Edges saturate: rectangles also come from applications (WIN_PRESENT
    // damage), and an edge past i32::MAX must clip instead of wrapping.
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        if x1 <= x0 || y1 <= y0 { Rect::default() } else { Rect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)) }
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        let x1 = self.right().max(o.right());
        let y1 = self.bottom().max(o.bottom());
        Rect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
    }
    /// Grow by `dw` x `dh` keeping the origin (use with `offset` to inflate).
    pub fn grow(&self, dw: i32, dh: i32) -> Rect {
        Rect::new(self.x, self.y, self.w + dw, self.h + dh)
    }
    /// Shrink by `d` on every side.
    pub fn inset(&self, d: i32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2 * d, self.h - 2 * d)
    }
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

/// Event kinds delivered by `event_wait`.
pub mod ev {
    pub const NONE: u16 = 0;
    pub const KEY_DOWN: u16 = 1;
    pub const KEY_UP: u16 = 2;
    pub const MOUSE_MOVE: u16 = 3;
    pub const MOUSE_DOWN: u16 = 4;
    pub const MOUSE_UP: u16 = 5;
    /// Vertical wheel: `code` = steps as `i32`, positive when the wheel is
    /// turned towards the user (scroll down); x/y = pointer in the window.
    pub const WHEEL: u16 = 6;
    /// The user clicked the close button (or the popup lost focus).
    pub const CLOSE: u16 = 7;
    pub const FOCUS: u16 = 8;
    pub const BLUR: u16 = 9;
    /// Window was resized; x/y hold the new client size.
    pub const RESIZE: u16 = 10;
    /// A timer set with `timer_set` fired. `code` = timer id.
    pub const TIMER: u16 = 11;
    /// (desktop only) The key for the desktop's menu was pressed: `code` 0 the
    /// programs (Windows key), 1 the state of the system (Windows key and A), 2 what was copied
    /// (Windows key and V).
    pub const START_MENU: u16 = 12;
    /// (desktop only) A process crashed. `code` = pid. Use `ps` / dmesg for details;
    /// `x` = fault kind (see [`crate::fault`]).
    pub const APP_CRASH: u16 = 13;
    /// (desktop only) Installed applications changed.
    pub const APPS_CHANGED: u16 = 14;
    /// Settings changed (theme, language, ...). `code` = config key.
    pub const SETTINGS_CHANGED: u16 = 15;
    pub const MOUSE_LEAVE: u16 = 16;
    /// A child process exited. `code` = pid, `x` = exit status.
    pub const CHILD_EXIT: u16 = 17;
    /// Window was minimized (x=1) or restored (x=0).
    pub const MINIMIZE: u16 = 18;
    /// Horizontal wheel or tilt: `code` = steps as `i32`, positive to the
    /// right; x/y as for `WHEEL`.
    pub const HWHEEL: u16 = 20;
    /// (desktop only) The notification list changed. `code` = id of a new
    /// notification to show, or 0.
    pub const NOTIFICATIONS_CHANGED: u16 = 21;
    /// (desktop only) Windows were opened, closed, renamed, minimized or got
    /// the focus, or the keyboard layout changed.
    pub const WINDOWS_CHANGED: u16 = 22;
    /// (desktop only) The menu of window `code` was asked for at x, y on the screen.
    pub const WINDOW_MENU: u16 = 23;
    /// (desktop only) Alt+Tab: `code` 1 = to the next window (and open the
    /// switcher), 2 = to the one before, 3 = go to the chosen one, 0 = cancel.
    pub const SWITCHER: u16 = 24;
    /// (desktop only) `code` 1 = the screen was locked (`x` 1: the account has
    /// a password), 0 = unlocked, 2 = the password was wrong.
    pub const LOCKED: u16 = 25;
    /// (desktop only) There is a question for the user about a program: `code` is its number
    /// (`PERMISSION` with `ASKED` tells the rest), or 0 when there is none any more.
    pub const PERMISSION: u16 = 26;
    /// (desktop only) Something was copied: `code` 1 = it is a secret, `x` = pid of the program.
    pub const CLIPBOARD_CHANGED: u16 = 27;
    /// Something from another window is over this one, at (`x`, `y`): `code` says what kind
    /// ([`crate::drag`]), but not what it is. Answer with `DRAG_ANSWER`.
    pub const DRAG_OVER: u16 = 40;
    /// It went away, or will not come.
    pub const DRAG_LEAVE: u16 = 41;
    /// It was dropped at (`x`, `y`): `DRAG_TAKE` gives it.
    pub const DROP: u16 = 42;
    /// (to the window it came from) It is over. `code`: what the other window said that it does.
    pub const DRAG_END: u16 = 43;
}

/// Flags for the clipboard.
pub mod clip {
    /// A password or the like: it can be pasted, but no list of what was copied keeps it.
    pub const SECRET: usize = 1;
    /// Only what may be shown in such a list.
    pub const SHOWN: usize = 1;
}

/// Dragging from one program to another.
pub mod drag {
    /// Whole paths, one in a line. Only the paths travel: who may not read a file still may not.
    pub const FILES: u32 = 1;
    pub const TEXT: u32 = 2;

    /// Effects: what the window under the pointer would do.
    pub const NOTHING: u32 = 0;
    pub const COPY: u32 = 1;
    pub const MOVE: u32 = 2;
    /// It takes it, and says no more.
    pub const TAKE: u32 = 3;

    /// Most bytes.
    pub const MAX: usize = 256 * 1024;
    pub const MOST_PATHS: usize = 10_000;
}

/// Modifier bits in `Event::mods`.
pub mod mods {
    pub const SHIFT: u16 = 1;
    pub const CTRL: u16 = 2;
    pub const ALT: u16 = 4;
    pub const CAPS: u16 = 8;
    pub const GUI: u16 = 16;
    /// Thai layout active when the key was pressed.
    pub const THAI: u16 = 32;
}

/// Pointer shapes for `WIN_SET_CURSOR` (the window server also uses the
/// resize shapes over window edges).
pub mod cursor {
    pub const ARROW: u32 = 0;
    /// Text I-beam.
    pub const TEXT: u32 = 1;
    /// Pointing hand (links).
    pub const HAND: u32 = 2;
    pub const MOVE: u32 = 3;
    /// Left-right resize.
    pub const RESIZE_EW: u32 = 4;
    /// Up-down resize.
    pub const RESIZE_NS: u32 = 5;
    /// Top-left to bottom-right resize.
    pub const RESIZE_NWSE: u32 = 6;
    /// Top-right to bottom-left resize.
    pub const RESIZE_NESW: u32 = 7;
    pub const BUSY: u32 = 8;
    pub const NOT_ALLOWED: u32 = 9;
    /// Number of shapes; ids from here on are refused.
    pub const COUNT: u32 = 10;
}

/// Mouse buttons.
pub mod button {
    pub const LEFT: u32 = 1;
    pub const RIGHT: u32 = 2;
    pub const MIDDLE: u32 = 4;
}

/// Fault kinds reported with APP_CRASH.
pub mod fault {
    pub const PAGE_FAULT: i32 = 1;
    pub const PROTECTION: i32 = 2;
    pub const ILLEGAL_INSTRUCTION: i32 = 3;
    pub const DIVIDE: i32 = 4;
    pub const BAD_SYSCALL_POINTER: i32 = 5;
    pub const PANIC: i32 = 6;
    pub const OTHER: i32 = 7;

    pub fn name(k: i32) -> &'static str {
        match k {
            PAGE_FAULT => "page fault",
            PROTECTION => "protection fault",
            ILLEGAL_INSTRUCTION => "illegal instruction",
            DIVIDE => "divide error",
            BAD_SYSCALL_POINTER => "bad pointer passed to the kernel",
            PANIC => "panic",
            _ => "fault",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Event {
    pub kind: u16,
    pub mods: u16,
    pub window: u32,
    pub x: i32,
    pub y: i32,
    /// Key code (USB HID usage, see [`key`]) or button mask or extra data.
    pub code: u32,
    /// Unicode scalar for key events (0 if none).
    pub ch: u32,
}

/// Key codes: USB HID keyboard usage IDs.
pub mod key {
    pub const A: u32 = 0x04;
    pub const Z: u32 = 0x1d;
    pub const N1: u32 = 0x1e;
    pub const N0: u32 = 0x27;
    pub const ENTER: u32 = 0x28;
    pub const ESCAPE: u32 = 0x29;
    pub const BACKSPACE: u32 = 0x2a;
    pub const TAB: u32 = 0x2b;
    pub const SPACE: u32 = 0x2c;
    pub const MINUS: u32 = 0x2d;
    pub const EQUAL: u32 = 0x2e;
    pub const LBRACKET: u32 = 0x2f;
    pub const RBRACKET: u32 = 0x30;
    pub const BACKSLASH: u32 = 0x31;
    pub const SEMICOLON: u32 = 0x33;
    pub const APOSTROPHE: u32 = 0x34;
    pub const GRAVE: u32 = 0x35;
    pub const COMMA: u32 = 0x36;
    pub const DOT: u32 = 0x37;
    pub const SLASH: u32 = 0x38;
    pub const CAPSLOCK: u32 = 0x39;
    pub const F1: u32 = 0x3a;
    pub const F12: u32 = 0x45;
    pub const PRINTSCREEN: u32 = 0x46;
    pub const SCROLLLOCK: u32 = 0x47;
    pub const PAUSE: u32 = 0x48;
    pub const INSERT: u32 = 0x49;
    pub const HOME: u32 = 0x4a;
    pub const PAGEUP: u32 = 0x4b;
    pub const DELETE: u32 = 0x4c;
    pub const END: u32 = 0x4d;
    pub const PAGEDOWN: u32 = 0x4e;
    pub const RIGHT: u32 = 0x4f;
    pub const LEFT: u32 = 0x50;
    pub const DOWN: u32 = 0x51;
    pub const UP: u32 = 0x52;
    pub const NUMLOCK: u32 = 0x53;
    pub const KP_SLASH: u32 = 0x54;
    pub const KP_STAR: u32 = 0x55;
    pub const KP_MINUS: u32 = 0x56;
    pub const KP_PLUS: u32 = 0x57;
    pub const KP_ENTER: u32 = 0x58;
    pub const KP_1: u32 = 0x59;
    pub const KP_0: u32 = 0x62;
    pub const KP_DOT: u32 = 0x63;
    pub const MENU: u32 = 0x65;
    pub const LCTRL: u32 = 0xe0;
    pub const LSHIFT: u32 = 0xe1;
    pub const LALT: u32 = 0xe2;
    pub const LGUI: u32 = 0xe3;
    pub const RCTRL: u32 = 0xe4;
    pub const RSHIFT: u32 = 0xe5;
    pub const RALT: u32 = 0xe6;
    pub const RGUI: u32 = 0xe7;

    pub const fn f(n: u32) -> u32 {
        F1 + n - 1
    }
    pub const fn letter(c: u8) -> u32 {
        A + (c.to_ascii_lowercase() - b'a') as u32
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    /// 0 running, 1 ready, 2 blocked, 3 zombie
    pub state: u32,
    /// CPU the main thread last ran on
    pub cpu: u32,
    pub threads: u32,
    pub windows: u32,
    /// Resident memory in KiB
    pub mem_kb: u64,
    /// Accumulated CPU time in milliseconds
    pub cpu_ms: u64,
    pub name: [u8; 32],
}

impl ProcInfo {
    pub fn name(&self) -> &str {
        let n = self.name.iter().position(|&b| b == 0).unwrap_or(32);
        core::str::from_utf8(&self.name[..n]).unwrap_or("?")
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SysInfo {
    pub total_mem: u64,
    pub free_mem: u64,
    pub kernel_heap: u64,
    pub uptime_ms: u64,
    pub ncpu: u32,
    pub nproc: u32,
    pub arch: u32, // 1 = x86_64, 2 = aarch64
    pub _pad: u32,
    pub version: [u8; 32],
}

/// Per-CPU busy time, returned by `cpu_stats` (one entry per CPU).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuStat {
    pub busy_ms: u64,
    pub idle_ms: u64,
    pub runnable: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirEntry {
    pub size: u64,
    pub mtime: u64,
    pub is_dir: u8,
    pub name_len: u8,
    pub name: [u8; 255],
    pub _pad: [u8; 5],
}

impl Default for DirEntry {
    fn default() -> Self {
        DirEntry { size: 0, mtime: 0, is_dir: 0, name_len: 0, name: [0; 255], _pad: [0; 5] }
    }
}

impl DirEntry {
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_len as usize]).unwrap_or("?")
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Stat {
    pub size: u64,
    /// Unix time in seconds
    pub mtime: u64,
    /// Owner and group.
    pub uid: u32,
    pub gid: u32,
    /// Permission bits (`0o7777` at most; see [`user`](crate::user)).
    pub mode: u16,
    pub is_dir: u8,
    pub read_only: u8,
    /// A symbolic link (only seen by calls that do not follow links).
    pub is_link: u8,
    pub _pad: [u8; 3],
}

/// What a file system knows of a file (`FILE_INFO`, `FD_INFO`). Times are Unix time in seconds.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileInfo {
    pub size: u64,
    /// The file system and the file's number on it: together they tell files apart.
    pub dev: u64,
    pub ino: u64,
    pub atime: i64,
    pub mtime: i64,
    pub ctime: i64,
    /// Space it takes, in bytes.
    pub allocated: u64,
    /// How many names it has.
    pub links: u32,
    pub uid: u32,
    pub gid: u32,
    /// Permission bits.
    pub mode: u16,
    /// [`kind`](crate::kind).
    pub kind: u8,
    pub read_only: u8,
}

/// `SET_TIMES`: Unix time in seconds, or one of [`times`](crate::times).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileTimes {
    pub atime: i64,
    pub mtime: i64,
}

/// `FILE_LOCK`: bytes `start..end` of a file, `end` 0 for "up to the end, however far it grows".
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileLock {
    pub start: u64,
    pub end: u64,
    /// [`lock::SHARED`](crate::lock::SHARED) and so on.
    pub kind: u32,
    /// `GET`: the process that has the lock.
    pub pid: u32,
}

/// `ITIMER`, in nanoseconds.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timer {
    /// Until it goes off, 0 for never.
    pub value: u64,
    /// Then again and again after this time, 0 for only once.
    pub interval: u64,
}

/// A resource of the graphics card (`GPU_CREATE`), in the numbers of Gallium and virgl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuResource {
    /// 0 for a buffer of `width` bytes, 2 for a texture with two dimensions.
    pub target: u32,
    pub format: u32,
    /// What it is used for (`VIRGL_BIND_*`).
    pub bind: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub array_size: u32,
    pub last_level: u32,
    pub samples: u32,
    pub flags: u32,
}

/// A part of a resource and of the memory behind it (`GPU_COPY`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuCopy {
    pub resource: u32,
    pub level: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Bytes from one row to the next in memory.
    pub stride: u32,
    /// 1 to copy from memory to the card, 0 for the other way.
    pub to_card: u32,
    pub offset: u64,
}

/// What ACPI reports about power (`POWER_INFO`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerInfo {
    /// Named objects in the ACPI namespace (0: no ACPI, e.g. a device-tree boot).
    pub objects: u32,
    /// 1 if presses of a power button are handled (they shut down cleanly).
    pub power_button: u8,
    /// Batteries present.
    pub batteries: u8,
    /// Charge of the first battery in percent (255: unknown or no battery).
    pub percent: u8,
    /// 1 charging, 2 discharging, 0 neither or unknown.
    pub battery_state: u8,
    /// AC adapter: 0 none found, 1 plugged in, 2 unplugged.
    pub ac: u8,
    /// Lid: 0 none, 1 open, 2 closed.
    pub lid: u8,
    pub _pad: [u8; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenInfo {
    pub width: u32,
    pub height: u32,
    pub cursor_x: i32,
    pub cursor_y: i32,
    /// Bit 0: hardware GPU (virtio-gpu) active. Bit 1: the size cannot be changed.
    pub flags: u32,
    pub refresh: u32,
}

/// A screen on the desktop (`SCREENS`). Screens stand side by side, their upper edges at y = 0.
/// The main one begins at (0, 0); what is left of it has negative places.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenPlace {
    /// Number of the output of the graphics card.
    pub output: u32,
    /// 1: the main screen.
    pub main: u32,
    pub rect: Rect,
    /// What the bar leaves of it for windows.
    pub room: Rect,
}

/// What the compositor has done since boot (`WM_STATS`): frames composed,
/// time spent composing them (nanoseconds), pixels redrawn.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WmStats {
    pub frames: u64,
    pub compose_ns_total: u64,
    pub compose_ns_max: u64,
    pub compose_ns_last: u64,
    pub pixels: u64,
    /// Of `compose_ns_total`: converting to the display's format and copying
    /// out (`present`), and handing the frame to the display (`flush`, e.g.
    /// a virtio-gpu transfer).
    pub present_ns_total: u64,
    pub flush_ns_total: u64,
    /// Redrawn areas that a window hid completely (nothing under it drawn).
    pub occluded: u64,
}

/// Information about a window (for taskbar-like tools).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WinInfo {
    pub id: u32,
    pub pid: u32,
    pub rect: Rect,
    pub flags: u32,
    pub minimized: u32,
    pub title: [u8; 64],
    /// Name of its program.
    pub app: [u8; 32],
    /// Has the keyboard.
    pub focused: u32,
    /// Fills the screen or half of it.
    pub maximized: u32,
}

impl WinInfo {
    /// Whether it is a window of the user, and not a part of the desktop or a popup.
    pub fn is_listed(&self) -> bool {
        self.flags & (win::NO_TASKBAR | win::DESKTOP | win::POPUP | win::BORDERLESS) == 0
    }
    pub fn title(&self) -> &str {
        text(&self.title)
    }
    pub fn app(&self) -> &str {
        text(&self.app)
    }
}

/// The text before the first zero, without a letter that was cut off.
fn text(b: &[u8]) -> &str {
    let b = &b[..b.iter().position(|b| *b == 0).unwrap_or(b.len())];
    core::str::from_utf8(b).unwrap_or_else(|e| core::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or_default())
}

impl Default for WinInfo {
    fn default() -> Self {
        WinInfo { id: 0, pid: 0, rect: Rect::default(), flags: 0, minimized: 0, title: [0; 64], app: [0; 32], focused: 0, maximized: 0 }
    }
}

/// What `WM_CONFIG(op, window)` does. Programs may do it to their own windows,
/// the desktop to all. `ACTIVATE` and `MINIMIZE` work for everybody on windows
/// that have a button in the taskbar.
pub mod wm {
    /// Restore, raise and focus.
    pub const ACTIVATE: usize = 1;
    pub const MINIMIZE: usize = 2;
    /// Read the wallpaper again (no window).
    pub const RELOAD_WALLPAPER: usize = 3;
    /// Fill the screen, or go back to the size before.
    pub const TOGGLE_MAXIMIZED: usize = 4;
    /// Ask the program to close it, as its close button does.
    pub const CLOSE: usize = 5;
    pub const TOGGLE_ON_TOP: usize = 6;
    /// Behind all others.
    pub const LOWER: usize = 7;
    /// Minimize all windows, or bring them back (no window; desktop only).
    pub const SHOW_DESKTOP: usize = 8;
    /// Let the user move it with the pointer that is held down.
    pub const DRAG: usize = 9;
    /// Press Ctrl+V in it (desktop only).
    pub const PASTE: usize = 10;
}

/// `config_get` / `config_set` keys.
pub mod config {
    /// 0 = English, 1 = Thai
    pub const LANGUAGE: usize = 1;
    /// Theme: bit 0 = dark mode, bits 4..8 = accent colour index.
    pub const THEME: usize = 2;
    /// Timezone offset in minutes east of UTC.
    pub const TZ_OFFSET: usize = 3;
    /// Wallpaper: 0 = Strata, 1 = Basalt, 2 = Lagoon, 3 = Chalk, 4 = Agate, 5 = Pigment, 100 = /home/wallpaper.png
    pub const WALLPAPER: usize = 4;
    /// Animations / transparency effects (1 = on).
    pub const EFFECTS: usize = 9;
    /// Display mode of the main screen: (w << 16) | h
    pub const RESOLUTION: usize = 5;
    /// Keyboard layout currently active, by its number in the crate `keymap` (0 = US, 1 = Kedmanee, …)
    pub const KBD_LAYOUT: usize = 6;
    /// Master volume 0..100
    pub const VOLUME: usize = 7;
    /// Mouse speed 1..10
    pub const MOUSE_SPEED: usize = 8;
    /// The tray clock in 12-hour form (1) instead of 24-hour (0).
    pub const CLOCK_12H: usize = 10;
    /// Years in the Christian era (1) even in Thai, instead of the Buddhist era (0).
    pub const ERA_CE: usize = 11;
    /// Do Not Disturb (1): notifications are kept without showing a toast.
    pub const DND: usize = 12;
    /// An accent color of the user's own: [`OWN_COLOR`] | 0xRRGGBB. 0 = the one in [`THEME`].
    pub const ACCENT: usize = 13;
    pub const OWN_COLOR: i64 = 1 << 24;
    /// What buttons and panels are made of, by number in Alovira's `Finish::ALL`:
    /// glass, paper, rubber, acrylic, hologram, ceramic, fabric.
    pub const MATERIAL: usize = 14;
    /// How round corners are, in percent of the usual (0..=150).
    pub const ROUNDNESS: usize = 15;
    /// Size of text and controls, in percent of the usual (80..=160).
    pub const TEXT_SIZE: usize = 16;
    /// How fast things move, in percent of the usual (50..=300).
    pub const MOTION_SPEED: usize = 17;
    /// Stronger edges, lines and text (1).
    pub const CONTRAST: usize = 18;
    /// How much glass is tinted, in percent (0..=100).
    pub const GLASS_TINT: usize = 19;
    /// The bar: 0 = small, 1 = medium, 2 = large ([`super::win::bar_height`]).
    pub const BAR_SIZE: usize = 20;
    /// Programs in the bar start at the left (0) or are in the middle (1).
    pub const BAR_CENTERED: usize = 21;
    /// The bar and the sheets of the desktop are dark (0) or follow the theme (1).
    pub const BAR_FOLLOWS: usize = 22;
    /// Minutes without input until the screen locks (0 = never, up to 240).
    pub const LOCK_AFTER: usize = 23;
    /// The system makes sounds, for notifications and the like (1).
    pub const SOUNDS: usize = 24;
    /// Music when the system has started (1).
    pub const STARTUP_SOUND: usize = 25;
    /// The bar is at the top of the screen (1).
    pub const BAR_TOP: usize = 26;
    /// The bar goes away while it is not used (1).
    pub const BAR_HIDES: usize = 27;
    /// What the bar shows, some of [`show`].
    pub const BAR_SHOWS: usize = 28;
    /// When the theme is dark by itself: 0 = never, else [`span`].
    pub const DARK_TIMES: usize = 29;
    /// The accent color comes from the picture behind the desktop (1).
    pub const ACCENT_FOLLOWS: usize = 30;
    /// Font of programs: 0 = Noto Sans, 1 = Noto Sans Mono, 2 = the file /home/font.ttf
    pub const FONT: usize = 31;
    /// How far things swing over when they move, in percent of the usual (0..=200).
    pub const BOUNCE: usize = 32;
    /// Files on the desktop: 0 = hidden, 1 = small, 2 = medium, 3 = large.
    pub const DESK_ICONS: usize = 33;
    /// The time on the desktop: 0 = hidden, 1 = lower left, 2 = in the middle, 3 = upper right.
    pub const DESK_CLOCK: usize = 34;
    /// The user's picture fills the screen (0), is seen as a whole (1), has its own size (2) or
    /// repeats (3).
    pub const PICTURE_FIT: usize = 35;
    /// Color behind the picture, and instead of it for [`PLAIN`] (0xRRGGBB).
    pub const GROUND: usize = 36;
    /// The [`WALLPAPER`] that is only a color.
    pub const PLAIN: i64 = 99;
    /// Minutes until the next picture (0 = it stays, up to 1440).
    pub const SLIDES: usize = 37;
    /// How much darker the picture is, in percent (0..=80).
    pub const PICTURE_DIM: usize = 38;
    /// The buttons of windows are at the left (1).
    pub const BUTTONS_LEFT: usize = 39;
    /// Shadows of windows, in percent of the usual (0..=200).
    pub const SHADOWS: usize = 40;
    /// How warm the colors of the screen are at night, in percent (0..=100).
    pub const NIGHT_LIGHT: usize = 41;
    /// When that is: 0 = always, else [`span`].
    pub const NIGHT_TIMES: usize = 42;
    /// How bright the picture on the screen is, in percent (30..=100).
    pub const BRIGHTNESS: usize = 43;
    /// The pointer: 0 = normal, 1 = large, 2 = very large.
    pub const CURSOR_SIZE: usize = 44;
    /// The right button of the mouse does what the left one does, and the other way around (1).
    pub const LEFT_HANDED: usize = 45;
    /// How far a step of the wheel goes, in percent of the usual (25..=400).
    pub const SCROLL_SPEED: usize = 46;
    /// The content follows the wheel, as on a touch screen (1).
    pub const SCROLL_NATURAL: usize = 47;
    /// Milliseconds until a key that is held repeats (150..=1000).
    pub const KEY_DELAY: usize = 48;
    /// How often it repeats in a second (5..=60).
    pub const KEY_RATE: usize = 49;
    /// Behind the lock screen is the picture out of focus (0) or as it is (1).
    pub const LOCK_LOOK: usize = 50;
    /// What has a sound, some of [`heard`].
    pub const SOUND_EVENTS: usize = 51;
    /// The sound of notifications (0..=3).
    pub const NOTIFY_SOUND: usize = 52;
    /// Seconds that a notification shows (2..=30).
    pub const TOAST_TIME: usize = 53;
    /// Where notifications show: 0 = lower right, 1 = upper right, 2 = lower left, 3 = upper left.
    pub const TOAST_PLACE: usize = 54;
    /// What the corners of the screen do, 4 bits for each ([`corner`]), from the upper left one
    /// in the order of reading.
    pub const CORNERS: usize = 55;
    /// Windows fill the screen or a half of it when they are dragged to its edge (1).
    pub const SNAP: usize = 56;
    /// The window under the pointer has the keyboard (1).
    pub const FOCUS_FOLLOWS: usize = 57;
    /// Windows let shine through what is behind them (1).
    pub const WINDOW_GLASS: usize = 58;
    /// Programs that start from now on draw on the 3D graphics card, if there is one (1).
    pub const DRAW_ON_CARD: usize = 59;
    /// Number of the output whose screen is the main one, with the bar. While that is not plugged
    /// in, it is the first one.
    pub const SCREEN_MAIN: usize = 60;
    /// The outputs from left to right: 4 bits for each, from the lowest ones on, with its number
    /// and one. Those that are missing come at the right.
    pub const SCREEN_ORDER: usize = 61;
    /// Display mode of an output: [`screen_size`]. It may be one that is not plugged in yet. Reads
    /// as the last one that was set.
    pub const SCREEN_SIZE: usize = 62;
    /// The list of what was copied: 0 = there is none, 1 = until the computer is switched off,
    /// 2 = until the screen locks.
    pub const CLIP_HISTORY: usize = 63;
    /// The keyboard layouts to change between, a bit for the number of each.
    pub const KEYBOARDS: usize = 64;
    /// So many layouts there are.
    pub const LAYOUTS: i64 = 9;
    /// The desktop looks for a new version of the system once a day (1).
    pub const UPDATES: usize = 65;
    /// As many screens as the window server uses.
    pub const MAX_SCREENS: usize = 8;

    /// A value for [`SCREEN_SIZE`]. That of output 0 is one for [`RESOLUTION`], too.
    pub const fn screen_size(output: u32, w: u32, h: u32) -> i64 {
        (output as i64) << 32 | (w as i64 & 0xffff) << 16 | h as i64 & 0xffff
    }

    /// Number of settings the kernel keeps.
    pub const COUNT: usize = 66;

    /// Bits of [`BAR_SHOWS`].
    pub mod show {
        pub const DATE: i64 = 1;
        pub const KEYBOARD: i64 = 2;
        pub const NETWORK: i64 = 4;
        pub const SOUND: i64 = 8;
        pub const BATTERY: i64 = 16;
        pub const SECONDS: i64 = 32;
        /// The names of programs next to their icons.
        pub const NAMES: i64 = 64;
    }

    /// Bits of [`SOUND_EVENTS`].
    pub mod heard {
        pub const NOTIFICATION: i64 = 1;
        pub const LOCK: i64 = 2;
        pub const ERROR: i64 = 4;
        pub const VOLUME: i64 = 8;
        pub const CAMERA: i64 = 16;
        pub const TRASH: i64 = 32;
    }

    /// What a corner of the screen does ([`CORNERS`]).
    pub mod corner {
        pub const NOTHING: i64 = 0;
        pub const APPS: i64 = 1;
        pub const NOW: i64 = 2;
        pub const DESKTOP: i64 = 3;
        pub const LOCK: i64 = 4;
    }

    /// A time of each day for [`DARK_TIMES`] and [`NIGHT_TIMES`], from one minute of the day until
    /// before another one.
    pub const fn span(from: i64, to: i64) -> i64 {
        1 << 24 | from << 12 | to
    }

    /// The minutes of a [`span`].
    pub const fn ends(span: i64) -> (i64, i64) {
        (span >> 12 & 0xfff, span & 0xfff)
    }

    /// Whether a minute of the day is in a [`span`], which may go past midnight.
    pub const fn within(span: i64, minute: i64) -> bool {
        let (from, to) = ends(span);
        if from <= to { from <= minute && minute < to } else { minute >= from || minute < to }
    }

    /// What a setting is before anybody changed it.
    pub const fn usual(key: usize) -> i64 {
        match key {
            TZ_OFFSET => 7 * 60, // Asia/Bangkok
            VOLUME => 80,
            MOUSE_SPEED => 5,
            ROUNDNESS | TEXT_SIZE | MOTION_SPEED | BOUNCE | SHADOWS | BRIGHTNESS | SCROLL_SPEED => 100,
            GLASS_TINT => 35,
            EFFECTS | BAR_SIZE | SOUNDS | STARTUP_SOUND | DESK_CLOCK | SNAP | CLIP_HISTORY | UPDATES => 1,
            BAR_SHOWS => 0b01_1111,
            // English and Thai Kedmanee.
            KEYBOARDS => 0b11,
            SOUND_EVENTS => 0b11_1111,
            DESK_ICONS => 2,
            GROUND => 0x1e_1a21,
            KEY_DELAY => 500,
            KEY_RATE => 30,
            TOAST_TIME => 5,
            _ => 0,
        }
    }

    /// What a setting can be. Anything else is a mistake.
    pub const fn allowed(key: usize) -> (i64, i64) {
        match key {
            CLOCK_12H | ERA_CE | EFFECTS | DND | CONTRAST | BAR_CENTERED | BAR_FOLLOWS | SOUNDS | STARTUP_SOUND => (0, 1),
            BAR_TOP | BAR_HIDES | ACCENT_FOLLOWS | BUTTONS_LEFT | LEFT_HANDED | SCROLL_NATURAL | LOCK_LOOK | SNAP => (0, 1),
            FOCUS_FOLLOWS | WINDOW_GLASS | DRAW_ON_CARD | UPDATES => (0, 1),
            ACCENT => (0, OWN_COLOR | 0xff_ffff),
            GROUND => (0, 0xff_ffff),
            MATERIAL => (0, 6),
            ROUNDNESS => (0, 150),
            TEXT_SIZE => (80, 160),
            MOTION_SPEED => (50, 300),
            GLASS_TINT | NIGHT_LIGHT => (0, 100),
            BAR_SIZE | FONT | CURSOR_SIZE | CLIP_HISTORY => (0, 2),
            KBD_LAYOUT => (0, LAYOUTS - 1),
            KEYBOARDS => (1, (1 << LAYOUTS) - 1),
            LOCK_AFTER => (0, 240),
            BAR_SHOWS => (0, 127),
            DARK_TIMES | NIGHT_TIMES => (0, span(1439, 1439)),
            BOUNCE | SHADOWS => (0, 200),
            DESK_ICONS | DESK_CLOCK | PICTURE_FIT | NOTIFY_SOUND | TOAST_PLACE => (0, 3),
            SLIDES => (0, 1440),
            PICTURE_DIM => (0, 80),
            BRIGHTNESS => (30, 100),
            SCROLL_SPEED => (25, 400),
            KEY_DELAY => (150, 1000),
            KEY_RATE => (5, 60),
            SOUND_EVENTS => (0, 63),
            TOAST_TIME => (2, 30),
            CORNERS => (0, 0xffff),
            SCREEN_MAIN => (0, MAX_SCREENS as i64 - 1),
            SCREEN_ORDER => (0, 0xffff_ffff),
            SCREEN_SIZE => (0, screen_size(MAX_SCREENS as u32 - 1, 0xffff, 0xffff)),
            _ => (i64::MIN, i64::MAX),
        }
    }
}

/// Socket kinds.
pub mod sock {
    pub const TCP: usize = 1;
    pub const UDP: usize = 2;
    /// CONNECT's fourth argument: the second argument is a pointer to a
    /// 16-byte IPv6 address instead of an IPv4 address in a `u32`
    /// (0 or `AF_INET` keep the IPv4 meaning).
    pub const AF_INET: usize = 4;
    pub const AF_INET6: usize = 6;
    /// RESOLVE's fourth argument: the output buffer is 16 bytes and may
    /// receive an IPv6 address (AAAA record) when the name has no IPv4
    /// address. The call then returns 4 (address in the first 4 bytes) or 6.
    pub const RESOLVE_ANY: usize = 1;
    /// Most connections a listening socket keeps waiting. Each place has the buffers of a
    /// connection (96 KiB) from the start.
    pub const MAX_BACKLOG: usize = 64;
    /// What programs ask for that do not say how many.
    pub const USUAL_BACKLOG: usize = 16;
    /// Largest UDP datagram sent or received (no IP fragmentation).
    pub const MAX_DATAGRAM: usize = 1472;
    /// `NET_SETOPT` options.
    pub const OPT_RECV_TIMEOUT: usize = 1;
    pub const OPT_SEND_TIMEOUT: usize = 2;
    pub const OPT_NONBLOCK: usize = 3;
    /// `NET_SHUTDOWN` directions.
    pub const SHUT_READ: usize = 0;
    pub const SHUT_WRITE: usize = 1;
    pub const SHUT_BOTH: usize = 2;
}

/// A socket address for the `NET_*` calls.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SockAddr {
    /// [`sock::AF_INET`] (address in the first 4 bytes of `ip`) or [`sock::AF_INET6`].
    pub family: u32,
    pub port: u16,
    pub _pad: u16,
    pub ip: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NetInfo {
    pub up: u32,
    pub has_ip: u32,
    pub ip: [u8; 4],
    pub prefix: u32,
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub mac: [u8; 6],
    pub _pad: [u8; 2],
    pub rx_packets: u64,
    pub tx_packets: u64,
    pub driver: [u8; 16],
}

/// IPv6 state of the network interface (NET_INFO6).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NetInfo6 {
    /// Number of valid entries in `addrs` / `prefix`.
    pub count: u32,
    /// `NET6_*` flags.
    pub flags: u32,
    /// Interface addresses: the link-local one first, then those from the
    /// network (there can be more than fit).
    pub addrs: [[u8; 16]; 4],
    pub prefix: [u8; 4],
    /// Default router learned from router advertisements (if `NET6_ROUTER`).
    pub router: [u8; 16],
}

/// `NetInfo6::flags`: a default router is known.
pub const NET6_ROUTER: u32 = 1;
/// `NetInfo6::flags`: an address was configured from a router advertisement.
pub const NET6_SLAAC: u32 = 2;
/// `NetInfo6::flags`: a DHCPv6 server has given an address.
pub const NET6_DHCP: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioInfo {
    pub present: u32,
    pub rate: u32,
    pub channels: u32,
    pub volume: u32,
    pub driver: [u8; 16],
}

/// The one of the workspace (`Cargo.toml`). It is written out because the standard library is built with a
/// copy of this file; a test of `ochre` compares them.
pub const VERSION: &str = "Ochre 0.1.0";

/// Longest path (in bytes) a system call accepts, and the longest symbolic
/// link target. The C library's `PATH_MAX` is the same value.
pub const MAX_PATH: usize = 4096;
/// Most descriptors that a process has open.
pub const MAX_OPEN: usize = 256;

#[cfg(test)]
mod tests {
    #[test]
    fn signals() {
        use super::sig;
        // A C library relies on these numbers.
        assert_eq!((sig::INT, sig::KILL, sig::SEGV, sig::TERM, sig::CHLD), (2, 9, 11, 15, 17));
        assert_eq!(sig::bit(sig::MAX), 1 << 31);
        assert!(sig::default_ignored(sig::CHLD) && sig::default_ignored(sig::WINCH));
        assert!(!sig::default_ignored(sig::TERM) && !sig::default_ignored(sig::KILL));
        assert!(sig::is_stop(sig::STOP) && sig::is_stop(sig::TSTP) && !sig::is_stop(sig::CONT));
        assert_eq!(sig::for_fault(super::fault::PAGE_FAULT), Some(sig::SEGV));
        assert_eq!(sig::for_fault(super::fault::PROTECTION), Some(sig::SEGV));
        assert_eq!(sig::for_fault(super::fault::ILLEGAL_INSTRUCTION), Some(sig::ILL));
        assert_eq!(sig::for_fault(super::fault::DIVIDE), Some(sig::FPE));
        // A bad system-call pointer or a panic is not something a handler can fix.
        assert_eq!(sig::for_fault(super::fault::BAD_SYSCALL_POINTER), None);
        assert_eq!(sig::for_fault(super::fault::PANIC), None);
        assert_eq!(sig::name(sig::USR1), "SIGUSR1");
        assert_eq!(sig::name(99), "signal");
    }

    use super::*;
    #[test]
    fn rect_ops() {
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(5, 5, 10, 10);
        assert_eq!(a.intersect(&b), Rect::new(5, 5, 5, 5));
        assert_eq!(a.union(&b), Rect::new(0, 0, 15, 15));
        assert!(a.intersect(&Rect::new(20, 20, 1, 1)).is_empty());
    }
    #[test]
    fn rect_edges_saturate() {
        // A damage rectangle from an application must clip, not wrap.
        let huge = Rect::new(100, 100, i32::MAX, i32::MAX);
        assert_eq!(huge.right(), i32::MAX);
        assert_eq!(huge.bottom(), i32::MAX);
        let screen = Rect::new(0, 0, 1280, 800);
        assert_eq!(huge.intersect(&screen), Rect::new(100, 100, 1180, 700));
        assert!(huge.contains(i32::MAX - 1, 200));
        let far = Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
        let u = far.union(&huge);
        assert!(u.w >= 0 && u.h >= 0);
        assert!(Rect::new(5, 5, -3, 10).is_empty());
        assert!(Rect::new(5, 5, -3, 10).intersect(&screen).is_empty());
    }
    #[test]
    fn no_hidden_padding() {
        // Structs copied to user space must not carry uninitialised padding
        // (kernel memory would leak through it): every byte is a named field.
        assert_eq!(core::mem::size_of::<SpawnEx>(), 3 * 4 + 4 + 8 + 8);
        assert_eq!(core::mem::size_of::<SpawnEnv>(), core::mem::size_of::<SpawnEx>() + 8 + 8);
        assert_eq!(core::mem::size_of::<SpawnAs>(), core::mem::size_of::<SpawnEnv>() + 4 + 4);
        assert_eq!(core::mem::size_of::<DiskSpace>(), 8 + 8);
        assert_eq!(core::mem::size_of::<PollFd>(), 4 + 2 + 2);
        assert_eq!(core::mem::size_of::<ProcInfo>(), 6 * 4 + 8 + 8 + 32);
        assert_eq!(core::mem::size_of::<SysInfo>(), 4 * 8 + 4 * 4 + 32);
        assert_eq!(core::mem::size_of::<CpuStat>(), 8 + 8 + 4 + 4);
        assert_eq!(core::mem::size_of::<PowerInfo>(), 4 + 6 + 2);
        assert_eq!(core::mem::size_of::<Stat>(), 8 + 8 + 4 + 4 + 2 + 1 + 1 + 1 + 3);
        assert_eq!(core::mem::size_of::<FileInfo>(), 7 * 8 + 3 * 4 + 2 + 1 + 1);
        assert_eq!(core::mem::size_of::<FileTimes>(), 2 * 8);
        assert_eq!(core::mem::size_of::<FileLock>(), 2 * 8 + 2 * 4);
        assert_eq!(core::mem::size_of::<Timer>(), 2 * 8);
        assert_eq!(core::mem::size_of::<ScreenInfo>(), 6 * 4);
        assert_eq!(core::mem::size_of::<ScreenPlace>(), 2 * 4 + 2 * 16);
        assert_eq!(core::mem::size_of::<WmStats>(), 8 * 8);
        assert_eq!(core::mem::size_of::<WinInfo>(), 4 + 4 + 16 + 4 + 4 + 64 + 32 + 4 + 4);
        assert_eq!(core::mem::size_of::<NetInfo>(), 4 + 4 + 4 + 4 + 4 + 4 + 6 + 2 + 8 + 8 + 16);
        assert_eq!(core::mem::size_of::<NetInfo6>(), 4 + 4 + 64 + 4 + 16);
        assert_eq!(core::mem::size_of::<AudioInfo>(), 4 * 4 + 16);
        assert_eq!(core::mem::size_of::<Rect>(), 16);
    }
    #[test]
    fn environment_text() {
        for good in ["", "A=1\0", "A=\0B==x=\0", "ชื่อ=ค่า\0"] {
            assert!(env::is_valid(good), "{good:?}");
        }
        // No NUL at the end, nothing between two, no `=`, no name.
        for bad in ["A=1", "\0", "A=1\0\0", "A=1\0\0B=2\0", "A\0", "=1\0", "A=1\0=\0"] {
            assert!(!env::is_valid(bad), "{bad:?}");
        }
        assert!(env::entries("A=\0B==x=\0").eq([("A", ""), ("B", "=x=")]));
        assert_eq!(env::entries("").count(), 0);
        assert!(env::is_variable("A", "") && env::is_variable("A", "x=y"));
        for (name, value) in [("", "x"), ("A=B", "x"), ("A\0", "x"), ("A", "x\0B=1")] {
            assert!(!env::is_variable(name, value), "{name:?} {value:?}");
        }
    }
    #[test]
    fn an_old_spawn_block_is_the_start_of_the_new_one() {
        assert_eq!(core::mem::offset_of!(SpawnEnv, ex), 0);
        assert_eq!(core::mem::offset_of!(SpawnEx, flags), 12);
        assert_eq!(core::mem::offset_of!(SpawnEnv, env_ptr), 32);
        // What programs from before the bit existed have there.
        assert_eq!(SpawnEx::default().flags, 0);
    }
    #[test]
    fn sizes() {
        assert_eq!(core::mem::size_of::<Event>(), 24);
        assert_eq!(core::mem::size_of::<DirEntry>(), 280);
    }
}
