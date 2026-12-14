//! A recorded set on disk (`.fset`, our own format): a zip holding
//! `set.json` (the header: what it is, its tracks by identity, its takes),
//! `base.events` (every move, `journal::codec` records), `outside.events`
//! (the timecode records' drives and the outside clock, block by block) and
//! `checkpoints.bin` (the decks and the clock once a second).
//!
//! While a set is recorded its moves go to `<name>.fset.part`, a plain
//! stream of records ([`fades_engine::journal::codec`]); stopping turns it
//! into the `.fset` ([`finish_part`]), and so does keeping one a crash cut
//! short.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::set_takes::Take;
use fades_engine::DeckCommand;
use fades_engine::journal::codec::{self, MoveWriter};
use fades_engine::journal::{Checkpoint, MaterialKind, Origin, SetEvent, Stamped};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const EXTENSION: &str = "fset";
pub const PART_EXTENSION: &str = "part";
pub const FORMAT: &str = "fades.performance";
pub const VERSION: u32 = 1;
/// The folder under the recordings folder sets go to.
pub const FOLDER: &str = "Sets";

const HEADER_ENTRY: &str = "set.json";
const BASE_ENTRY: &str = "base.events";
const CHECKPOINTS_ENTRY: &str = "checkpoints.bin";
const OUTSIDE_ENTRY: &str = "outside.events";

/// What the set's header says of it. Read field by field: a field that
/// cannot be read falls back to its default, unknown ones are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetHeader {
    pub format: String,
    pub version: u32,
    pub app_version: String,
    pub title: String,
    /// When it was recorded, as `2026-12-13 21:04`.
    pub made: String,
    pub rate: u32,
    /// The callback size it was recorded with (a playback with the same
    /// one lands each move on the same callback).
    pub block: u32,
    pub length_frames: u64,
    pub flags: Flags,
    pub tracks: Vec<TrackEntry>,
    /// The takes played over the set, oldest first (their moves are in
    /// `take-<id>.events`).
    pub takes: Vec<TakeEntry>,
}

/// What the header says of a take.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TakeEntry {
    pub id: u32,
    /// When it was played, as `2026-12-14 15:04`.
    pub made: String,
    /// Muted: kept, but the set plays as if it were not there.
    pub muted: bool,
    /// The first and the last frame it holds a control.
    pub from: u64,
    pub to: u64,
}

impl Default for SetHeader {
    fn default() -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            title: String::new(),
            made: String::new(),
            rate: 0,
            block: 0,
            length_frames: 0,
            flags: Flags::default(),
            tracks: Vec::new(),
            takes: Vec::new(),
        }
    }
}

impl SetHeader {
    pub fn length_s(&self) -> f64 {
        if self.rate == 0 {
            0.0
        } else {
            self.length_frames as f64 / f64::from(self.rate)
        }
    }
}

/// What the recording missed or how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flags {
    /// Moves were lost (a ring was full) or the end was cut: it may not
    /// play as it was heard.
    pub damaged: bool,
    pub dropped: u64,
    /// Kept after a crash cut the recording short.
    pub recovered: bool,
    /// A live input or the microphone played: their sound is not in it.
    pub live_inputs: bool,
}

/// A track the set loads, by its audio's identity (never its path).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackEntry {
    /// `None`: its identity could not be worked out (it stays missing).
    pub uid: Option<String>,
    pub title: String,
    pub artist: String,
    pub length_s: f64,
    /// The track's stems on the machine that recorded the set (whether a
    /// load played them is the load's own kind, `MaterialKind::LoadStems`).
    /// Absent from sets written before and for a track without stems.
    pub stems: Option<StemsUsed>,
}

/// The stems a set's track had, found again on playback by the track's
/// identity (never a path); what separated them tells whether the stems
/// found are the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StemsUsed {
    /// What separated them; `None` for another application's stem file or
    /// a separation that recorded nothing.
    pub separated_by: Option<fades_formats::bstem::Separation>,
}

/// Reads `text` as `T` field by field: what cannot be read is left at its
/// default.
pub fn tolerant<T: DeserializeOwned + Default>(text: &[u8]) -> T {
    if let Ok(value) = serde_json::from_slice(text) {
        return value;
    }
    let Ok(serde_json::Value::Object(fields)) = serde_json::from_slice(text) else {
        log::warn!("set file: the header cannot be read");
        return T::default();
    };
    let mut accepted = serde_json::Map::new();
    for (key, value) in fields {
        let mut trial = accepted.clone();
        trial.insert(key.clone(), value);
        if serde_json::from_value::<T>(serde_json::Value::Object(trial.clone())).is_ok() {
            accepted = trial;
        } else {
            log::warn!("set file: the header's {key} cannot be read");
        }
    }
    serde_json::from_value(serde_json::Value::Object(accepted)).unwrap_or_default()
}

/// A track record of the part file: its number in the set and the entry.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackRecord {
    pub index: usize,
    pub entry: TrackEntry,
}

/// A set read back.
#[derive(Debug, Default)]
pub struct SetFile {
    pub header: SetHeader,
    pub moves: Vec<Stamped>,
    /// The timecode records' drives and the outside clock, block by block.
    pub outside: Vec<Stamped>,
    pub checkpoints: Vec<Checkpoint>,
    /// The takes, as the header lists them.
    pub takes: Vec<Take>,
    /// Moves this version cannot play (of a kind it does not know).
    pub unknown: usize,
    /// Written by a later version: shown, never written back.
    pub newer: bool,
}

/// The set's whole stream from the part file's records: the state at its
/// start first, then where the decks stood at that start (the audio
/// thread's first checkpoint: exact), then the moves.
pub fn compose(stream: codec::Stream) -> SetFile {
    let mut header: SetHeader = stream.header.as_deref().map_or_default(tolerant);
    let mut tracks: Vec<TrackEntry> = Vec::new();
    for record in &stream.tracks {
        let r: TrackRecord = tolerant(record);
        if tracks.len() <= r.index {
            tracks.resize(r.index + 1, TrackEntry::default());
        }
        tracks[r.index] = r.entry;
    }
    header.tracks = tracks;
    let (snapshot, played): (Vec<_>, Vec<_>) = stream
        .moves
        .into_iter()
        .partition(|m| m.origin == Origin::Snapshot);
    let mut moves = snapshot;
    if let Some(first) = stream.checkpoints.first() {
        moves.extend(placing(first, &moves));
    }
    moves.extend(played);
    let last_move = moves
        .last()
        .into_iter()
        .chain(stream.outside.last())
        .map(|m| m.frame)
        .max()
        .unwrap_or(0);
    let last_mark = stream.checkpoints.last().map_or(0, |c| c.frame);
    header.length_frames = header.length_frames.max(last_move).max(last_mark);
    SetFile {
        header,
        moves,
        outside: stream.outside,
        checkpoints: stream.checkpoints,
        takes: Vec::new(),
        unknown: stream.unknown,
        newer: false,
    }
}

/// The clock as the first checkpoint found it, and each deck the snapshot
/// loads, placed where it stood and started when it played.
fn placing(first: &Checkpoint, snapshot: &[Stamped]) -> Vec<Stamped> {
    let mut out = vec![Stamped {
        frame: 0,
        seq: 0,
        origin: Origin::Snapshot,
        event: SetEvent::Sync(fades_engine::SyncCommand::SetClock {
            bpm: first.clock_bpm,
            beat: first.clock_beat,
        }),
        note: 0,
    }];
    for (d, mark) in first.decks.iter().enumerate() {
        let loaded = snapshot
            .iter()
            .any(|m| matches!(m.event, SetEvent::Material(deck, _) if deck == d));
        if !loaded || !mark.loaded {
            continue;
        }
        let mut put = |command| {
            out.push(Stamped {
                frame: 0,
                seq: 0,
                origin: Origin::Snapshot,
                event: SetEvent::Deck(d, command),
                note: 0,
            });
        };
        put(DeckCommand::Seek {
            seconds: mark.position_s,
        });
        if mark.playing {
            put(DeckCommand::Play);
        }
    }
    out
}

/// Writes the set to `path` (through a file beside it, renamed once whole).
pub fn write(path: &Path, set: &SetFile) -> std::io::Result<()> {
    let mut header = set.header.clone();
    header.takes = set
        .takes
        .iter()
        .map(|t| {
            let (from, to) = t.span();
            TakeEntry {
                id: t.id,
                made: t.made.clone(),
                muted: t.muted,
                from,
                to,
            }
        })
        .collect();
    let header = serde_json::to_vec_pretty(&header).map_err(std::io::Error::other)?;
    let takes: Vec<(String, Vec<u8>)> = set
        .takes
        .iter()
        .map(|t| (take_entry(t.id), t.encode()))
        .collect();
    let mut base = Vec::new();
    let mut writer = MoveWriter::default();
    for m in &set.moves {
        writer.put(&mut base, m);
    }
    let mut outside = Vec::new();
    let mut writer = MoveWriter::default();
    for m in &set.outside {
        writer.put_as(&mut outside, codec::OUTSIDE, m);
    }
    let mut marks = Vec::new();
    for c in &set.checkpoints {
        codec::put_checkpoint(&mut marks, c);
    }
    let temporary = path.with_extension("fset.writing");
    {
        let file = std::fs::File::create(&temporary)?;
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
        let options =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let entries = [
            (HEADER_ENTRY, &header),
            (BASE_ENTRY, &base),
            (CHECKPOINTS_ENTRY, &marks),
            (OUTSIDE_ENTRY, &outside),
        ]
        .into_iter()
        .chain(takes.iter().map(|(name, bytes)| (name.as_str(), bytes)));
        for (name, bytes) in entries {
            zip.start_file(name, options)
                .map_err(std::io::Error::other)?;
            zip.write_all(bytes)?;
        }
        zip.finish()
            .map_err(std::io::Error::other)?
            .into_inner()
            .map_err(std::io::IntoInnerError::into_error)?
            .sync_all()?;
    }
    std::fs::rename(&temporary, path)
}

fn entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    match zip.by_name(name) {
        Ok(mut f) => {
            f.read_to_end(&mut bytes)?;
        }
        Err(zip::result::ZipError::FileNotFound) => {}
        Err(e) => return Err(std::io::Error::other(e)),
    }
    Ok(bytes)
}

/// Reads a set; what this version does not know is skipped and counted.
///
/// # Errors
/// The file cannot be opened or is not a zip.
pub fn read(path: &Path) -> std::io::Result<SetFile> {
    let file = std::fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(std::io::Error::other)?;
    let header: SetHeader = tolerant(&entry(&mut zip, HEADER_ENTRY)?);
    let base = codec::read_stream(&entry(&mut zip, BASE_ENTRY)?);
    let marks = codec::read_stream(&entry(&mut zip, CHECKPOINTS_ENTRY)?);
    let outside = codec::read_stream(&entry(&mut zip, OUTSIDE_ENTRY)?);
    let mut takes = Vec::new();
    for t in &header.takes {
        let mut take = Take::decode(t.id, &entry(&mut zip, &take_entry(t.id))?);
        take.made.clone_from(&t.made);
        take.muted = t.muted;
        takes.push(take);
    }
    Ok(SetFile {
        takes,
        newer: header.version > VERSION,
        header,
        moves: base.moves,
        outside: outside.outside,
        checkpoints: marks.checkpoints,
        unknown: base.unknown + outside.unknown,
    })
}

fn take_entry(id: u32) -> String {
    format!("take-{id}.events")
}

/// Only the header of a set, for a listing.
///
/// # Errors
/// The file cannot be opened or is not a zip.
pub fn read_header(path: &Path) -> std::io::Result<SetHeader> {
    let file = std::fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(std::io::Error::other)?;
    Ok(tolerant(&entry(&mut zip, HEADER_ENTRY)?))
}

/// The `.fset` a part file becomes.
pub fn finished_path(part: &Path) -> PathBuf {
    part.with_extension("")
}

/// Turns a part file into its set, `update` correcting the header (how the
/// recording ended), and removes the part once the set is written.
///
/// # Errors
/// The part cannot be read or the set cannot be written: the part stays.
pub fn finish_part(part: &Path, update: impl FnOnce(&mut SetHeader)) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(part)?;
    let mut set = compose(codec::read_stream(&bytes));
    update(&mut set.header);
    let path = finished_path(part);
    write(&path, &set)?;
    std::fs::remove_file(part)?;
    Ok(path)
}

/// The part files a crash left in `dir`.
pub fn leftover_parts(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut parts: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| is_part(p))
        .collect();
    parts.sort();
    parts
}

fn is_part(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == PART_EXTENSION)
        && path
            .file_stem()
            .and_then(|s| Path::new(s).extension())
            .is_some_and(|e| e == EXTENSION)
}

/// The sets in `dir`, newest name last.
pub fn sets_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut sets: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == EXTENSION))
        .collect();
    sets.sort();
    sets
}

/// A set's file name from when it started: `Set 2026-12-13 21-04`.
pub fn name_at(now: fades_library::clock::LocalTime) -> String {
    format!(
        "Set {}-{:02}-{:02} {:02}-{:02}",
        now.year,
        now.month,
        now.day,
        now.seconds / 3600,
        now.seconds / 60 % 60
    )
}

/// A free path in `dir` for `name` (a number added when taken).
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let at = |n: u32| {
        let stem = if n == 0 {
            name.to_owned()
        } else {
            format!("{name} ({n})")
        };
        dir.join(format!("{stem}.{EXTENSION}.{PART_EXTENSION}"))
    };
    (0..u32::MAX)
        .map(at)
        .find(|p| !p.exists() && !finished_path(p).exists())
        .unwrap_or_else(|| at(0))
}

/// Which material kinds start a new track on a deck.
pub fn starts_track(kind: MaterialKind) -> bool {
    matches!(
        kind,
        MaterialKind::Load
            | MaterialKind::LoadStems
            | MaterialKind::LoadPartial
            | MaterialKind::LoadStreamed
    )
}

#[cfg(test)]
mod tests;
