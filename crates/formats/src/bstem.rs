use serde::{Deserialize, Serialize};

use crate::stem::StemInfo;

/// The extension of the stem files the app writes.
pub const EXTENSION: &str = "fstem";

/// The extension the same files had under the app's earlier name: still
/// read, never written.
pub const EARLIER_EXTENSION: &str = "bstem";

/// The version of the file format. Version 1 files written before
/// [`Header::separation`] existed read as made by
/// [`Separation::earliest`].
pub const VERSION: u32 = 1;

const MAGIC: &[u8; 8] = b"BSPNSTEM";

/// The longest header read by [`read_header`]: far more than any header.
const MAX_HEADER: u64 = 1 << 20;

/// What separated the stems of a file: the version of the separation
/// (raised whenever its output changes) and the identity of its model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Separation {
    pub version: u32,
    /// The model's SHA-256, as verified before it runs.
    pub model: String,
}

impl Separation {
    /// What made the files written before separations were recorded: the
    /// earliest version, an unknown model.
    pub fn earliest() -> Self {
        Self {
            version: 0,
            model: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub version: u32,
    pub rate: u32,
    pub frames: u64,
    pub pre_skip: u32,
    pub stems: Vec<StemInfo>,
    /// What separated the stems; absent from earlier files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separation: Option<Separation>,
}

impl Header {
    /// What separated the stems: [`Separation::earliest`] for a file that
    /// does not say.
    pub fn separated_by(&self) -> Separation {
        self.separation.clone().unwrap_or_else(Separation::earliest)
    }
}

/// Whether stems should be separated again: those made by an earlier
/// separation, or by the same version with another model. `made_by` is
/// `None` for stems Fades did not separate (another application's file,
/// the user's own): never stale. Stems from a later version (a newer app)
/// are kept.
pub fn stale(made_by: Option<&Separation>, current: &Separation) -> bool {
    made_by.is_some_and(|made| {
        made.version < current.version
            || (made.version == current.version && made.model != current.model)
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct StemFile {
    pub header: Header,
    pub packets: Vec<Vec<Vec<u8>>>,
}

impl StemFile {
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        let json = serde_json::to_vec(&self.header).ok()?;
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&u32::try_from(json.len()).ok()?.to_le_bytes());
        out.extend_from_slice(&json);
        for stem in &self.packets {
            out.extend_from_slice(&u32::try_from(stem.len()).ok()?.to_le_bytes());
            for packet in stem {
                out.extend_from_slice(&u16::try_from(packet.len()).ok()?.to_le_bytes());
                out.extend_from_slice(packet);
            }
        }
        Some(out)
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader { bytes, at: 0 };
        let header = r.header()?;
        let packets = (0..header.stems.len())
            .map(|_| {
                let count = r.u32()? as usize;
                (0..count)
                    .map(|_| {
                        let len = usize::from(r.u16()?);
                        r.take(len).map(<[u8]>::to_vec)
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { header, packets })
    }
}

pub fn header(bytes: &[u8]) -> Option<Header> {
    Reader { bytes, at: 0 }.header()
}

/// The header of the stem file at `path`, reading only its first bytes.
pub fn read_header(path: &std::path::Path) -> Option<Header> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut start = [0u8; MAGIC.len() + 4];
    file.read_exact(&mut start).ok()?;
    let len = u32::from_le_bytes(start[MAGIC.len()..].try_into().ok()?);
    let mut bytes = start.to_vec();
    file.take(u64::from(len).min(MAX_HEADER))
        .read_to_end(&mut bytes)
        .ok()?;
    header(&bytes)
}

pub fn is_own_stem_file(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.eq_ignore_ascii_case(EXTENSION) || e.eq_ignore_ascii_case(EARLIER_EXTENSION)
    })
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let out = self.bytes.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        Some(out)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn header(&mut self) -> Option<Header> {
        if self.take(MAGIC.len())? != MAGIC {
            return None;
        }
        let len = self.u32()? as usize;
        serde_json::from_slice(self.take(len)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> StemFile {
        let info = |name: &str| StemInfo {
            name: name.into(),
            color: "#102030".into(),
        };
        StemFile {
            header: Header {
                version: VERSION,
                rate: 48_000,
                frames: 96_000,
                pre_skip: 312,
                stems: vec![info("Drums"), info("Bass"), info("Other"), info("Vocals")],
                separation: Some(Separation {
                    version: 3,
                    model: "abc123".into(),
                }),
            },
            packets: vec![
                vec![vec![1, 2, 3], vec![]],
                vec![vec![4; 300]],
                vec![],
                vec![vec![5], vec![6], vec![7]],
            ],
        }
    }

    #[test]
    fn a_stem_file_reads_back_as_written() {
        let f = file();
        let bytes = f.to_bytes().unwrap();
        assert!(bytes.starts_with(MAGIC));
        assert_eq!(StemFile::parse(&bytes), Some(f.clone()));
        assert_eq!(header(&bytes), Some(f.header));
    }

    #[test]
    fn the_separation_reads_back_and_files_without_it_read_as_the_earliest() {
        let f = file();
        let bytes = f.to_bytes().unwrap();
        assert_eq!(
            header(&bytes).unwrap().separated_by(),
            Separation {
                version: 3,
                model: "abc123".into()
            }
        );
        let mut older = f.clone();
        older.header.separation = None;
        let bytes = older.to_bytes().unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("separation"),
            "nothing written without it"
        );
        let read = StemFile::parse(&bytes).unwrap();
        assert_eq!(read, older);
        assert_eq!(read.header.separated_by(), Separation::earliest());
    }

    #[test]
    fn a_version_1_header_from_before_separations_still_reads() {
        let json = br##"{"version":1,"rate":48000,"frames":10,"pre_skip":312,"stems":[{"name":"Drums","color":"#FD6C38"}]}"##;
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&u32::try_from(json.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(json);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let read = StemFile::parse(&bytes).unwrap();
        assert_eq!(read.header.version, 1);
        assert_eq!(read.header.separation, None);
        assert_eq!(read.header.separated_by(), Separation::earliest());
    }

    #[test]
    fn stems_are_stale_when_an_earlier_separation_or_another_model_made_them() {
        let current = Separation {
            version: 2,
            model: "new".into(),
        };
        let made = |version, model: &str| Separation {
            version,
            model: model.into(),
        };
        assert!(!stale(Some(&current), &current), "current");
        assert!(stale(Some(&made(1, "new")), &current), "earlier version");
        assert!(stale(Some(&made(2, "old")), &current), "other model");
        assert!(
            stale(Some(&Separation::earliest()), &current),
            "files from before versions"
        );
        assert!(
            !stale(Some(&made(3, "newer")), &current),
            "a newer app's stems are kept"
        );
        assert!(!stale(None, &current), "not separated by Fades: never");
    }

    #[test]
    fn the_header_is_read_from_the_start_of_a_file() {
        let dir = std::env::temp_dir().join(format!("fades-bstem-head-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.fstem");
        let f = file();
        std::fs::write(&path, f.to_bytes().unwrap()).unwrap();
        assert_eq!(read_header(&path), Some(f.header));
        std::fs::write(&path, b"BSPNSTEM").unwrap();
        assert_eq!(read_header(&path), None, "cut");
        assert_eq!(read_header(&dir.join("missing.fstem")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_or_cut_files_are_not_read() {
        let bytes = file().to_bytes().unwrap();
        assert_eq!(StemFile::parse(&bytes[..bytes.len() - 1]), None);
        assert_eq!(header(&bytes[..10]), None);
        let mut other = bytes.clone();
        other[0] = b'X';
        assert_eq!(StemFile::parse(&other), None);
        assert_eq!(StemFile::parse(&[]), None);
    }

    #[test]
    fn a_packet_too_long_is_refused() {
        let mut f = file();
        f.packets[0].push(vec![0; 70_000]);
        assert_eq!(f.to_bytes(), None);
    }

    #[test]
    fn own_stem_files_go_by_their_extension() {
        assert!(is_own_stem_file(std::path::Path::new("/s/001/ABC.fstem")));
        assert!(is_own_stem_file(std::path::Path::new("ABC.FSTEM")));
        assert!(is_own_stem_file(std::path::Path::new("/s/001/ABC.bstem")));
        assert!(is_own_stem_file(std::path::Path::new("ABC.BSTEM")));
        assert!(!is_own_stem_file(std::path::Path::new("ABC.stem.mp4")));
    }
}
