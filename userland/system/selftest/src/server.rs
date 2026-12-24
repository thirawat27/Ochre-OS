//! `selftest server`: what a server may count on, measured (`tests/cases/server-limits.test`). Not a
//! part of the self-test at boot, because it takes some seconds and an eighth of the memory.

use alloc::format;
use alloc::vec::Vec;

use rt::abi::{PollFd, err, poll, sock};
use rt::net::{TcpListener, TcpStream};
use rt::{fs, log, proc, time};

const ME: [u8; 4] = [127, 0, 0, 1];

pub fn main() -> i32 {
    let mut failed = 0;
    for (name, ok) in
        [("connections", connections()), ("burst", burst()), ("places", places()), ("full", full()), ("rest", rest()), ("web", web()), ("memory", memory())]
    {
        log(&format!("server: {name}: {}", if ok { "ok" } else { "FAILED" }));
        failed += !ok as i32;
    }
    log(if failed == 0 { "server: PASS" } else { "server: FAIL" });
    failed
}

/// 110 connections, both ends of which are in this process: 220 descriptors.
fn connections() -> bool {
    let Ok(l) = TcpListener::listen(0, sock::USUAL_BACKLOG) else { return false };
    let port = l.port();
    let before = rt::sysinfo().kernel_heap;
    let mut open = Vec::new();
    for i in 0..110 {
        match TcpStream::connect(ME, port).and_then(|c| Ok((c, l.accept(5000)?.0))) {
            Ok(both) => open.push(both),
            Err(e) => {
                log(&format!("server: connection {i}: {}", err::name(e)));
                return false;
            }
        }
    }
    let each = (rt::sysinfo().kernel_heap - before) / 1024 / 220;
    log(&format!("server: a socket takes {each} KiB"));
    let mut b = [0; 8];
    open.iter().enumerate().all(|(i, (c, s))| c.send(&[i as u8]) == Ok(1) && s.recv(&mut b) == Ok(1) && b[0] == i as u8)
}

/// As many clients at once as the longest queue has places, before the server takes any.
fn burst() -> bool {
    let before = rt::sysinfo().kernel_heap;
    let Ok(l) = TcpListener::listen(0, usize::MAX) else { return false };
    log(&format!("server: a listener with {} places takes {} KiB", sock::MAX_BACKLOG, (rt::sysinfo().kernel_heap - before) / 1024));
    let clients: Vec<_> = (0..sock::MAX_BACKLOG).map(|_| TcpStream::connect(ME, l.port())).collect();
    let taken = clients.iter().filter(|_| l.accept(2000).is_ok()).count();
    clients.iter().all(|c| c.is_ok()) && taken == sock::MAX_BACKLOG
}

/// Clients that go away before they are accepted do not use up the queue. The kernel lets a closed
/// connection linger for 5 seconds, and then breaks it.
fn places() -> bool {
    let Ok(l) = TcpListener::listen(0, 2) else { return false };
    let gone = (0..2).all(|_| TcpStream::connect(ME, l.port()).is_ok());
    time::sleep_ms(6500);
    let Ok(c) = TcpStream::connect(ME, l.port()) else { return false };
    let mut b = [0; 4];
    gone && c.send(b"here") == Ok(4) && l.accept(2000).is_ok_and(|(s, _)| s.recv(&mut b) == Ok(4) && &b == b"here")
}

/// A client that finds the queue full is not refused: it asks again, and gets in when there is room.
fn full() -> bool {
    let Ok(l) = TcpListener::listen(0, 2) else { return false };
    let port = l.port();
    let before: Vec<_> = (0..2).filter_map(|_| TcpStream::connect(ME, port).ok()).collect();
    let taker = rt::thread::spawn(move || {
        time::sleep_ms(1500);
        let all: Vec<_> = (0..3).map(|_| l.accept(8000)).collect();
        // Until the client has looked at its connection.
        time::sleep_ms(500);
        drop(all);
    });
    let began = time::uptime_ms();
    let late = TcpStream::connect(ME, port);
    log(&format!("server: a client of a full queue: {:?} after {} ms", late.as_ref().err().map(|e| err::name(*e)), time::uptime_ms() - began));
    before.len() == 2 && taker.is_ok() && late.is_ok() && time::uptime_ms() - began >= 1000
}

/// A client that is slow to read gets all that was sent before the server closed.
fn rest() -> bool {
    const SENT: usize = 88 << 10;
    let Ok(l) = TcpListener::listen(0, 2) else { return false };
    let Ok(c) = TcpStream::connect(ME, l.port()) else { return false };
    let Ok((s, _)) = l.accept(2000) else { return false };
    let (piece, mut sent) = ([7; 4096], 0);
    while sent < SENT {
        match s.send(&piece) {
            Ok(n) if n > 0 => sent += n,
            _ => return false,
        }
    }
    drop(s);
    time::sleep_ms(7000);
    let (mut b, mut got) = ([0; 4096], 0);
    while let Ok(n) = c.recv(&mut b) {
        if n == 0 {
            break;
        }
        got += n;
    }
    log(&format!("server: a slow client got {got} of {sent} bytes"));
    got == sent
}

/// The web server answers a client that comes when its places have just been taken.
fn web() -> bool {
    const PORT: u16 = 8099;
    let Ok((r, w)) = proc::pipe(0) else { return false };
    // It listens and then says so. With no room for that it stands still, and finds all clients at once.
    let room = |w: usize| fs::poll(&mut [PollFd { fd: w as i32, events: poll::OUT, revents: 0 }], Some(0)) == Ok(1);
    while room(w) {
        if fs::write_fd(w, &[b' '; 1024]).is_err() {
            return false;
        }
    }
    let Ok(pid) = proc::spawn_ex("/sys/apps/httpd", &["-p", "8099", "-c", "2", "/sys/apps"], "/", [-1, w as i32, -1]) else { return false };
    let mut all: Vec<_> = (0..50)
        .filter_map(|_| {
            time::sleep_ms(100);
            TcpStream::connect(ME, PORT).ok()
        })
        .take(3)
        .collect();
    let mut b = [0; 16];
    let answer = all.pop().ok_or(-err::ECONNREFUSED).and_then(|c| {
        c.send(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")?;
        fs::read_fd(r, &mut [0; 32 << 10])?;
        c.recv(&mut b)
    });
    log(&format!("server: the web server gave the third of {} clients {answer:?} bytes", all.len() + 1));
    let _ = proc::kill(pid);
    let _ = proc::wait(pid);
    fs::close_fd(r);
    fs::close_fd(w);
    all.len() == 2 && b.starts_with(b"HTTP/1.1 ")
}

/// Listeners without end are refused at some point, and the system goes on.
fn memory() -> bool {
    let mut all = Vec::new();
    let refused = loop {
        match TcpListener::listen(0, usize::MAX) {
            Ok(l) => all.push(l),
            Err(e) => break e,
        }
        if all.len() > 200 {
            return false;
        }
    };
    let left = rt::sysinfo().free_mem;
    log(&format!("server: {} such listeners, then {}; {} MiB are free", all.len(), err::name(refused), left >> 20));
    drop(all);
    let file = fs::write("/tmp/.server", b"on").is_ok() && fs::remove("/tmp/.server").is_ok();
    (refused == -err::ENOMEM || refused == -err::EMFILE) && left > 16 << 20 && file && TcpListener::listen(0, 4).is_ok()
}
