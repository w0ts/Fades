//! This device's identity: one self-signed ECDSA P-256 key and certificate,
//! made once and kept in a private file. The device ID is the SHA-256 of the
//! certificate.

use std::fmt;
use std::io::Write as _;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

use crate::device_id::DeviceId;
use crate::{Error, Result};

/// The name inside the certificate. Peers are told apart by the hash of the
/// certificate, never by this name, but the other program refuses a peer
/// whose certificate is not issued for exactly this name ("certificate is
/// valid for fades, not syncthing", seen against version 2.2.0 on
/// 2026-12-08). An identity made before this was fixed keeps its old name
/// (its device ID is the hash, so it is never replaced on its own) and can
/// only reach other Fades devices.
const CERT_NAME: &str = "syncthing";
const FILE_HEADER: &str = "fades-bep-identity-1";

#[derive(Clone)]
pub struct Identity {
    key_der: Vec<u8>,
    cert_der: Vec<u8>,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({})", self.device_id())
    }
}

impl Identity {
    /// A new key and a self-signed certificate.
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

    /// Reads the identity at `path`, or makes one and writes it there
    /// (readable by the user only). A file that exists but cannot be read is
    /// an error: it is never replaced silently, because the NAS knows this
    /// device by that identity.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let made = Self::generate()?;
                made.save(path)?;
                Ok(made)
            }
            Err(e) => Err(Error::Identity(format!("{}: {e}", path.display()))),
        }
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(self.to_text().as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn device_id(&self) -> DeviceId {
        DeviceId::from_cert_der(&self.cert_der)
    }

    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    pub(crate) fn key(&self) -> PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key_der.clone()).into()
    }

    /// The file text: a header line, the key, the certificate (base64).
    pub fn to_text(&self) -> String {
        format!(
            "{FILE_HEADER}\n{}\n{}\n",
            STANDARD.encode(&self.key_der),
            STANDARD.encode(&self.cert_der)
        )
    }

    pub fn from_text(text: &str) -> Result<Self> {
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some(FILE_HEADER) {
            return Err(Error::Identity("not an identity file".into()));
        }
        let mut field = |what: &str| -> Result<Vec<u8>> {
            let line = lines
                .next()
                .ok_or_else(|| Error::Identity(format!("the {what} is missing")))?;
            STANDARD
                .decode(line.trim())
                .map_err(|e| Error::Identity(format!("the {what}: {e}")))
        };
        let key = field("key")?;
        let cert = field("certificate")?;
        Self::from_parts(key, cert)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_identity_is_different_and_survives_storing() {
        let a = Identity::generate().unwrap();
        let b = Identity::generate().unwrap();
        assert_ne!(a.device_id(), b.device_id());
        let back = Identity::from_text(&a.to_text()).unwrap();
        assert_eq!(back.device_id(), a.device_id());
        assert_eq!(back.cert_der(), a.cert_der());
    }

    #[test]
    fn broken_text_is_refused() {
        for bad in [
            "",
            "{",
            "fades-bep-identity-1\n",
            "fades-bep-identity-1\nAAAA\nAAAA\n",
            "other\nAAAA\nAAAA\n",
        ] {
            assert!(Identity::from_text(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn load_or_create_makes_the_file_once_and_keeps_it_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("identity");
        let first = Identity::load_or_create(&path).unwrap();
        let second = Identity::load_or_create(&path).unwrap();
        assert_eq!(first.device_id(), second.device_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "the key file is private");
        }
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn a_damaged_file_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity");
        std::fs::write(&path, "garbage").unwrap();
        assert!(Identity::load_or_create(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "garbage");
    }

    #[test]
    fn the_certificate_is_issued_for_the_name_the_other_program_checks() {
        // Version 2.2.0 closed every connection of a certificate made for
        // "fades": it checks the peer certificate against this exact name.
        let id = Identity::generate().unwrap();
        let name = b"syncthing";
        assert!(id.cert_der().windows(name.len()).any(|w| w == name));
        assert!(!id.cert_der().windows(5).any(|w| w == b"fades"));
    }

    #[test]
    fn the_debug_never_shows_the_key() {
        let id = Identity::generate().unwrap();
        let shown = format!("{id:?}");
        assert!(!shown.contains(&STANDARD.encode(&id.key_der)));
    }
}
