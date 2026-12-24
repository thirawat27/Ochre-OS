//! Host-side check of the TLS client (runs on the host with std):
//!
//!     cargo run -p tls --example fetch -- <host> <port> <path> [extra-ca.pem] [1.2|1.3] [cert.pem key.pem]
//!
//! Connects twice. Prints the negotiated version and cipher suite, whether the second connection
//! went on with the session of the first, and the response, or the error the browser would show.
//! `-` leaves out an argument.

use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::ops::DerefMut;
use std::sync::{Arc, Mutex};

use tls::rustls::lock::{Lock, MakeMutex, Poisoned};

struct Tcp(TcpStream);

impl tls::Transport for Tcp {
    fn send(&mut self, data: &[u8]) -> Result<usize, isize> {
        self.0.write(data).map_err(|_| -5)
    }
    fn recv(&mut self, buf: &mut [u8]) -> Result<usize, isize> {
        self.0.read(buf).map_err(|_| -5)
    }
}

struct Std<T>(Mutex<T>);

impl<T> fmt::Debug for Std<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Std")
    }
}

impl<T: Send> Lock<T> for Std<T> {
    fn lock(&self) -> Result<Box<dyn DerefMut<Target = T> + '_>, Poisoned> {
        self.0.lock().map(|g| Box::new(g) as Box<dyn DerefMut<Target = T>>).map_err(|_| Poisoned)
    }
}

struct Locks;

impl MakeMutex for Locks {
    fn make_mutex<T: Send + 'static>(value: T) -> Arc<dyn Lock<T>> {
        Arc::new(Std(Mutex::new(value)))
    }
}

/// Good enough to try something on every host: the keys of a hash table come from the system's
/// random numbers.
fn random(buf: &mut [u8]) {
    for piece in buf.chunks_mut(8) {
        piece.copy_from_slice(&RandomState::new().hash_one(0u8).to_le_bytes()[..piece.len()]);
    }
}

fn now() -> Option<u64> {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        eprintln!("usage: fetch <host> <port> <path> [extra-ca.pem] [1.2|1.3] [cert.pem key.pem]");
        std::process::exit(2);
    }
    let mut trust = tls::Trust::mozilla();
    if let Some(ca) = a.get(4).filter(|s| !s.is_empty() && *s != "-") {
        let n = trust.add_pem(&std::fs::read(ca).expect("read CA file"));
        println!("added {n} CA certificate(s) from {ca}");
    }
    let versions: &[&'static tls::rustls::SupportedProtocolVersion] = match a.get(5).map(|s| s.as_str()) {
        Some("1.2") => &[&tls::rustls::version::TLS12],
        Some("1.3") => &[&tls::rustls::version::TLS13],
        _ => &[&tls::rustls::version::TLS13, &tls::rustls::version::TLS12],
    };
    let platform = tls::Platform { random, unix_time: now };
    let failed = |e: tls::Error| -> ! {
        println!("error: {e} [{:?}]", e.kind());
        std::process::exit(1);
    };
    let mut config = tls::client_config_versions::<Locks>(&platform, trust, versions).expect("config");
    if let [cert, key] = a.get(6..).unwrap_or_default() {
        let file = |f| std::fs::read(f).expect("read certificate or key");
        config = config.with_identity::<Locks>(&file(cert), &file(key)).unwrap_or_else(|e| failed(e));
    }
    for _ in 0..2 {
        let tcp = TcpStream::connect((a[1].as_str(), a[2].parse::<u16>().expect("port"))).expect("connect");
        let t0 = std::time::Instant::now();
        let mut s = tls::TlsStream::connect(&config, &a[1], Tcp(tcp)).unwrap_or_else(|e| failed(e));
        let info = s.info();
        println!("handshake: {} {}{} in {:?}", info.version, info.suite, if info.resumed { ", resumed" } else { "" }, t0.elapsed());
        let req = format!("GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", a[3], a[1]);
        s.write_all(req.as_bytes()).unwrap_or_else(|e| failed(e));
        let body = s.read_to_end(16 << 20).unwrap_or_else(|e| failed(e));
        s.close();
        println!("received {} bytes", body.len());
        println!("{}", String::from_utf8_lossy(&body[..body.len().min(600)]));
    }
}
