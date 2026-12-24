//! Private keys of client certificates.

use alloc::boxed::Box;
use alloc::string::ToString;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;

use ed25519_dalek::pkcs8::DecodePrivateKey;
use pki_types::{PrivateKeyDer, SubjectPublicKeyInfoDer, alg_id};
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPublicKey};
use rsa::traits::PublicKeyParts;
use rustls::sign::{Signer, SigningKey, public_key_to_spki};
use rustls::{SignatureAlgorithm, SignatureScheme};
use signature::{RandomizedSigner, SignatureEncoding, Signer as _};

use crate::provider::{RSA_BITS, Random};

/// Reads private keys for rustls.
#[derive(Debug)]
pub(crate) struct Keys(pub Random);

impl rustls::crypto::KeyProvider for Keys {
    fn load_private_key(&self, der: PrivateKeyDer<'static>) -> Result<Arc<dyn SigningKey>, rustls::Error> {
        let secret = read(&der).ok_or_else(|| rustls::Error::General("private key not understood".to_string()))?;
        Ok(Arc::new(Key { secret: Arc::new(secret), rng: self.0 }))
    }
}

enum Secret {
    Rsa(Box<rsa::PrivateKey>),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
    Ed25519(ed25519_dalek::SigningKey),
}

fn read(der: &PrivateKeyDer<'_>) -> Option<Secret> {
    let rsa = |k: rsa::PrivateKey| RSA_BITS.contains(&(k.n().bit_width() as usize)).then(|| Secret::Rsa(Box::new(k)));
    match der {
        PrivateKeyDer::Pkcs1(k) => rsa::PrivateKey::from_pkcs1_der(k.secret_pkcs1_der()).ok().and_then(rsa),
        PrivateKeyDer::Sec1(k) => {
            let k = k.secret_sec1_der();
            let p256 = p256::SecretKey::from_sec1_der(k).map(|k| Secret::P256(k.into()));
            p256.ok().or_else(|| p384::SecretKey::from_sec1_der(k).map(|k| Secret::P384(k.into())).ok())
        }
        PrivateKeyDer::Pkcs8(k) => {
            let k = k.secret_pkcs8_der();
            None.or_else(|| p256::SecretKey::from_pkcs8_der(k).map(|k| Secret::P256(k.into())).ok())
                .or_else(|| p384::SecretKey::from_pkcs8_der(k).map(|k| Secret::P384(k.into())).ok())
                .or_else(|| ed25519_dalek::SigningKey::from_pkcs8_der(k).map(Secret::Ed25519).ok())
                .or_else(|| rsa::PrivateKey::from_pkcs8_der(k).ok().and_then(rsa))
        }
        _ => None,
    }
}

#[derive(Clone)]
struct Key {
    secret: Arc<Secret>,
    rng: Random,
}

impl Key {
    fn schemes(&self) -> &'static [SignatureScheme] {
        use SignatureScheme as S;
        match *self.secret {
            // PKCS #1 v1.5 is for TLS 1.2 only, which rustls sees to.
            Secret::Rsa(_) => &[S::RSA_PSS_SHA256, S::RSA_PSS_SHA384, S::RSA_PSS_SHA512, S::RSA_PKCS1_SHA256, S::RSA_PKCS1_SHA384, S::RSA_PKCS1_SHA512],
            Secret::P256(_) => &[S::ECDSA_NISTP256_SHA256],
            Secret::P384(_) => &[S::ECDSA_NISTP384_SHA384],
            Secret::Ed25519(_) => &[S::ED25519],
        }
    }

    fn sign(&self, scheme: SignatureScheme, message: &[u8]) -> Option<Vec<u8>> {
        // RSA with random numbers also where the scheme needs none: they hide the key from those
        // who measure the time.
        macro_rules! rsa {
            ($key:expr, $scheme:ident, $digest:ty) => {
                rsa::$scheme::SigningKey::<$digest>::new(rsa::PrivateKey::clone($key)).try_sign_with_rng(&mut { self.rng }, message).ok().map(|s| s.to_vec())
            };
        }
        match &*self.secret {
            Secret::Rsa(k) => match scheme {
                SignatureScheme::RSA_PSS_SHA256 => rsa!(k, pss, sha2::Sha256),
                SignatureScheme::RSA_PSS_SHA384 => rsa!(k, pss, sha2::Sha384),
                SignatureScheme::RSA_PSS_SHA512 => rsa!(k, pss, sha2::Sha512),
                SignatureScheme::RSA_PKCS1_SHA256 => rsa!(k, pkcs1v15, sha2::Sha256),
                SignatureScheme::RSA_PKCS1_SHA384 => rsa!(k, pkcs1v15, sha2::Sha384),
                SignatureScheme::RSA_PKCS1_SHA512 => rsa!(k, pkcs1v15, sha2::Sha512),
                _ => None,
            },
            Secret::P256(k) => k.try_sign(message).ok().map(|s: p256::ecdsa::DerSignature| s.as_bytes().to_vec()),
            Secret::P384(k) => k.try_sign(message).ok().map(|s: p384::ecdsa::DerSignature| s.as_bytes().to_vec()),
            Secret::Ed25519(k) => k.try_sign(message).ok().map(|s| s.to_bytes().to_vec()),
        }
    }
}

/// Nothing of the key itself.
impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({:?})", self.algorithm())
    }
}

impl SigningKey for Key {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        let scheme = *self.schemes().iter().find(|s| offered.contains(s))?;
        Some(Box::new(Signing { key: self.clone(), scheme }))
    }

    fn public_key(&self) -> Option<SubjectPublicKeyInfoDer<'_>> {
        Some(match &*self.secret {
            Secret::Rsa(k) => public_key_to_spki(&alg_id::RSA_ENCRYPTION, k.to_public_key().to_pkcs1_der().ok()?.as_bytes()),
            Secret::P256(k) => public_key_to_spki(&alg_id::ECDSA_P256, k.verifying_key().to_sec1_point(false).as_bytes()),
            Secret::P384(k) => public_key_to_spki(&alg_id::ECDSA_P384, k.verifying_key().to_sec1_point(false).as_bytes()),
            Secret::Ed25519(k) => public_key_to_spki(&alg_id::ED25519, k.verifying_key().as_bytes()),
        })
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        match *self.secret {
            Secret::Rsa(_) => SignatureAlgorithm::RSA,
            Secret::P256(_) | Secret::P384(_) => SignatureAlgorithm::ECDSA,
            Secret::Ed25519(_) => SignatureAlgorithm::ED25519,
        }
    }
}

/// A key and the scheme that was agreed on.
#[derive(Debug)]
struct Signing {
    key: Key,
    scheme: SignatureScheme,
}

impl Signer for Signing {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        self.key.sign(self.scheme, message).ok_or_else(|| rustls::Error::General("signing failed".to_string()))
    }

    fn scheme(&self) -> SignatureScheme {
        self.scheme
    }
}
