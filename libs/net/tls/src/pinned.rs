//! TLS between two machines that know each other by their keys, without certificates of anybody
//! else: TLS 1.3 with raw public keys (RFC 7250) on both sides, Ed25519.
//!
//! [`Link`] holds one connection and no socket: bytes from the other side go in with
//! [`Link::receive`], bytes for it are in [`Link::outgoing`]. So both directions can go on at the
//! same time, and it can be tried without a network.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use ed25519_dalek::Signer as _;
use pki_types::{CertificateDer, IpAddr, Ipv4Addr, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{AlwaysResolvesClientRawPublicKeys, Resumption, UnbufferedClientConnection};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, verify_tls13_signature_with_raw_key};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{AlwaysResolvesServerRawPublicKeys, UnbufferedServerConnection};
use rustls::sign::{CertifiedKey, Signer, SigningKey};
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, PeerIncompatible, ServerConfig, SignatureAlgorithm, SignatureScheme};

use crate::Error;
use crate::provider::{self, RandomFn};

/// An Ed25519 public key.
pub type PublicKey = [u8; 32];

/// The public key that belongs to a private one.
pub fn public_key(secret: &[u8; 32]) -> PublicKey {
    ed25519_dalek::SigningKey::from_bytes(secret).verifying_key().to_bytes()
}

/// What stands before the key in the form that is sent (SubjectPublicKeyInfo, RFC 8410).
const SPKI: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];
/// More that is not understood yet is never kept: a record has 16 KiB, and the messages of this
/// handshake are far smaller.
const MOST_WAITING: usize = 64 * 1024;

fn key_of(spki: &[u8]) -> Option<PublicKey> {
    spki.strip_prefix(&SPKI)?.try_into().ok()
}

/// The key of this machine.
struct Own {
    key: ed25519_dalek::SigningKey,
    spki: [u8; 44],
}

impl core::fmt::Debug for Own {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Own")
    }
}

impl SigningKey for Own {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        offered.contains(&SignatureScheme::ED25519).then(|| Box::new(Signs(self.key.clone())) as _)
    }
    fn public_key(&self) -> Option<SubjectPublicKeyInfoDer<'_>> {
        Some(SubjectPublicKeyInfoDer::from(&self.spki[..]))
    }
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ED25519
    }
}

struct Signs(ed25519_dalek::SigningKey);

impl core::fmt::Debug for Signs {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Signs")
    }
}

impl Signer for Signs {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        Ok(self.0.sign(message).to_bytes().to_vec())
    }
    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::ED25519
    }
}

/// Checks that the other side has the private key of the public key that it shows, and that this is
/// the one that is wanted, if one is.
#[derive(Debug)]
struct Check {
    wanted: Option<PublicKey>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl Check {
    fn key(&self, shown: &CertificateDer<'_>) -> Result<(), rustls::Error> {
        let key = key_of(shown).ok_or(CertificateError::BadEncoding)?;
        if self.wanted.is_some_and(|w| w != key) {
            return Err(CertificateError::ApplicationVerificationFailure.into());
        }
        Ok(())
    }

    fn signature(&self, message: &[u8], shown: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature_with_raw_key(message, &SubjectPublicKeyInfoDer::from(shown.as_ref()), dss, &self.algorithms)
    }
}

/// Never asked for: only TLS 1.3 is offered.
const NO_TLS12: rustls::Error = rustls::Error::PeerIncompatible(PeerIncompatible::Tls12NotOfferedOrEnabled);

impl ServerCertVerifier for Check {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.key(end_entity).map(|()| ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(NO_TLS12)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Check {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, end_entity: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, rustls::Error> {
        self.key(end_entity).map(|()| ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(NO_TLS12)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// Keys do not expire, so it does not matter whether the clock is set.
#[derive(Debug)]
struct NoTime;

impl rustls::time_provider::TimeProvider for NoTime {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::since_unix_epoch(core::time::Duration::ZERO))
    }
}

/// Makes connections with the key of this machine. Build it once per process.
pub struct Pinned {
    provider: Arc<CryptoProvider>,
    own: Arc<CertifiedKey>,
    public: PublicKey,
    protocol: &'static [u8],
    server: Arc<ServerConfig>,
}

impl Pinned {
    /// `secret` is the private key: 32 random bytes that nobody else knows. Both sides must name
    /// the same `protocol` (ALPN).
    pub fn new(random: RandomFn, secret: &[u8; 32], protocol: &'static [u8]) -> Result<Pinned, Error> {
        let key = ed25519_dalek::SigningKey::from_bytes(secret);
        let public = key.verifying_key().to_bytes();
        let mut spki = [0; 44];
        spki[..12].copy_from_slice(&SPKI);
        spki[12..].copy_from_slice(&public);
        let own = Arc::new(CertifiedKey::new(vec![CertificateDer::from(spki.to_vec())], Arc::new(Own { key, spki })));
        let provider = Arc::new(provider::provider(random));
        let check = Check { wanted: None, algorithms: provider.signature_verification_algorithms };
        let mut server = ServerConfig::builder_with_details(provider.clone(), Arc::new(NoTime))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(Error::Tls)?
            .with_client_cert_verifier(Arc::new(check))
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(own.clone())));
        server.alpn_protocols = vec![protocol.to_vec()];
        server.send_tls13_tickets = 0;
        Ok(Pinned { provider, own, public, protocol, server: Arc::new(server) })
    }

    pub fn public(&self) -> PublicKey {
        self.public
    }

    /// The side that connects. Only the machine with the key `wanted` is accepted. Without one it is
    /// the caller who has to look at [`Link::peer`].
    pub fn connect(&self, wanted: Option<PublicKey>) -> Result<Link, Error> {
        let check = Check { wanted, algorithms: self.provider.signature_verification_algorithms };
        let mut config = ClientConfig::builder_with_details(self.provider.clone(), Arc::new(NoTime))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(Error::Tls)?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(check))
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(self.own.clone())));
        config.alpn_protocols = vec![self.protocol.to_vec()];
        config.resumption = Resumption::disabled();
        // An address is not sent, unlike a name.
        let nobody = ServerName::IpAddress(IpAddr::V4(Ipv4Addr::from([0; 4])));
        let conn = UnbufferedClientConnection::new(Arc::new(config), nobody).map_err(Error::Tls)?;
        Link::begin(Side::Client(conn), self.protocol)
    }

    /// The side that was connected to. The other one has proved that it has the key that
    /// [`Link::peer`] tells; whether that key may do anything is for the caller to decide.
    pub fn accept(&self) -> Result<Link, Error> {
        let conn = UnbufferedServerConnection::new(self.server.clone()).map_err(Error::Tls)?;
        Link::begin(Side::Server(conn), self.protocol)
    }
}

enum Side {
    Client(UnbufferedClientConnection),
    Server(UnbufferedServerConnection),
}

macro_rules! on_side {
    ($side:expr, $c:ident => $what:expr) => {
        match $side {
            Side::Client($c) => $what,
            Side::Server($c) => $what,
        }
    };
}

/// One connection.
pub struct Link {
    side: Side,
    protocol: &'static [u8],
    /// From the other side, not understood yet.
    waiting: Vec<u8>,
    out: Queue,
    plain: Queue,
    ready: bool,
    closed: bool,
}

/// Bytes that are added at the end and taken from the front.
#[derive(Default)]
struct Queue {
    bytes: Vec<u8>,
    from: usize,
}

impl Queue {
    fn rest(&self) -> &[u8] {
        &self.bytes[self.from..]
    }
    fn take(&mut self, n: usize) {
        self.from += n.min(self.bytes.len() - self.from);
        if self.from == self.bytes.len() {
            self.bytes.clear();
            self.from = 0;
        }
    }
    /// Lets `f` write at the end; it says how much room it needs if there is too little.
    fn grow(&mut self, mut f: impl FnMut(&mut [u8]) -> Result<Result<usize, usize>, Error>) -> Result<(), Error> {
        if self.from > 0 {
            self.bytes.drain(..self.from);
            self.from = 0;
        }
        let end = self.bytes.len();
        let mut room = 256;
        loop {
            self.bytes.resize(end + room, 0);
            match f(&mut self.bytes[end..]) {
                Ok(Ok(n)) => {
                    self.bytes.truncate(end + n);
                    return Ok(());
                }
                Ok(Err(need)) => room = need.max(room + 1),
                Err(e) => {
                    self.bytes.truncate(end);
                    return Err(e);
                }
            }
        }
    }
}

enum Step {
    Again,
    Wait,
    Ready,
    Closed,
}

fn step<D>(status: UnbufferedStatus<'_, '_, D>, out: &mut Queue, plain: &mut Queue) -> (usize, Result<Step, Error>) {
    let go = |state: ConnectionState<'_, '_, D>| {
        Ok(match state {
            ConnectionState::EncodeTlsData(mut e) => {
                out.grow(|room| match e.encode(room) {
                    Ok(n) => Ok(Ok(n)),
                    Err(EncodeError::InsufficientSize(s)) => Ok(Err(s.required_size)),
                    Err(EncodeError::AlreadyEncoded) => Ok(Ok(0)),
                })?;
                Step::Again
            }
            // It is in the queue, whose order is kept.
            ConnectionState::TransmitTlsData(t) => {
                t.done();
                Step::Again
            }
            ConnectionState::ReadTraffic(mut r) => {
                while let Some(record) = r.next_record() {
                    plain.bytes.extend_from_slice(record.map_err(Error::Tls)?.payload);
                }
                Step::Again
            }
            ConnectionState::WriteTraffic(_) => Step::Ready,
            ConnectionState::PeerClosed | ConnectionState::Closed => Step::Closed,
            _ => Step::Wait,
        })
    };
    (status.discard, status.state.map_err(Error::Tls).and_then(go))
}

impl Link {
    fn begin(side: Side, protocol: &'static [u8]) -> Result<Link, Error> {
        let mut l = Link { side, protocol, waiting: Vec::new(), out: Queue::default(), plain: Queue::default(), ready: false, closed: false };
        l.run()?;
        Ok(l)
    }

    fn step(&mut self) -> Result<Step, Error> {
        let (discard, next) = on_side!(&mut self.side, c => step(c.process_tls_records(&mut self.waiting), &mut self.out, &mut self.plain));
        self.waiting.drain(..discard.min(self.waiting.len()));
        next
    }

    fn run(&mut self) -> Result<(), Error> {
        while !self.closed {
            match self.step() {
                Ok(Step::Again) => {}
                Ok(Step::Wait) => return Ok(()),
                Ok(Step::Ready) => {
                    if !self.ready && on_side!(&self.side, c => c.alpn_protocol()) != Some(self.protocol) {
                        return Err(Error::Tls(rustls::Error::NoApplicationProtocol));
                    }
                    self.ready = true;
                    return Ok(());
                }
                Ok(Step::Closed) => self.closed = true,
                Err(e) => {
                    self.closed = true;
                    // The other side is told why, as far as it goes.
                    for _ in 0..4 {
                        if !matches!(self.step(), Ok(Step::Again)) {
                            break;
                        }
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Takes bytes that came from the other side. After an error the connection is over, once
    /// [`Link::outgoing`] is sent.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.waiting.len() + bytes.len() > MOST_WAITING {
            self.closed = true;
            return Err(Error::Tls(rustls::Error::General("a message is too large".into())));
        }
        self.waiting.extend_from_slice(bytes);
        self.run()
    }

    /// Whether the handshake is done: the other side has proved its key.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// The other side has said that nothing more comes, or the connection failed.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The key of the other side, once the handshake is done.
    pub fn peer(&self) -> Option<PublicKey> {
        if !self.ready {
            return None;
        }
        key_of(on_side!(&self.side, c => c.peer_certificates())?.first()?)
    }

    /// What has to be sent to the other side.
    pub fn outgoing(&self) -> &[u8] {
        self.out.rest()
    }

    pub fn sent(&mut self, n: usize) {
        self.out.take(n);
    }

    /// What the other side has written.
    pub fn plain(&self) -> &[u8] {
        self.plain.rest()
    }

    pub fn taken(&mut self, n: usize) {
        self.plain.take(n);
    }

    /// Encrypts `data` for the other side.
    pub fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        data.chunks(16 * 1024).try_for_each(|piece| self.seal(Some(piece)))
    }

    /// Tells the other side that nothing more comes.
    pub fn close(&mut self) {
        let _ = self.seal(None);
    }

    fn seal(&mut self, data: Option<&[u8]>) -> Result<(), Error> {
        if !self.ready || self.closed {
            return Err(Error::Closed);
        }
        on_side!(&mut self.side, c => seal(c.process_tls_records(&mut self.waiting), data, &mut self.out))
    }
}

/// Encrypts `data`, or the end of all data.
fn seal<D>(status: UnbufferedStatus<'_, '_, D>, data: Option<&[u8]>, out: &mut Queue) -> Result<(), Error> {
    // Everything that had arrived was worked through before, so this is the only state there is.
    let Ok(ConnectionState::WriteTraffic(mut w)) = status.state else { return Err(Error::Closed) };
    out.grow(|room| {
        let done = match data {
            Some(d) => w.encrypt(d, room),
            None => w.queue_close_notify(room),
        };
        match done {
            Ok(n) => Ok(Ok(n)),
            Err(EncryptError::InsufficientSize(s)) => Ok(Err(s.required_size)),
            Err(_) => Err(Error::Tls(rustls::Error::EncryptError)),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU64, Ordering};

    const PROTOCOL: &[u8] = b"test/1";

    /// Different bytes each time, and no secret: for tests only.
    fn random(out: &mut [u8]) {
        static N: AtomicU64 = AtomicU64::new(1);
        for part in out.chunks_mut(8) {
            let v = N.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            part.copy_from_slice(&v.to_le_bytes()[..part.len()]);
        }
    }

    fn machine(seed: u8) -> Pinned {
        Pinned::new(random, &[seed; 32], PROTOCOL).unwrap()
    }

    /// Carries bytes between both in small pieces, until nothing is left or one fails.
    fn carry(a: &mut Link, b: &mut Link) -> Result<(), Error> {
        while !a.outgoing().is_empty() || !b.outgoing().is_empty() {
            pass(a, b)?;
            pass(b, a)?;
        }
        Ok(())
    }

    fn pass(from: &mut Link, to: &mut Link) -> Result<(), Error> {
        let n = from.outgoing().len().min(700);
        let piece = from.outgoing()[..n].to_vec();
        from.sent(n);
        if n == 0 { Ok(()) } else { to.receive(&piece) }
    }

    fn linked(a: &Pinned, b: &Pinned) -> (Link, Link) {
        let (mut x, mut y) = (a.connect(Some(b.public())).unwrap(), b.accept().unwrap());
        carry(&mut x, &mut y).unwrap();
        (x, y)
    }

    #[test]
    fn both_sides_know_each_other() {
        let (a, b) = (machine(1), machine(2));
        assert_ne!(a.public(), b.public());
        let (x, y) = linked(&a, &b);
        assert!(x.is_ready() && y.is_ready());
        assert_eq!((x.peer(), y.peer()), (Some(b.public()), Some(a.public())));
    }

    #[test]
    fn data_goes_both_ways_at_once() {
        let (mut x, mut y) = linked(&machine(1), &machine(2));
        let (up, down): (Vec<u8>, Vec<u8>) = ((0..100_000u32).map(|i| i as u8).collect(), vec![7; 50_000]);
        x.write(&up).unwrap();
        y.write(&down).unwrap();
        // What is on the way cannot be read.
        assert!(!y.outgoing().windows(100).any(|w| w == &down[..100]));
        carry(&mut x, &mut y).unwrap();
        assert!(y.plain() == up && x.plain() == down);
        y.taken(99_000);
        assert_eq!(y.plain(), &up[99_000..]);
        x.close();
        carry(&mut x, &mut y).unwrap();
        assert!(y.is_closed() && y.plain().len() == 1000 && y.write(b"x").is_err());
    }

    #[test]
    fn another_key_than_the_wanted_one_is_refused() {
        let (a, b, c) = (machine(1), machine(2), machine(3));
        let (mut x, mut y) = (a.connect(Some(c.public())).unwrap(), b.accept().unwrap());
        assert!(carry(&mut x, &mut y).is_err());
        assert!(!x.is_ready() && x.peer().is_none() && x.write(b"secret").is_err());
        // The other side hears of it.
        while !x.outgoing().is_empty() {
            let _ = pass(&mut x, &mut y);
        }
        assert!(!y.is_ready() && y.is_closed());
        // Without a wanted key the caller sees whom it has.
        let (mut x, mut y) = (a.connect(None).unwrap(), b.accept().unwrap());
        carry(&mut x, &mut y).unwrap();
        assert_eq!(x.peer(), Some(b.public()));
    }

    #[test]
    fn who_changes_a_byte_ends_the_connection() {
        let (a, b) = (machine(1), machine(2));
        let (mut x, mut y) = linked(&a, &b);
        x.write(b"hello").unwrap();
        let mut bytes = x.outgoing().to_vec();
        bytes[8] ^= 1;
        assert!(y.receive(&bytes).is_err() && y.is_closed() && y.plain().is_empty());
    }

    #[test]
    fn noise_takes_no_memory() {
        let b = machine(2);
        for noise in [&[0u8; 100][..], &[0xff; 70_000], b"GET / HTTP/1.1\r\n\r\n", &[22, 3, 1, 0x40, 0, 1, 0, 0xff, 0xff]] {
            let mut y = b.accept().unwrap();
            for _ in 0..100 {
                if y.receive(noise).is_err() {
                    break;
                }
            }
            assert!(!y.is_ready() && y.waiting.len() <= MOST_WAITING);
        }
        // Every beginning of a true handshake, and then nothing.
        let hello = machine(1).connect(None).unwrap().outgoing().to_vec();
        for n in 0..hello.len() {
            let mut y = b.accept().unwrap();
            y.receive(&hello[..n]).unwrap();
            assert!(!y.is_ready());
        }
    }

    #[test]
    fn another_protocol_is_refused() {
        let (a, b) = (Pinned::new(random, &[1; 32], b"other/1").unwrap(), machine(2));
        let (mut x, mut y) = (a.connect(None).unwrap(), b.accept().unwrap());
        assert!(carry(&mut x, &mut y).is_err() && !y.is_ready());
    }
}
