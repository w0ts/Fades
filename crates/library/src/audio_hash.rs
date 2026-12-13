//! The hash of a file's audio only (`fades_formats::payload`), which tag
//! edits leave as it is: the identity of a track, and the key under which
//! the library keeps what it knows of a file whatever its name, place or
//! tags. A file of a format not known there is hashed whole.

use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::Path;

use fades_formats::payload::{self, Span};

use crate::storage::Hasher;

/// The two hashes of a file, from one read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileHashes {
    /// Of every byte (`storage::file_hash`): the identity earlier versions
    /// gave a track.
    pub whole: [u32; 4],
    /// Of the audio only.
    pub audio: [u32; 4],
}

/// The hash of the audio of the file at `path`.
pub fn audio_hash(path: &Path) -> io::Result<[u32; 4]> {
    hash(path, false).map(|h| h.audio)
}

/// The hash of the file's audio and of all its bytes, read once.
pub fn file_hashes(path: &Path) -> io::Result<FileHashes> {
    hash(path, true)
}

/// How many bytes of the file are audio: cheap (only the tags and headers
/// are read), to tell files apart before hashing them.
pub fn audio_len(path: &Path) -> io::Result<u64> {
    let mut file = std::fs::File::open(path)?;
    Ok(match payload::audio_spans(&mut file)? {
        Some(spans) => payload::spans_len(&spans),
        None => file.metadata()?.len(),
    })
}

fn hash(path: &Path, whole_too: bool) -> io::Result<FileHashes> {
    let mut file = std::fs::File::open(path)?;
    let spans = payload::audio_spans(&mut file)?;
    file.seek(SeekFrom::Start(0))?;
    let mut whole = Hasher::new();
    let mut audio = Hasher::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut at = 0u64;
    loop {
        let n = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let chunk = &buffer[..n];
        if whole_too || spans.is_none() {
            whole.update(chunk);
        }
        if let Some(spans) = &spans {
            feed(&mut audio, spans, at, chunk);
        }
        at += n as u64;
    }
    let whole = whole.finish();
    Ok(FileHashes {
        whole,
        audio: if spans.is_some() {
            audio.finish()
        } else {
            whole
        },
    })
}

/// Hashes the parts of `chunk` (bytes from `at` in the file) inside `spans`.
fn feed(hasher: &mut Hasher, spans: &[Span], at: u64, chunk: &[u8]) {
    let end = at + chunk.len() as u64;
    for span in spans {
        let (from, to) = (span.start.max(at), span.end.min(end));
        if from < to {
            let range =
                usize::try_from(from - at).unwrap_or(0)..usize::try_from(to - at).unwrap_or(0);
            hasher.update(&chunk[range]);
        }
    }
}

#[cfg(test)]
mod tests {
    use fades_formats::nml::KeyNotation;

    use super::*;
    use crate::TextField;
    use crate::storage::{file_hash, hash};
    use crate::test_files::{FORMATS, one, scratch};

    #[test]
    fn spans_across_buffers_hash_as_if_joined() {
        let data: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        let spans = [10..20, 990..1010, 4000..5000];
        let mut joined = Vec::new();
        for s in &spans {
            joined.extend_from_slice(&data[s.start as usize..s.end as usize]);
        }
        let mut hasher = Hasher::new();
        for (i, chunk) in data.chunks(1000).enumerate() {
            feed(&mut hasher, &spans, i as u64 * 1000, chunk);
        }
        assert_eq!(hasher.finish(), hash(&joined));
    }

    #[test]
    fn tag_edits_by_the_tag_writer_leave_the_audio_hash_as_it_was() {
        let dir = scratch("audio-hash-edit");
        for (name, make) in FORMATS {
            let (mut lib, id, path) = one(&dir, name, &make());
            let before = file_hashes(&path).unwrap();
            lib.set_text(id, TextField::Title, "A much longer title than before")
                .unwrap();
            lib.set_text(id, TextField::Artist, "Bob").unwrap();
            lib.write_tags(id, KeyNotation::OpenKey).unwrap();
            let after = file_hashes(&path).unwrap();
            assert_ne!(after.whole, before.whole, "{name}: the file was written");
            assert_eq!(after.audio, before.audio, "{name}");
            assert_eq!(audio_len(&path).unwrap(), {
                let mut f = std::fs::File::open(&path).unwrap();
                payload::spans_len(&payload::audio_spans(&mut f).unwrap().unwrap())
            });
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn other_audio_hashes_otherwise() {
        let dir = scratch("audio-hash-other");
        for (name, make) in FORMATS {
            let path = dir.join(name);
            std::fs::write(&path, make()).unwrap();
            let one = audio_hash(&path).unwrap();
            let mut bytes = make();
            let last = bytes.len() - 1;
            bytes[last] ^= 0x01;
            std::fs::write(&path, bytes).unwrap();
            assert_ne!(audio_hash(&path).unwrap(), one, "{name}");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_file_of_an_unknown_kind_is_hashed_whole() {
        let dir = scratch("audio-hash-unknown");
        let path = dir.join("notes.txt");
        std::fs::write(&path, b"not audio at all").unwrap();
        let h = file_hashes(&path).unwrap();
        assert_eq!(h.audio, h.whole);
        assert_eq!(h.whole, file_hash(&path).unwrap());
        assert_eq!(audio_len(&path).unwrap(), 16);
        assert!(audio_hash(&dir.join("missing.mp3")).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    /// Gives `path` a title and a long comment of another program's making.
    fn edit_tags(path: &Path) -> Result<(), String> {
        use lofty::config::WriteOptions;
        use lofty::file::TaggedFileExt as _;
        use lofty::tag::{Accessor as _, Tag, TagExt as _};
        let mut file = lofty::read_from_path(path).map_err(|e| e.to_string())?;
        let kind = file.primary_tag_type();
        if file.primary_tag_mut().is_none() {
            file.insert_tag(Tag::new(kind));
        }
        let tag = file.primary_tag_mut().ok_or("no tag")?;
        tag.set_title("Edited elsewhere".into());
        tag.set_comment("x".repeat(9_000));
        tag.save_to_path(path, WriteOptions::default())
            .map_err(|e| e.to_string())
    }

    /// The audio hash of copies of real files before and after their tags are edited.
    /// The files in `FADES_AUDIO_HASH_DIR` are only read: the edits are made on copies.
    #[test]
    #[ignore = "needs FADES_AUDIO_HASH_DIR pointing to a folder of audio files"]
    fn real_files_keep_their_audio_hash_through_tag_edits() {
        let from = std::env::var("FADES_AUDIO_HASH_DIR").expect("FADES_AUDIO_HASH_DIR");
        let dir = scratch("audio-hash-real");
        let mut held = 0;
        for entry in std::fs::read_dir(from).unwrap() {
            let source = entry.unwrap().path();
            let copy = dir.join(source.file_name().unwrap());
            std::fs::copy(&source, &copy).unwrap();
            let before = file_hashes(&copy).unwrap();
            if let Err(why) = edit_tags(&copy) {
                println!("{}: not edited: {why}", copy.display());
                continue;
            }
            let after = file_hashes(&copy).unwrap();
            println!(
                "{}: whole {}, audio {}",
                copy.display(),
                if after.whole == before.whole {
                    "same"
                } else {
                    "changed"
                },
                if after.audio == before.audio {
                    "same"
                } else {
                    "CHANGED"
                },
            );
            assert_ne!(after.whole, before.whole, "{}", copy.display());
            assert_eq!(after.audio, before.audio, "{}", copy.display());
            held += 1;
        }
        println!("{held} files kept their audio hash");
        std::fs::remove_dir_all(dir).ok();
    }
}
