//! Pairing: the text in the QR code, the single-use secret, and the proof
//! that both sides saw the same secret and the same two certificates.
//!
//! The QR carries the desktop's address and port, a 256-bit secret and the
//! desktop's certificate fingerprint. The tablet connects over TLS and
//! accepts only a certificate with that fingerprint (so a man in the middle
//! is refused), then sends `HMAC-SHA256(secret, client_fp || server_fp)`.
//! The secret itself never crosses the network.

use std::fmt;
use std::net::Ipv6Addr;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use qrcode::{Color, EcLevel, QrCode};
use rand::RngCore as _;
use sha2::Sha256;

use crate::hex;
use crate::identity::Fingerprint;

const SCHEME: &str = "fades-sync://";
pub const SECRET_LEN: usize = 32;
/// Wrong proofs a secret survives.
pub const MAX_TRIES: u8 = 3;
/// How long a shown QR code stays valid.
pub const OFFER_LIFETIME: Duration = Duration::from_mins(10);

type HmacSha256 = Hmac<Sha256>;

/// The secret in the QR code. Never printed by `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret([u8; SECRET_LEN]);

impl Secret {
    pub fn random() -> Self {
        let mut bytes = [0u8; SECRET_LEN];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        Self(bytes)
    }

    pub fn from_bytes(bytes: [u8; SECRET_LEN]) -> Self {
        Self(bytes)
    }

    /// `HMAC-SHA256(secret, client_fp || server_fp)`.
    fn mac(&self, client: &Fingerprint, server: &Fingerprint) -> HmacSha256 {
        let mut mac = HmacSha256::new_from_slice(&self.0).expect("HMAC takes any key length");
        mac.update(client.as_bytes());
        mac.update(server.as_bytes());
        mac
    }

    /// The proof the client sends, as lower-case hex.
    pub fn proof(&self, client: &Fingerprint, server: &Fingerprint) -> String {
        hex::encode(&self.mac(client, server).finalize().into_bytes())
    }

    /// Constant-time check of a proof in hex.
    fn check(&self, proof_hex: &str, client: &Fingerprint, server: &Fingerprint) -> bool {
        hex::decode(proof_hex).is_some_and(|p| self.mac(client, server).verify_slice(&p).is_ok())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    #[error("this is not a Fades pairing code: {0}")]
    BadPayload(&'static str),
    #[error("no pairing is open")]
    NotOffered,
    #[error("the pairing code was already used")]
    AlreadyUsed,
    #[error("the pairing code expired")]
    Expired,
    #[error("too many wrong tries: the pairing code is closed")]
    Locked,
    #[error("wrong pairing proof ({0} tries left)")]
    WrongProof(u8),
}

/// What the QR code says.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingPayload {
    /// A host name or an IPv4 / IPv6 address (no brackets).
    pub host: String,
    pub port: u16,
    pub secret: Secret,
    pub fingerprint: Fingerprint,
}

impl fmt::Debug for PairingPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "PairingPayload({}:{}, {:?})",
            self.host, self.port, self.fingerprint
        )
    }
}

fn valid_host(host: &str) -> bool {
    host.parse::<Ipv6Addr>().is_ok()
        || (!host.is_empty()
            && host.len() <= 253
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-'))
}

impl PairingPayload {
    /// The text to put in the QR code.
    pub fn to_text(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!(
            "{SCHEME}{host}:{}/?s={}&f={}",
            self.port,
            URL_SAFE_NO_PAD.encode(self.secret.0),
            self.fingerprint.to_hex()
        )
    }

    /// Strict: the exact scheme, a valid host, a port 1-65535, a secret of
    /// exactly 32 bytes, a fingerprint of 64 hex digits, each key once, no
    /// other key and nothing after.
    pub fn parse(text: &str) -> Result<Self, PairError> {
        let rest = text
            .strip_prefix(SCHEME)
            .ok_or(PairError::BadPayload("wrong scheme"))?;
        let (authority, query) = rest
            .split_once("/?")
            .ok_or(PairError::BadPayload("no query"))?;
        let (host, port) = authority
            .rsplit_once(':')
            .ok_or(PairError::BadPayload("no port"))?;
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        if !valid_host(host) {
            return Err(PairError::BadPayload("bad host"));
        }
        let port: u16 = port
            .parse()
            .ok()
            .filter(|p| *p != 0)
            .ok_or(PairError::BadPayload("bad port"))?;
        let (mut secret, mut fingerprint) = (None, None);
        for pair in query.split('&') {
            let (key, value) = pair
                .split_once('=')
                .ok_or(PairError::BadPayload("bad query"))?;
            match key {
                "s" if secret.is_none() => {
                    let bytes = URL_SAFE_NO_PAD
                        .decode(value)
                        .ok()
                        .and_then(|b| <[u8; SECRET_LEN]>::try_from(b).ok())
                        .ok_or(PairError::BadPayload("bad secret"))?;
                    secret = Some(Secret(bytes));
                }
                "f" if fingerprint.is_none() => {
                    fingerprint = Some(
                        Fingerprint::from_hex(value)
                            .ok_or(PairError::BadPayload("bad fingerprint"))?,
                    );
                }
                _ => return Err(PairError::BadPayload("unexpected or repeated key")),
            }
        }
        Ok(Self {
            host: host.to_string(),
            port,
            secret: secret.ok_or(PairError::BadPayload("no secret"))?,
            fingerprint: fingerprint.ok_or(PairError::BadPayload("no fingerprint"))?,
        })
    }

    /// The QR code for `to_text`, as a matrix a UI can draw.
    pub fn qr(&self) -> Option<QrMatrix> {
        QrMatrix::of_text(&self.to_text())
    }
}

/// A QR code as rows of modules: `true` is a dark module. Drawing it needs a
/// light border of 4 modules around, and dark on light for scanners.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub size: usize,
    pub rows: Vec<Vec<bool>>,
}

impl QrMatrix {
    pub fn of_text(text: &str) -> Option<Self> {
        let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M).ok()?;
        let size = code.width();
        let rows = code
            .to_colors()
            .chunks(size)
            .map(|row| row.iter().map(|c| *c == Color::Dark).collect())
            .collect();
        Some(Self { size, rows })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Open { tries_left: u8 },
    Used,
    Locked,
}

/// The desktop's side of one shown QR code: single use, three wrong tries,
/// and a lifetime. Pure: the clock is passed in.
#[derive(Debug, Clone)]
pub struct PairingSession {
    secret: Secret,
    state: State,
    expires_at: Instant,
}

impl PairingSession {
    pub fn new(secret: Secret, now: Instant) -> Self {
        Self {
            secret,
            state: State::Open {
                tries_left: MAX_TRIES,
            },
            expires_at: now + OFFER_LIFETIME,
        }
    }

    /// Checks a proof from a client. `Ok` closes the session for good (the
    /// secret works once); a wrong proof costs a try and the third closes
    /// the session.
    pub fn verify(
        &mut self,
        proof_hex: &str,
        client: &Fingerprint,
        server: &Fingerprint,
        now: Instant,
    ) -> Result<(), PairError> {
        let State::Open { tries_left } = self.state else {
            return Err(match self.state {
                State::Used => PairError::AlreadyUsed,
                _ => PairError::Locked,
            });
        };
        if now >= self.expires_at {
            self.state = State::Locked;
            return Err(PairError::Expired);
        }
        if self.secret.check(proof_hex, client, server) {
            self.state = State::Used;
            return Ok(());
        }
        let left = tries_left - 1;
        if left == 0 {
            self.state = State::Locked;
            return Err(PairError::Locked);
        }
        self.state = State::Open { tries_left: left };
        Err(PairError::WrongProof(left))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(n: u8) -> Fingerprint {
        Fingerprint::from_bytes([n; 32])
    }

    fn payload() -> PairingPayload {
        PairingPayload {
            host: "192.168.1.20".into(),
            port: 51234,
            secret: Secret::from_bytes([9; 32]),
            fingerprint: fp(3),
        }
    }

    #[test]
    fn the_payload_round_trips_for_names_v4_and_v6() {
        for host in ["192.168.1.20", "studio-mac.local", "fe80::1"] {
            let p = PairingPayload {
                host: host.into(),
                ..payload()
            };
            assert_eq!(PairingPayload::parse(&p.to_text()), Ok(p));
        }
        assert!(
            payload()
                .to_text()
                .starts_with("fades-sync://192.168.1.20:51234/?s=")
        );
    }

    #[test]
    fn the_parser_is_strict() {
        let good = payload().to_text();
        let s = URL_SAFE_NO_PAD.encode([9u8; 32]);
        let f = fp(3).to_hex();
        let bad = [
            good.replace("fades-sync", "http"),
            good.replace(":51234", ":0"),
            good.replace(":51234", ":70000"),
            good.replace(":51234", ""),
            good.replace("192.168.1.20", "bad host"),
            good.replace("192.168.1.20", ""),
            format!("{good}&x=1"),
            format!("{good}&s={s}"),
            format!("{good}#frag"),
            format!("fades-sync://h:1/?s={}&f={f}", &s[..40]),
            format!("fades-sync://h:1/?s={s}&f={}", &f[..62]),
            format!("fades-sync://h:1/?s={s}"),
            format!("fades-sync://h:1/?f={f}"),
            format!("fades-sync://h:1/?s={s}&f=zz{}", &f[2..]),
            String::new(),
        ];
        for text in &bad {
            assert!(PairingPayload::parse(text).is_err(), "accepted: {text}");
        }
    }

    #[test]
    fn the_debug_never_shows_the_secret() {
        let p = payload();
        let secret = URL_SAFE_NO_PAD.encode([9u8; 32]);
        assert!(!format!("{p:?}").contains(&secret));
        assert!(!format!("{:?}", p.secret).contains(&secret));
    }

    #[test]
    fn the_qr_matrix_is_square_and_has_finder_patterns() {
        let m = payload().qr().unwrap();
        assert_eq!(m.rows.len(), m.size);
        assert!(m.rows.iter().all(|r| r.len() == m.size));
        assert!(m.size >= 21 && (m.size - 21).is_multiple_of(4));
        // The three finder patterns start with a dark 7-module line.
        assert!(m.rows[0][..7].iter().all(|d| *d));
        assert!(m.rows[0][m.size - 7..].iter().all(|d| *d));
        assert!(m.rows[m.size - 1][..7].iter().all(|d| *d));
    }

    #[test]
    fn a_proof_binds_the_secret_and_both_fingerprints() {
        let s = Secret::from_bytes([1; 32]);
        let proof = s.proof(&fp(1), &fp(2));
        assert!(s.check(&proof, &fp(1), &fp(2)));
        assert!(!s.check(&proof, &fp(2), &fp(1)));
        assert!(!s.check(&proof, &fp(1), &fp(9)));
        assert!(!Secret::from_bytes([2; 32]).check(&proof, &fp(1), &fp(2)));
        assert!(!s.check("not hex", &fp(1), &fp(2)));
        assert!(!s.check(&proof[..62], &fp(1), &fp(2)));
    }

    #[test]
    fn the_secret_works_once() {
        let now = Instant::now();
        let s = Secret::from_bytes([5; 32]);
        let mut session = PairingSession::new(s.clone(), now);
        let proof = s.proof(&fp(1), &fp(2));
        assert_eq!(session.verify(&proof, &fp(1), &fp(2), now), Ok(()));
        assert_eq!(
            session.verify(&proof, &fp(1), &fp(2), now),
            Err(PairError::AlreadyUsed)
        );
    }

    #[test]
    fn three_wrong_tries_close_the_session_even_for_the_right_proof() {
        let now = Instant::now();
        let s = Secret::from_bytes([5; 32]);
        let mut session = PairingSession::new(s.clone(), now);
        let good = s.proof(&fp(1), &fp(2));
        assert_eq!(
            session.verify("00", &fp(1), &fp(2), now),
            Err(PairError::WrongProof(2))
        );
        assert_eq!(
            session.verify("00", &fp(1), &fp(2), now),
            Err(PairError::WrongProof(1))
        );
        assert_eq!(
            session.verify("00", &fp(1), &fp(2), now),
            Err(PairError::Locked)
        );
        assert_eq!(
            session.verify(&good, &fp(1), &fp(2), now),
            Err(PairError::Locked)
        );
    }

    #[test]
    fn the_session_expires() {
        let now = Instant::now();
        let s = Secret::from_bytes([5; 32]);
        let mut session = PairingSession::new(s.clone(), now);
        let late = now + OFFER_LIFETIME;
        assert_eq!(
            session.verify(&s.proof(&fp(1), &fp(2)), &fp(1), &fp(2), late),
            Err(PairError::Expired)
        );
    }
}
