//! `DeviceSQL` strings: short (one length byte, ASCII) or long (a 4-byte header, then ASCII
//! or UTF-16LE), encoded the way rekordbox writes them.

use crate::{Result, format_error};

/// `text` as a `DeviceSQL` string.
pub fn encode(text: &str) -> Result<Vec<u8>> {
    if text.is_ascii() {
        let bytes = text.as_bytes();
        if bytes.len() <= 126 {
            let mut out = vec![u8::try_from((bytes.len() + 1) * 2 + 1).unwrap_or(0xFF)];
            out.extend_from_slice(bytes);
            return Ok(out);
        }
        if bytes.len() > 32763 {
            return Err(format_error("string too long for DeviceSQL encoding"));
        }
        return Ok(long(0x40, bytes));
    }
    let payload: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if payload.len() + 4 > usize::from(u16::MAX) {
        return Err(format_error("string too long for DeviceSQL encoding"));
    }
    Ok(long(0x90, &payload))
}

fn long(kind: u8, payload: &[u8]) -> Vec<u8> {
    let total = u16::try_from(payload.len() + 4).unwrap_or(u16::MAX);
    let mut out = vec![kind];
    out.extend_from_slice(&total.to_le_bytes());
    out.push(0);
    out.extend_from_slice(payload);
    out
}

/// Whether an encoded string is the short form.
pub fn is_short(encoded: &[u8]) -> bool {
    encoded.first().is_some_and(|b| b & 1 == 1)
}

/// The string at `off` in `buf`.
pub fn decode(buf: &[u8], off: usize) -> Result<String> {
    let bad = || format_error(format!("bad DeviceSQL string at {off:#x}"));
    let b0 = *buf.get(off).ok_or_else(bad)?;
    if b0 & 1 == 1 {
        let len = usize::from(b0 >> 1).saturating_sub(1);
        let bytes = buf.get(off + 1..off + 1 + len).ok_or_else(bad)?;
        return ascii(bytes).ok_or_else(bad);
    }
    let total = usize::from(u16::from_le_bytes([
        *buf.get(off + 1).ok_or_else(bad)?,
        *buf.get(off + 2).ok_or_else(bad)?,
    ]));
    let payload = buf.get(off + 4..off + total.max(4)).ok_or_else(bad)?;
    match b0 {
        0x40 => ascii(payload).ok_or_else(bad),
        0x90 => {
            if payload.len() % 2 != 0 {
                return Err(bad());
            }
            let units: Vec<u16> = payload
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            String::from_utf16(&units).map_err(|_| bad())
        }
        _ => Err(format_error(format!(
            "unknown DeviceSQL string kind {b0:#04x} at offset {off:#x}"
        ))),
    }
}

fn ascii(bytes: &[u8]) -> Option<String> {
    bytes
        .is_ascii()
        .then(|| String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_long_and_wide_strings_round_trip() {
        for text in [
            "",
            "ON",
            &"x".repeat(126),
            &"y".repeat(127),
            "NØRBAK",
            "GRÜV #4",
        ] {
            let enc = encode(text).expect("encodes");
            assert_eq!(decode(&enc, 0).expect("decodes"), text);
        }
        assert_eq!(encode("ON").expect("short"), vec![7, b'O', b'N']);
        assert_eq!(
            encode(&"y".repeat(127)).expect("long")[..4],
            [0x40, 131, 0, 0]
        );
        assert_eq!(encode("Ø").expect("wide")[..4], [0x90, 6, 0, 0]);
        assert!(is_short(&encode("a").expect("short")));
    }

    #[test]
    fn a_damaged_string_is_an_error() {
        assert!(decode(&[0x42], 0).is_err());
        assert!(decode(&[0x90, 9, 0, 0, 1], 0).is_err());
    }
}
