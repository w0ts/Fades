//! A device's identity: one self-signed key and certificate, made once and
//! kept by the caller (this module writes nothing to disk).

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::hex;
use crate::{Error, Result};

/// The name inside every certificate. Peers are told apart by fingerprint,
/// never by name.
pub(crate) const CERT_NAME: &str = "fades-sync.local";

/// SHA-256 of a certificate's DER bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    pub fn of_cert(der: &[u8]) -> Self {
        Self(Sha256::digest(der).into())
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Lower-case hex, 64 characters.
    pub fn to_hex(&self) -> String {
        hex::encode(&self.0)
    }

    /// 64 hex digits in either case.
    pub fn from_hex(text: &str) -> Option<Self> {
        hex::decode(text)?.try_into().ok().map(Self)
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fingerprint({})", &self.to_hex()[..12])
    }
}

/// What the caller stores: the key and the certificate, as base64 text.
/// The key is a secret: keep the file private to the user.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredIdentity {
    pub version: u32,
    pub key_pkcs8_b64: String,
    pub cert_der_b64: String,
}

impl fmt::Debug for StoredIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoredIdentity(..)")
    }
}

#[derive(Clone)]
pub struct Identity {
    key_der: Vec<u8>,
    cert_der: Vec<u8>,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({:?})", self.fingerprint())
    }
}

impl Identity {
    /// A new key and a self-signed certificate (ECDSA P-256).
    pub fn generate() -> Result<Self> {
        let made = rcgen::generate_simple_self_signed(vec![CERT_NAME.to_string()])
            .map_err(|e| Error::Identity(e.to_string()))?;
        Self::from_parts(made.signing_key.serialize_der(), made.cert.der().to_vec())
    }

    fn from_parts(key_der: Vec<u8>, cert_der: Vec<u8>) -> Result<Self> {
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key_der.clone()));
        rustls::crypto::ring::sign::any_supported_type(&key)
            .map_err(|e| Error::Identity(format!("unusable key: {e}")))?;
        if cert_der.is_empty() {
            return Err(Error::Identity("empty certificate".into()));
        }
        Ok(Self { key_der, cert_der })
    }

    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of_cert(&self.cert_der)
    }

    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    pub(crate) fn key(&self) -> PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key_der.clone()).into()
    }

    pub fn to_stored(&self) -> StoredIdentity {
        StoredIdentity {
            version: 1,
            key_pkcs8_b64: STANDARD.encode(&self.key_der),
            cert_der_b64: STANDARD.encode(&self.cert_der),
        }
    }

    pub fn from_stored(stored: &StoredIdentity) -> Result<Self> {
        let key = STANDARD
            .decode(&stored.key_pkcs8_b64)
            .map_err(|e| Error::Identity(format!("key: {e}")))?;
        let cert = STANDARD
            .decode(&stored.cert_der_b64)
            .map_err(|e| Error::Identity(format!("certificate: {e}")))?;
        Self::from_parts(key, cert)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.to_stored()).unwrap_or_default()
    }

    /// An unreadable file is an error: the caller makes a new identity (and
    /// every peer must pair again).
    pub fn from_json(text: &str) -> Result<Self> {
        let stored: StoredIdentity =
            serde_json::from_str(text).map_err(|e| Error::Identity(e.to_string()))?;
        Self::from_stored(&stored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_identity_is_different_and_survives_storing() {
        let a = Identity::generate().unwrap();
        let b = Identity::generate().unwrap();
        assert_ne!(a.fingerprint(), b.fingerprint());
        let back = Identity::from_json(&a.to_json()).unwrap();
        assert_eq!(back.fingerprint(), a.fingerprint());
        assert_eq!(back.cert_der(), a.cert_der());
    }

    #[test]
    fn broken_stored_identities_are_refused() {
        assert!(Identity::from_json("{").is_err());
        assert!(Identity::from_json("{}").is_err());
        let mut s = Identity::generate().unwrap().to_stored();
        s.key_pkcs8_b64 = "AAAA".into();
        assert!(Identity::from_stored(&s).is_err());
    }

    #[test]
    fn fingerprint_hex_round_trips_and_the_debug_hides_the_key() {
        let id = Identity::generate().unwrap();
        let fp = id.fingerprint();
        assert_eq!(fp.to_hex().len(), 64);
        assert_eq!(Fingerprint::from_hex(&fp.to_hex().to_uppercase()), Some(fp));
        assert_eq!(Fingerprint::from_hex("00"), None);
        let shown = format!("{id:?} {:?}", id.to_stored());
        assert!(!shown.contains(&id.to_stored().key_pkcs8_b64));
    }
}
