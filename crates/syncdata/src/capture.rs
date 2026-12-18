//! Capture: turns what changed in the library (the journal filled by
//! triggers) into registers with fresh clocks.
//!
//! For every changed record the current rows are compared with the stored
//! registers; each field group that differs gets a new register stamped by
//! the device's hybrid clock, a record that is gone gets a tombstone, a
//! record that is back gets an "alive" register. Nothing is written for a
//! change that did not alter a synced value (a re-analysis that produced the
//! same numbers, an overview redraw).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use fades_bep::CancelToken;
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::{Value, json};

use crate::clock::{Clock, Hlc};
use crate::db;
use crate::error::Result;
use crate::record::{EXISTS, Kind, Regs, exists_value, local_differs, visible};
use crate::track_map;
use crate::turns::{Room, Turns};

/// What a capture did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureStats {
    /// Registers written (each is one line in a record file later).
    pub registers: usize,
    /// Changed records looked at.
    pub records: usize,
    /// Tracks left out because their identity could not be worked out (the
    /// file is not readable here).
    pub unidentified: usize,
}

impl CaptureStats {
    pub(crate) fn add(&mut self, more: Self) {
        self.registers += more.registers;
        self.records += more.records;
        self.unidentified += more.unidentified;
    }
}

/// The state of one capture or merge pass on a transaction.
#[derive(Debug)]
pub struct Ctx<'a> {
    pub tx: &'a Transaction<'a>,
    pub device: &'a str,
    pub hlc: Hlc,
    pub seq: i64,
    pub stats: CaptureStats,
}

impl<'a> Ctx<'a> {
    pub fn new(tx: &'a Transaction<'a>, device: &'a str) -> Result<Self> {
        let hlc = db::meta(tx, "hlc")?.map_or_else(Hlc::default, |t| Hlc::parse(&t));
        let seq = db::meta(tx, "seq")?
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        Ok(Self {
            tx,
            device,
            hlc,
            seq,
            stats: CaptureStats::default(),
        })
    }

    /// Saves the clock and sequence counter.
    pub fn finish(&self) -> Result<()> {
        db::set_meta(self.tx, "hlc", &self.hlc.text())?;
        db::set_meta(self.tx, "seq", &self.seq.to_string())
    }

    fn write(&mut self, kind: Kind, key: &str, group: &str, value: Value, ms: u64) -> Result<()> {
        let clock = self.hlc.tick(ms, self.device);
        self.write_at(kind, key, group, value, clock)
    }

    /// Writes one register of this device at `clock`.
    pub(crate) fn write_at(
        &mut self,
        kind: Kind,
        key: &str,
        group: &str,
        value: Value,
        clock: Clock,
    ) -> Result<()> {
        self.seq += 1;
        db::put(self.tx, kind, key, group, &(clock, value), self.seq)?;
        self.stats.registers += 1;
        Ok(())
    }

    /// Says that a record that was gone exists again, from now.
    pub(crate) fn exists_again(&mut self, kind: Kind, key: &str) -> Result<()> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let ms = now.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
        self.write(kind, key, EXISTS, exists_value(true), ms)
    }

    /// Brings one record's registers in line with what the library holds.
    /// `alive`: the record is in the library; `groups`: its current field
    /// groups; `moved_to`: for a record that is gone because its identity
    /// changed.
    pub fn record(
        &mut self,
        kind: Kind,
        key: &str,
        alive: bool,
        groups: &BTreeMap<String, Value>,
        moved_to: Option<&str>,
        ms: u64,
    ) -> Result<()> {
        let state = db::load(self.tx, kind, key)?;
        self.stats.records += 1;
        if alive {
            let mut wrote = false;
            for (group, value) in groups {
                if local_differs(group, state.get(group), value) {
                    self.write(kind, key, group, value.clone(), ms)?;
                    wrote = true;
                }
            }
            let now = if wrote {
                db::load(self.tx, kind, key)?
            } else {
                state.clone()
            };
            if state.is_empty() || !visible(&now) {
                self.write(kind, key, EXISTS, exists_value(true), ms)?;
            }
        } else if !state.is_empty() && visible(&state) {
            let mut value = exists_value(false);
            if let Some(to) = moved_to {
                value["moved_to"] = json!(to);
            }
            self.write(kind, key, EXISTS, value, ms)?;
        }
        Ok(())
    }
}

/// Dirty rows looked at in one go while the library is held.
const BATCH: i64 = 100;

/// The first dirty rows of a kind, with the latest change time of each key.
pub(crate) fn take_dirty(conn: &Connection, kind: &str, most: i64) -> Result<Vec<(String, u64)>> {
    let mut stmt = conn
        .prepare_cached("SELECT key, ms FROM sync_dirty WHERE kind = ?1 ORDER BY key LIMIT ?2")?;
    let rows = stmt.query_map(params![kind, most], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (key, ms) = row?;
        out.push((key, u64::try_from(ms).unwrap_or(0)));
    }
    Ok(out)
}

/// Takes `key` off the journal: what it stood for is written down.
pub(crate) fn captured(conn: &Connection, kind: &str, key: &str) -> Result<()> {
    conn.prepare_cached("DELETE FROM sync_dirty WHERE kind = ?1 AND key = ?2")?
        .execute(params![kind, key])?;
    Ok(())
}

/// Whether the journal holds anything to capture.
fn any_dirty(conn: &Connection) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM sync_dirty)")?
        .query_row([], |r| r.get(0))?)
}

/// Captures every journalled change. Run inside the caller's transaction.
pub fn capture(ctx: &mut Ctx<'_>) -> Result<()> {
    track_map::relink(ctx.tx)?;
    capture_some(ctx, &mut Room::unlimited()).map(|_| ())
}

/// Captures what was journalled since a [`capture`] a moment ago.
pub(crate) fn capture_since(ctx: &mut Ctx<'_>) -> Result<()> {
    if any_dirty(ctx.tx)? {
        capture_some(ctx, &mut Room::unlimited())?;
    }
    Ok(())
}

/// Captures the journalled changes there is `room` for; whether that is all
/// of them. What is left stays in the journal.
fn capture_some(ctx: &mut Ctx<'_>, room: &mut Room) -> Result<bool> {
    // In this order: an entry that is gone goes by what is known of its track.
    let all = capture_tracks(ctx, room)? && {
        crate::capture_lists::capture_nodes(ctx)?;
        crate::capture_lists::capture_entries(ctx, room)?
            && crate::capture_lists::capture_sessions(ctx, room)?
    };
    Ok(all)
}

/// Captures every journalled change, in transactions of its own short enough
/// for the app to write in between.
pub(crate) fn capture_in_turns(
    conn: &mut Connection,
    device: &str,
    turns: &Turns,
    cancel: &CancelToken,
) -> Result<CaptureStats> {
    let mut stats = CaptureStats::default();
    let (mut first, mut held) = (true, Duration::ZERO);
    loop {
        let hurry = turns.hurry();
        let tx = conn.transaction()?;
        let mut room = turns.room();
        let mut ctx = Ctx::new(&tx, device)?;
        if std::mem::take(&mut first) {
            track_map::relink(&tx)?;
            db::mark_still_here(&tx, device)?;
        }
        let all = capture_some(&mut ctx, &mut room)?;
        ctx.finish()?;
        stats.add(ctx.stats);
        tx.commit()?;
        drop(hurry);
        if all {
            return Ok(stats);
        }
        held += room.lasted();
        turns.next(&mut held, cancel)?;
    }
}

/// The changed tracks of some dirty rows: each one's latest change, and the
/// rows that stand for it.
type Wanted = BTreeMap<String, (u64, Vec<String>)>;

fn capture_tracks(ctx: &mut Ctx<'_>, room: &mut Room) -> Result<bool> {
    loop {
        // A file that arrived for a stand-in row first joins it, so the
        // fresh row's own values are never taken for an edit.
        track_map::relink_changed(ctx.tx, BATCH)?;
        let dirty = take_dirty(ctx.tx, "track", BATCH)?;
        if dirty.is_empty() {
            return Ok(true);
        }
        let wanted = wanted_tracks(ctx, dirty)?;
        let mut done: BTreeSet<String> = BTreeSet::new();
        for (uid, (ms, keys)) in wanted {
            if !done.contains(&uid) {
                if !room.take() {
                    return Ok(false);
                }
                done.extend(capture_track(ctx, &uid, ms)?);
            }
            for key in keys {
                captured(ctx.tx, "track", &key)?;
            }
        }
    }
}

/// The tracks `dirty` stands for. Rows of tracks that cannot be captured go
/// off the journal: one without an identity comes back when it gets one.
fn wanted_tracks(ctx: &mut Ctx<'_>, dirty: Vec<(String, u64)>) -> Result<Wanted> {
    let mut wanted = Wanted::new();
    for (key, ms) in dirty {
        let uid = if let Some(id) = key.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) {
            let row: Option<Option<String>> = ctx
                .tx
                .prepare_cached("SELECT uid FROM tracks WHERE id = ?1")?
                .query_row([id], |r| r.get(0))
                .optional()?;
            if let Some(Some(uid)) = row {
                uid
            } else {
                ctx.stats.unidentified += usize::from(row.is_some());
                captured(ctx.tx, "track", &key)?;
                continue;
            }
        } else {
            key.trim_start_matches('=').to_owned()
        };
        let (latest, keys) = wanted.entry(uid).or_default();
        *latest = (*latest).max(ms);
        keys.push(key);
    }
    Ok(wanted)
}

/// Captures the track `uid`; also gives the identity it has now, when that
/// was captured with it.
fn capture_track(ctx: &mut Ctx<'_>, uid: &str, ms: u64) -> Result<Option<String>> {
    let gone = BTreeMap::new();
    let Some(id) = track_map::find(ctx.tx, uid)? else {
        ctx.record(Kind::Track, uid, false, &gone, None, ms)?;
        return Ok(None);
    };
    let current: Option<String> = ctx
        .tx
        .prepare_cached("SELECT uid FROM tracks WHERE id = ?1")?
        .query_row([id], |r| r.get(0))?;
    let Some(now) = current else { return Ok(None) };
    let groups = track_map::read(ctx.tx, id)?;
    if now != uid {
        ctx.record(Kind::Track, uid, false, &gone, Some(&now), ms)?;
    }
    ctx.record(Kind::Track, &now, true, &groups, None, ms)?;
    Ok((now != uid).then_some(now))
}

/// The current registers of a record (a convenience for the merge side).
pub fn regs_of(conn: &Connection, kind: Kind, key: &str) -> Result<Regs> {
    db::load(conn, kind, key)
}
