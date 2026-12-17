//! The library in a backup: the consistent copy made with SQLite's own
//! `VACUUM INTO`, the dry run of a restore, the NEW library file built from a
//! backup, and the swap that puts that file in place of the live one.
//!
//! The live library file is never written by a restore. The new file is
//! extracted (and checked) beside it; its tracks are tied to the audio this
//! device has: a track whose path or content identity (`uid`) is in the live
//! library takes that library's path, so cues and playlists land on the files
//! that are here; a track that is nowhere here keeps the path it had and is
//! reported as missing audio when that file is not there.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use super::{Archive, BackupError, LIBRARY_ENTRY, Result};
use crate::{Library, drives};

/// What a library holds, for summaries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub tracks: u64,
    pub cues: u64,
    /// Playlists and smart lists (not folders).
    pub playlists: u64,
    pub history_sessions: u64,
    pub sample_sets: u64,
}

fn count(conn: &Connection, sql: &str) -> Result<u64> {
    let n: i64 = conn.query_row(sql, [], |r| r.get(0))?;
    Ok(u64::try_from(n).unwrap_or(0))
}

fn counts_in(conn: &Connection) -> Result<Counts> {
    Ok(Counts {
        tracks: count(conn, "SELECT COUNT(*) FROM tracks")?,
        cues: count(conn, "SELECT COUNT(*) FROM cues")?,
        playlists: count(conn, "SELECT COUNT(*) FROM nodes WHERE kind != 'folder'")?,
        history_sessions: count(conn, "SELECT COUNT(*) FROM history_sessions")?,
        sample_sets: count(conn, "SELECT COUNT(*) FROM sample_sets")?,
    })
}

/// A track of the live library, for tying the backup's tracks to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTrack {
    pub uid: Option<String>,
    pub path: String,
}

/// What the live library holds, as a restore needs to know it.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub tracks: Vec<LiveTrack>,
    pub counts: Counts,
}

/// Whether the audio file a track's path names is there now.
pub fn audio_exists(path: &str) -> bool {
    drives::file_of(path).exists()
}

/// What a restore would do, before it does anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// What the backup holds, and what the library holds now.
    pub backup: Counts,
    pub here: Counts,
    /// Backup tracks that are here too, found by their content identity.
    pub by_uid: u64,
    /// Found by their path only.
    pub by_path: u64,
    /// Backup tracks that are not in this library (the restore adds them).
    pub added: u64,
    /// Tracks of this library that are not in the backup (the restored
    /// library no longer lists them; the copy of the current library keeps
    /// them).
    pub only_here: u64,
    /// Tracks whose audio file is not on this device.
    pub missing_audio: u64,
    /// A few of them, by name.
    pub missing_examples: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Uid,
    Path,
    New,
}

struct BackupTrack {
    id: i64,
    uid: String,
    path: String,
    name: String,
}

struct Mapped {
    id: i64,
    path: String,
    how: How,
    name: String,
}

/// Ties the backup's tracks to the live ones (see the module's text).
fn map_tracks(tracks: Vec<BackupTrack>, live: &Live) -> Vec<Mapped> {
    let mut by_uid: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut paths: HashSet<&str> = HashSet::new();
    for t in &live.tracks {
        paths.insert(&t.path);
        if let Some(uid) = t.uid.as_deref().filter(|u| !u.is_empty()) {
            by_uid.entry(uid).or_default().push(&t.path);
        }
    }
    let mut claimed: HashSet<String> = HashSet::new();
    // First the tracks whose own path is here: they keep it.
    let kept: Vec<bool> = tracks
        .iter()
        .map(|t| paths.contains(t.path.as_str()) && claimed.insert(t.path.clone()))
        .collect();
    // Then the rest: a live file of the same content, or their own path
    // (with a `#<n>` when another track already has it).
    let mut result = Vec::new();
    for (t, kept) in tracks.into_iter().zip(kept) {
        let how = if !t.uid.is_empty() && by_uid.contains_key(t.uid.as_str()) {
            How::Uid
        } else if kept {
            How::Path
        } else {
            How::New
        };
        let chosen = if kept {
            t.path.clone()
        } else {
            let wanted = by_uid
                .get(t.uid.as_str())
                .and_then(|list| list.iter().find(|p| !claimed.contains(**p)))
                .map_or(t.path.as_str(), |p| *p);
            let mut chosen = wanted.to_owned();
            let mut n = 2;
            while claimed.contains(&chosen) {
                chosen = format!("{wanted}#{n}");
                n += 1;
            }
            claimed.insert(chosen.clone());
            chosen
        };
        result.push(Mapped {
            id: t.id,
            path: chosen,
            how,
            name: t.name,
        });
    }
    result
}

/// Removes a library file and the files SQLite keeps beside it.
pub fn remove_library_files(path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal", ".part"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let _ = std::fs::remove_file(name);
    }
}

impl Library {
    /// The file this library is open on (`None` for one in memory).
    pub fn file_path(&self) -> Option<std::path::PathBuf> {
        self.conn
            .path()
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from)
    }

    /// A consistent copy of the library in a new file `dest`, made with
    /// SQLite's `VACUUM INTO` (a view as of one moment, while the app keeps
    /// writing). Without `waveforms` the copy leaves out the overview and the
    /// transients, which analysis rebuilds. Returns what the copy holds.
    pub fn backup_copy(&self, dest: &Path, waveforms: bool) -> Result<Counts> {
        if dest.exists() {
            return Err(BackupError::Library(
                "the copy's file exists already".to_owned(),
            ));
        }
        let result = (|| {
            self.conn
                .execute("VACUUM INTO ?1", [dest.to_string_lossy()])?;
            let copy = Connection::open(dest)?;
            if !waveforms {
                copy.execute_batch("UPDATE tracks SET overview = NULL; DELETE FROM transients;")?;
                copy.execute_batch("VACUUM")?;
            }
            counts_in(&copy)
        })();
        if result.is_err() {
            remove_library_files(dest);
        }
        result
    }

    /// The live library as a restore reads it: each track's identity and
    /// path, and the counts.
    pub fn live_for_restore(&self) -> Result<Live> {
        let mut stmt = self
            .conn
            .prepare("SELECT uid, path FROM tracks ORDER BY id")?;
        let tracks = stmt
            .query_map([], |r| {
                Ok(LiveTrack {
                    uid: r.get(0)?,
                    path: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Live {
            tracks,
            counts: counts_in(&self.conn)?,
        })
    }

    /// Puts the library file `new_file` (built beside the live one, closed)
    /// in place of the file this library is open on, and opens it. If
    /// anything fails before the swap the live file is as it was and still
    /// open. The caller keeps a copy of the old library first, where the
    /// device keeps backups.
    pub fn adopt_file(&mut self, new_file: &Path) -> Result<()> {
        let live = self
            .file_path()
            .ok_or_else(|| BackupError::Library("this library is not a file".to_owned()))?;
        // The new file must be there, hold a library and open before anything
        // moves: opening a missing or empty file would make an empty library
        // and put it in place of the live one.
        holds_a_library(new_file)?;
        Library::open(new_file)?
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        // Everything the WAL holds goes into the file first, so no stale
        // WAL is left to be read against the new one.
        let busy: i64 = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        if busy != 0 {
            return Err(BackupError::Library(
                "the library is busy; try again in a moment".to_owned(),
            ));
        }
        let placeholder = Connection::open_in_memory()?;
        let old = std::mem::replace(&mut self.conn, placeholder);
        if let Err((old, e)) = old.close() {
            self.conn = old;
            return Err(e.into());
        }
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut name = live.as_os_str().to_owned();
            name.push(suffix);
            let _ = std::fs::remove_file(name);
        }
        let swapped = std::fs::rename(new_file, &live);
        // Whatever happened, the file at `live` is a library: open it.
        match (swapped, Library::open(&live)) {
            (Ok(()), Ok(lib)) => {
                self.conn = lib.conn;
                Ok(())
            }
            (swapped, reopened) => {
                if let Ok(lib) = reopened {
                    self.conn = lib.conn;
                }
                Err(BackupError::Library(match swapped {
                    Err(e) => format!("the restored library could not be put in place: {e}"),
                    Ok(()) => "the restored library could not be opened".to_owned(),
                }))
            }
        }
    }
}

fn backup_tracks(conn: &Connection) -> Result<Vec<BackupTrack>> {
    let mut stmt =
        conn.prepare("SELECT id, COALESCE(uid, ''), path, artist, title FROM tracks ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        let (artist, title): (String, String) = (r.get(3)?, r.get(4)?);
        Ok(BackupTrack {
            id: r.get(0)?,
            uid: r.get(1)?,
            path: r.get(2)?,
            name: [artist, title]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" - "),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Archive {
    /// Builds a NEW library file at `target` (which must not exist) from this
    /// backup, tied to the audio of `live`, and gives the dry run: what the
    /// restore would do. The live file is not touched; on any error nothing
    /// is left at `target`. `exists` says whether an audio file is on this
    /// device.
    pub fn prepare_library(
        &self,
        live: &Live,
        exists: &dyn Fn(&str) -> bool,
        target: &Path,
    ) -> Result<Plan> {
        if target.exists() {
            return Err(BackupError::Library(
                "the file for the restored library already exists".to_owned(),
            ));
        }
        let result = self.prepare_into(live, exists, target);
        if result.is_err() {
            remove_library_files(target);
        }
        result
    }

    fn prepare_into(
        &self,
        live: &Live,
        exists: &dyn Fn(&str) -> bool,
        target: &Path,
    ) -> Result<Plan> {
        if self.entry(LIBRARY_ENTRY).is_none() {
            return Err(BackupError::Incomplete(LIBRARY_ENTRY.to_owned()));
        }
        self.extract(LIBRARY_ENTRY, target)?;
        let lib = Library::open(target)?;
        let mapped = map_tracks(backup_tracks(&lib.conn)?, live);
        let tx = lib.conn.unchecked_transaction()?;
        // Two steps, so that no path is ever taken twice on the way.
        for m in &mapped {
            tx.execute(
                "UPDATE tracks SET path = ?2 WHERE id = ?1",
                params![m.id, format!("\u{1}{}", m.id)],
            )?;
        }
        for m in &mapped {
            tx.execute(
                "UPDATE tracks SET path = ?2 WHERE id = ?1",
                params![m.id, m.path],
            )?;
        }
        tx.commit()?;
        let mut plan = Plan {
            backup: counts_in(&lib.conn)?,
            here: live.counts,
            ..Plan::default()
        };
        let mut kept_live: HashSet<&str> = HashSet::new();
        for m in &mapped {
            match m.how {
                How::Uid => plan.by_uid += 1,
                How::Path => plan.by_path += 1,
                How::New => plan.added += 1,
            }
            kept_live.insert(&m.path);
            if !exists(&m.path) {
                plan.missing_audio += 1;
                if plan.missing_examples.len() < 5 {
                    let name = if m.name.is_empty() { &m.path } else { &m.name };
                    plan.missing_examples.push(name.clone());
                }
            }
        }
        plan.only_here = live
            .tracks
            .iter()
            .filter(|t| !kept_live.contains(t.path.as_str()))
            .count() as u64;
        lib.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        drop(lib);
        Ok(plan)
    }
}

/// Puts the restored library `new_file` in place of the library file at
/// `live`, which does not open: it is not removed but kept beside, under a
/// name of its own (with its side files). Gives the library, open, and where
/// the damaged file went. If anything fails, `live` is as it was.
pub fn replace_damaged(live: &Path, new_file: &Path) -> Result<(Library, PathBuf)> {
    // A link stays one: the file it leads to is set aside and replaced.
    let live = &std::fs::canonicalize(live).unwrap_or_else(|_| live.to_owned());
    holds_a_library(new_file)?;
    Library::open(new_file)?
        .conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    let with = |path: &Path, suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let aside = (1..=999)
        .map(|n| match n {
            1 => with(live, ".damaged"),
            n => with(live, &format!(".damaged-{n}")),
        })
        .find(|p| !p.exists())
        .ok_or_else(|| {
            BackupError::Library("no free name to set the damaged library aside".to_owned())
        })?;
    let suffixes = ["", "-wal", "-shm", "-journal"];
    let mut moved = Vec::new();
    let put_back = |moved: &[&str]| {
        for suffix in moved {
            drop(std::fs::rename(with(&aside, suffix), with(live, suffix)));
        }
    };
    for suffix in suffixes {
        match std::fs::rename(with(live, suffix), with(&aside, suffix)) {
            Ok(()) => moved.push(suffix),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !suffix.is_empty() => {}
            Err(e) => {
                put_back(&moved);
                return Err(BackupError::Library(format!(
                    "the damaged library could not be set aside: {e}"
                )));
            }
        }
    }
    if let Err(e) = std::fs::rename(new_file, live) {
        put_back(&moved);
        return Err(BackupError::Library(format!(
            "the restored library could not be put in place: {e}"
        )));
    }
    let lib = Library::open(live).map_err(|e| {
        BackupError::Library(format!(
            "the restored library is in place but did not open ({e}); the damaged one is kept as {}",
            aside.display()
        ))
    })?;
    Ok((lib, aside))
}

/// An error unless `file` exists and already has the tracks of a library.
fn holds_a_library(file: &Path) -> Result<()> {
    let missing = || BackupError::Library("the restored library is missing or empty".to_owned());
    if std::fs::metadata(file).map_or(true, |m| m.len() == 0) {
        return Err(missing());
    }
    let tables: i64 = Connection::open(file)?.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'tracks'",
        [],
        |r| r.get(0),
    )?;
    if tables == 0 {
        return Err(missing());
    }
    Ok(())
}
