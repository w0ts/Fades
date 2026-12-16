//! Our record beside the database (`track-kommander.json`), so a later export can tell what
//! changed: each track's audio and everything about it that reaches the key, fingerprinted
//! apart. Its name and layout are those of earlier keys, so an
//! export carries on from them.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::track::DeviceTrack;

pub const MANIFEST_NAME: &str = "track-kommander.json";
pub const DB_DIR: &str = "PIONEER/rekordbox";
/// Raised when what is written for an unchanged track changes.
pub const MANIFEST_VERSION: i64 = 5;

/// Device path -> {`all`, `audio`, `hash`, `offset_ms`, `source`}: `source` is the library
/// track the file came from, `hash` its content hash (ours only; an entry written before has
/// none), `offset_ms` the timing nudge its analysis files were written with (ours only; an
/// entry without it was written with none).
pub type Manifest = BTreeMap<String, BTreeMap<String, String>>;

/// The entry field holding the offset its analysis files were written with.
pub const OFFSET_FIELD: &str = "offset_ms";
/// The entry field holding the library path of the track the file came from.
pub const SOURCE_FIELD: &str = "source";
/// The entry field holding the content hash of the file (the one Fades files stems under).
pub const HASH_FIELD: &str = "hash";
/// The entry field holding the audio file's fingerprint ([`audio_fingerprint`]).
pub const AUDIO_FIELD: &str = "audio";

/// The file's size, as an audio fingerprint gives it.
pub fn size_of_audio(fingerprint: &str) -> Option<u64> {
    fingerprint.split_once(':')?.0.parse().ok()
}

/// The content hashes `manifest` records, by source path and audio fingerprint.
pub fn recorded_hashes(manifest: &Manifest) -> HashMap<(String, String), String> {
    manifest
        .values()
        .filter_map(|e| {
            let source = e.get(SOURCE_FIELD)?;
            let audio = e.get(AUDIO_FIELD)?;
            let hash = e.get(HASH_FIELD)?;
            Some(((source.clone(), audio.clone()), hash.clone()))
        })
        .collect()
}

/// The content hash of `source` (whose fingerprint is `audio`): the one recorded for the same
/// file unchanged, else read from the whole file. `None` when the file cannot be read.
pub fn content_hash<S: std::hash::BuildHasher>(
    recorded: &HashMap<(String, String), String, S>,
    source: &Path,
    audio: &str,
) -> Option<String> {
    let key = (source.to_string_lossy().into_owned(), audio.to_owned());
    if let Some(hash) = recorded.get(&key) {
        return Some(hash.clone());
    }
    size_of_audio(audio)?;
    match fades_library::storage::track_hash(None, source) {
        Ok(hash) => Some(fades_library::storage::hash_text(hash)),
        Err(e) => {
            log::warn!("cannot hash {}: {e}", source.display());
            None
        }
    }
}

/// An offset as an entry holds it.
pub fn offset_text(offset_ms: f64) -> String {
    format!("{offset_ms}")
}

/// The offset of `device_path`'s analysis files, as `manifest` says; 0 when it says none.
pub fn offset_of(manifest: &Manifest, device_path: &str) -> f64 {
    manifest
        .get(device_path)
        .and_then(|e| e.get(OFFSET_FIELD))
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|o| o.is_finite())
        .unwrap_or(0.0)
}

/// What an export has to do to one track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Not on the key: copy, analyse, write.
    New,
    /// The audio changed: everything is redone.
    Full,
    /// Only cues or tags changed: the waveform on the key is reused.
    Cues,
    Unchanged,
}

/// The audio file itself: its size and nanosecond modification time.
pub fn audio_fingerprint(source: &Path) -> String {
    let Ok(meta) = std::fs::metadata(source) else {
        return "missing".into();
    };
    let ns = meta
        .modified()
        .ok()
        .map_or(0, |t| match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => i128::try_from(d.as_nanos()).unwrap_or(i128::MAX),
            Err(e) => -i128::try_from(e.duration().as_nanos()).unwrap_or(i128::MAX),
        });
    format!("{}:{ns}", meta.len())
}

/// Everything about a track that reaches the key.
pub fn track_fingerprint(t: &DeviceTrack) -> String {
    let mut cues: Vec<_> = t.cues.iter().collect();
    cues.sort_by_key(|c| (c.hot_cue, c.time_ms));
    let cues = cues
        .iter()
        .map(|c| {
            // A colour or a name is added only when the cue has one, so a cue without
            // either fingerprints as the earlier app's does.
            let mut one = format!("{}@{}+{}", c.hot_cue, c.time_ms, c.loop_end_ms.unwrap_or(0));
            if let Some((r, g, b)) = c.rgb {
                let _ = write!(one, "#{r:02x}{g:02x}{b:02x}");
            }
            if !c.comment.is_empty() {
                let _ = write!(one, "~{}", c.comment);
            }
            one
        })
        .collect::<Vec<_>>()
        .join(";");
    let parts = [
        audio_fingerprint(&t.source),
        t.title.clone(),
        t.artist.clone(),
        t.album.clone(),
        t.genre.clone(),
        t.key.clone(),
        format!("{:.4}", t.bpm),
        t.duration_s.to_string(),
        t.bitrate_kbps.to_string(),
        t.rating.to_string(),
        t.year.to_string(),
        format!("{:.3}", t.first_beat_ms),
        cues,
    ];
    let digest = Sha256::digest(parts.join("\u{1f}").as_bytes());
    digest[..16].iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The manifest of the key at `dest`; empty when absent, older or unreadable.
pub fn read_manifest(dest: &Path) -> Manifest {
    let path = dest.join(DB_DIR).join(MANIFEST_NAME);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Manifest::new();
    };
    parse_manifest(&text)
}

pub fn parse_manifest(text: &str) -> Manifest {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Manifest::new();
    };
    let version = value.get("version").and_then(serde_json::Value::as_f64);
    let Some(tracks) = value.get("tracks").and_then(serde_json::Value::as_object) else {
        return Manifest::new();
    };
    if version != Some(MANIFEST_VERSION as f64) {
        return Manifest::new();
    }
    tracks
        .iter()
        .filter_map(|(k, v)| {
            let entry = v.as_object()?;
            let fields = entry
                .iter()
                .filter_map(|(f, s)| Some((f.clone(), s.as_str()?.to_owned())))
                .collect();
            Some((k.clone(), fields))
        })
        .collect()
}

/// Writes the manifest; a failure only makes the next export slower.
pub fn write_manifest(dest: &Path, tracks: &Manifest) {
    let dir = dest.join(DB_DIR);
    let path = dir.join(MANIFEST_NAME);
    let written =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, render_manifest(tracks)));
    if let Err(e) = written {
        log::warn!("could not write {}: {e}", path.display());
    }
}

/// The manifest as Python's `json.dumps(indent=1, sort_keys=True)` writes it.
pub fn render_manifest(tracks: &Manifest) -> String {
    let mut out = String::from("{\n \"tracks\": ");
    if tracks.is_empty() {
        out.push_str("{}");
    } else {
        out.push_str("{\n");
        for (i, (path, entry)) in tracks.iter().enumerate() {
            let _ = write!(out, "  {}: ", json_string(path));
            if entry.is_empty() {
                out.push_str("{}");
            } else {
                out.push_str("{\n");
                for (j, (k, v)) in entry.iter().enumerate() {
                    let _ = write!(out, "   {}: {}", json_string(k), json_string(v));
                    out.push_str(if j + 1 < entry.len() { ",\n" } else { "\n" });
                }
                out.push_str("  }");
            }
            out.push_str(if i + 1 < tracks.len() { ",\n" } else { "\n" });
        }
        out.push_str(" }");
    }
    let _ = write!(out, ",\n \"version\": {MANIFEST_VERSION}\n}}");
    out
}

/// A JSON string with everything outside printable ASCII escaped, as Python does.
fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (' '..='\u{7e}').contains(&c) || c == '\u{7f}' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{u:04x}");
                }
            }
        }
    }
    out.push('"');
    out
}

fn decide_one(
    device_path: &str,
    t: &DeviceTrack,
    listed: &dyn Fn(&str) -> bool,
    manifest: &Manifest,
    merge: bool,
) -> Change {
    let known = manifest.get(device_path);
    let Some(known) = known.filter(|_| merge && listed(device_path)) else {
        return Change::New;
    };
    if known.get("all").map(String::as_str) == Some(track_fingerprint(t).as_str()) {
        return Change::Unchanged;
    }
    if known.get(AUDIO_FIELD).map(String::as_str) == Some(audio_fingerprint(&t.source).as_str()) {
        return Change::Cues;
    }
    Change::Full
}

/// What an export does to each placed track: `(index, device path, track)`, the paths the
/// key's database lists, and its manifest.
pub fn decide_changes(
    placed: &[(usize, String, &DeviceTrack)],
    listed: &dyn Fn(&str) -> bool,
    manifest: &Manifest,
    merge: bool,
    refresh_existing: bool,
    reanalyse: bool,
) -> BTreeMap<usize, Change> {
    let mut decisions: BTreeMap<usize, Change> = placed
        .iter()
        .map(|(i, path, t)| (*i, decide_one(path, t, listed, manifest, merge)))
        .collect();
    if merge && reanalyse {
        for c in decisions.values_mut() {
            if *c != Change::New {
                *c = Change::Full;
            }
        }
    }
    if merge && !refresh_existing {
        for (i, path, _) in placed {
            if listed(path) {
                decisions.insert(*i, Change::Unchanged);
            }
        }
    }
    decisions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anlz::Cue;

    #[test]
    fn the_manifest_is_written_as_python_writes_it() {
        assert_eq!(
            render_manifest(&Manifest::new()),
            "{\n \"tracks\": {},\n \"version\": 5\n}"
        );
        let mut m = Manifest::new();
        let entry: BTreeMap<String, String> = [
            ("all", "x"),
            ("audio", "1:2"),
            ("source", "/m/Kölsch 🎵.mp3"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        m.insert("/Contents/b.mp3".into(), entry.clone());
        m.insert("/Contents/a.mp3".into(), entry);
        let text = render_manifest(&m);
        assert!(
            text.starts_with("{\n \"tracks\": {\n  \"/Contents/a.mp3\": {\n   \"all\": \"x\",\n")
        );
        assert!(text.contains("K\\u00f6lsch \\ud83c\\udfb5.mp3"));
        assert_eq!(parse_manifest(&text), m);
        assert!(parse_manifest(&text.replace("\"version\": 5", "\"version\": 4")).is_empty());
    }

    #[test]
    fn an_entry_says_its_offset_or_none() {
        let mut m = Manifest::new();
        let with = |o: &str| {
            [(OFFSET_FIELD.to_owned(), o.to_owned())]
                .into_iter()
                .collect()
        };
        m.insert("/a".into(), with(&offset_text(-5.0)));
        m.insert("/b".into(), with("not a number"));
        m.insert("/c".into(), BTreeMap::new());
        assert!((offset_of(&m, "/a") + 5.0).abs() < f64::EPSILON);
        assert!((offset_of(&parse_manifest(&render_manifest(&m)), "/a") + 5.0).abs() < 1e-12);
        for none in ["/b", "/c", "/missing"] {
            assert!(offset_of(&m, none).abs() < f64::EPSILON, "{none}");
        }
    }

    #[test]
    fn a_content_hash_is_read_once_and_kept_while_the_file_is_unchanged() {
        let dir = tempfile::tempdir().expect("dir");
        let src = dir.path().join("a.mp3");
        std::fs::write(&src, b"abc").expect("write");
        let audio = audio_fingerprint(&src);
        assert_eq!(size_of_audio(&audio), Some(3));
        assert_eq!(size_of_audio("missing"), None);
        let read = content_hash(&HashMap::new(), &src, &audio).expect("hash");
        let want = fades_library::storage::track_hash(None, &src).expect("hash");
        assert_eq!(read, fades_library::storage::hash_text(want));

        let mut m = Manifest::new();
        let entry = |audio: &str, hash: &str| -> BTreeMap<String, String> {
            [
                (SOURCE_FIELD.to_owned(), src.to_string_lossy().into_owned()),
                (AUDIO_FIELD.to_owned(), audio.to_owned()),
                (HASH_FIELD.to_owned(), hash.to_owned()),
            ]
            .into_iter()
            .collect()
        };
        m.insert("/Contents/a.mp3".into(), entry(&audio, "kept"));
        assert_eq!(
            parse_manifest(&render_manifest(&m)),
            m,
            "the field round-trips"
        );
        let recorded = recorded_hashes(&m);
        assert_eq!(
            content_hash(&recorded, &src, &audio).as_deref(),
            Some("kept")
        );
        assert_eq!(
            content_hash(&recorded, &src, "4:1").as_deref(),
            Some(read.as_str()),
            "changed audio is read again"
        );
        let gone = dir.path().join("gone.mp3");
        assert_eq!(
            content_hash(&recorded, &gone, &audio_fingerprint(&gone)),
            None
        );
    }

    #[test]
    fn a_change_is_new_full_cues_or_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let src = dir.path().join("a.mp3");
        std::fs::write(&src, b"abc").expect("write");
        let mut t = DeviceTrack {
            source: src.clone(),
            bpm: 120.0,
            ..DeviceTrack::default()
        };
        let mut m = Manifest::new();
        let entry: BTreeMap<String, String> = [
            ("all".to_owned(), track_fingerprint(&t)),
            ("audio".to_owned(), audio_fingerprint(&src)),
        ]
        .into_iter()
        .collect();
        m.insert("/Contents/a.mp3".into(), entry);
        let listed = |p: &str| p == "/Contents/a.mp3";
        let run = |t: &DeviceTrack, merge, refresh, re| {
            decide_changes(
                &[(0, "/Contents/a.mp3".into(), t)],
                &listed,
                &m,
                merge,
                refresh,
                re,
            )[&0]
        };
        assert_eq!(run(&t, true, true, false), Change::Unchanged);
        assert_eq!(run(&t, false, true, false), Change::New);
        assert_eq!(run(&t, true, true, true), Change::Full);
        t.cues.push(Cue::default());
        assert_eq!(run(&t, true, true, false), Change::Cues);
        let plain = track_fingerprint(&t);
        t.cues[0].comment = "Drop".into();
        let named = track_fingerprint(&t);
        t.cues[0].rgb = Some((1, 2, 3));
        assert!(plain != named && named != track_fingerprint(&t));
        assert_eq!(run(&t, true, false, true), Change::Unchanged);
        std::fs::write(&src, b"abcd").expect("write");
        assert_eq!(run(&t, true, true, false), Change::Full);
        assert_eq!(audio_fingerprint(&dir.path().join("none")), "missing");
    }
}
