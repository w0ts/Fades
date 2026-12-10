use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::Error;

use crate::quality::{Quality, quality};

/// The network of htdemucs (MIT), without its spectral parts
/// (`crate::spectral` does those), built by `scripts/export_stem_model.py`
/// and attached to every release. Computers use the 7.8 s window model; an
/// iOS device with little memory the 3.9 s one (`Quality::Short`), exported
/// by `scripts/export_stem_model_short.py`, because the long one needs more
/// memory than a 4 GB iPad has. The app builds the download address from
/// the models release and the file name, so the short file must be uploaded
/// to that release under `IOS_MODEL_FILE`.
pub(crate) const DESKTOP_MODEL_FILE: &str = "htdemucs_core.onnx";
pub(crate) const DESKTOP_MODEL_SHA256: &str =
    "38bd6792fa6973477285c9991ac04685a410c3f93c684905969362231b8e1440";
pub(crate) const DESKTOP_MODEL_SIZE: u64 = 85_319_898;

/// The 3.9 s window model (segment 171,990). Not hosted yet: it must be
/// uploaded to the models release under this name before the short model
/// can be downloaded.
pub(crate) const IOS_MODEL_FILE: &str = "htdemucs_core_171990.onnx";
pub(crate) const IOS_MODEL_SHA256: &str =
    "e1c081f0ef5afc9ae3cc60729a40c61cde2c759a8287d5d718e06d2c98de85ca";
pub(crate) const IOS_MODEL_SIZE: u64 = 171_416_053;

fn sha256(mut reader: impl Read) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    }))
}

/// A file the app downloads: where from, and what it must hash to.
#[derive(Debug, Clone, Copy)]
pub struct Download<'a> {
    pub url: &'a str,
    pub sha256: &'a str,
    /// Expected size, for the progress when the server does not say.
    pub size: u64,
}

/// The separation model file published at `url`, for the quality new
/// separations use now.
pub fn stem_model(url: &str) -> Download<'_> {
    quality().download(url)
}

/// The file name of the separation model new separations use now.
pub fn model_file() -> &'static str {
    quality().model_file()
}

/// The size in bytes of that model.
pub fn model_size() -> u64 {
    quality().model_size()
}

/// Whether the file at `path` is the separation model of `quality`.
pub fn verify(quality: Quality, path: &Path) -> bool {
    matches(&quality.download(""), path)
}

/// Downloads the separation model of `quality` from `url` to `path`.
pub fn download(
    quality: Quality,
    url: &str,
    path: &Path,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    fetch(&quality.download(url), path, progress, cancel)
}

/// Whether the file at `path` hashes to what `spec` expects.
pub fn matches(spec: &Download, path: &Path) -> bool {
    std::fs::File::open(path)
        .and_then(sha256)
        .is_ok_and(|h| h == spec.sha256)
}

/// Downloads `spec` to `path`; nothing is left at `path` unless the whole
/// file arrived and matches its hash.
pub fn fetch(
    spec: &Download,
    path: &Path,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let partial = path.with_extension("part");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let response = ureq::get(spec.url)
        .call()
        .map_err(|e| Error::Download(e.to_string()))?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(spec.size);
    let mut body = response.into_body().into_reader();
    let mut file = std::fs::File::create(&partial)?;
    let mut buf = vec![0; 1 << 16];
    let mut got = 0;
    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            break Err(Error::Cancelled);
        }
        match body.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                file.write_all(&buf[..n])?;
                got += n as u64;
                progress(got, total);
            }
            Err(e) => break Err(Error::Download(e.to_string())),
        }
    };
    drop(file);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    if !matches(spec, &partial) {
        let _ = std::fs::remove_file(&partial);
        return Err(Error::Checksum);
    }
    std::fs::rename(&partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_refuses_other_files() {
        assert_eq!(
            sha256(&b"abc"[..]).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dir = std::env::temp_dir().join(format!("fades-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join(DESKTOP_MODEL_FILE);
        std::fs::write(&fake, b"not a model").unwrap();
        for q in [Quality::Long, Quality::Short] {
            assert!(!verify(q, &fake));
            assert!(!verify(q, &dir.join("missing.onnx")));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn each_quality_has_its_own_model() {
        assert_ne!(IOS_MODEL_FILE, DESKTOP_MODEL_FILE);
        assert_ne!(IOS_MODEL_SHA256, DESKTOP_MODEL_SHA256);
        for hash in [IOS_MODEL_SHA256, DESKTOP_MODEL_SHA256] {
            assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        assert_eq!(Quality::Long.model_file(), DESKTOP_MODEL_FILE);
        assert_eq!(Quality::Short.model_file(), IOS_MODEL_FILE);
        assert_eq!(Quality::Long.model_size(), DESKTOP_MODEL_SIZE);
        assert_eq!(Quality::Short.model_size(), IOS_MODEL_SIZE);
    }
}
