//! Projection: writes the merged state into the library's tables.
//!
//! Every function here reads the registers (the single source of truth after
//! a merge) and brings the rows in line, touching only what differs. They run
//! with the journal muted, so a merge is not counted as a local edit.
//! Nothing here touches an audio file: a tombstone removes library rows only.

use rusqlite::{Transaction, params};
use serde_json::Value;

use crate::db;
use crate::error::Result;
use crate::record::{EXISTS, Kind, visible};
use crate::track_map;

/// What a projection removed, for the import guard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Effects {
    pub tracks_added: usize,
    pub tracks_removed: usize,
    pub nodes_removed: usize,
    pub entries_removed: usize,
    pub plays_removed: usize,
}

impl Effects {
    pub(crate) fn add(&mut self, more: Self) {
        self.tracks_added += more.tracks_added;
        self.tracks_removed += more.tracks_removed;
        self.nodes_removed += more.nodes_removed;
        self.entries_removed += more.entries_removed;
        self.plays_removed += more.plays_removed;
    }

    /// Rows removed in all.
    pub fn removed(&self) -> usize {
        self.tracks_removed + self.nodes_removed + self.entries_removed + self.plays_removed
    }
}

/// Brings the local row of track `uid` in line with its registers.
pub fn project_track(tx: &Transaction<'_>, uid: &str, fx: &mut Effects) -> Result<()> {
    let regs = db::load(tx, Kind::Track, uid)?;
    let row = track_map::find(tx, uid)?;
    let row_uid = match row {
        Some(id) => tx.query_row("SELECT uid FROM tracks WHERE id = ?1", [id], |r| {
            r.get::<_, Option<String>>(0)
        })?,
        None => None,
    };
    if !visible(&regs) {
        let (Some(id), Some(current)) = (row, row_uid) else {
            return Ok(());
        };
        if current != uid {
            return Ok(());
        }
        let moved_to = regs
            .get(EXISTS)
            .and_then(|(_, v)| v.get("moved_to"))
            .and_then(Value::as_str);
        if let Some(to) = moved_to.filter(|to| track_map::find(tx, to).ok().flatten().is_none()) {
            let burn = fades_library::identity::is_burned_shape(to).then_some("burned");
            tx.execute(
                "UPDATE tracks SET uid = ?2, uid_burn = ?3 WHERE id = ?1",
                params![id, to, burn],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO uid_aliases (old_uid, track_id) VALUES (?1, ?2)",
                params![uid, id],
            )?;
        } else {
            // The track's entries go with it (they would be left pointing at
            // nothing); they are listed again if the track comes back.
            tx.execute(
                "INSERT OR IGNORE INTO sync_pending (kind, key) SELECT 'entries', k.key FROM playlist_entries e \
                 JOIN sync_node_keys k ON k.node_id = e.node_id WHERE e.track_id = ?1",
                [id],
            )?;
            tx.execute("DELETE FROM playlist_entries WHERE track_id = ?1", [id])?;
            tx.execute("DELETE FROM tracks WHERE id = ?1", [id])?;
            fx.tracks_removed += 1;
        }
        return Ok(());
    }
    let id = match (row, row_uid) {
        (Some(id), Some(current)) if current == uid => id,
        (Some(_), _) => return Ok(()),
        (None, _) => {
            fx.tracks_added += 1;
            track_map::insert_placeholder(tx, uid)?
        }
    };
    let local = track_map::read(tx, id)?;
    for (group, (_, value)) in &regs {
        if group != EXISTS && local.get(group) != Some(value) {
            track_map::write_group(tx, id, group, value)?;
        }
    }
    Ok(())
}
