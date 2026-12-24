//! The client against a rustls server with the same provider, over real sockets.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::ops::DerefMut;
use std::sync::{Arc, Mutex, MutexGuard};

use pki_types::pem::PemObject;
use pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::lock::{Lock, MakeMutex, Poisoned};
use rustls::server::{ServerConfig, StoresServerSessions, UnbufferedServerConnection, WebPkiClientVerifier};
use rustls::unbuffered::{ConnectionState, EncodeError};
use rustls::{RootCertStore, SupportedProtocolVersion};
use tls::{Config, ErrorKind, Platform, TlsStream, Trust};

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Not random at all, but no number comes twice.
fn random(buf: &mut [u8]) {
    static STATE: Mutex<u64> = Mutex::new(1);
    let mut s = STATE.lock().unwrap();
    for b in buf {
        *s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        *b = (*s >> 56) as u8;
    }
}

/// 2026-01-04, when all certificates in `data` are valid.
const NOW: u64 = 1_767_484_800;
const PLATFORM: Platform = Platform { random, unix_time: || Some(NOW) };

struct Std<T>(Mutex<T>);

impl<T> fmt::Debug for Std<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Std")
    }
}

impl<T: Send> Lock<T> for Std<T> {
    fn lock(&self) -> Result<Box<dyn DerefMut<Target = T> + '_>, Poisoned> {
        let g: MutexGuard<'_, T> = self.0.lock().map_err(|_| Poisoned)?;
        Ok(Box::new(g))
    }
}

struct Locks;

impl MakeMutex for Locks {
    fn make_mutex<T: Send + 'static>(value: T) -> Arc<dyn Lock<T>> {
        Arc::new(Std(Mutex::new(value)))
    }
}

struct Tcp(TcpStream);

impl tls::Transport for Tcp {
    fn send(&mut self, data: &[u8]) -> Result<usize, isize> {
        self.0.write(data).map_err(|_| -5)
    }
    fn recv(&mut self, buf: &mut [u8]) -> Result<usize, isize> {
        self.0.read(buf).map_err(|_| -5)
    }
}

// ---- the server ----------------------------------------------------------------------

#[derive(Debug, Default)]
struct Sessions(Mutex<BTreeMap<Vec<u8>, Vec<u8>>>);

impl StoresServerSessions for Sessions {
    fn put(&self, key: Vec<u8>, value: Vec<u8>) -> bool {
        self.0.lock().unwrap().insert(key, value);
        true
    }
    fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn take(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.0.lock().unwrap().remove(key)
    }
    fn can_cache(&self) -> bool {
        true
    }
}

#[derive(Debug)]
struct Clock;

impl rustls::time_provider::TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::since_unix_epoch(std::time::Duration::from_secs(NOW)))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Nothing,
    /// For a certificate, if there is one.
    May,
    Must,
}

/// The certificates that a client showed, or why the connection failed.
type Shown = Result<Vec<Vec<u8>>, String>;

struct Server {
    port: u16,
    /// Of every connection.
    seen: Arc<Mutex<Vec<Shown>>>,
}

type Version = &'static SupportedProtocolVersion;
const BOTH: [Version; 2] = [&rustls::version::TLS13, &rustls::version::TLS12];

fn server(cert: &str, version: Version, ask: Ask) -> Server {
    let provider = Arc::new(tls::provider::provider(random));
    let builder = ServerConfig::builder_with_details(provider.clone(), Arc::new(Clock)).with_protocol_versions(&[version]).unwrap();
    let builder = if ask == Ask::Nothing {
        builder.with_no_client_auth()
    } else {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_slice(&data("ca.pem")).unwrap()).unwrap();
        let v = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider);
        builder.with_client_cert_verifier(if ask == Ask::May { v.allow_unauthenticated() } else { v }.build().unwrap())
    };
    let chain = vec![CertificateDer::from_pem_slice(&data(cert)).unwrap()];
    let mut config = builder.with_single_cert(chain, PrivateKeyDer::from_pem_slice(&data("server.key")).unwrap()).unwrap();
    config.session_storage = Arc::new(Sessions::default());
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let tell = seen.clone();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let r = serve(config.clone(), s.unwrap());
            tell.lock().unwrap().push(r);
        }
    });
    Server { port, seen }
}

/// Sends back what comes, up to the end of the connection.
fn serve(config: Arc<ServerConfig>, mut io: TcpStream) -> Shown {
    let mut conn = UnbufferedServerConnection::new(config).unwrap();
    let (mut incoming, mut outgoing, mut echo) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let status = conn.process_tls_records(&mut incoming);
        let (mut read, mut end, mut failed) = (false, false, None);
        match status.state {
            Ok(ConnectionState::EncodeTlsData(mut e)) => {
                let mut buf = vec![0; 32 * 1024];
                match e.encode(&mut buf) {
                    Ok(n) => outgoing.extend_from_slice(&buf[..n]),
                    Err(EncodeError::AlreadyEncoded) => {}
                    Err(e) => panic!("{e}"),
                }
            }
            Ok(ConnectionState::TransmitTlsData(t)) => {
                let _ = io.write_all(&outgoing);
                outgoing.clear();
                t.done();
            }
            Ok(ConnectionState::ReadTraffic(mut r)) => {
                while let Some(rec) = r.next_record() {
                    echo.extend_from_slice(rec.unwrap().payload);
                }
            }
            Ok(ConnectionState::WriteTraffic(mut w)) => {
                read = echo.is_empty();
                if !read {
                    let mut buf = vec![0; echo.len() + 1024];
                    let n = w.encrypt(&echo, &mut buf).unwrap();
                    let _ = io.write_all(&buf[..n]);
                    echo.clear();
                }
            }
            Ok(ConnectionState::BlockedHandshake) => read = true,
            Ok(_) => end = true,
            // The alert is the next thing to send.
            Err(e) => failed = Some(e.to_string()),
        }
        let discard = status.discard;
        incoming.drain(..discard);
        if let Some(why) = failed {
            if let Ok(ConnectionState::EncodeTlsData(mut e)) = conn.process_tls_records(&mut incoming).state {
                let mut buf = vec![0; 1024];
                let n = e.encode(&mut buf).unwrap();
                let _ = io.write_all(&buf[..n]);
            }
            return Err(why);
        }
        if read {
            let mut buf = [0; 4096];
            let n = io.read(&mut buf).unwrap_or(0);
            incoming.extend_from_slice(&buf[..n]);
            end = n == 0;
        }
        if end {
            return Ok(conn.peer_certificates().unwrap_or_default().iter().map(|c| c.to_vec()).collect());
        }
    }
}

// ---- the client ----------------------------------------------------------------------

fn trust() -> Trust {
    let mut t = Trust::empty();
    assert_eq!(t.add_pem(&data("ca.pem")), 1);
    t
}

fn config(trust: Trust) -> Config {
    tls::client_config::<Locks>(&PLATFORM, trust).unwrap()
}

impl Server {
    fn connect(&self, config: &Config, host: &str) -> Result<TlsStream<Tcp>, tls::Error> {
        let mut s = TlsStream::connect(config, host, Tcp(TcpStream::connect(("127.0.0.1", self.port)).unwrap()))?;
        // The answer also brings the tickets of TLS 1.3, and its alerts about certificates.
        s.write_all(b"hello")?;
        let mut buf = [0; 16];
        match s.read(&mut buf)? {
            0 => return Err(tls::Error::Closed),
            n => assert_eq!(&buf[..n], b"hello"),
        }
        Ok(s)
    }

    /// Whether a connection goes on with an earlier one.
    fn resumes(&self, config: &Config, host: &str) -> bool {
        let mut s = self.connect(config, host).unwrap();
        let r = s.info().resumed;
        assert_eq!(s.peer_certificates().len(), 1);
        s.close();
        r
    }

    /// What the last of `n` connections showed.
    fn shown(&self, n: usize) -> Shown {
        for _ in 0..500 {
            if let Some(r) = self.seen.lock().unwrap().get(n - 1) {
                return r.clone();
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("connection {n} does not end");
    }
}

#[test]
fn the_second_connection_resumes() {
    for version in BOTH {
        let (s, c) = (server("server.pem", version, Ask::Nothing), config(trust()));
        assert!(!s.resumes(&c, "a.test"), "{version:?}");
        for _ in 0..5 {
            assert!(s.resumes(&c, "a.test"), "{version:?}");
        }
        // A clone is the same client, and another client knows nothing.
        assert!(s.resumes(&c.clone(), "a.test"));
        assert!(!s.resumes(&config(trust()), "a.test"));
    }
}

#[test]
fn sessions_stay_with_their_host() {
    for version in BOTH {
        // The certificate is good for both names, and it is even the same server.
        let (s, c) = (server("server.pem", version, Ask::Nothing), config(trust()));
        assert!(!s.resumes(&c, "a.test"));
        assert!(!s.resumes(&c, "b.test"), "{version:?}");
        assert!(s.resumes(&c, "a.test"));
        assert!(s.resumes(&c, "b.test"));
        assert_eq!(s.connect(&c, "c.test").err().unwrap().kind(), ErrorKind::CertNameMismatch);
    }
}

#[test]
fn a_server_that_forgot_the_session_starts_anew() {
    for version in BOTH {
        let (s, other, c) = (server("server.pem", version, Ask::Nothing), server("server.pem", version, Ask::Nothing), config(trust()));
        assert!(!s.resumes(&c, "a.test"));
        assert!(!other.resumes(&c, "a.test"));
    }
}

#[test]
fn client_certificates() {
    for version in BOTH {
        let s = server("server.pem", version, Ask::Must);
        let plain = config(trust());
        for (i, name) in ["p256", "p384", "p256-pkcs8", "p384-pkcs8", "ed25519", "rsa", "rsa-pkcs8"].into_iter().enumerate() {
            let (cert, key) = (data(&format!("{name}.pem")), data(&format!("{name}.key")));
            let c = plain.with_identity::<Locks>(&cert, &key).unwrap();
            s.connect(&c, "a.test").unwrap_or_else(|e| panic!("{name} {version:?}: {e}")).close();
            assert_eq!(s.shown(i + 1).unwrap(), [CertificateDer::from_pem_slice(&cert).unwrap().to_vec()], "{name}");
        }
    }
}

#[test]
fn a_certificate_is_shown_only_by_who_has_it() {
    for version in BOTH {
        let s = server("server.pem", version, Ask::May);
        let plain = config(trust());
        let named = plain.with_identity::<Locks>(&data("p256.pem"), &data("p256.key")).unwrap();
        assert!(!s.resumes(&named, "a.test"));
        assert_eq!(s.shown(1).unwrap().len(), 1);
        // Neither the certificate nor the session, which would stand for it.
        assert!(!s.resumes(&plain, "a.test"));
        assert_eq!(s.shown(2).unwrap().len(), 0);
        assert!(s.resumes(&named, "a.test"));
        assert_eq!(s.shown(3).unwrap().len(), 1);

        let s = server("server.pem", version, Ask::Must);
        let e = s.connect(&plain, "a.test").err().unwrap();
        assert_eq!(e.kind(), ErrorKind::IdentityWanted, "{version:?}: {e}");
        assert!(s.shown(1).is_err());
        // Nobody asked.
        let s = server("server.pem", version, Ask::Nothing);
        s.connect(&named, "a.test").unwrap().close();
        assert_eq!(s.shown(1).unwrap().len(), 0);
    }
}

#[test]
fn unusable_certificates_and_keys() {
    let c = config(trust());
    let why = |cert: &[u8], key: &[u8]| match c.with_identity::<Locks>(cert, key).err() {
        Some(tls::Error::Identity(why)) => why,
        _ => panic!("no error"),
    };
    let (cert, key) = (data("p256.pem"), data("p256.key"));
    assert_eq!(why(b"", &key), "there is no certificate in the file");
    assert_eq!(why(&key, &key), "there is no certificate in the file");
    assert_eq!(why(&cert, b"x"), "there is no private key in the file");
    assert_eq!(why(&cert, &cert), "there is no private key in the file");
    assert_eq!(why(&cert, &data("locked.key")), "the private key has a password");
    assert_eq!(why(&cert, &data("locked-old.key")), "the private key has a password");
    assert_eq!(why(&cert, &data("p384.key")), "the private key belongs to another certificate");
    assert_eq!(why(&cert, &data("rsa.key")), "the private key belongs to another certificate");
    assert_eq!(why(&data("rsa-small.pem"), &data("rsa-small.key")), "a private key of this kind is not known");
    let half = cert.len() / 2;
    assert!(["the certificate file is damaged", "there is no certificate in the file"].contains(&why(&cert[..half], &key)));
    let empty = b"-----BEGIN CERTIFICATE-----\nMAA=\n-----END CERTIFICATE-----\n";
    assert_eq!(why(empty, &key), "the certificate is damaged");
}

#[test]
fn listed_certificates_are_refused() {
    let with = |file: &str| {
        let mut t = trust();
        t.add_crl(&data(file));
        config(t)
    };
    for version in BOTH {
        let s = server("server.pem", version, Ask::Nothing);
        for file in ["revoked.crl", "revoked.crl.pem", "old-revoked.crl"] {
            let e = s.connect(&with(file), "a.test").err().unwrap();
            assert_eq!(e.kind(), ErrorKind::CertRevoked, "{file}: {e}");
            assert!(e.kind().is_certificate());
        }
        // The last is no list, and must not stop everything.
        for file in ["good.crl", "old.crl", "ca.pem"] {
            s.connect(&with(file), "a.test").unwrap_or_else(|e| panic!("{file}: {e}"));
        }
    }
}

#[test]
fn asking_the_authority() {
    let c = config(trust());
    let chain = |s: &str| vec![CertificateDer::from_pem_slice(&data(s)).unwrap()];
    let ask = |cert: &str, answer: Option<&str>| {
        let mut asked = Vec::new();
        let r = c.check_revocation("a.test", &chain(cert), &mut |url| {
            asked.push(url.to_string());
            answer.map(data)
        });
        (r.err().map(|e| e.kind()), asked.join(" "))
    };
    let unknown = Some(ErrorKind::RevocationUnknown);
    let url = "http://crl.test/list.crl".to_string();
    assert_eq!(ask("listed.pem", Some("good.crl")), (None, url.clone()));
    assert_eq!(ask("listed.pem", Some("revoked.crl")), (Some(ErrorKind::CertRevoked), url.clone()));
    // No answer, an old one, one that somebody else signed, and nonsense.
    for answer in [None, Some("old.crl"), Some("forged.crl"), Some("ca.pem")] {
        assert_eq!(ask("listed.pem", answer), (unknown, url.clone()), "{answer:?}");
    }
    // Without the address of a list only short lives pass.
    assert_eq!(ask("server.pem", Some("good.crl")), (unknown, String::new()));
    assert_eq!(ask("short.pem", None), (None, String::new()));
    assert_eq!(c.check_revocation("a.test", &[], &mut |_| None).unwrap_err().kind(), ErrorKind::RevocationUnknown);
}
