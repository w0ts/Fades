//! The four player-settings files rekordbox leaves in `PIONEER/`.
//! Without them an older player stops at "MY SETTING DATA was not found". A key that already
//! has one keeps it: it may be the DJ's own.

use std::path::Path;

pub const HEADER_LEN: u32 = 0x60;
const FIELD: usize = 32;

/// One settings file: its header strings and payload (rekordbox 7.2.18's values).
#[derive(Debug, Clone, Copy)]
pub struct SettingsFile {
    pub name: &'static str,
    pub brand: &'static str,
    pub software: &'static str,
    pub version: &'static str,
    pub payload: &'static [u8],
    /// The checksum covers the header too (`DJMMYSETTING.DAT`).
    pub checksum_covers_header: bool,
}

pub const SETTINGS_FILES: [SettingsFile; 4] = [
    SettingsFile {
        name: "MYSETTING.DAT",
        brand: "PIONEER",
        software: "rekordbox",
        version: "0.001",
        payload: &[
            0x78, 0x56, 0x34, 0x12, 0x02, 0x00, 0x00, 0x00, 0x81, 0x83, 0x81, 0x88, 0x81, 0x01,
            0x82, 0x81, 0x81, 0x01, 0x01, 0x01, 0x82, 0x80, 0x80, 0x81, 0x80, 0x81, 0x80, 0x00,
            0x00, 0x81, 0x00, 0x00, 0x81, 0x81, 0x81, 0x80, 0x81, 0x80, 0x00, 0x00,
        ],
        checksum_covers_header: false,
    },
    SettingsFile {
        name: "MYSETTING2.DAT",
        brand: "PIONEER",
        software: "rekordbox",
        version: "0.001",
        payload: &[
            0x81, 0x80, 0x83, 0x83, 0x81, 0x80, 0x80, 0x00, 0x00, 0x00, 0x80, 0x81, 0x85, 0x00,
            0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
        checksum_covers_header: false,
    },
    SettingsFile {
        name: "DJMMYSETTING.DAT",
        brand: "PioneerDJ",
        software: "rekordbox",
        version: "1.000",
        payload: &[
            0x78, 0x56, 0x34, 0x12, 0x01, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x81, 0x82,
            0x80, 0x80, 0x81, 0x81, 0x80, 0x81, 0x80, 0x80, 0x85, 0x82, 0x80, 0x80, 0x82, 0x84,
            0x81, 0x81, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
        checksum_covers_header: true,
    },
    SettingsFile {
        name: "DEVSETTING.DAT",
        brand: "PIONEER DJ",
        software: "rekordbox",
        version: "7.2.18",
        payload: &[
            0x78, 0x56, 0x34, 0x12, 0x01, 0x00, 0x00, 0x00, 0x01, 0x01, 0x03, 0x01, 0x01, 0x01,
            0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
        checksum_covers_header: false,
    },
];

/// CRC-16/XMODEM: polynomial 0x1021, initial 0, no reflection.
pub fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn field(text: &str) -> Vec<u8> {
    let mut raw = text.as_bytes().to_vec();
    raw.resize(FIELD, 0);
    raw
}

/// The file's bytes, checksum included.
pub fn encode(spec: &SettingsFile) -> Vec<u8> {
    let mut body = HEADER_LEN.to_le_bytes().to_vec();
    body.extend(field(spec.brand));
    body.extend(field(spec.software));
    body.extend(field(spec.version));
    body.extend_from_slice(&(spec.payload.len() as u32).to_le_bytes());
    body.extend_from_slice(spec.payload);
    let crc = if spec.checksum_covers_header {
        crc16_xmodem(&body)
    } else {
        crc16_xmodem(spec.payload)
    };
    body.extend_from_slice(&crc.to_le_bytes());
    body.extend_from_slice(&[0, 0]);
    body
}

/// Writes each settings file `pioneer_dir` lacks; returns the names written.
pub fn write_missing(pioneer_dir: &Path) -> crate::Result<Vec<String>> {
    std::fs::create_dir_all(pioneer_dir).map_err(crate::io_error(pioneer_dir))?;
    let mut written = Vec::new();
    for spec in &SETTINGS_FILES {
        let dest = pioneer_dir.join(spec.name);
        if dest.exists() {
            continue;
        }
        crate::write_atomic(&dest, &encode(spec))?;
        written.push(spec.name.to_owned());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_and_layout() {
        assert_eq!(crc16_xmodem(b"123456789"), 0x31C3);
        let f = encode(&SETTINGS_FILES[0]);
        assert_eq!(f.len(), 4 + 96 + 4 + 40 + 4);
        assert_eq!(&f[4..11], b"PIONEER");
    }

    #[test]
    fn a_file_the_key_has_is_kept() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("MYSETTING.DAT"), b"mine").expect("write");
        let written = write_missing(dir.path()).expect("writes");
        assert_eq!(written.len(), 3);
        assert_eq!(
            std::fs::read(dir.path().join("MYSETTING.DAT")).expect("read"),
            b"mine"
        );
    }
}
