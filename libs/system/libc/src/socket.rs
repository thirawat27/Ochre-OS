//! BSD sockets: `sys/socket.h`, `netinet/in.h`, `arpa/inet.h`, `netdb.h` and
//! `sys/select.h`, for TCP and UDP over IPv4 and IPv6 and for `socketpair`.
//!
//! The kernel takes the time to wait with a call or as a setting of the
//! socket, and does not keep the address of the other end for programs. What
//! C asks for besides (`getpeername`, `O_NONBLOCK`, `SO_RCVTIMEO`) is kept
//! here, for every descriptor.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_uint, c_void};
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicBool, Ordering};

use abi::SockAddr;
use abi::sock::{MAX_BACKLOG, OPT_NONBLOCK, OPT_RECV_TIMEOUT, OPT_SEND_TIMEOUT, TCP, UDP};
use rt::net::Addr;
use rt::sys::{self, call1, call2, call3, call4, call5};

use crate::thread::LIB;
use crate::time::timeval;
use crate::unistd::{O_CLOEXEC, O_NONBLOCK, pollfd};
use crate::{EBADF, EFAULT, EINVAL, Global, cstr, set_errno, sysret};

const EAGAIN: c_int = abi::err::EAGAIN as c_int;
const ENOTSOCK: c_int = abi::err::ENOTSOCK as c_int;
const ENOTCONN: c_int = abi::err::ENOTCONN as c_int;
const EDESTADDRREQ: c_int = 89;
const EPROTOTYPE: c_int = 91;
const ENOPROTOOPT: c_int = 92;
const EPROTONOSUPPORT: c_int = 93;
const EOPNOTSUPP: c_int = 95;
const EAFNOSUPPORT: c_int = 97;

const AF_UNSPEC: c_int = 0;
const AF_UNIX: c_int = 1;
const AF_INET: c_int = 2;
const AF_INET6: c_int = 10;
const SOCK_STREAM: c_int = 1;
const SOCK_DGRAM: c_int = 2;
const SOCK_FLAGS: c_int = O_NONBLOCK | O_CLOEXEC;

const MSG_PEEK: c_int = 0x02;
const MSG_DONTWAIT: c_int = 0x40;
const MSG_WAITALL: c_int = 0x100;
const MSG_NOSIGNAL: c_int = 0x4000;

const SOL_SOCKET: c_int = 1;
const SO_REUSEADDR: c_int = 2;
const SO_TYPE: c_int = 3;
const SO_ERROR: c_int = 4;
const SO_RCVTIMEO: c_int = 20;
const SO_SNDTIMEO: c_int = 21;
const SO_ACCEPTCONN: c_int = 30;

/// No limit to a wait.
const FOREVER: usize = usize::MAX;

#[derive(Clone, Copy)]
struct Socket {
    kind: c_int,
    v6: bool,
    listening: bool,
    nonblock: bool,
    recv_ms: usize,
    send_ms: usize,
    peer: Option<SockAddr>,
}

static OPEN: Global<BTreeMap<c_int, Socket>> = Global::new(BTreeMap::new());
/// Programs without sockets do not look for them in the table.
static ANY: AtomicBool = AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut BTreeMap<c_int, Socket>) -> R) -> Option<R> {
    ANY.load(Ordering::Acquire).then(|| {
        let _g = LIB.hold();
        f(OPEN.get())
    })
}

fn get(fd: c_int) -> Option<Socket> {
    with(|t| t.get(&fd).copied()).flatten()
}

fn keep(fd: c_int, s: Socket) {
    let _g = LIB.hold();
    ANY.store(true, Ordering::Release);
    OPEN.get().insert(fd, s);
}

/// The descriptor is closed, or is going to be something else.
pub(crate) fn forget(fd: c_int) {
    with(|t| t.remove(&fd));
}

/// `new` is a copy of `old`.
pub(crate) fn copied(old: c_int, new: c_int) {
    forget(new);
    if let Some(s) = get(old) {
        keep(new, s);
    }
}

pub(crate) fn is_socket(fd: c_int) -> bool {
    get(fd).is_some()
}

/// `O_NONBLOCK` of a socket.
pub(crate) fn nonblock(fd: c_int) -> bool {
    get(fd).is_some_and(|s| s.nonblock)
}

pub(crate) fn set_nonblock(fd: c_int, on: bool) -> bool {
    let set = sysret(call3(sys::NET_SETOPT, fd as usize, OPT_NONBLOCK, on as usize)) == 0;
    if set {
        with(|t| t.get_mut(&fd).map(|s| s.nonblock = on));
    }
    set
}

fn fail(e: c_int) -> c_int {
    set_errno(e);
    -1
}

/// The socket `fd`, or -1 with why it is none.
macro_rules! socket {
    ($fd:expr) => {
        match get($fd) {
            Some(s) => s,
            None => return fail(if $fd < 0 || call3(sys::FCNTL, $fd as usize, abi::fcntl::GETFL, 0) < 0 { EBADF } else { ENOTSOCK }) as _,
        }
    };
}

// ---- addresses --------------------------------------------------------------------------------

/// `struct sockaddr_in` and `struct sockaddr_in6`; numbers in network order.
#[repr(C)]
#[derive(Clone, Copy)]
struct In {
    family: u16,
    port: [u8; 2],
    addr: [u8; 4],
    zero: [u8; 8],
}

#[repr(C, align(4))]
#[derive(Clone, Copy)]
struct In6 {
    family: u16,
    port: [u8; 2],
    flow: u32,
    addr: [u8; 16],
    scope: u32,
}

const MAPPED: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff];

/// An address of a program as the kernel takes it. An IPv4 address in IPv6 form is one of IPv4.
unsafe fn from_c(p: *const c_void, len: c_uint) -> Result<SockAddr, c_int> {
    if p.is_null() {
        return Err(EFAULT);
    }
    if (len as usize) < size_of::<In>() {
        return Err(EINVAL);
    }
    let mut a = SockAddr::default();
    match unsafe { (p as *const u16).read_unaligned() } as c_int {
        AF_INET => {
            let i = unsafe { (p as *const In).read_unaligned() };
            a.family = abi::sock::AF_INET as u32;
            a.port = u16::from_be_bytes(i.port);
            a.ip[..4].copy_from_slice(&i.addr);
        }
        AF_INET6 if len as usize >= size_of::<In6>() - 4 => {
            let i = unsafe { (p as *const In6).read_unaligned() };
            a.port = u16::from_be_bytes(i.port);
            if i.addr[..12] == MAPPED {
                a.family = abi::sock::AF_INET as u32;
                a.ip[..4].copy_from_slice(&i.addr[12..]);
            } else {
                a.family = abi::sock::AF_INET6 as u32;
                a.ip = i.addr;
            }
        }
        AF_INET6 => return Err(EINVAL),
        _ => return Err(EAFNOSUPPORT),
    }
    Ok(a)
}

/// `a` as a program reads it from a socket of that family.
fn c_form(a: &SockAddr, v6: bool) -> Vec<u8> {
    let port = a.port.to_be_bytes();
    let is4 = a.family as usize != abi::sock::AF_INET6;
    let mut out = Vec::new();
    if !v6 {
        let mut b = [0u8; 16];
        b[..2].copy_from_slice(&(AF_INET as u16).to_ne_bytes());
        b[2..4].copy_from_slice(&port);
        b[4..8].copy_from_slice(&a.ip[..4]);
        out.extend_from_slice(&b);
        return out;
    }
    let mut b = [0u8; 28];
    b[..2].copy_from_slice(&(AF_INET6 as u16).to_ne_bytes());
    b[2..4].copy_from_slice(&port);
    if !is4 {
        b[8..24].copy_from_slice(&a.ip);
    } else if a.ip[..4] != [0; 4] {
        b[8..20].copy_from_slice(&MAPPED);
        b[20..24].copy_from_slice(&a.ip[..4]);
    }
    out.extend_from_slice(&b);
    out
}

/// Write an address where C wants it: cut to the room there is, the length as it is.
unsafe fn give(a: &SockAddr, v6: bool, out: *mut c_void, len: *mut c_uint) {
    if out.is_null() || len.is_null() {
        return;
    }
    let b = c_form(a, v6);
    unsafe {
        core::ptr::copy_nonoverlapping(b.as_ptr(), out as *mut u8, b.len().min(*len as usize));
        *len = b.len() as c_uint;
    }
}

// ---- sockets --------------------------------------------------------------------------------

/// Reads and writes of a new TCP socket wait as long as it takes (the kernel's start with 30 s).
fn no_limits(fd: isize) {
    call3(sys::NET_SETOPT, fd as usize, OPT_RECV_TIMEOUT, FOREVER);
    call3(sys::NET_SETOPT, fd as usize, OPT_SEND_TIMEOUT, FOREVER);
}

fn fresh(kind: c_int, v6: bool) -> Socket {
    Socket { kind, v6, listening: false, nonblock: false, recv_ms: FOREVER, send_ms: FOREVER, peer: None }
}

#[unsafe(no_mangle)]
pub extern "C" fn socket(family: c_int, kind: c_int, protocol: c_int) -> c_int {
    if family != AF_INET && family != AF_INET6 {
        return fail(EAFNOSUPPORT);
    }
    let (kind, flags) = (kind & !SOCK_FLAGS, kind & SOCK_FLAGS);
    let k = match (kind, protocol) {
        (SOCK_STREAM, 0 | 6) => TCP,
        (SOCK_DGRAM, 0 | 17) => UDP,
        (SOCK_STREAM | SOCK_DGRAM, _) => return fail(EPROTONOSUPPORT),
        _ => return fail(EPROTOTYPE),
    };
    let fd = sysret(call1(sys::SOCKET, k));
    if fd < 0 {
        return -1;
    }
    no_limits(fd);
    keep(fd as c_int, fresh(kind, family == AF_INET6));
    if flags & O_NONBLOCK != 0 {
        set_nonblock(fd as c_int, true);
    }
    fd as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn socketpair(family: c_int, kind: c_int, protocol: c_int, out: *mut c_int) -> c_int {
    if family != AF_UNIX {
        return fail(if family == AF_INET || family == AF_INET6 { EOPNOTSUPP } else { EAFNOSUPPORT });
    }
    if kind & !SOCK_FLAGS != SOCK_STREAM || protocol != 0 {
        return fail(EPROTONOSUPPORT);
    }
    let flags = if kind & O_NONBLOCK != 0 { abi::local::NONBLOCK } else { 0 };
    sysret(call2(sys::SOCKETPAIR, out as usize, flags)) as c_int
}

/// The kernel listens on every address of the machine, whichever is asked for.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bind(fd: c_int, addr: *const c_void, len: c_uint) -> c_int {
    socket!(fd);
    match unsafe { from_c(addr, len) } {
        Ok(a) if sysret(call2(sys::NET_BIND, fd as usize, a.port as usize)) >= 0 => 0,
        Ok(_) => -1,
        Err(e) => fail(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn listen(fd: c_int, backlog: c_int) -> c_int {
    let mut s = socket!(fd);
    if s.kind != SOCK_STREAM {
        return fail(EOPNOTSUPP);
    }
    if sysret(call2(sys::NET_LISTEN, fd as usize, (backlog.max(1) as usize).min(MAX_BACKLOG))) < 0 {
        return -1;
    }
    s.listening = true;
    keep(fd, s);
    0
}

/// A limit that ran out is `EAGAIN` for programs.
fn waited(r: isize) -> isize {
    sysret(if r == -abi::err::ETIMEDOUT { -abi::err::EAGAIN } else { r })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn accept4(fd: c_int, addr: *mut c_void, len: *mut c_uint, flags: c_int) -> c_int {
    let s = socket!(fd);
    if !s.listening || flags & !SOCK_FLAGS != 0 {
        return fail(EINVAL);
    }
    let mut peer = SockAddr::default();
    let new = waited(call3(sys::NET_ACCEPT, fd as usize, &raw mut peer as usize, if s.nonblock { 0 } else { s.recv_ms }));
    if new < 0 {
        return -1;
    }
    no_limits(new);
    keep(new as c_int, Socket { peer: Some(peer), ..fresh(SOCK_STREAM, s.v6) });
    if flags & O_NONBLOCK != 0 {
        set_nonblock(new as c_int, true);
    }
    unsafe { give(&peer, s.v6, addr, len) };
    new as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn accept(fd: c_int, addr: *mut c_void, len: *mut c_uint) -> c_int {
    unsafe { accept4(fd, addr, len, 0) }
}

/// Waits for the connection also when the socket does not wait otherwise.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn connect(fd: c_int, addr: *const c_void, len: c_uint) -> c_int {
    let mut s = socket!(fd);
    let a = match unsafe { from_c(addr, len) } {
        Ok(a) => a,
        Err(e) => return fail(e),
    };
    let r = if a.family as usize == abi::sock::AF_INET6 {
        call4(sys::CONNECT, fd as usize, a.ip.as_ptr() as usize, a.port as usize, abi::sock::AF_INET6)
    } else {
        let ip = u32::from_be_bytes([a.ip[0], a.ip[1], a.ip[2], a.ip[3]]);
        call4(sys::CONNECT, fd as usize, ip as usize, a.port as usize, 0)
    };
    if sysret(r) < 0 {
        return -1;
    }
    s.peer = Some(a);
    keep(fd, s);
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn shutdown(fd: c_int, how: c_int) -> c_int {
    if (0..=2).contains(&how) { sysret(call2(sys::NET_SHUTDOWN, fd as usize, how as usize)) as c_int } else { fail(EINVAL) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getsockname(fd: c_int, addr: *mut c_void, len: *mut c_uint) -> c_int {
    let s = socket!(fd);
    let mut a = SockAddr::default();
    // A socket without an address yet is at port 0 of any.
    let r = call2(sys::NET_SOCKNAME, fd as usize, &raw mut a as usize);
    if r < 0 && r != -abi::err::EINVAL {
        return sysret(r) as c_int;
    }
    unsafe { give(&a, s.v6, addr, len) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getpeername(fd: c_int, addr: *mut c_void, len: *mut c_uint) -> c_int {
    let s = socket!(fd);
    let Some(a) = s.peer else { return fail(ENOTCONN) };
    unsafe { give(&a, s.v6, addr, len) };
    0
}

/// Whether there is something to read now.
fn ready(fd: c_int) -> bool {
    let mut p = abi::PollFd { fd, events: abi::poll::IN, revents: 0 };
    call3(sys::POLL, &raw mut p as usize, 1, 0) > 0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn recvfrom(fd: c_int, buf: *mut c_void, n: usize, flags: c_int, addr: *mut c_void, len: *mut c_uint) -> isize {
    if flags & MSG_PEEK != 0 || flags & !(MSG_DONTWAIT | MSG_WAITALL | MSG_NOSIGNAL) != 0 {
        return fail(EOPNOTSUPP) as isize;
    }
    let Some(s) = get(fd) else {
        // One of a `socketpair`, or no socket at all.
        return if call1(sys::LOCAL_PEER, fd as usize) >= 0 { sysret(call3(sys::READ, fd as usize, buf as usize, n)) } else { socket_error(fd) };
    };
    let now = s.nonblock || flags & MSG_DONTWAIT != 0;
    if s.kind == SOCK_DGRAM {
        let mut from = SockAddr::default();
        let r = waited(call5(sys::NET_RECVFROM, fd as usize, buf as usize, n, &raw mut from as usize, if now { 0 } else { s.recv_ms }));
        if r >= 0 {
            unsafe { give(&from, s.v6, addr, len) };
        }
        return r;
    }
    let mut done = 0;
    loop {
        if now && !ready(fd) {
            return if done > 0 { done as isize } else { fail(EAGAIN) as isize };
        }
        let r = waited(call3(sys::RECV, fd as usize, buf as usize + done, n - done));
        match r {
            1.. => done += r as usize,
            0 => break,
            _ => return if done > 0 { done as isize } else { r },
        }
        if flags & MSG_WAITALL == 0 || done >= n {
            break;
        }
    }
    if let (Some(a), false) = (s.peer, addr.is_null()) {
        unsafe { give(&a, s.v6, addr, len) };
    }
    done as isize
}

fn socket_error(fd: c_int) -> isize {
    socket!(fd);
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn recv(fd: c_int, buf: *mut c_void, n: usize, flags: c_int) -> isize {
    unsafe { recvfrom(fd, buf, n, flags, null_mut(), null_mut()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sendto(fd: c_int, buf: *const c_void, n: usize, flags: c_int, addr: *const c_void, len: c_uint) -> isize {
    if flags & !(MSG_DONTWAIT | MSG_NOSIGNAL) != 0 {
        return fail(EOPNOTSUPP) as isize;
    }
    let Some(s) = get(fd) else {
        return if call1(sys::LOCAL_PEER, fd as usize) >= 0 { sysret(call3(sys::WRITE, fd as usize, buf as usize, n)) } else { socket_error(fd) };
    };
    if s.kind == SOCK_STREAM {
        return waited(call3(sys::SEND, fd as usize, buf as usize, n));
    }
    let to = if addr.is_null() { s.peer.ok_or(EDESTADDRREQ) } else { unsafe { from_c(addr, len) } };
    match to {
        Ok(a) => sysret(call4(sys::NET_SENDTO, fd as usize, buf as usize, n, &raw const a as usize)),
        Err(e) => fail(e) as isize,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn send(fd: c_int, buf: *const c_void, n: usize, flags: c_int) -> isize {
    unsafe { sendto(fd, buf, n, flags, null(), 0) }
}

// ---- options ------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setsockopt(fd: c_int, level: c_int, opt: c_int, value: *const c_void, len: c_uint) -> c_int {
    let mut s = socket!(fd);
    if level != SOL_SOCKET {
        return fail(ENOPROTOOPT);
    }
    match opt {
        // A port that nothing listens on is free here, always.
        SO_REUSEADDR => 0,
        SO_RCVTIMEO | SO_SNDTIMEO => {
            if value.is_null() || (len as usize) < size_of::<timeval>() {
                return fail(EINVAL);
            }
            let t = unsafe { (value as *const timeval).read_unaligned() };
            if t.tv_sec < 0 || !(0..1_000_000).contains(&t.tv_usec) {
                return fail(33); // EDOM
            }
            let ms = match (t.tv_sec as usize).saturating_mul(1000).saturating_add((t.tv_usec as usize).div_ceil(1000)) {
                0 => FOREVER,
                ms => ms,
            };
            let which = if opt == SO_RCVTIMEO { OPT_RECV_TIMEOUT } else { OPT_SEND_TIMEOUT };
            if sysret(call3(sys::NET_SETOPT, fd as usize, which, ms)) < 0 {
                return -1;
            }
            *(if opt == SO_RCVTIMEO { &mut s.recv_ms } else { &mut s.send_ms }) = ms;
            keep(fd, s);
            0
        }
        _ => fail(ENOPROTOOPT),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getsockopt(fd: c_int, level: c_int, opt: c_int, value: *mut c_void, len: *mut c_uint) -> c_int {
    let s = socket!(fd);
    if value.is_null() || len.is_null() {
        return fail(EFAULT);
    }
    let int = |v: c_int| v.to_ne_bytes().to_vec();
    let bytes = match opt {
        _ if level != SOL_SOCKET => return fail(ENOPROTOOPT),
        SO_TYPE => int(s.kind),
        // `connect` says itself how it went.
        SO_ERROR => int(0),
        SO_REUSEADDR => int(1),
        SO_ACCEPTCONN => int(s.listening as c_int),
        SO_RCVTIMEO | SO_SNDTIMEO => {
            let ms = if opt == SO_RCVTIMEO { s.recv_ms } else { s.send_ms };
            let ms = if ms == FOREVER { 0 } else { ms };
            [((ms / 1000) as i64).to_ne_bytes(), ((ms % 1000 * 1000) as i64).to_ne_bytes()].concat()
        }
        _ => return fail(ENOPROTOOPT),
    };
    unsafe {
        let n = bytes.len().min(*len as usize);
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), value as *mut u8, n);
        *len = n as c_uint;
    }
    0
}

// ---- arpa/inet.h -----------------------------------------------------------------------------------

/// The bytes of a C string as text.
unsafe fn text<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() { None } else { core::str::from_utf8(unsafe { cstr(p) }).ok() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_pton(family: c_int, s: *const c_char, out: *mut c_void) -> c_int {
    let bytes: Option<Vec<u8>> = unsafe { text(s) }.and_then(|s| match family {
        AF_INET => s.parse::<core::net::Ipv4Addr>().ok().map(|a| a.octets().to_vec()),
        _ => s.parse::<core::net::Ipv6Addr>().ok().map(|a| a.octets().to_vec()),
    });
    if family != AF_INET && family != AF_INET6 {
        return fail(EAFNOSUPPORT);
    }
    let Some(b) = bytes else { return 0 };
    unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), out as *mut u8, b.len()) };
    1
}

unsafe fn written(ip: *const c_void, v6: bool) -> String {
    unsafe { if v6 { rt::net::fmt_ip6(*(ip as *const [u8; 16])) } else { rt::net::fmt_ip(*(ip as *const [u8; 4])) } }
}

/// `s` with its NUL, if there is room for it.
unsafe fn put(s: &str, out: *mut c_char, room: usize) -> bool {
    if out.is_null() || s.len() >= room {
        return false;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(s.as_ptr(), out as *mut u8, s.len());
        *out.add(s.len()) = 0;
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_ntop(family: c_int, ip: *const c_void, out: *mut c_char, room: c_uint) -> *const c_char {
    if family != AF_INET && family != AF_INET6 {
        set_errno(EAFNOSUPPORT);
        return null();
    }
    if !unsafe { put(&written(ip, family == AF_INET6), out, room as usize) } {
        set_errno(abi::err::ENOSPC as c_int);
        return null();
    }
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_addr(s: *const c_char) -> u32 {
    let mut a = u32::MAX;
    unsafe { inet_pton(AF_INET, s, &raw mut a as *mut c_void) };
    a
}

#[unsafe(no_mangle)]
pub extern "C" fn inet_ntoa(ip: u32) -> *mut c_char {
    static TEXT: Global<[c_char; 16]> = Global::new([0; 16]);
    let out = TEXT.get().as_mut_ptr();
    unsafe { inet_ntop(AF_INET, &raw const ip as *const c_void, out, 16) };
    out
}

// ---- netdb.h -----------------------------------------------------------------------------------------

#[repr(C)]
pub struct addrinfo {
    flags: c_int,
    family: c_int,
    kind: c_int,
    protocol: c_int,
    len: c_uint,
    addr: *mut c_void,
    name: *mut c_char,
    next: *mut addrinfo,
}

const AI_PASSIVE: c_int = 1;
const AI_CANONNAME: c_int = 2;
const AI_NUMERICHOST: c_int = 4;

const EAI_NONAME: c_int = -2;
const EAI_AGAIN: c_int = -3;
const EAI_FAMILY: c_int = -6;
const EAI_SOCKTYPE: c_int = -7;
const EAI_SERVICE: c_int = -8;
const EAI_MEMORY: c_int = -10;
const EAI_OVERFLOW: c_int = -12;

const SERVICES: [(&str, u16); 14] = [
    ("ftp", 21),
    ("ssh", 22),
    ("telnet", 23),
    ("smtp", 25),
    ("domain", 53),
    ("http", 80),
    ("pop3", 110),
    ("ntp", 123),
    ("imap", 143),
    ("https", 443),
    ("submission", 587),
    ("imaps", 993),
    ("pop3s", 995),
    ("irc", 6667),
];

fn addr(family: usize, ip: &[u8]) -> SockAddr {
    let mut a = SockAddr { family: family as u32, ..SockAddr::default() };
    a.ip[..ip.len()].copy_from_slice(ip);
    a
}

/// The addresses of a name.
fn look_up(name: &str, numeric: bool) -> Result<SockAddr, c_int> {
    let found = match Addr::parse(name) {
        Some(a) => a,
        None if numeric => return Err(EAI_NONAME),
        None if name.eq_ignore_ascii_case("localhost") => Addr::V4([127, 0, 0, 1]),
        None => rt::net::resolve_any(name).map_err(|e| if e == -abi::err::ETIMEDOUT || e == -abi::err::EHOSTUNREACH { EAI_AGAIN } else { EAI_NONAME })?,
    };
    Ok(match found {
        Addr::V4(ip) => addr(abi::sock::AF_INET, &ip),
        Addr::V6(ip) => addr(abi::sock::AF_INET6, &ip),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getaddrinfo(name: *const c_char, service: *const c_char, hints: *const addrinfo, out: *mut *mut addrinfo) -> c_int {
    let (flags, family, kind, protocol) = unsafe { hints.as_ref() }.map_or((0, AF_UNSPEC, 0, 0), |h| (h.flags, h.family, h.kind, h.protocol));
    if ![AF_UNSPEC, AF_INET, AF_INET6].contains(&family) {
        return EAI_FAMILY;
    }
    if name.is_null() && service.is_null() {
        return EAI_NONAME;
    }
    let port = match unsafe { text(service) } {
        None if service.is_null() => 0,
        None => return EAI_SERVICE,
        Some(s) => match s.parse::<u16>().ok().or_else(|| SERVICES.iter().find(|e| e.0 == s).map(|e| e.1)) {
            Some(p) => p,
            None => return EAI_SERVICE,
        },
    };
    let mut a = if name.is_null() {
        let any = flags & AI_PASSIVE != 0;
        if family == AF_INET6 {
            addr(abi::sock::AF_INET6, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, !any as u8])
        } else {
            addr(abi::sock::AF_INET, if any { &[0; 4] } else { &[127, 0, 0, 1] })
        }
    } else {
        let Some(name) = (unsafe { text(name) }) else { return EAI_NONAME };
        match look_up(name, flags & AI_NUMERICHOST != 0) {
            Ok(a) => a,
            Err(e) => return e,
        }
    };
    a.port = port;
    let v6 = a.family as usize == abi::sock::AF_INET6;
    if v6 && family == AF_INET {
        return EAI_NONAME;
    }
    // An IPv4 address for who wants only IPv6 is in IPv6 form.
    let v6 = v6 || family == AF_INET6;
    let bytes = c_form(&a, v6);
    let kinds = [(SOCK_STREAM, 6), (SOCK_DGRAM, 17)];
    let mut first: *mut addrinfo = null_mut();
    for (k, p) in kinds.into_iter().rev().filter(|&(k, p)| (kind == 0 || kind == k) && (protocol == 0 || protocol == p)) {
        // One piece of memory: the entry, its address and the name.
        let name = if flags & AI_CANONNAME != 0 && !name.is_null() { unsafe { cstr(name) } } else { &[] };
        let e = unsafe { crate::stdlib::calloc(1, size_of::<addrinfo>() + 32 + name.len() + 1) } as *mut addrinfo;
        if e.is_null() {
            unsafe { freeaddrinfo(first) };
            return EAI_MEMORY;
        }
        unsafe {
            let at = e.add(1) as *mut u8;
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
            core::ptr::copy_nonoverlapping(name.as_ptr(), at.add(32), name.len());
            *e = addrinfo {
                flags,
                family: if v6 { AF_INET6 } else { AF_INET },
                kind: k,
                protocol: p,
                len: bytes.len() as c_uint,
                addr: at as *mut c_void,
                name: if name.is_empty() { null_mut() } else { at.add(32) as *mut c_char },
                next: first,
            };
        }
        first = e;
    }
    if first.is_null() {
        return EAI_SOCKTYPE;
    }
    unsafe { *out = first };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn freeaddrinfo(mut a: *mut addrinfo) {
    while !a.is_null() {
        let next = unsafe { (*a).next };
        unsafe { crate::stdlib::free(a as *mut c_void) };
        a = next;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gai_strerror(e: c_int) -> *const c_char {
    (match e {
        0 => c"Success",
        EAI_NONAME => c"Name does not resolve",
        EAI_AGAIN => c"Try again",
        EAI_FAMILY => c"Address family is not supported",
        EAI_SOCKTYPE => c"Socket type is not supported",
        EAI_SERVICE => c"Unknown service",
        EAI_MEMORY => c"Out of memory",
        EAI_OVERFLOW => c"Result is too long",
        _ => c"Unknown error",
    })
    .as_ptr()
}

/// The numbers only: addresses are not turned into names.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn getnameinfo(
    p: *const c_void,
    len: c_uint,
    host: *mut c_char,
    host_room: c_uint,
    service: *mut c_char,
    service_room: c_uint,
    flags: c_int,
) -> c_int {
    const NI_NAMEREQD: c_int = 8;
    let Ok(a) = (unsafe { from_c(p, len) }) else { return EAI_FAMILY };
    if flags & NI_NAMEREQD != 0 {
        return EAI_NONAME;
    }
    let ip = unsafe { written(a.ip.as_ptr() as *const c_void, a.family as usize == abi::sock::AF_INET6) };
    let fits = unsafe {
        (host.is_null() || host_room == 0 || put(&ip, host, host_room as usize))
            && (service.is_null() || service_room == 0 || put(&alloc::format!("{}", a.port), service, service_room as usize))
    };
    if fits { 0 } else { EAI_OVERFLOW }
}

#[repr(C)]
pub struct hostent {
    name: *mut c_char,
    aliases: *mut *mut c_char,
    family: c_int,
    len: c_int,
    list: *mut *mut c_char,
}

/// The old way to look up a name; `getaddrinfo` is the one to use.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostbyname(name: *const c_char) -> *mut hostent {
    struct All {
        name: Vec<u8>,
        ip: [u8; 4],
        list: [*mut c_char; 2],
        none: [*mut c_char; 1],
        ent: hostent,
    }
    static ALL: Global<Option<All>> = Global::new(None);
    let a = match unsafe { text(name) }.map(|n| look_up(n, false)) {
        Some(Ok(a)) if a.family as usize == abi::sock::AF_INET => a,
        _ => return null_mut(),
    };
    let all = ALL.get().insert(All {
        name: crate::with_nul(unsafe { cstr(name) }),
        ip: [a.ip[0], a.ip[1], a.ip[2], a.ip[3]],
        list: [null_mut(); 2],
        none: [null_mut()],
        ent: hostent { name: null_mut(), aliases: null_mut(), family: AF_INET, len: 4, list: null_mut() },
    });
    all.list[0] = all.ip.as_mut_ptr() as *mut c_char;
    all.ent.name = all.name.as_mut_ptr() as *mut c_char;
    all.ent.aliases = all.none.as_mut_ptr();
    all.ent.list = all.list.as_mut_ptr();
    &mut all.ent
}

// ---- sys/select.h --------------------------------------------------------------------------------------

/// Descriptors a set has room for.
const FD_SETSIZE: usize = 256;

type fd_set = [c_long; FD_SETSIZE / 64];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn select(n: c_int, r: *mut fd_set, w: *mut fd_set, e: *mut fd_set, t: *mut timeval) -> c_int {
    if !(0..=FD_SETSIZE as c_int).contains(&n) {
        return fail(EINVAL);
    }
    let ms = match unsafe { t.as_ref() } {
        None => -1,
        Some(t) if t.tv_sec < 0 || !(0..1_000_000).contains(&t.tv_usec) => return fail(EINVAL),
        Some(t) => t.tv_sec.saturating_mul(1000).saturating_add((t.tv_usec + 999) / 1000).min(c_int::MAX as i64) as c_int,
    };
    let has = |s: *mut fd_set, fd: usize| unsafe { s.as_ref() }.is_some_and(|s| s[fd / 64] >> (fd % 64) & 1 != 0);
    let mut list: Vec<pollfd> = Vec::new();
    for fd in 0..n as usize {
        let mut events = 0;
        for (set, bit) in [(r, abi::poll::IN), (w, abi::poll::OUT)] {
            if has(set, fd) {
                events |= bit;
            }
        }
        if events != 0 || has(e, fd) {
            list.push(pollfd { fd: fd as c_int, events: events as i16, revents: 0 });
        }
    }
    let got = unsafe { crate::unistd::poll(list.as_mut_ptr(), list.len() as u64, ms) };
    if got < 0 {
        return -1;
    }
    if list.iter().any(|p| p.revents as u16 & abi::poll::NVAL != 0) {
        return fail(EBADF);
    }
    let mut count = 0;
    for (set, asked, bits) in
        [(r, abi::poll::IN, abi::poll::IN | abi::poll::HUP | abi::poll::ERR), (w, abi::poll::OUT, abi::poll::OUT | abi::poll::ERR), (e, 0, 0)]
    {
        let Some(set) = (unsafe { set.as_mut() }) else { continue };
        *set = [0; FD_SETSIZE / 64];
        for p in list.iter().filter(|p| p.events as u16 & asked != 0 && p.revents as u16 & bits != 0) {
            set[p.fd as usize / 64] |= 1 << (p.fd % 64);
            count += 1;
        }
    }
    count
}
