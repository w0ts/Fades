//! A key's cues and beat grids read back from its analysis files (`ANLZ0000.DAT` and `.EXT`)
//! with the public reader, back in the library's timeline: a key of ours was written with a
//! timing nudge, which its record ([`crate::manifest`]) keeps beside each track and which is
//! taken back off here; any other key was written with none.
//!
//! The same files feed two readers: the NML collection of a key (tracks carried over from
//! an earlier export, whose library rows this export does not have) and a guest's key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fades_library::CuePoint;
use fades_library::external::Grid;
use fades_library::outside::anlz::{self, Beat, Cue};
use fades_library::outside::guest::GuestMarks;

use crate::anlz::HOTCUE_COLOURS;
use crate::anlz_path::anlz_dir;
use crate::cue_types::{from_key, library_kind};
use crate::key_read::{AnalysisSource, KeyAnalysis, KeyCue, KeyTrack, library_ms};
use crate::manifest::{Manifest, offset_of};

/// The basic analysis file's name; the extended one sits beside it.
pub const BASIC_FILE: &str = "ANLZ0000.DAT";

/// Where the basic analysis file of a track is on the key at `root`: where its row says
/// when that file is there, else in the folder a player works out from its path.
pub fn basic_path(root: &Path, device_path: &str, analyze_path: &str) -> PathBuf {
    let listed = analyze_path.trim_start_matches(['/', '\\']);
    if !listed.is_empty() {
        let path = root.join(listed);
        if path.is_file() {
            return path;
        }
    }
    root.join(anlz_dir(device_path)).join(BASIC_FILE)
}

/// A track's beats and cues as its analysis files hold them, on the key's timeline.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FileMarks {
    pub beats: Vec<Beat>,
    pub cues: Vec<Cue>,
}

/// A cue's colour, unless it is the stock colour of its hot cue slot: an export writes that
/// for a cue without one of its own, so read back it is no colour of its own.
fn own_colour(hotcue: Option<u8>, [r, g, b]: [u8; 3]) -> Option<(u8, u8, u8)> {
    let stock = hotcue.and_then(|h| HOTCUE_COLOURS.get(usize::from(h)).copied());
    (stock != Some((r, g, b))).then_some((r, g, b))
}

/// A cue of the files: a memory cue named only with a fade's or a load point's word, or a
/// cue named "Drop" or "Break", is that type again ([`crate::cue_types`]).
fn key_cue(c: &Cue, offset_ms: f64) -> KeyCue {
    let looping = c.end_ms.is_some();
    let memory_point = c.hotcue.is_none() && !looping;
    let (kind, name) = from_key(memory_point, looping, &c.comment);
    KeyCue {
        start_ms: library_ms(f64::from(c.start_ms), offset_ms),
        hotcue: c.hotcue,
        len_ms: c
            .end_ms
            .map_or(0.0, |end| f64::from(end) - f64::from(c.start_ms)),
        name,
        rgb: c.rgb.and_then(|rgb| own_colour(c.hotcue, rgb)),
        kind,
    }
}

/// A cue as the library keeps it.
pub fn cue_point(c: &KeyCue) -> CuePoint {
    CuePoint {
        kind: library_kind(c.kind, c.len_ms),
        name: c.name.clone(),
        start_s: c.start_ms / 1000.0,
        len_s: c.len_ms / 1000.0,
        hotcue: c.hotcue,
        display_order: 0,
        repeats: -1,
        color: c.rgb.map(|(r, g, b)| format!("#{r:02X}{g:02X}{b:02X}")),
    }
}

impl FileMarks {
    /// From the two files' bytes (either may be empty).
    pub fn parse(basic: &[u8], extended: &[u8]) -> Self {
        Self {
            beats: anlz::beats(basic),
            cues: anlz::cues(basic, extended),
        }
    }

    /// From the basic file at `basic` and the extended one beside it.
    pub fn read(basic: &Path) -> Self {
        let (basic, extended) = anlz::read_files(basic);
        Self::parse(&basic, &extended)
    }

    pub fn is_empty(&self) -> bool {
        self.beats.is_empty() && self.cues.is_empty()
    }

    /// The grid, with `offset_ms` taken off.
    pub fn grid(&self, offset_ms: f64) -> Option<Grid> {
        let shift = |s: f64| library_ms(s * 1000.0, offset_ms) / 1000.0;
        anlz::grid(&self.beats).map(|g| Grid {
            bpm: g.bpm,
            anchor_s: shift(g.anchor_s),
            markers_s: g.markers_s.into_iter().map(shift).collect(),
        })
    }

    /// The cues in time order, with `offset_ms` taken off.
    pub fn key_cues(&self, offset_ms: f64) -> Vec<KeyCue> {
        let mut cues: Vec<KeyCue> = self.cues.iter().map(|c| key_cue(c, offset_ms)).collect();
        cues.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        cues
    }

    /// As an export's analysis, with `offset_ms` taken off.
    pub fn analysis(&self, offset_ms: f64) -> KeyAnalysis {
        let grid = self.grid(offset_ms);
        KeyAnalysis {
            bpm: grid.as_ref().map(|g| g.bpm),
            first_beat_ms: grid.map(|g| g.anchor_s * 1000.0),
            cues: self.key_cues(offset_ms),
        }
    }

    /// As a guest's track's marks, with `offset_ms` taken off.
    pub fn guest_marks(&self, offset_ms: f64) -> GuestMarks {
        GuestMarks {
            cues: self.key_cues(offset_ms).iter().map(cue_point).collect(),
            grid: self.grid(offset_ms),
        }
    }
}

/// The analysis files of the key at `root`, each track's offset from the key's record.
#[derive(Debug, Clone, Default)]
pub struct KeyFiles {
    root: PathBuf,
    offsets: HashMap<String, f64>,
}

impl KeyFiles {
    pub fn new(root: &Path, manifest: &Manifest) -> Self {
        Self {
            root: root.to_path_buf(),
            offsets: manifest
                .keys()
                .map(|p| (p.clone(), offset_of(manifest, p)))
                .collect(),
        }
    }

    /// The offset `device_path`'s analysis files were written with.
    pub fn offset(&self, device_path: &str) -> f64 {
        self.offsets.get(device_path).copied().unwrap_or(0.0)
    }

    /// The marks of the track at `device_path` (its row's analyze path `analyze_path`).
    pub fn marks(&self, device_path: &str, analyze_path: &str) -> FileMarks {
        FileMarks::read(&basic_path(&self.root, device_path, analyze_path))
    }
}

impl AnalysisSource for KeyFiles {
    fn analysis(&self, track: &KeyTrack) -> Option<KeyAnalysis> {
        let marks = self.marks(&track.device_path, &track.analyze_path);
        (!marks.is_empty()).then(|| marks.analysis(self.offset(&track.device_path)))
    }
}

/// Two sources: the first that knows a track.
#[derive(Clone, Copy)]
pub struct FirstOf<'a>(pub &'a dyn AnalysisSource, pub &'a dyn AnalysisSource);

impl std::fmt::Debug for FirstOf<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FirstOf")
    }
}

impl AnalysisSource for FirstOf<'_> {
    fn analysis(&self, track: &KeyTrack) -> Option<KeyAnalysis> {
        self.0.analysis(track).or_else(|| self.1.analysis(track))
    }
}

#[cfg(test)]
#[path = "key_files_tests.rs"]
mod tests;
