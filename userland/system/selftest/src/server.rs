//! `selftest server`: what a server may count on, measured (`tests/cases/server-limits.test`). Not a
//! part of the self-test at boot, because it takes some seconds and an eighth of the memory.

use alloc::format;
use alloc::vec::Vec;

use rt::abi::{err, sock};
use rt::net::{TcpListener, TcpStream};
use rt::{fs, log, time};

const ME: [u8; 4] = [127, 0, 0, 1];

pub fn main() -> i32 {
    let mut failed = 0;
    for (name, ok) in [("connections", connections()), ("burst", burst()), ("places", places()), ("memory", memory())] {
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
