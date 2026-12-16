//! A guest drive's tracks in Next: those its analysis file describes join
//! the library's in the suggestions. They have no library id, so each gets
//! one of its own, below every id the lists use ([`NEXT_BASE`]): the
//! library's are positive and a list's outside rows count down from -1.
//! The rules, without drawing or threads.

use std::collections::HashMap;
use std::path::Path;

use fades_library::TrackRow;
use fades_library::drive_analysis::{self, TrackAnalysis};
use fades_library::external::ExternalTrack;
use fades_library::matching::rank::STYLE_PREFIX;

/// The first id of a guest's track in Next; the next ones count down.
pub const NEXT_BASE: i64 = -(1 << 40);

/// The id of the `k`th guest track in Next.
pub fn next_id(k: usize) -> i64 {
    NEXT_BASE - i64::try_from(k).unwrap_or(i64::MAX / 2)
}

/// Where the id `id` is in Next's guest tracks; `None` for any other id.
pub fn next_index(id: i64) -> Option<usize> {
    if id > NEXT_BASE {
        return None;
    }
    usize::try_from(NEXT_BASE - id).ok()
}

/// What a guest drive's analysis file gave.
#[derive(Debug, Clone, PartialEq)]
pub enum DriveFile {
    /// The drive has none.
    Absent,
    /// Its tracks still true, by their path from the drive's root, and
    /// whether parts of another version were left out.
    Read {
        tracks: HashMap<String, TrackAnalysis>,
        skipped: bool,
    },
    /// It could not be read.
    Failed(String),
}

impl DriveFile {
    /// From what the reader found.
    pub fn of(read: Result<Option<drive_analysis::Decoded>, String>) -> Self {
        match read {
            Ok(None) => Self::Absent,
            Ok(Some(d)) => Self::Read {
                skipped: !d.skipped.is_empty(),
                tracks: d
                    .entries
                    .into_iter()
                    .map(|e| (e.path, e.analysis))
                    .collect(),
            },
            Err(e) => Self::Failed(e),
        }
    }
}

/// A ticked guest drive, as Next reads it.
pub struct Drive<'a> {
    pub guest: u64,
    pub root: &'a Path,
    pub tracks: &'a [ExternalTrack],
    pub file: &'a DriveFile,
}

/// The guests' tracks Next suggests from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NextPool {
    /// Their rows, the `k`th with the id [`next_id`]`(k)`.
    pub rows: Vec<TrackRow>,
    /// Each row's guest and its index in that guest's tracks.
    pub origins: Vec<(u64, usize)>,
    /// Their measures and styles (as `style:` measures), by id.
    pub measures: Vec<(i64, Vec<(String, f64)>)>,
    /// Their sound vectors of the model in use, by id.
    pub sounds: Vec<(i64, Vec<f32>)>,
}

/// `row` with what the analysis says of it.
fn analysed(row: TrackRow, a: &TrackAnalysis) -> TrackRow {
    let or = |own: &str, theirs: String| {
        if own.is_empty() {
            theirs
        } else {
            own.to_owned()
        }
    };
    TrackRow {
        bpm: a.bpm.or(row.bpm),
        musical_key: a.key.or(row.musical_key),
        genre: or(&a.genre, row.genre.clone()),
        label: or(&a.label, row.label.clone()),
        ..row
    }
}

fn measures_of(a: &TrackAnalysis) -> Vec<(String, f64)> {
    let styles = a
        .styles
        .iter()
        .map(|(name, p)| (format!("{STYLE_PREFIX}{name}"), *p));
    a.measures.iter().cloned().chain(styles).collect()
}

/// The pool of `drives`' tracks their files describe, but those
/// `left_out` (the library has their song) and those not on the drive.
/// `row` makes a track's row with an id; `model` is the similarity model
/// in use: vectors of another are not taken.
pub fn build(
    drives: &[Drive],
    left_out: &dyn Fn(&ExternalTrack) -> bool,
    row: &dyn Fn(i64, &ExternalTrack) -> TrackRow,
    model: &str,
) -> NextPool {
    let mut pool = NextPool::default();
    for drive in drives {
        let DriveFile::Read { tracks, .. } = drive.file else {
            continue;
        };
        for (index, track) in drive.tracks.iter().enumerate() {
            if track.path.is_empty() || left_out(track) {
                continue;
            }
            let Some(a) = drive_analysis::relative(drive.root, Path::new(&track.path))
                .and_then(|path| tracks.get(&path))
            else {
                continue;
            };
            let id = next_id(pool.rows.len());
            pool.rows.push(analysed(row(id, track), a));
            pool.origins.push((drive.guest, index));
            pool.measures.push((id, measures_of(a)));
            if let Some(sound) = a.sound.as_ref().filter(|s| s.model == model) {
                pool.sounds.push((id, sound.vector.clone()));
            }
        }
    }
    pool
}

/// What Next says under its bar about the ticked guest drives (`files`,
/// `None` while a drive's file is not read yet): why a drive's tracks are
/// not suggested, and when part of a file was left out.
pub fn notes(files: &[Option<&DriveFile>]) -> Vec<&'static str> {
    let mut out = Vec::new();
    if files
        .iter()
        .any(|f| matches!(f, Some(DriveFile::Absent | DriveFile::Failed(_))))
    {
        out.push("This drive has no Fades analysis: right-click it and choose Analyse.");
    }
    if files
        .iter()
        .any(|f| matches!(f, Some(DriveFile::Read { skipped: true, .. })))
    {
        out.push("Some of this drive's analysis is from another Fades version and is not used.");
    }
    out
}

#[cfg(test)]
#[path = "next_pool_tests.rs"]
mod tests;
