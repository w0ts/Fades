//! The library Engine DJ 4 players and desktop read from a key: `Engine Library/Database2/m.db`
//! beside the export's own folders, pointing at the same audio under `Contents/`.
//!
//! What this relies on, in our words:
//! - The database is plain SQLite. Its `Information` row holds the library's identity (a
//!   UUID every playlist entry repeats) and the layout version; we write layout 3.0.2, the
//!   one Engine DJ 4.5 uses, and write into an existing library of any 3.x layout.
//! - `Track` holds one row per file, its `path` relative to the `Engine Library` folder
//!   (`../Contents/…`), its facts as plain columns: `length` in whole seconds, `bpm` rounded
//!   and `bpmAnalyzed` exact, `key` as a code (8B is 0, 8A 1, up the wheel two by two),
//!   `rating` 0–100. Dates are seconds since 1970. A trigger makes each track's
//!   `PerformanceData` row, which holds the analysis blobs.
//! - Positions in every blob are counted in samples at the file's own rate.
//! - `trackData`, `beatData`, `quickCues` and `overviewWaveFormData` are zlib streams behind a
//!   four-byte big-endian length of what they unpack to; inside, fields are big-endian except
//!   the beat grid's markers. `loops` is not packed and is little-endian throughout. Each
//!   module below describes its own blob.
//! - There is no column for the scrolling waveform: players draw it from the audio.
//! - Covers are `AlbumArt` rows and files under `Artwork/`; [`art`] describes them.
//! - `Playlist` rows form a tree (`parentListId`, 0 at the top) and each level is a chain
//!   through `nextListId`, 0 ending it; the library's triggers keep that chain when a list is
//!   added at the end. `PlaylistEntity` rows chain a list's tracks the same way through
//!   `nextEntityId`, which we set ourselves.

pub mod art;
pub mod beat_data;
pub mod bytes;
pub mod convert;
pub mod loops;
pub mod overview;
pub mod quick_cues;
pub mod schema;
pub mod track_data;
pub mod writer;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::anlz::waveform_from_files;
use crate::anlz_path::anlz_dir;
use crate::covers::CopiedFiles;
use crate::m3u::{PlaylistKey, Playlists};
use crate::track::DeviceTrack;
use crate::{Result, format_error, io_error};
pub use writer::Counts;

/// The library's folder at the key's top.
pub const LIBRARY_DIR: &str = "Engine Library";
/// The database, within it.
pub const DB_FILE: &str = "Database2/m.db";
/// The database of the older layout, which we leave alone.
const OLD_DB_FILE: &str = "m.db";

/// The library database on the key at `dest`.
pub fn db_path(dest: &Path) -> PathBuf {
    dest.join(LIBRARY_DIR).join(DB_FILE)
}

/// A random version-4 UUID in its usual text form.
fn new_uuid() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format_error(format!("random: {e}")))?;
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    let hex = b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    });
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn random_i64() -> Result<i64> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| format_error(format!("random: {e}")))?;
    Ok(i64::from_le_bytes(b) & i64::MAX)
}

/// The tracks on the key as the library holds them (their covers by their place in the
/// files' gallery) and the playlists by the tracks' indices.
struct LibraryRows {
    tracks: Vec<convert::EngineTrack>,
    lists: Vec<(PlaylistKey, Vec<usize>)>,
}

fn library_rows(
    dest: &Path,
    tracks: &[DeviceTrack],
    playlists: &Playlists,
    offset_ms: f64,
    files: &mut CopiedFiles,
) -> LibraryRows {
    let mut rows = Vec::new();
    let mut at: HashMap<usize, usize> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        if t.device_path.is_empty() {
            continue;
        }
        let facts = files.facts(dest, &t.device_path);
        let rate = facts
            .rate
            .unwrap_or(t.sample_rate.clamp(1, i64::from(u32::MAX)) as u32);
        let wave = t
            .analysis
            .is_none()
            .then(|| waveform_from_files(&dest.join(anlz_dir(&t.device_path)).join("ANLZ0000.DAT")))
            .flatten();
        at.insert(i, rows.len());
        let mut row = convert::engine_track(t, rate, offset_ms, wave.as_ref());
        row.art = facts.cover;
        rows.push(row);
    }
    let lists = playlists
        .iter()
        .map(|(k, members)| {
            (
                k.clone(),
                members.iter().filter_map(|m| at.get(m).copied()).collect(),
            )
        })
        .collect();
    LibraryRows {
        tracks: rows,
        lists,
    }
}

/// What writing the library did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyWritten {
    pub counts: Counts,
    /// Covers no track needs any more whose files could not be deleted.
    pub cover_errors: Vec<String>,
}

/// The library's database while it is written: a copy in a folder of its own on the
/// computer. A key waits for every page a database writes; the finished file goes over at
/// once, in one step.
struct Working {
    folder: PathBuf,
    conn: Connection,
    uuid: String,
}

impl Working {
    fn file(folder: &Path) -> PathBuf {
        folder.join("m.db")
    }

    /// A copy of the key's library, or a new one when there is none.
    fn open(dest: &Path) -> Result<Self> {
        let folder = std::env::temp_dir().join(format!("engine-{}", new_uuid()?));
        std::fs::create_dir_all(&folder).map_err(io_error(&folder))?;
        let opened = open_in(dest, &Self::file(&folder));
        if opened.is_err() {
            let _ = std::fs::remove_dir_all(&folder);
        }
        let (conn, uuid) = opened?;
        Ok(Self { folder, conn, uuid })
    }

    /// Puts the database on the key at `dest` when `keep`, and removes the copy.
    fn finish(self, dest: &Path, keep: bool) -> Result<()> {
        let Self { folder, conn, .. } = self;
        let closed = conn.close().map_err(|(_, e)| e);
        let put = || -> Result<()> {
            closed?;
            let file = Self::file(&folder);
            let data = std::fs::read(&file).map_err(io_error(&file))?;
            crate::write_atomic(&db_path(dest), &data)
        };
        let done = if keep { put() } else { Ok(()) };
        let _ = std::fs::remove_dir_all(&folder);
        done
    }
}

/// Opens `file` as a copy of the library on the key at `dest`, or as a new one.
fn open_in(dest: &Path, file: &Path) -> Result<(Connection, String)> {
    let db = db_path(dest);
    if db.is_file() {
        // Opened where it is first: a write another program left half done is undone.
        schema::check_existing(&Connection::open(&db)?)?;
        std::fs::copy(&db, file).map_err(io_error(&db))?;
        let conn = Connection::open(file)?;
        let id = schema::check_existing(&conn)?;
        return Ok((conn, id.uuid));
    }
    let dir = dest.join(LIBRARY_DIR);
    if dir.join(OLD_DB_FILE).is_file() {
        return Err(format_error(
            "the key holds an Engine library of an older version; it was left as it is",
        ));
    }
    let folder = db.parent().unwrap_or(&dir).to_path_buf();
    std::fs::create_dir_all(&folder).map_err(io_error(&folder))?;
    let conn = Connection::open(file)?;
    let uuid = new_uuid()?;
    schema::create(&conn, &uuid, random_i64()?)?;
    Ok((conn, uuid))
}

/// Writes the export's tracks (those with a place on the key) and playlists into the
/// library on the key at `dest`. `offset_ms` is the nudge the tracks' times carry; `files`
/// what the copied files say.
pub fn write_key(
    dest: &Path,
    tracks: &[DeviceTrack],
    playlists: &Playlists,
    replace: bool,
    offset_ms: f64,
    files: &mut CopiedFiles,
) -> Result<KeyWritten> {
    let rows = library_rows(dest, tracks, playlists, offset_ms, files);
    let arts = &files.gallery.arts;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let mut work = Working::open(dest)?;
    let write = writer::Write {
        tracks: &rows.tracks,
        playlists: &rows.lists,
        art: arts,
        replace,
        now,
    };
    let written = art::write_files(dest, arts)
        .and_then(|()| writer::write_library(&mut work.conn, &work.uuid, &write));
    work.finish(dest, written.is_ok())?;
    // The library without their rows is in place: only now may the files go.
    let (counts, dropped) = written?;
    Ok(KeyWritten {
        counts,
        cover_errors: art::remove_files(dest, &dropped),
    })
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
