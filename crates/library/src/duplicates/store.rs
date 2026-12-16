//! The database side of the duplicates: what the grouping reads, the groups
//! the user set aside, and the merge of a group into the track kept.

use std::collections::HashSet;

use rusqlite::{OptionalExtension as _, Transaction, params};

use super::{CopyFacts, Facts, audio_id_in, extension};
use crate::{CuePoint, Error, Library, Result};

/// The pairs of tracks the user said are not the same recording, each as
/// (lower id, higher id). They leave with their tracks.
pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS duplicates_set_aside (
    a INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    b INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    PRIMARY KEY (a, b)
);
";

/// The longest audio identity read from a track's imported entry; a longer
/// one is cut and not used.
const AUDIO_ID_READ: i64 = 4096;

/// The cues a merge carries over: all but the hidden marks (the beatgrid
/// anchor, the sections the user removed).
fn shown_cues() -> String {
    format!(
        "kind != {} AND NOT (kind = {} AND hotcue < 0)",
        CuePoint::NO_SECTION,
        CuePoint::GRID
    )
}

/// The kept track's comment with another's added, each said once.
pub fn joined_comment(kept: &str, other: &str) -> String {
    let (kept, other) = (kept.trim(), other.trim());
    if other.is_empty() || kept.contains(other) {
        kept.to_owned()
    } else if kept.is_empty() || other.contains(kept) {
        other.to_owned()
    } else {
        format!("{kept} / {other}")
    }
}

impl Library {
    /// What the grouping needs of every track.
    pub fn duplicate_facts(&self) -> Result<Vec<Facts>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, uid, duration_s, \
             CASE WHEN instr(nml_raw, 'AUDIO_ID=\"') > 0 \
             THEN substr(nml_raw, instr(nml_raw, 'AUDIO_ID=\"'), ?1) END \
             FROM tracks ORDER BY id",
        )?;
        let rows = stmt.query_map([AUDIO_ID_READ], |r| {
            Ok(Facts {
                id: r.get(0)?,
                uid: r.get(1)?,
                duration_s: r.get(2)?,
                audio_id: r
                    .get::<_, Option<String>>(3)?
                    .as_deref()
                    .and_then(audio_id_in),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What decides which tracks without an identity are read for one.
    pub fn copy_facts(&self) -> Result<Vec<CopyFacts>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, uid IS NOT NULL, path, duration_s, filesize_kib FROM tracks ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CopyFacts {
                id: r.get(0)?,
                identified: r.get(1)?,
                extension: extension(&r.get::<_, String>(2)?),
                duration_s: r.get(3)?,
                size_kib: r
                    .get::<_, Option<i64>>(4)?
                    .and_then(|v| u64::try_from(v).ok()),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The pairs set aside as not the same recording.
    pub fn not_duplicates(&self) -> Result<HashSet<(i64, i64)>> {
        let mut stmt = self.conn.prepare("SELECT a, b FROM duplicates_set_aside")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Remembers that the tracks of `group` are not the same recording: the
    /// group is not proposed again (until another track joins it).
    pub fn set_not_duplicates(&mut self, group: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (n, &a) in group.iter().enumerate() {
            for &b in &group[n + 1..] {
                tx.execute(
                    "INSERT OR IGNORE INTO duplicates_set_aside (a, b) \
                     SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM tracks WHERE id = ?1) \
                     AND EXISTS (SELECT 1 FROM tracks WHERE id = ?2)",
                    params![a.min(b), a.max(b)],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Merges `others` into `keep`, in one transaction: `keep` takes their
    /// places in the playlists (where it is not in the list already), their
    /// plays in the history, their sample slots, their cues when it has none
    /// shown, the highest rating, their colour when it has none, their
    /// comments, the sum of the play counts and their identities (as
    /// aliases, so other devices still find it). Then they leave the
    /// collection; their files are not touched. Tracks no longer there are
    /// skipped.
    pub fn merge_duplicates(&mut self, keep: i64, others: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        if !exists(&tx, keep)? {
            return Err(Error::Invalid(
                "The track to keep is no longer in the collection.".into(),
            ));
        }
        let key = crate::nml_io::primary_key_of(&tx, keep)?;
        for &other in others {
            if other == keep || !exists(&tx, other)? {
                continue;
            }
            take_places(&tx, keep, other, &key)?;
            take_fields(&tx, keep, other)?;
            take_cues(&tx, keep, other)?;
            take_identity(&tx, keep, other)?;
            crate::maintenance::delete_track_rows(&tx, other)?;
        }
        tx.execute("UPDATE tracks SET dirty = 1 WHERE id = ?1", [keep])?;
        tx.commit()?;
        Ok(())
    }
}

fn exists(tx: &Transaction<'_>, id: i64) -> Result<bool> {
    Ok(tx
        .query_row("SELECT 1 FROM tracks WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// The playlist entries, the plays and the sample slots of `other` go to
/// `keep`, at the same positions. In a playlist that has `keep` already,
/// `other`'s entries go: the list would hold the same recording twice.
fn take_places(tx: &Transaction<'_>, keep: i64, other: i64, key: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM playlist_entries WHERE track_id = ?2 \
         AND node_id IN (SELECT node_id FROM playlist_entries WHERE track_id = ?1)",
        params![keep, other],
    )?;
    tx.execute(
        "UPDATE playlist_entries SET track_id = ?1, key = ?3 WHERE track_id = ?2",
        params![keep, other, key],
    )?;
    tx.execute(
        "UPDATE history_entries SET track_id = ?1 WHERE track_id = ?2",
        params![keep, other],
    )?;
    tx.execute(
        "UPDATE sample_cells SET track_id = ?1 WHERE track_id = ?2",
        params![keep, other],
    )?;
    Ok(())
}

fn take_fields(tx: &Transaction<'_>, keep: i64, other: i64) -> Result<()> {
    let comment = |id: i64| -> Result<String> {
        Ok(
            tx.query_row("SELECT comment FROM tracks WHERE id = ?1", [id], |r| {
                r.get(0)
            })?,
        )
    };
    let comment = joined_comment(&comment(keep)?, &comment(other)?);
    tx.execute(
        "UPDATE tracks SET \
         rating = MAX(rating, (SELECT rating FROM tracks WHERE id = ?2)), \
         playcount = playcount + (SELECT playcount FROM tracks WHERE id = ?2), \
         color = CASE WHEN color = 0 THEN (SELECT color FROM tracks WHERE id = ?2) ELSE color END, \
         comment = ?3 \
         WHERE id = ?1",
        params![keep, other, comment],
    )?;
    Ok(())
}

/// `other`'s cues, hot cues and loops, when `keep` has none shown.
fn take_cues(tx: &Transaction<'_>, keep: i64, other: i64) -> Result<()> {
    let shown = shown_cues();
    let kept: i64 = tx.query_row(
        &format!("SELECT COUNT(*) FROM cues WHERE track_id = ?1 AND {shown}"),
        [keep],
        |r| r.get(0),
    )?;
    if kept == 0 {
        tx.execute(
            &format!(
                "INSERT INTO cues (track_id, position, kind, name, start_s, len_s, hotcue, \
                 display_order, repeats, color) \
                 SELECT ?1, position, kind, name, start_s, len_s, hotcue, display_order, repeats, color \
                 FROM cues WHERE track_id = ?2 AND {shown} ORDER BY position, rowid"
            ),
            params![keep, other],
        )?;
    }
    Ok(())
}

/// `other`'s identities answer for `keep` from now on: its own (unless it
/// is `keep`'s too) and those it answered for.
fn take_identity(tx: &Transaction<'_>, keep: i64, other: i64) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO uid_aliases (old_uid, track_id) \
         SELECT uid, ?1 FROM tracks WHERE id = ?2 AND uid IS NOT NULL \
         AND uid IS NOT (SELECT uid FROM tracks WHERE id = ?1)",
        params![keep, other],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO uid_aliases (old_uid, track_id) \
         SELECT old_uid, ?1 FROM uid_aliases WHERE track_id = ?2",
        params![keep, other],
    )?;
    Ok(())
}
