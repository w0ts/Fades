//! The device ID: SHA-256 of the certificate (DER), shown as base32
//! (`A-Z2-7`) in four groups of 13 characters, each followed by a check
//! character (Luhn mod 32), cut into eight groups of seven joined by dashes.
//!
//! The parser accepts what the other program accepts: upper or lower case,
//! dashes and spaces anywhere, the look-alike digits 0, 1 and 8 read as O, I
//! and B, and the older 52-character form without check characters.

use std::fmt;
use std::str::FromStr;

use sha2::{Digest, Sha256};

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId([u8; 32]);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseDeviceIdError {
    #[error("the device ID is empty")]
    Empty,
    #[error("a device ID has 56 characters (7 groups of 8 with dashes); this one has {0}")]
    Length(usize),
    #[error("the device ID has a character that is not a letter or a digit 2 to 7: {0:?}")]
    Character(char),
    #[error("the device ID has a typing error: the check character of group {0} does not match")]
    Check(usize),
}

fn index_of(c: u8) -> Option<u32> {
    ALPHABET.iter().position(|&a| a == c).map(|i| i as u32)
}

/// The check character of one group (Luhn mod 32).
fn luhn(group: &[u8]) -> u8 {
    let mut factor = 1;
    let mut sum = 0;
    for &c in group {
        let code = index_of(c).unwrap_or(0);
        let addend = factor * code;
        factor = if factor == 2 { 1 } else { 2 };
        sum += addend / 32 + addend % 32;
    }
    ALPHABET[((32 - sum % 32) % 32) as usize]
}

fn base32_encode(bytes: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(52);
    let mut buffer = 0u32;
    let mut bits = 0;
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((buffer >> (bits - 5)) & 31) as usize]);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize]);
    }
    out
}

fn base32_decode(text: &[u8]) -> Option<[u8; 32]> {
    let mut out = Vec::with_capacity(32);
    let mut buffer = 0u32;
    let mut bits = 0;
    for &c in text {
        buffer = (buffer << 5) | index_of(c)?;
        bits += 5;
        if bits >= 8 {
            out.push(((buffer >> (bits - 8)) & 255) as u8);
            bits -= 8;
        }
    }
    out.try_into().ok()
}

impl DeviceId {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn from_cert_der(der: &[u8]) -> Self {
        Self(Sha256::digest(der).into())
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The first 64 bits, big-endian: the id of this device in a version
    /// vector.
    pub fn short(&self) -> u64 {
        let mut head = [0u8; 8];
        head.copy_from_slice(&self.0[..8]);
        u64::from_be_bytes(head)
    }

    /// The first group of the text form (7 characters): enough for a
    /// status line.
    pub fn short_text(&self) -> String {
        self.to_string().chars().take(7).collect()
    }

    /// Parses any spelling the other program accepts.
    pub fn parse(text: &str) -> Result<Self, ParseDeviceIdError> {
        let mut chars = Vec::with_capacity(56);
        for c in text.trim_end_matches('=').chars() {
            match c {
                '-' | ' ' => {}
                '0' => chars.push(b'O'),
                '1' => chars.push(b'I'),
                '8' => chars.push(b'B'),
                c if c.is_ascii_alphanumeric() => chars.push(c.to_ascii_uppercase() as u8),
                c => return Err(ParseDeviceIdError::Character(c)),
            }
        }
        if chars.is_empty() {
            return Err(ParseDeviceIdError::Empty);
        }
        let data = match chars.len() {
            56 => {
                let mut data = Vec::with_capacity(52);
                for (n, group) in chars.chunks(14).enumerate() {
                    let (body, check) = group.split_at(13);
                    if body.iter().any(|&c| index_of(c).is_none()) {
                        let bad = body.iter().find(|&&c| index_of(c).is_none());
                        return Err(ParseDeviceIdError::Character(
                            bad.map_or('?', |&c| char::from(c)),
                        ));
                    }
                    if luhn(body) != check[0] {
                        return Err(ParseDeviceIdError::Check(n + 1));
                    }
                    data.extend_from_slice(body);
                }
                data
            }
            52 => chars,
            n => return Err(ParseDeviceIdError::Length(n)),
        };
        if let Some(&bad) = data.iter().find(|&&c| index_of(c).is_none()) {
            return Err(ParseDeviceIdError::Character(char::from(bad)));
        }
        base32_decode(&data)
            .map(Self)
            .ok_or(ParseDeviceIdError::Length(data.len()))
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let data = base32_encode(&self.0);
        let mut with_checks = Vec::with_capacity(56);
        for group in data.chunks(13) {
            with_checks.extend_from_slice(group);
            with_checks.push(luhn(group));
        }
        for (n, group) in with_checks.chunks(7).enumerate() {
            if n > 0 {
                f.write_str("-")?;
            }
            f.write_str(std::str::from_utf8(group).map_err(|_| fmt::Error)?)?;
        }
        Ok(())
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({self})")
    }
}

impl FromStr for DeviceId {
    type Err = ParseDeviceIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example in the protocol documentation.
    const EXAMPLE: &str = "MFZWI3D-BONSGYC-YLTMRWG-C43ENR5-QXGZDMM-FZWI3DP-BONSGYY-LTMRWAD";

    #[test]
    fn the_documented_example_parses_and_prints_back() {
        let id = DeviceId::parse(EXAMPLE).unwrap();
        assert_eq!(id.to_string(), EXAMPLE);
    }

    #[test]
    fn typing_variants_are_accepted() {
        let id = DeviceId::parse(EXAMPLE).unwrap();
        let lower = EXAMPLE.to_lowercase();
        assert_eq!(DeviceId::parse(&lower).unwrap(), id);
        let plain: String = EXAMPLE.chars().filter(|&c| c != '-').collect();
        assert_eq!(DeviceId::parse(&plain).unwrap(), id);
        assert_eq!(DeviceId::parse(&format!("  {plain} ")).unwrap(), id);
        assert_eq!(DeviceId::parse(&plain.replace('O', "0")).unwrap(), id);
        assert_eq!(DeviceId::parse(&plain.replace('B', "8")).unwrap(), id);
        assert_eq!(DeviceId::parse(&plain.replace('I', "1")).unwrap(), id);
        let no_checks: String = plain
            .chars()
            .enumerate()
            .filter(|(n, _)| n % 14 != 13)
            .map(|(_, c)| c)
            .collect();
        assert_eq!(no_checks.len(), 52);
        assert_eq!(DeviceId::parse(&no_checks).unwrap(), id);
    }

    #[test]
    fn mistakes_are_refused() {
        assert_eq!(DeviceId::parse(""), Err(ParseDeviceIdError::Empty));
        assert_eq!(DeviceId::parse("----"), Err(ParseDeviceIdError::Empty));
        assert_eq!(DeviceId::parse("ABC"), Err(ParseDeviceIdError::Length(3)));
        let shorter = &EXAMPLE[..EXAMPLE.len() - 1];
        assert!(matches!(
            DeviceId::parse(shorter),
            Err(ParseDeviceIdError::Length(_))
        ));
        assert!(matches!(
            DeviceId::parse(&format!("{EXAMPLE}A")),
            Err(ParseDeviceIdError::Length(_))
        ));
        // A flipped data character breaks that group's check character.
        let flipped = EXAMPLE.replacen("MFZWI3D", "MFZWI3E", 1);
        assert_eq!(DeviceId::parse(&flipped), Err(ParseDeviceIdError::Check(1)));
        // A flipped check character.
        let bad_check = EXAMPLE.replacen("LTMRWAD", "LTMRWAE", 1);
        assert_eq!(
            DeviceId::parse(&bad_check),
            Err(ParseDeviceIdError::Check(4))
        );
        assert!(matches!(
            DeviceId::parse("MFZWI3D-BONSGYC!"),
            Err(ParseDeviceIdError::Character('!'))
        ));
        assert!(matches!(
            DeviceId::parse("é"),
            Err(ParseDeviceIdError::Character('é'))
        ));
    }

    #[test]
    fn every_id_round_trips_through_text() {
        let mut seed = 0x1234_5678_9abc_def0_u64;
        for _ in 0..200 {
            let mut bytes = [0u8; 32];
            for b in &mut bytes {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *b = (seed >> 24) as u8;
            }
            let id = DeviceId::from_bytes(bytes);
            let text = id.to_string();
            assert_eq!(text.len(), 63);
            assert_eq!(DeviceId::parse(&text).unwrap(), id);
        }
    }

    #[test]
    fn a_single_changed_character_is_always_caught() {
        let id = DeviceId::from_bytes([7; 32]);
        let text = id.to_string();
        for (n, original) in text.char_indices().filter(|(_, c)| *c != '-') {
            for &other in ALPHABET {
                if char::from(other) == original {
                    continue;
                }
                let mut changed = text.clone().into_bytes();
                changed[n] = other;
                let changed = String::from_utf8(changed).unwrap();
                assert!(DeviceId::parse(&changed).is_err(), "{changed}");
            }
        }
    }

    #[test]
    fn the_certificate_hash_is_the_id() {
        let id = DeviceId::from_cert_der(b"not a real certificate");
        assert_eq!(id.as_bytes().len(), 32);
        assert_eq!(id, DeviceId::from_cert_der(b"not a real certificate"));
        assert_ne!(id, DeviceId::from_cert_der(b"another"));
        assert_eq!(id.short().to_be_bytes(), id.as_bytes()[..8]);
    }
}
