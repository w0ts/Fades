//! An audio recording's track list on disk: a small JSON file of our own
//! beside the recording, with its name (`Recording_….wav` has
//! `Recording_….ftracks`). It is read field by field: what cannot be read is
//! left at its default, what is not known is ignored.

use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{ListedTrack, TrackList};
use crate::set_file::tolerant;

pub const EXTENSION: &str = "ftracks";
const FORMAT: &str = "fades.tracklist";
const VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    format: String,
    version: u32,
    app_version: String,
    /// The recording's length.
    length_s: f64,
    /// [`ListedTrack`]s, each read on its own.
    tracks: Vec<serde_json::Value>,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            length_s: 0.0,
            tracks: Vec::new(),
        }
    }
}

/// Where the track list of `recording` is.
pub fn beside(recording: &Path) -> PathBuf {
    recording.with_extension(EXTENSION)
}

/// Writes the track list of `recording` through a file beside it, renamed
/// once whole. `flush` waits until it is on the disk: for the last write,
/// not for those made while the recording goes on.
pub fn write(recording: &Path, list: &TrackList, flush: bool) -> io::Result<()> {
    let tracks: Result<Vec<_>, _> = list.tracks.iter().map(serde_json::to_value).collect();
    let stored = Stored {
        length_s: list.length_s,
        tracks: tracks?,
        ..Stored::default()
    };
    let path = beside(recording);
    let temporary = path.with_extension(format!("{EXTENSION}.writing"));
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(&stored)?)?;
    if flush {
        file.sync_all()?;
    }
    drop(file);
    std::fs::rename(&temporary, &path)
}

/// The track list of `recording`; `None` when none was kept.
///
/// # Errors
/// There is one and it cannot be read.
pub fn read(recording: &Path) -> io::Result<Option<TrackList>> {
    let bytes = match std::fs::read(beside(recording)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // Not JSON at all: an error, not an empty list.
    serde_json::from_slice::<serde::de::IgnoredAny>(&bytes)?;
    let stored: Stored = tolerant(&bytes);
    let tracks = stored.tracks.iter().filter(|t| t.is_object());
    Ok(Some(TrackList {
        length_s: stored.length_s,
        tracks: tracks
            .map(|t| tolerant::<ListedTrack>(t.to_string().as_bytes()))
            .collect(),
    }))
}

/// Deletes the track list of `recording`, which was deleted.
pub fn remove(recording: &Path) {
    match std::fs::remove_file(beside(recording)) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            log::warn!(
                "cannot delete the track list of {}: {e}",
                recording.display()
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let name = format!("fades-track-list-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            drop(std::fs::remove_dir_all(&dir));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_list_comes_back_as_it_was_written() {
        let dir = Dir::new("round-trip");
        let recording = dir.0.join("Mix.wav");
        assert_eq!(read(&recording).unwrap(), None, "none kept");
        let list = TrackList {
            length_s: 61.5,
            tracks: vec![ListedTrack {
                uid: Some("abc".into()),
                artist: "Ann".into(),
                title: "One".into(),
                length_s: 300.0,
                deck: 1,
                in_s: 0.25,
                out_s: 61.5,
            }],
        };
        write(&recording, &TrackList::default(), false).unwrap();
        write(&recording, &list, true).unwrap();
        assert_eq!(read(&recording).unwrap(), Some(list));
        let files = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(files, 1, "nothing left beside Mix.ftracks");
        remove(&recording);
        assert_eq!(read(&recording).unwrap(), None);
        remove(&recording);
    }

    #[test]
    fn unknown_and_missing_fields_and_bad_entries_are_passed_over() {
        let dir = Dir::new("tolerant");
        let recording = dir.0.join("Mix.mp3");
        let text = r#"{"version": 7, "later": {"a": 1}, "length_s": "long", "tracks": [
            {"title": "One", "deck": "B", "in_s": 2.5, "colour": 3},
            17,
            {"artist": "Bob", "out_s": 9.0}
        ]}"#;
        std::fs::write(beside(&recording), text).unwrap();
        let list = read(&recording).unwrap().unwrap();
        assert_eq!(list.length_s, 0.0);
        let one = ListedTrack {
            title: "One".into(),
            in_s: 2.5,
            ..ListedTrack::default()
        };
        let bob = ListedTrack {
            artist: "Bob".into(),
            out_s: 9.0,
            ..ListedTrack::default()
        };
        assert_eq!(list.tracks, [one, bob]);
        std::fs::write(beside(&recording), "half a fi").unwrap();
        assert!(read(&recording).is_err());
    }

    #[test]
    fn it_is_not_music() {
        assert!(!crate::is_audio(&beside(Path::new("/r/Mix.wav"))));
    }
}
