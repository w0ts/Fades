//! Remembers a track's computed waveform so an export never decodes it twice
//!, whichever key it goes to. One small file per track in the
//! app's folder, keyed by the track's path; it carries the file's `size:mtime_ns` and the
//! analysis version, so an edited file or a better analysis misses.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::manifest::audio_fingerprint;
use crate::waveform::{WAVEFORM_VERSION, Waveform};

const MAGIC: &[u8; 4] = b"BSWF";

/// The cache in `dir`.
#[derive(Debug, Clone)]
pub struct WaveformCache {
    dir: PathBuf,
}

impl WaveformCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn file_for(&self, source: &Path) -> PathBuf {
        let digest = Sha256::digest(source.to_string_lossy().as_bytes());
        let name = digest[..16].iter().fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        });
        self.dir.join(format!("{name}.wf"))
    }

    /// The waveform stored for `source`, when it is still the same file and analysis.
    pub fn load(&self, source: &Path) -> Option<Waveform> {
        let raw = std::fs::read(self.file_for(source)).ok()?;
        let (fingerprint, path, wave) = decode(&raw)?;
        (path == source.to_string_lossy() && fingerprint == audio_fingerprint(source))
            .then_some(wave)
    }

    /// Keeps `wave` for `source`. A failure only costs a decode next time.
    pub fn store(&self, source: &Path, wave: &Waveform) {
        let data = encode(&audio_fingerprint(source), &source.to_string_lossy(), wave);
        let target = self.file_for(source);
        let written = std::fs::create_dir_all(&self.dir)
            .map_err(crate::io_error(&self.dir))
            .and_then(|()| crate::write_atomic(&target, &data));
        if let Err(e) = written {
            log::warn!("waveform cache: {e}");
        }
    }
}

fn put_text(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn encode(fingerprint: &str, path: &str, w: &Waveform) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&WAVEFORM_VERSION.to_le_bytes());
    put_text(&mut out, fingerprint);
    put_text(&mut out, path);
    for list in [&w.preview, &w.detail] {
        out.extend_from_slice(&(list.len() as u32).to_le_bytes());
        out.extend(list.iter().map(|&h| h.clamp(0, 255) as u8));
    }
    out.extend_from_slice(&(w.colour.len() as u32).to_le_bytes());
    for &(r, g, b) in &w.colour {
        out.extend([r, g, b].map(|c| c.clamp(0, 255) as u8));
    }
    out
}

struct Reader<'a> {
    raw: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.raw.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn bytes(&mut self, each: usize) -> Option<&[u8]> {
        let n = self.u32()? as usize;
        self.take(n.checked_mul(each)?)
    }
}

fn decode(raw: &[u8]) -> Option<(String, String, Waveform)> {
    let mut r = Reader { raw, at: 0 };
    if r.take(4)? != MAGIC || r.u32()? != WAVEFORM_VERSION {
        return None;
    }
    let fingerprint = r.text()?;
    let path = r.text()?;
    let preview = r.bytes(1)?.iter().map(|&b| i32::from(b)).collect();
    let detail = r.bytes(1)?.iter().map(|&b| i32::from(b)).collect();
    let colour = r
        .bytes(3)?
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[r, g, b]| (i32::from(r), i32::from(g), i32::from(b)))
        .collect();
    Some((
        fingerprint,
        path,
        Waveform {
            preview,
            detail,
            colour,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_waveform_comes_back_until_the_file_changes() {
        let dir = tempfile::tempdir().expect("dir");
        let audio = dir.path().join("a.wav");
        std::fs::write(&audio, b"one").expect("write");
        let cache = WaveformCache::new(dir.path().join("cache"));
        let wave = Waveform {
            preview: vec![1, 2, 31],
            detail: vec![3, 4],
            colour: vec![(1, 2, 3), (7, 0, 7)],
        };
        assert_eq!(cache.load(&audio), None);
        cache.store(&audio, &wave);
        assert_eq!(cache.load(&audio), Some(wave));
        std::fs::write(&audio, b"longer").expect("write");
        assert_eq!(cache.load(&audio), None);
        assert!(decode(b"BSWF").is_none());
    }
}
