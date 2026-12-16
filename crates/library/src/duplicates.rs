//! Duplicate tracks: the rules that find them and pick the copy to keep.
//!
//! Two tracks are the same recording when
//! - they have the same audio identity (`Library::track_uid`, the hash of
//!   the file's audio, or the audio identity an imported collection gave
//!   them): exact copies, whatever their tags; or
//! - their sound vectors are near-identical ([`SAME_SOUND`]) and their
//!   lengths differ by at most [`SAME_LENGTH_S`]: the same audio in another
//!   quality (a lossless file and a lossy one, two bitrates).
//!
//! Artist and title are never compared. Groups are transitive: when A is B
//! and B is C, the three are one group. The database side (the facts, the
//! merge, the groups set aside) is in `duplicates::store`.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use crate::TrackRow;

pub mod store;

/// The similarity of two sound vectors from which they are one recording.
/// Measured with the similarity model on a 150 s mix of looped recordings
/// (`fades_separate::embed` tests, `similarity_of_files`): the same audio as
/// FLAC, MP3 320, MP3 128 and AAC 128 scored 0.966 to 1.000 against each
/// other, and 0.951 with half a second of silence in front; MP3 96 scored
/// 0.87 (not matched); three other mixes of the same style scored 0.35 to
/// 0.79 against it.
pub const SAME_SOUND: f32 = 0.95;
/// The most two lengths of one recording may differ by, in seconds.
pub const SAME_LENGTH_S: f64 = 1.0;
/// How close the lengths of two exact copies are, in seconds, and their
/// file sizes, as a share: a track without an identity yet is read for one
/// only when another track is that close.
const COPY_LENGTH_S: f64 = 0.05;
const COPY_SIZE_SHARE: f64 = 0.05;
/// Audio identities shorter than this are not trusted to tell tracks apart.
const SHORTEST_AUDIO_ID: usize = 16;
/// The bitrate (bits per second) from which an MP4 file's audio is lossless:
/// lossy MP4 audio stays at 320 kbps or under.
const LOSSLESS_MP4_BPS: u32 = 500_000;

/// What the grouping knows of a track.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub id: i64,
    /// The hash of the file's audio, when worked out (`Library::track_uid`).
    pub uid: Option<String>,
    /// The audio identity an imported collection gave the track.
    pub audio_id: Option<String>,
    pub duration_s: Option<f64>,
}

/// What decides whether a track without an identity is worth reading.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CopyFacts {
    pub id: i64,
    pub identified: bool,
    /// The file's extension, lower case.
    pub extension: String,
    pub duration_s: Option<f64>,
    pub size_kib: Option<u64>,
}

/// The audio identity in a track's imported entry, if it has one.
pub(crate) fn audio_id_in(xml: &str) -> Option<String> {
    let start = xml.find("AUDIO_ID=\"")? + "AUDIO_ID=\"".len();
    let len = xml[start..].find('"')?;
    Some(xml[start..start + len].to_string()).filter(|id| !id.is_empty())
}

/// The tracks that are one recording, in groups of two or more: each group
/// in the order of the tracks' ids, the groups in the order of their first.
/// A group the user said holds no duplicates (every pair of it in
/// `dismissed`, as `(lower id, higher id)`) is left out.
pub fn groups<S: BuildHasher, D: BuildHasher>(
    facts: &[Facts],
    sounds: &HashMap<i64, Vec<f32>, S>,
    dismissed: &HashSet<(i64, i64), D>,
) -> Vec<Vec<i64>> {
    let mut sorted: Vec<&Facts> = facts.iter().collect();
    sorted.sort_by_key(|f| f.id);
    let mut sets = Sets::new(sorted.len());
    same_identity(&sorted, &mut sets);
    same_sound(&sorted, sounds, &mut sets);
    let mut groups: Vec<Vec<i64>> = sets
        .groups()
        .into_iter()
        .map(|members| members.into_iter().map(|i| sorted[i].id).collect())
        .filter(|g: &Vec<i64>| !all_dismissed(g, dismissed))
        .collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

/// Joins the tracks that share an audio identity.
fn same_identity(sorted: &[&Facts], sets: &mut Sets) {
    let mut first: HashMap<(&str, u8), usize> = HashMap::new();
    for (i, f) in sorted.iter().enumerate() {
        let audio = f
            .audio_id
            .as_deref()
            .filter(|a| a.len() >= SHORTEST_AUDIO_ID);
        for key in [f.uid.as_deref().map(|u| (u, 0)), audio.map(|a| (a, 1))]
            .into_iter()
            .flatten()
        {
            match first.get(&key) {
                Some(&j) => sets.join(i, j),
                None => {
                    first.insert(key, i);
                }
            }
        }
    }
}

/// Joins the tracks of near-identical sound and length. Only tracks whose
/// lengths are close are compared: the tracks in order of length, each
/// against the next ones until a length is too far.
fn same_sound<S: BuildHasher>(
    sorted: &[&Facts],
    sounds: &HashMap<i64, Vec<f32>, S>,
    sets: &mut Sets,
) {
    let mut measured: Vec<(f64, usize, &[f32])> = sorted
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((f.duration_s?, i, sounds.get(&f.id)?.as_slice())))
        .collect();
    measured.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (n, (length, i, a)) in measured.iter().enumerate() {
        for (other, j, b) in &measured[n + 1..] {
            if other - length > SAME_LENGTH_S {
                break;
            }
            if a.len() == b.len() && crate::suggest::similarity(a, b) >= SAME_SOUND {
                sets.join(*i, *j);
            }
        }
    }
}

fn all_dismissed<D: BuildHasher>(group: &[i64], dismissed: &HashSet<(i64, i64), D>) -> bool {
    group.iter().enumerate().all(|(n, &a)| {
        group[n + 1..]
            .iter()
            .all(|&b| dismissed.contains(&(a.min(b), a.max(b))))
    })
}

/// The tracks without an identity worth reading one for: those of which
/// another track looks like an exact copy (same kind of file, the same
/// length and nearly the same size). Reading every file of a library would
/// take hours; exact copies are rare and look alike.
pub fn worth_identifying(tracks: &[CopyFacts]) -> Vec<i64> {
    let mut sorted: Vec<&CopyFacts> = tracks.iter().filter(|t| t.duration_s.is_some()).collect();
    sorted.sort_by(|a, b| {
        (a.extension.as_str(), a.duration_s.unwrap_or(0.0))
            .partial_cmp(&(b.extension.as_str(), b.duration_s.unwrap_or(0.0)))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.id.cmp(&b.id))
    });
    let mut wanted = HashSet::new();
    for (n, a) in sorted.iter().enumerate() {
        for b in &sorted[n + 1..] {
            if b.extension != a.extension
                || b.duration_s.unwrap_or(0.0) - a.duration_s.unwrap_or(0.0) > COPY_LENGTH_S
            {
                break;
            }
            if sizes_close(a.size_kib, b.size_kib) {
                for t in [a, b] {
                    if !t.identified {
                        wanted.insert(t.id);
                    }
                }
            }
        }
    }
    let mut out: Vec<i64> = wanted.into_iter().collect();
    out.sort_unstable();
    out
}

fn sizes_close(a: Option<u64>, b: Option<u64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            let (a, b) = (a as f64, b as f64);
            (a - b).abs() <= a.max(b) * COPY_SIZE_SHARE
        }
        _ => true,
    }
}

/// Whether the track's file keeps all of its audio: a lossless format, or
/// an MP4 whose bitrate only lossless audio reaches.
pub fn is_lossless(track: &TrackRow) -> bool {
    match extension(&track.path).as_str() {
        "flac" | "wav" | "wave" | "aif" | "aiff" | "aifc" => true,
        "m4a" | "mp4" => track.bitrate.is_some_and(|b| b >= LOSSLESS_MP4_BPS),
        _ => false,
    }
}

/// The file's extension, lower case, without the `#<n>` of a duplicate import.
pub fn extension(path: &str) -> String {
    std::path::Path::new(crate::drives::file_part(path))
        .extension()
        .map_or_else(String::new, |e| e.to_string_lossy().to_lowercase())
}

/// The copy to keep: lossless first, then the higher bitrate, then the
/// larger file, then the track that came first.
pub fn best<'a>(tracks: impl IntoIterator<Item = &'a TrackRow>) -> Option<i64> {
    tracks
        .into_iter()
        .max_by(|a, b| {
            let rank = |t: &TrackRow| {
                (
                    is_lossless(t),
                    t.bitrate.unwrap_or(0),
                    t.filesize_kib.unwrap_or(0),
                )
            };
            rank(a).cmp(&rank(b)).then(b.id.cmp(&a.id))
        })
        .map(|t| t.id)
}

/// Disjoint sets of indices (union-find).
struct Sets {
    parent: Vec<usize>,
}

impl Sets {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn root(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if a != b {
            self.parent[a.max(b)] = a.min(b);
        }
    }

    /// The sets of two or more, each in index order.
    fn groups(&mut self) -> Vec<Vec<usize>> {
        let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
        for i in 0..self.parent.len() {
            let root = self.root(i);
            by_root.entry(root).or_default().push(i);
        }
        by_root.into_values().filter(|g| g.len() > 1).collect()
    }
}

#[cfg(test)]
mod tests;
