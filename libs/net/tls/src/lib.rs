//! TLS 1.2 / 1.3 client for Ochre applications.
//!
//! [rustls](https://github.com/rustls/rustls) does the protocol; [`provider`] supplies the
//! cryptography from pure-Rust RustCrypto crates, so this builds for every app target
//! (the prebuilt cores of both architectures) without C code or an OS.
//!
//! Certificates are always verified: the chain must lead to a trusted root (Mozilla's set from
//! `webpki-roots`, plus any certificates the user adds, see [`Trust::add_pem`]), the leaf must
//! be valid for the host name (or IP address) and the current time must lie inside every
//! certificate's validity period. There is no switch to turn this off.
//!
//! A certificate that a list of revoked certificates names is refused, for the lists that the user
//! added ([`Trust::add_crl`]). [`Config::check_revocation`] asks the certificate authority itself.
//!
//! Sessions are kept in memory, so that the next connection to the same host needs no certificates
//! and less arithmetic ([`SESSIONS`]).
//!
//! The crate is OS-independent: the caller supplies a [`Platform`] (random bytes and the wall
//! clock) and a [`Transport`] (a connected byte stream). `rt::net` wires these to the Ochre
//! kernel.
//!
//! ```ignore
//! let config = tls::client_config::<Lock>(&platform, tls::Trust::mozilla())?;
//! let mut s = tls::TlsStream::connect(&config, "example.com", tcp)?;
//! s.write_all(b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n")?;
//! let n = s.read(&mut buf)?;
//! ```
//!
//! [`pinned`] is for two machines that know each other's key, without certificates.
#![no_std]

extern crate alloc;

mod keys;
pub mod pinned;
pub mod provider;
mod revocation;
mod stream;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;

pub use rustls;
pub use stream::{SessionInfo, TlsStream, Transport};

use pki_types::pem::PemObject;
use pki_types::{CertificateDer, CertificateRevocationListDer, PrivateKeyDer, UnixTime};
use rustls::client::{ClientSessionMemoryCache, Resumption, WebPkiServerVerifier};
use rustls::lock::MakeMutex;
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls::{CertificateError, ClientConfig, RootCertStore};

/// What the TLS client needs from the operating system.
#[derive(Clone, Copy)]
pub struct Platform {
    /// Fill the buffer with cryptographically secure random bytes.
    pub random: provider::RandomFn,
    /// Seconds since the Unix epoch (UTC), or `None` if the clock is not set.
    pub unix_time: fn() -> Option<u64>,
}

#[derive(Debug)]
struct Clock(fn() -> Option<u64>);

impl rustls::time_provider::TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        (self.0)().map(|s| UnixTime::since_unix_epoch(core::time::Duration::from_secs(s)))
    }
}

/// The set of trusted root certificates, and lists of certificates that are no longer to be trusted.
pub struct Trust {
    store: RootCertStore,
    crls: Vec<CertificateRevocationListDer<'static>>,
}

impl Trust {
    /// Mozilla's root store (as shipped by the `webpki-roots` crate).
    pub fn mozilla() -> Trust {
        Trust { store: RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }, crls: Vec::new() }
    }

    /// An empty store (for tests).
    pub fn empty() -> Trust {
        Trust { store: RootCertStore::empty(), crls: Vec::new() }
    }

    /// Add every `-----BEGIN CERTIFICATE-----` block of a PEM file as a trusted root.
    /// Returns how many were added; malformed blocks are skipped.
    pub fn add_pem(&mut self, pem: &[u8]) -> usize {
        let mut n = 0;
        for der in CertificateDer::pem_slice_iter(pem).flatten() {
            if self.add_der(der.as_ref()) {
                n += 1;
            }
        }
        n
    }

    /// Add one DER-encoded certificate as a trusted root; false if it does not parse.
    pub fn add_der(&mut self, der: &[u8]) -> bool {
        self.store.add(CertificateDer::from(der.to_vec())).is_ok()
    }

    /// Add the revocation lists of a file: PEM, or DER as certificate authorities publish them.
    /// They count only if the authority that issued a certificate signed them. An old list still
    /// counts, and a certificate that no list is about passes.
    pub fn add_crl(&mut self, file: &[u8]) {
        let before = self.crls.len();
        self.crls.extend(CertificateRevocationListDer::pem_slice_iter(file).flatten());
        if self.crls.len() == before {
            self.crls.push(CertificateRevocationListDer::from(file.to_vec()));
        }
    }

    /// Number of trusted roots.
    pub fn len(&self) -> usize {
        self.store.len()
    }

    pub fn is_empty(&self) -> bool {
        self.store.is_empty()
    }
}

/// Sessions kept for the next connection: eight tickets for each of 32 hosts, of which the oldest
/// goes first.
pub const SESSIONS: usize = 256;

/// How to connect. Make it once and share it: it holds the crypto provider, the parsed roots and
/// the sessions. A clone shares the sessions, too.
#[derive(Clone)]
pub struct Config {
    client: Arc<ClientConfig>,
    roots: Arc<RootCertStore>,
}

/// Build a client configuration (TLS 1.3 and 1.2, certificate verification against `trust`).
/// `M` makes the lock around the sessions.
pub fn client_config<M: MakeMutex>(platform: &Platform, trust: Trust) -> Result<Config, Error> {
    client_config_versions::<M>(platform, trust, &[&rustls::version::TLS13, &rustls::version::TLS12])
}

/// Like [`client_config`] with an explicit list of protocol versions.
pub fn client_config_versions<M: MakeMutex>(
    platform: &Platform,
    trust: Trust,
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> Result<Config, Error> {
    let provider = Arc::new(provider::provider(platform.random));
    let clock = Arc::new(Clock(platform.unix_time));
    let roots = Arc::new(trust.store);
    let verifier = || WebPkiServerVerifier::builder_with_provider(roots.clone(), provider.clone());
    // One file that is no list must not stop every connection.
    let crls = trust.crls.into_iter().filter(|c| verifier().with_crls([c.clone()]).build().is_ok());
    let verifier = verifier().with_crls(crls).allow_unknown_revocation_status().build().map_err(|e| Error::Config(alloc::format!("{e}")))?;
    let mut client = ClientConfig::builder_with_details(provider, clock)
        .with_protocol_versions(versions)
        .map_err(Error::Tls)?
        .with_webpki_verifier(verifier)
        .with_no_client_auth();
    client.alpn_protocols = alloc::vec![b"http/1.1".to_vec()];
    client.resumption = sessions::<M>();
    Ok(Config { client: Arc::new(client), roots })
}

/// rustls keeps them by the name of the host, and drops those of another configuration.
fn sessions<M: MakeMutex>() -> Resumption {
    Resumption::store(Arc::new(ClientSessionMemoryCache::new::<M>(SESSIONS)))
}

impl Config {
    /// The same, but servers that ask who is there get this certificate. `chain` is a PEM file with
    /// the certificate and those between it and its authority, `key` one with the private key
    /// (PKCS #8, PKCS #1 or SEC 1, without a password).
    pub fn with_identity<M: MakeMutex>(&self, chain: &[u8], key: &[u8]) -> Result<Config, Error> {
        let chain: Vec<_> = CertificateDer::pem_slice_iter(chain).collect::<Result<_, _>>().map_err(|_| Error::Identity("the certificate file is damaged"))?;
        if chain.is_empty() {
            return Err(Error::Identity("there is no certificate in the file"));
        }
        if key.windows(9).any(|w| w == b"ENCRYPTED") {
            return Err(Error::Identity("the private key has a password"));
        }
        let key = PrivateKeyDer::from_pem_slice(key).map_err(|_| Error::Identity("there is no private key in the file"))?;
        let identity = CertifiedKey::from_der(chain, key, self.client.crypto_provider()).map_err(|e| {
            Error::Identity(match e {
                rustls::Error::InconsistentKeys(_) => "the private key belongs to another certificate",
                rustls::Error::InvalidCertificate(_) => "the certificate is damaged",
                _ => "a private key of this kind is not known",
            })
        })?;
        let mut client = ClientConfig::clone(&self.client);
        client.client_auth_cert_resolver = Arc::new(SingleCertAndKey::from(identity));
        client.resumption = sessions::<M>();
        Ok(Config { client: Arc::new(client), roots: self.roots.clone() })
    }
}

/// Broad classes of failure, for choosing what to show the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The certificate chain does not lead to a trusted root (includes self-signed).
    CertUntrusted,
    /// A certificate in the chain has expired.
    CertExpired,
    /// A certificate in the chain is not valid yet (or the clock is wrong).
    CertNotYetValid,
    /// The certificate is not valid for the requested host name.
    CertNameMismatch,
    /// Any other certificate problem (bad signature, unsupported algorithm, wrong usage...).
    CertInvalid,
    /// The authority has revoked the certificate.
    CertRevoked,
    /// It was asked whether the certificate is revoked, and there is no telling.
    RevocationUnknown,
    /// The system clock is not set, so certificates cannot be checked.
    NoClock,
    /// The server does not support any protocol version / cipher / group we offer.
    Incompatible,
    /// The server sent an alert or broke the protocol.
    Protocol,
    /// The underlying connection failed or was closed early.
    Io,
    /// The host name is not a valid DNS name or IP address.
    BadName,
    /// The certificate or the key of this side cannot be used.
    Identity,
    /// The server wants a certificate of this side, or another one.
    IdentityWanted,
    /// Configuration error.
    Config,
}

impl ErrorKind {
    /// True for the certificate problems a browser shows a security warning for.
    pub fn is_certificate(self) -> bool {
        matches!(
            self,
            ErrorKind::CertUntrusted
                | ErrorKind::CertExpired
                | ErrorKind::CertNotYetValid
                | ErrorKind::CertNameMismatch
                | ErrorKind::CertInvalid
                | ErrorKind::CertRevoked
                | ErrorKind::RevocationUnknown
                | ErrorKind::NoClock
        )
    }
}

/// A TLS connection error.
#[derive(Debug)]
pub enum Error {
    /// The transport returned this (negative errno-style) code.
    Io(isize),
    /// The peer closed the connection during the handshake.
    Closed,
    /// rustls reported an error.
    Tls(rustls::Error),
    /// The host name is not a valid server name.
    BadName,
    /// The client certificate or its key cannot be used, and why.
    Identity(&'static str),
    /// The configuration could not be built.
    Config(String),
}

impl Error {
    pub fn kind(&self) -> ErrorKind {
        use rustls::Error as E;
        match self {
            Error::Io(_) | Error::Closed => ErrorKind::Io,
            Error::BadName => ErrorKind::BadName,
            Error::Identity(_) => ErrorKind::Identity,
            Error::Config(_) => ErrorKind::Config,
            Error::Tls(E::InvalidCertificate(c)) => match c {
                // Without std, webpki's structural chain errors (a CA certificate used as the
                // server certificate, which is what most self-signed certificates are, path
                // length or name constraints...) arrive as an opaque `Other`.
                CertificateError::UnknownIssuer | CertificateError::Other(_) => ErrorKind::CertUntrusted,
                CertificateError::Expired | CertificateError::ExpiredContext { .. } => ErrorKind::CertExpired,
                CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => ErrorKind::CertNotYetValid,
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => ErrorKind::CertNameMismatch,
                CertificateError::Revoked => ErrorKind::CertRevoked,
                CertificateError::UnknownRevocationStatus => ErrorKind::RevocationUnknown,
                _ => ErrorKind::CertInvalid,
            },
            Error::Tls(E::FailedToGetCurrentTime) => ErrorKind::NoClock,
            Error::Tls(E::PeerIncompatible(_)) | Error::Tls(E::NoCertificatesPresented) => ErrorKind::Incompatible,
            Error::Tls(E::AlertReceived(
                rustls::AlertDescription::HandshakeFailure | rustls::AlertDescription::ProtocolVersion | rustls::AlertDescription::InsufficientSecurity,
            )) => ErrorKind::Incompatible,
            Error::Tls(E::AlertReceived(a)) if wants_identity(*a) => ErrorKind::IdentityWanted,
            Error::Tls(_) => ErrorKind::Protocol,
        }
    }
}

/// Alerts about certificates come from a server only if it asked for one of this side.
fn wants_identity(a: rustls::AlertDescription) -> bool {
    use rustls::AlertDescription as A;
    matches!(
        a,
        A::CertificateRequired
            | A::BadCertificate
            | A::UnsupportedCertificate
            | A::CertificateRevoked
            | A::CertificateExpired
            | A::CertificateUnknown
            | A::UnknownCA
    )
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use rustls::Error as E;
        match self {
            Error::Io(code) => write!(f, "connection error ({code})"),
            Error::Closed => f.write_str("the server closed the connection during the TLS handshake"),
            Error::BadName => f.write_str("invalid host name"),
            Error::Identity(why) => write!(f, "client certificate: {why}"),
            Error::Config(s) => write!(f, "TLS configuration error: {s}"),
            Error::Tls(E::InvalidCertificate(c)) => match c {
                CertificateError::UnknownIssuer => f.write_str("certificate not trusted (unknown issuer or self-signed)"),
                CertificateError::Expired | CertificateError::ExpiredContext { .. } => f.write_str("certificate expired"),
                CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                    f.write_str("certificate not valid yet (check the system clock)")
                }
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                    f.write_str("certificate name mismatch (issued for a different host)")
                }
                CertificateError::Other(_) => f.write_str("certificate not trusted (invalid chain or self-signed certificate)"),
                CertificateError::Revoked => f.write_str("certificate revoked by its authority"),
                CertificateError::UnknownRevocationStatus => f.write_str("cannot find out whether the certificate was revoked"),
                other => write!(f, "invalid certificate: {other:?}"),
            },
            Error::Tls(E::FailedToGetCurrentTime) => f.write_str("system clock not set; cannot check certificates"),
            Error::Tls(E::AlertReceived(a)) if wants_identity(*a) => write!(f, "the server wants a client certificate that it knows ({a:?})"),
            Error::Tls(e) => write!(f, "TLS error: {e}"),
        }
    }
}
