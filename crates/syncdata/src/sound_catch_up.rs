//! The sound vectors of a library that synced before they travelled
//! (`track_map::SOUND`). Done once, by the first export after the update:
//!
//! - a vector another device sent while this one ran the earlier version,
//!   which only kept it in the registers, gets its row;
//! - a vector this library has, and no register tells of, gets its register.
//!   No other field group is looked at.
//!
//! In steps of a hundred tracks, each a transaction of its own: the app
//! never waits long to write, and a run that is stopped goes on next time
//! with what is left.

use std::time::Duration;

use fades_bep::CancelToken;
use fades_library::sound::MODEL;
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::Value;

use crate::capture::Ctx;
use crate::clock::Clock;
use crate::db;
use crate::error::{Error, Result};
use crate::record::{EXISTS, Kind};
use crate::track_map::{self, PLACEHOLDER_PREFIX, SOUND};

/// Says for which model this was done.
const DONE: &str = "sounds_caught_up";
/// Tracks per transaction.
const STEP: usize = 100;
/// Between two steps, so another writer gets its turn.
const PAUSE: Duration = Duration::from_millis(10);

/// What catching up did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caught {
    /// Vectors received earlier that have their row now.
    pub taken: usize,
    /// Vectors of this library that go out now.
    pub sent: usize,
}

/// Catches up, after a capture (every track that syncs has its record).
pub(crate) fn run(conn: &mut Connection, device: &str, cancel: &CancelToken) -> Result<Caught> {
    if db::meta(conn, DONE)?.as_deref() == Some(MODEL) {
        return Ok(Caught::default());
    }
    let waiting = received(conn)?;
    in_steps(conn, &waiting, cancel, take)?;
    let own = untold(conn)?;
    in_steps(conn, &own, cancel, |tx, tracks| tell(tx, device, tracks))?;
    db::set_meta(conn, DONE, MODEL)?;
    Ok(Caught {
        taken: waiting.len(),
        sent: own.len(),
    })
}

/// A track's row and identity.
type Track = (i64, String);

fn in_steps(
    conn: &mut Connection,
    tracks: &[Track],
    cancel: &CancelToken,
    step: impl Fn(&Transaction<'_>, &[Track]) -> Result<()>,
) -> Result<()> {
    for some in tracks.chunks(STEP) {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let tx = conn.transaction()?;
        step(&tx, some)?;
        tx.commit()?;
        std::thread::sleep(PAUSE);
    }
    Ok(())
}

fn tracks(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Track>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(args, |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The tracks without a vector of this model whose registers hold one.
fn received(conn: &Connection) -> Result<Vec<Track>> {
    tracks(
        conn,
        "SELECT t.id, t.uid FROM tracks t \
         JOIN sync_state s ON s.kind = ?1 AND s.key = t.uid AND s.grp = ?2 \
         WHERE NOT EXISTS (SELECT 1 FROM sound_vectors v WHERE v.track_id = t.id AND v.model = ?3)",
        params![Kind::Track.as_str(), SOUND, MODEL],
    )
}

/// The tracks with a vector of this model, a file here and a record, whose
/// registers hold no vector.
fn untold(conn: &Connection) -> Result<Vec<Track>> {
    tracks(
        conn,
        "SELECT t.id, t.uid FROM sound_vectors v JOIN tracks t ON t.id = v.track_id \
         JOIN sync_state e ON e.kind = ?1 AND e.key = t.uid AND e.grp = ?4 \
         WHERE v.model = ?3 AND substr(t.path, 1, length(?5)) <> ?5 \
         AND NOT EXISTS (SELECT 1 FROM sync_state s \
             WHERE s.kind = ?1 AND s.key = t.uid AND s.grp = ?2) \
         GROUP BY t.uid",
        params![
            Kind::Track.as_str(),
            SOUND,
            MODEL,
            EXISTS,
            PLACEHOLDER_PREFIX
        ],
    )
}

fn take(tx: &Transaction<'_>, tracks: &[Track]) -> Result<()> {
    let muted: i64 = tx.query_row("SELECT muted FROM sync_mute", [], |r| r.get(0))?;
    db::set_muted(tx, true)?;
    for (id, uid) in tracks {
        let value: Option<String> = tx
            .prepare_cached(
                "SELECT value FROM sync_state WHERE kind = ?1 AND key = ?2 AND grp = ?3",
            )?
            .query_row(params![Kind::Track.as_str(), uid, SOUND], |r| r.get(0))
            .optional()?;
        if let Some(value) = value.and_then(|v| serde_json::from_str::<Value>(&v).ok()) {
            track_map::write_group(tx, *id, SOUND, &value)?;
        }
    }
    db::set_muted(tx, muted != 0)
}

/// Writes the registers at the time of each track's last edit: telling of a
/// vector is no edit, and a track another device deleted since stays deleted.
fn tell(tx: &Transaction<'_>, device: &str, tracks: &[Track]) -> Result<()> {
    let mut ctx = Ctx::new(tx, device)?;
    for (id, uid) in tracks {
        let Some(value) = track_map::read_sound(tx, *id)? else {
            continue;
        };
        let last: Option<String> = tx
            .prepare_cached("SELECT MAX(clock) FROM sync_state WHERE kind = ?1 AND key = ?2")?
            .query_row(params![Kind::Track.as_str(), uid], |r| r.get(0))?;
        if let Some(at) = last.as_deref().and_then(Clock::parse) {
            let clock = Clock::new(at.wall, at.counter, device);
            ctx.write_at(Kind::Track, uid, SOUND, value, clock)?;
        }
    }
    ctx.finish()
}
