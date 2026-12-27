//! The `.fsnap` file: an Overbridge box's project as Fades keeps it.
//!
//! ```text
//! FADES-SNAPSHOT 1\n
//! {"name": …, "device_type": …, …}\n     one line of JSON: what it is
//! <the box's project bytes, as the box sent them>
//! ```
//!
//! The bytes after the second line are the box's own, byte for byte (the
//! inner layer of its recall, any trailer its firmware added included);
//! Fades never rebuilds them. The JSON is read field by field: a field
//! missing or of another type takes its default, so files of earlier
//! versions read. Length and SHA-256 of the bytes are checked when the file
//! states them.

use serde::Serialize;
use serde::de::DeserializeOwned;
#[cfg(any(target_os = "macos", windows, test))]
use sha2::{Digest, Sha256};

/// The file's first line, up to its version.
const MAGIC: &str = "FADES-SNAPSHOT ";
/// The version this one writes.
#[cfg(any(target_os = "macos", windows, test))]
const VERSION: u32 = 1;
/// The longest JSON line read.
const MAX_META: usize = 64 * 1024;
pub const EXTENSION: &str = "fsnap";

/// What a snapshot is: saved beside the box's bytes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Meta {
    /// The name it was saved under.
    pub name: String,
    /// "Wishes", or the box's model ("Digitone II"...): a snapshot goes
    /// back only onto a box of the same type.
    pub device_type: String,
    pub usb_pid: u16,
    /// The box's model name.
    pub model: String,
    /// "wishes" or "stock", an FM-1's "optimist".
    pub firmware: String,
    /// The box's OS version, when it said it ("1.12").
    pub os_version: String,
    /// A Wishes box's version and build label, when it said them.
    pub wishes_version: String,
    pub build_label: String,
    /// The box's firmware said it takes its own data back with a project.
    pub takes_trailers: bool,
    /// The bytes carry the firmware's own data behind the project.
    pub has_trailers: bool,
    /// The project's name on the box, when Fades can read it.
    pub project_name: String,
    /// Seconds since 1970 (UTC).
    pub saved_at: u64,
    pub bytes: u64,
    /// SHA-256 of the bytes, in hex.
    pub sha256: String,
}

fn field<T: DeserializeOwned + Default>(meta: &serde_json::Value, key: &str) -> T {
    match meta.get(key) {
        None => T::default(),
        Some(v) => serde_json::from_value(v.clone()).unwrap_or_else(|e| {
            log::warn!("snapshot: field {key} unreadable ({e}), its default taken");
            T::default()
        }),
    }
}

impl Meta {
    fn from_json(text: &str) -> Result<Self, String> {
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("its description: {e}"))?;
        if !v.is_object() {
            return Err("its description is no record".into());
        }
        Ok(Self {
            name: field(&v, "name"),
            device_type: field(&v, "device_type"),
            usb_pid: field(&v, "usb_pid"),
            model: field(&v, "model"),
            firmware: field(&v, "firmware"),
            os_version: field(&v, "os_version"),
            wishes_version: field(&v, "wishes_version"),
            build_label: field(&v, "build_label"),
            takes_trailers: field(&v, "takes_trailers"),
            has_trailers: field(&v, "has_trailers"),
            project_name: field(&v, "project_name"),
            saved_at: field(&v, "saved_at"),
            bytes: field(&v, "bytes"),
            sha256: field(&v, "sha256"),
        })
    }
}

#[cfg(any(target_os = "macos", windows, test))]
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(any(target_os = "macos", windows, test))]
pub fn sha256(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// The whole file for `meta` and the box's `data`; length and sum are set
/// here.
#[cfg(any(target_os = "macos", windows, test))]
pub fn encode(meta: &Meta, data: &[u8]) -> Result<Vec<u8>, String> {
    let meta = Meta {
        bytes: data.len() as u64,
        sha256: sha256(data),
        ..meta.clone()
    };
    let json = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
    let mut out = format!("{MAGIC}{VERSION}\n{json}\n").into_bytes();
    out.extend_from_slice(data);
    Ok(out)
}

/// The two lines in front, and where the bytes start.
fn head(file: &[u8]) -> Result<(Meta, usize), String> {
    let first = file
        .iter()
        .take(64)
        .position(|b| *b == b'\n')
        .ok_or("not a snapshot")?;
    let line = std::str::from_utf8(&file[..first]).map_err(|_| "not a snapshot")?;
    let version: u32 = line
        .strip_prefix(MAGIC)
        .and_then(|v| v.trim().parse().ok())
        .ok_or("not a snapshot")?;
    if version == 0 {
        return Err("not a snapshot".into());
    }
    let rest = &file[first + 1..];
    let second = rest
        .iter()
        .take(MAX_META)
        .position(|b| *b == b'\n')
        .ok_or("its description is cut short")?;
    let json = std::str::from_utf8(&rest[..second]).map_err(|_| "its description is not text")?;
    Ok((Meta::from_json(json)?, first + 1 + second + 1))
}

/// Only the description, from the start of a file (`head` of it is
/// enough).
pub fn read_meta(start: &[u8]) -> Result<Meta, String> {
    head(start).map(|(meta, _)| meta)
}

/// The description and the box's bytes, checked against the length and
/// sum the file states.
#[cfg(any(target_os = "macos", windows, test))]
pub fn decode(file: &[u8]) -> Result<(Meta, Vec<u8>), String> {
    let (meta, at) = head(file)?;
    let data = &file[at..];
    if meta.bytes != 0 && meta.bytes != data.len() as u64 {
        return Err(format!(
            "damaged: {} bytes, the file says {}",
            data.len(),
            meta.bytes
        ));
    }
    if !meta.sha256.is_empty() && !meta.sha256.eq_ignore_ascii_case(&sha256(data)) {
        return Err("damaged: its bytes do not match their sum".into());
    }
    if data.is_empty() {
        return Err("it holds no project".into());
    }
    Ok((meta, data.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> Meta {
        Meta {
            name: "Digitone II 2026-12-21 14.05".into(),
            device_type: "Digitone II".into(),
            usb_pid: 0x0b34,
            model: "Digitone II".into(),
            firmware: "stock".into(),
            saved_at: 1_798_000_000,
            ..Meta::default()
        }
    }

    /// Bytes as a box's project might be: every value, a trailer-like
    /// tail, newlines inside.
    fn data() -> Vec<u8> {
        (0..70_000u32)
            .map(|i| (i * 31 % 256) as u8)
            .chain(*b"\n\nMTRL\0\n")
            .collect()
    }

    #[test]
    fn the_box_s_bytes_come_back_byte_for_byte() {
        let file = encode(&meta(), &data()).unwrap();
        assert!(file.starts_with(b"FADES-SNAPSHOT 1\n{"));
        let (m, d) = decode(&file).unwrap();
        assert_eq!(d, data());
        assert_eq!(m.bytes, data().len() as u64);
        assert_eq!(m.sha256, sha256(&data()));
        assert_eq!(
            Meta {
                bytes: 0,
                sha256: String::new(),
                ..m
            },
            meta()
        );
        assert_eq!(read_meta(&file[..400]).unwrap().name, meta().name);
    }

    #[test]
    fn damage_is_found() {
        let file = encode(&meta(), &data()).unwrap();
        assert!(decode(&file[..file.len() - 1]).is_err(), "cut short");
        let mut flipped = file.clone();
        let last = flipped.len() - 10;
        flipped[last] ^= 1;
        assert!(decode(&flipped).unwrap_err().contains("sum"));
        assert!(decode(b"something else\n{}\nxx").is_err());
        assert!(decode(b"FADES-SNAPSHOT 1\n{\"name\":").is_err());
        assert!(decode(b"FADES-SNAPSHOT 1\n[1,2]\nxx").is_err());
        assert!(decode(b"FADES-SNAPSHOT 1\n{}\n").is_err(), "no bytes");
    }

    #[test]
    fn a_description_is_read_field_by_field() {
        let file = b"FADES-SNAPSHOT 1\n{\"name\":\"Old\",\"usb_pid\":\"not a number\",\"unknown\":3,\"device_type\":\"Wishes\"}\nBYTES";
        let (m, d) = decode(file).unwrap();
        assert_eq!(
            (m.name.as_str(), m.device_type.as_str(), m.usb_pid),
            ("Old", "Wishes", 0)
        );
        assert_eq!(d, b"BYTES", "no length or sum stated: nothing to check");
        let later = b"FADES-SNAPSHOT 2\n{\"name\":\"New\",\"bytes\":1}\nX";
        assert_eq!(
            decode(later).unwrap().0.name,
            "New",
            "a later version reads"
        );
    }
}
