//! Writes the export's tracks and playlists into a library database, new or already on the
//! key. A track is known by its path: one this export lists is updated in place (its id,
//! date added and plays kept), every other track is left alone. A playlist this export names
//! gets exactly this export's tracks, in order; other playlists are left alone. On Replace,
//! tracks that point into `Contents/` but are not in this export go, since their audio is
//! swept from the key, and so do the covers only they pointed at and the playlists this
//! export does not name, unless they hold a track from elsewhere. A cover is stored once: a
//! row with the same hash is reused. No other cover row is ever changed or removed, whether
//! or not a track points at it: it may belong to other software.

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use super::art::NO_ART;
use super::convert::EngineTrack;
use crate::Result;
use crate::covers::{Art, Hash};
use crate::m3u::PlaylistKey;

/// Where the export's audio sits, as the library names it.
pub const OUR_AUDIO: &str = "../Contents/";

/// What a write did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// Tracks in the library this export did not touch.
    pub kept: usize,
    pub playlists: usize,
}

/// Everything one write needs.
#[derive(Debug, Clone, Copy)]
pub struct Write<'a> {
    pub tracks: &'a [EngineTrack],
    /// Indices into `tracks`, by playlist, in order.
    pub playlists: &'a [(PlaylistKey, Vec<usize>)],
    /// The covers the tracks' `art` points into.
    pub art: &'a [Art],
    /// Drop our earlier tracks this export no longer lists.
    pub replace: bool,
    /// Seconds since 1970, for the dates the rows carry.
    pub now: i64,
}

fn track_id(db: &Connection, path: &str) -> Result<Option<i64>> {
    Ok(db
        .query_row("SELECT id FROM Track WHERE path = ?1", [path], |r| r.get(0))
        .optional()?)
}

fn text(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

/// The row of the cover `art`, made when the library has none with its hash.
fn art_row(db: &Connection, art: &Art) -> Result<i64> {
    let hash = art.hash.as_slice();
    if let Some(id) = db
        .query_row(
            "SELECT id FROM AlbumArt WHERE hash = ?1 ORDER BY id LIMIT 1",
            [hash],
            |r| r.get(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    db.execute(
        "INSERT INTO AlbumArt (hash, albumArt) VALUES (?1, ?2)",
        params![hash, art.jpeg],
    )?;
    Ok(db.last_insert_rowid())
}

/// The cover rows of the export's covers that its tracks use, by their place in `w.art`.
fn art_rows(db: &Connection, w: &Write) -> Result<HashMap<usize, i64>> {
    let mut rows = HashMap::new();
    for at in w.tracks.iter().filter_map(|t| t.art) {
        if let Some(art) = w.art.get(at).filter(|_| !rows.contains_key(&at)) {
            rows.insert(at, art_row(db, art)?);
        }
    }
    Ok(rows)
}

fn update_track(
    db: &Connection,
    id: i64,
    t: &EngineTrack,
    art: Option<i64>,
    now: i64,
) -> Result<()> {
    db.execute(
        "UPDATE Track SET length = ?2, bpm = ?3, year = ?4, filename = ?5, bitrate = ?6, \
         bpmAnalyzed = ?7, fileBytes = ?8, title = ?9, artist = ?10, album = ?11, genre = ?12, \
         key = ?13, rating = ?14, fileType = ?15, isAnalyzed = 1, isAvailable = 1, \
         isBeatGridLocked = 1, lastEditTime = ?16, albumArtId = COALESCE(?17, albumArtId) \
         WHERE id = ?1",
        params![
            id,
            t.length,
            t.bpm.round() as i64,
            t.year,
            t.filename,
            t.bitrate,
            t.bpm,
            t.file_bytes,
            t.title,
            text(&t.artist),
            text(&t.album),
            text(&t.genre),
            t.key,
            t.rating,
            t.file_type,
            now,
            art
        ],
    )?;
    Ok(())
}

fn insert_track(db: &Connection, t: &EngineTrack, art: i64, now: i64) -> Result<i64> {
    db.execute(
        "INSERT INTO Track (length, bpm, year, path, filename, bitrate, bpmAnalyzed, \
         albumArtId, fileBytes, title, artist, album, genre, key, rating, isPlayed, fileType, \
         isAnalyzed, dateCreated, dateAdded, isAvailable, isMetadataOfPackedTrackChanged, \
         isPerfomanceDataOfPackedTrackChanged, isMetadataImported, pdbImportKey, \
         isBeatGridLocked, streamingFlags, explicitLyrics, lastEditTime) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?17, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 0, ?15, 1, \
         ?16, ?16, 1, 0, 0, 1, 0, 1, 0, 0, ?16)",
        params![
            t.length,
            t.bpm.round() as i64,
            t.year,
            t.path,
            t.filename,
            t.bitrate,
            t.bpm,
            t.file_bytes,
            t.title,
            text(&t.artist),
            text(&t.album),
            text(&t.genre),
            t.key,
            t.rating,
            t.file_type,
            now,
            art
        ],
    )?;
    Ok(db.last_insert_rowid())
}

fn write_performance(db: &Connection, id: i64, t: &EngineTrack) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO PerformanceData (trackId) VALUES (?1)",
        [id],
    )?;
    db.execute(
        "UPDATE PerformanceData SET trackData = ?2, \
         overviewWaveFormData = COALESCE(?3, overviewWaveFormData), beatData = ?4, \
         quickCues = ?5, loops = ?6, thirdPartySourceId = 0, activeOnLoadLoops = NULL \
         WHERE trackId = ?1",
        params![
            id,
            t.track_data,
            t.overview,
            t.beat_data,
            t.quick_cues,
            t.loops
        ],
    )?;
    Ok(())
}

/// Removes a track and everything that points at it; a list's entry for a track of another
/// library, whose number may be the same, stays.
fn remove_track(db: &Connection, id: i64, uuid: &str) -> Result<()> {
    // One by one, so the list's links are mended around each.
    let entities: Vec<i64> = db
        .prepare(
            "SELECT id FROM PlaylistEntity \
             WHERE trackId = ?1 AND COALESCE(databaseUuid, ?2) = ?2",
        )?
        .query_map(params![id, uuid], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for e in entities {
        db.execute("DELETE FROM PlaylistEntity WHERE id = ?1", [e])?;
    }
    db.execute("DELETE FROM PreparelistEntity WHERE trackId = ?1", [id])?;
    db.execute("DELETE FROM PerformanceData WHERE trackId = ?1", [id])?;
    db.execute("DELETE FROM Track WHERE id = ?1", [id])?;
    Ok(())
}

/// Removes our tracks that `w` no longer lists; how many went, and the covers they showed.
fn remove_unlisted(db: &Connection, w: &Write, uuid: &str) -> Result<(usize, BTreeSet<i64>)> {
    let listed: HashSet<&str> = w.tracks.iter().map(|t| t.path.as_str()).collect();
    let ours: Vec<(i64, String, Option<i64>)> = db
        .prepare("SELECT id, path, albumArtId FROM Track WHERE substr(path, 1, ?1) = ?2")?
        .query_map(params![OUR_AUDIO.len() as i64, OUR_AUDIO], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut removed = 0;
    let mut covers = BTreeSet::new();
    for (id, path, art) in ours {
        if !listed.contains(path.as_str()) {
            remove_track(db, id, uuid)?;
            removed += 1;
            covers.extend(art);
        }
    }
    Ok((removed, covers))
}

fn any(db: &Connection, sql: &str, by: impl rusqlite::ToSql) -> Result<bool> {
    Ok(db.query_row(sql, [by], |_| Ok(())).optional()?.is_some())
}

/// Removes the cover rows `covers` that no track points at any more, the empty row never;
/// the hashes no row holds after that, whose files can go.
fn remove_unused_covers(db: &Connection, covers: &BTreeSet<i64>) -> Result<Vec<Hash>> {
    let mut hashes: Vec<Hash> = Vec::new();
    for &id in covers.iter().filter(|&&id| id != NO_ART) {
        if any(db, "SELECT 1 FROM Track WHERE albumArtId = ?1 LIMIT 1", id)? {
            continue;
        }
        let hash: Option<Value> = db
            .query_row("SELECT hash FROM AlbumArt WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        db.execute("DELETE FROM AlbumArt WHERE id = ?1", [id])?;
        // A hash of another kind names no file we know of.
        if let Some(Value::Blob(bytes)) = hash {
            hashes.extend(Hash::try_from(bytes.as_slice()));
        }
    }
    let mut free = Vec::new();
    for hash in hashes {
        let held = "SELECT 1 FROM AlbumArt WHERE hash = ?1 LIMIT 1";
        if !any(db, held, hash.as_slice())? {
            free.push(hash);
        }
    }
    Ok(free)
}

/// A list's edit date is text (`2026-12-25 10:00:00`), unlike a track's, which is in
/// seconds: turns the seconds our earlier exports wrote into it.
fn mend_list_dates(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE Playlist SET lastEditTime = datetime(lastEditTime, 'unixepoch') \
         WHERE typeof(lastEditTime) = 'integer'",
        [],
    )?;
    Ok(())
}

/// The list called `title` under `parent` (0 for the top), made last among its siblings
/// when there is none.
fn list_id(db: &Connection, title: &str, parent: i64, now: i64) -> Result<i64> {
    if let Some(id) = db
        .query_row(
            "SELECT id FROM Playlist WHERE title = ?1 AND parentListId = ?2",
            params![title, parent],
            |r| r.get(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    db.execute(
        "INSERT INTO Playlist (title, parentListId, isPersisted, nextListId, lastEditTime, \
         isExplicitlyExported) VALUES (?1, ?2, 1, 0, datetime(?3, 'unixepoch'), 1)",
        params![title, parent, now],
    )?;
    Ok(db.last_insert_rowid())
}

/// Sets the list `list` to `tracks`, in order, each once.
fn fill_list(db: &Connection, list: i64, tracks: &[i64], uuid: &str) -> Result<()> {
    db.execute("DELETE FROM PlaylistEntity WHERE listId = ?1", [list])?;
    let mut seen = HashSet::new();
    let mut previous: Option<i64> = None;
    for &track in tracks.iter().filter(|t| seen.insert(**t)) {
        db.execute(
            "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, \
             membershipReference) VALUES (?1, ?2, ?3, 0, 0)",
            params![list, track, uuid],
        )?;
        let id = db.last_insert_rowid();
        if let Some(p) = previous {
            db.execute(
                "UPDATE PlaylistEntity SET nextEntityId = ?2 WHERE id = ?1",
                [p, id],
            )?;
        }
        previous = Some(id);
    }
    Ok(())
}

/// Writes `w`'s playlists with a track on the key, whose rows are `ids`; the lists' ids.
fn write_lists(db: &Connection, w: &Write, ids: &[i64], uuid: &str) -> Result<HashSet<i64>> {
    let mut named = HashSet::new();
    for (key, members) in w.playlists {
        let chosen: Vec<i64> = members
            .iter()
            .filter_map(|&i| ids.get(i).copied())
            .collect();
        if chosen.is_empty() {
            continue;
        }
        let mut parent = 0;
        for folder in &key.folders {
            parent = list_id(db, folder, parent, w.now)?;
        }
        let list = list_id(db, &key.name, parent, w.now)?;
        fill_list(db, list, &chosen, uuid)?;
        named.insert(list);
    }
    Ok(named)
}

/// The lists holding a track that is not our export's: one from elsewhere on the key, or
/// of another library.
fn lists_of_others(db: &Connection, uuid: &str) -> Result<HashSet<i64>> {
    Ok(db
        .prepare(
            "SELECT DISTINCT e.listId FROM PlaylistEntity e LEFT JOIN Track t \
             ON t.id = e.trackId AND e.databaseUuid = ?1 \
             WHERE t.path IS NULL OR substr(t.path, 1, ?2) != ?3",
        )?
        .query_map(params![uuid, OUR_AUDIO.len() as i64, OUR_AUDIO], |r| {
            r.get(0)
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Removes every list but the ones `named`, those with a track that is not ours, and the
/// folders these are in.
fn remove_other_lists(db: &Connection, named: HashSet<i64>, uuid: &str) -> Result<()> {
    let parents: HashMap<i64, i64> = db
        .prepare("SELECT id, parentListId FROM Playlist")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut kept = HashSet::new();
    for list in named.into_iter().chain(lists_of_others(db, uuid)?) {
        let mut at = Some(list);
        while let Some(id) = at.filter(|&id| kept.insert(id)) {
            at = parents.get(&id).copied();
        }
    }
    // One by one, so the chain of lists is mended around each.
    for id in parents.keys().filter(|id| !kept.contains(id)) {
        db.execute("DELETE FROM PlaylistEntity WHERE listId = ?1", [id])?;
        db.execute("DELETE FROM Playlist WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Writes `w` into the library `db`, whose identity is `uuid`, in one transaction; what it
/// did, and the covers whose rows went and whose files are no longer needed.
pub fn write_library(db: &mut Connection, uuid: &str, w: &Write) -> Result<(Counts, Vec<Hash>)> {
    let tx = db.transaction()?;
    let mut counts = Counts::default();
    let mut unneeded = Vec::new();
    let mut ids = Vec::with_capacity(w.tracks.len());
    let arts = art_rows(&tx, w)?;
    for t in w.tracks {
        let art = t.art.and_then(|at| arts.get(&at).copied());
        let id = if let Some(id) = track_id(&tx, &t.path)? {
            update_track(&tx, id, t, art, w.now)?;
            counts.updated += 1;
            id
        } else {
            counts.added += 1;
            insert_track(&tx, t, art.unwrap_or(NO_ART), w.now)?
        };
        write_performance(&tx, id, t)?;
        ids.push(id);
    }
    if w.replace {
        let (removed, covers) = remove_unlisted(&tx, w, uuid)?;
        counts.removed = removed;
        unneeded = remove_unused_covers(&tx, &covers)?;
    }
    mend_list_dates(&tx)?;
    let named = write_lists(&tx, w, &ids, uuid)?;
    counts.playlists = named.len();
    if w.replace {
        remove_other_lists(&tx, named, uuid)?;
    }
    let total: i64 = tx.query_row("SELECT COUNT(*) FROM Track", [], |r| r.get(0))?;
    let touched: HashSet<i64> = ids.iter().copied().collect();
    counts.kept = usize::try_from(total)
        .unwrap_or(0)
        .saturating_sub(touched.len());
    tx.commit()?;
    Ok((counts, unneeded))
}

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;
