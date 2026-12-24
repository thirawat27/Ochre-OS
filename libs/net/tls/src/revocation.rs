//! Asks a certificate authority whether it has revoked the certificate of a server.
//!
//! Authorities have to publish lists of revoked certificates (CRLs), and most have stopped to
//! answer for single ones (OCSP), so only the lists are used. The address of a list is in the
//! certificate. Whoever publishes it learns that someone here is about to visit one of the many
//! hosts on that list, which is why only those who ask for it get this check.

use alloc::string::String;
use alloc::vec::Vec;

use pki_types::{CertificateDer, CertificateRevocationListDer, ServerName};
use rustls::CertificateError;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::ServerCertVerifier;

use crate::{Config, Error};

/// Addresses that are tried for one certificate.
const MAX_LISTS: usize = 4;
/// Certificates that live no longer need no list (Baseline Requirements of the CA/Browser Forum).
const SHORT_LIVED: u64 = 7 * 24 * 60 * 60;

const UNKNOWN: Error = Error::Tls(rustls::Error::InvalidCertificate(CertificateError::UnknownRevocationStatus));

impl Config {
    /// Whether the certificate in front of `chain`, which a connection to `host` has verified, is
    /// still good, as its authority says. `fetch` gets a list from an `http://` address. No answer,
    /// an old list or one that somebody else signed is [`crate::ErrorKind::RevocationUnknown`].
    /// Certificates between it and the root are not looked up.
    pub fn check_revocation(&self, host: &str, chain: &[CertificateDer<'_>], fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<(), Error> {
        let (leaf, between) = chain.split_first().ok_or(UNKNOWN)?;
        let Facts { lists, lives } = facts(leaf).ok_or(UNKNOWN)?;
        if lists.is_empty() && lives <= SHORT_LIVED {
            return Ok(());
        }
        let name = ServerName::try_from(host).map_err(|_| Error::BadName)?;
        let now = self.client.time_provider.current_time().ok_or(Error::Tls(rustls::Error::FailedToGetCurrentTime))?;
        for list in lists.iter().take(MAX_LISTS) {
            let Some(list) = fetch(list) else { continue };
            let verifier = WebPkiServerVerifier::builder_with_provider(self.roots.clone(), self.client.crypto_provider().clone())
                .with_crls([CertificateRevocationListDer::from(list)])
                .only_check_end_entity_revocation()
                .enforce_revocation_expiration();
            let Ok(verifier) = verifier.build() else { continue };
            match verifier.verify_server_cert(leaf, between, &name, &[], now) {
                Ok(_) => return Ok(()),
                Err(e @ rustls::Error::InvalidCertificate(CertificateError::Revoked)) => return Err(Error::Tls(e)),
                Err(_) => {}
            }
        }
        Err(UNKNOWN)
    }
}

struct Facts {
    /// Where its authority publishes the lists that would name it.
    lists: Vec<String>,
    /// How many seconds it is valid in all.
    lives: u64,
}

/// The first element of `der`: its tag, what is in it, and what comes after it.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&[tag, short], mut rest) = der.split_first_chunk::<2>()?;
    let mut len = usize::from(short);
    if short >= 0x80 {
        // Longer than 4 GiB is nothing here, and an unknown length is not DER.
        let n = usize::from(short & 0x7f);
        if !(1..=4).contains(&n) {
            return None;
        }
        let (bytes, after) = rest.split_at_checked(n)?;
        len = bytes.iter().fold(0, |a, &b| a << 8 | usize::from(b));
        rest = after;
    }
    let (inside, after) = rest.split_at_checked(len)?;
    Some((tag, inside, after))
}

/// All elements of `der` up to the first that is damaged.
fn elements(mut der: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    core::iter::from_fn(move || {
        let (tag, inside, after) = element(der)?;
        der = after;
        Some((tag, inside))
    })
}

const SEQUENCE: u8 = 0x30;
const OCTETS: u8 = 0x04;
const OID: u8 = 0x06;
const UTC_TIME: u8 = 0x17;
const TIME: u8 = 0x18;
/// `[0]` and `[3]` around something, and `[6]`: an address among general names.
const CONTEXT_0: u8 = 0xa0;
const CONTEXT_3: u8 = 0xa3;
const URI: u8 = 0x86;
/// id-ce-cRLDistributionPoints.
const LISTS: [u8; 3] = [0x55, 0x1d, 0x1f];

fn facts(cert: &[u8]) -> Option<Facts> {
    let inside = |der, tag| elements(der).find(|e| e.0 == tag).map(|e| e.1);
    let cert = inside(cert, SEQUENCE)?;
    let body = inside(cert, SEQUENCE)?;
    // The algorithm, the issuer, and then from when to when.
    let mut times = elements(elements(body).filter(|e| e.0 == SEQUENCE).nth(2)?.1).map(|(tag, t)| seconds(tag, t));
    let (from, to) = (times.next()??, times.next()??);
    let mut lists = Vec::new();
    let extensions = inside(body, CONTEXT_3).and_then(|e| inside(e, SEQUENCE)).unwrap_or_default();
    for (_, e) in elements(extensions).filter(|(_, e)| inside(e, OID) == Some(&LISTS)) {
        for (_, point) in elements(inside(inside(e, OCTETS)?, SEQUENCE)?) {
            let names = inside(point, CONTEXT_0).and_then(|p| inside(p, CONTEXT_0)).unwrap_or_default();
            let uris = elements(names).filter(|e| e.0 == URI).filter_map(|e| core::str::from_utf8(e.1).ok());
            lists.extend(uris.filter(|u| u.starts_with("http://")).map(String::from));
        }
    }
    Some(Facts { lists, lives: to.checked_sub(from)?.checked_add(1)? })
}

/// `YYMMDDhhmmssZ` or `YYYYMMDDhhmmssZ` in seconds since 1970.
fn seconds(tag: u8, text: &[u8]) -> Option<u64> {
    let digits = text.strip_suffix(b"Z")?;
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = |d: &[u8]| d.iter().fold(0u64, |a, &d| a * 10 + u64::from(d - b'0'));
    let (year, rest) = match (tag, digits.len()) {
        (UTC_TIME, 12) => (n(&digits[..2]) + if digits[0] < b'5' { 2000 } else { 1900 }, &digits[2..]),
        (TIME, 14) => (n(&digits[..4]), &digits[4..]),
        _ => return None,
    };
    let (month, day) = (n(&rest[..2]), n(&rest[2..4]));
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Years that begin in March have the leap day at their end.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = (y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + day - 1).checked_sub(719_468)?;
    Some(((days * 24 + n(&rest[4..6])) * 60 + n(&rest[6..8])) * 60 + n(&rest[8..10]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read() {
        assert_eq!(seconds(UTC_TIME, b"700101000000Z"), Some(0));
        assert_eq!(seconds(UTC_TIME, b"240229235959Z"), Some(1_709_251_199));
        assert_eq!(seconds(TIME, b"20500101000000Z"), Some(2_524_608_000));
        for (tag, bad) in
            [(UTC_TIME, &b"6912312359Z"[..]), (UTC_TIME, b"691231235959Z"), (TIME, b"240229235959Z"), (UTC_TIME, b"24022923595xZ"), (UTC_TIME, b"")]
        {
            assert_eq!(seconds(tag, bad), None);
        }
        assert_eq!(seconds(UTC_TIME, b"241301000000Z"), None);
    }

    #[test]
    fn damaged_certificates_are_no_trouble() {
        use pki_types::pem::PemObject;
        let cert = CertificateDer::from_pem_slice(include_bytes!("../tests/data/listed.pem")).unwrap();
        let f = facts(&cert).unwrap();
        assert_eq!(f.lists, ["http://crl.test/list.crl"]);
        assert_eq!(f.lives, 365 * 24 * 60 * 60 + 1);
        for n in 0..cert.len() {
            let _ = facts(&cert[..n]);
            for b in [0, 0x7f, 0x80, 0x84, 0xff] {
                let mut c = cert.to_vec();
                c[n] = b;
                let _ = facts(&c);
            }
        }
        assert!(element(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff, 0]).is_none());
        assert!(element(&[0x30, 0x80, 0, 0]).is_none());
    }
}
