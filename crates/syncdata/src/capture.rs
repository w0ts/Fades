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

use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};

use crate::clock::{Clock, Hlc};
use crate::db;
use crate::error::Result;
use crate::record::{EXISTS, Kind, Regs, exists_value, local_differs, visible};
use crate::track_map;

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

/// The dirty rows of a kind, with the latest change time of each key.
pub fn take_dirty(conn: &Connection, kind: &str) -> Result<Vec<(String, u64)>> {
    let mut stmt = conn.prepare("SELECT key, ms FROM sync_dirty WHERE kind = ?1 ORDER BY key")?;
    let rows = stmt.query_map([kind], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (key, ms) = row?;
        out.push((key, u64::try_from(ms).unwrap_or(0)));
    }
    Ok(out)
}

/// Captures every journalled change. Run inside the caller's transaction.
pub fn capture(ctx: &mut Ctx<'_>) -> Result<()> {
    // A file that arrived for a stand-in row first joins it, so the fresh
    // row's own values are never taken for an edit.
    track_map::relink(ctx.tx)?;
    capture_tracks(ctx)?;
    crate::capture_lists::capture_nodes(ctx)?;
    crate::capture_lists::capture_entries(ctx)?;
    crate::capture_lists::capture_sessions(ctx)?;
    ctx.tx.execute("DELETE FROM sync_dirty", [])?;
    Ok(())
}

fn capture_tracks(ctx: &mut Ctx<'_>) -> Result<()> {
    let mut wanted: BTreeMap<String, u64> = BTreeMap::new();
    for (key, ms) in take_dirty(ctx.tx, "track")? {
        let uid = if let Some(id) = key.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) {
            let row: Option<Option<String>> = rusqlite::OptionalExtension::optional(
                ctx.tx
                    .query_row("SELECT uid FROM tracks WHERE id = ?1", [id], |r| r.get(0)),
            )?;
            match row {
                None => continue,
                Some(None) => {
                    ctx.stats.unidentified += 1;
                    continue;
                }
                Some(Some(uid)) => uid,
            }
        } else {
            key.trim_start_matches('=').to_owned()
        };
        let slot = wanted.entry(uid).or_insert(0);
        *slot = (*slot).max(ms);
    }
    let mut done: BTreeSet<String> = BTreeSet::new();
    for (uid, ms) in wanted {
        if !done.insert(uid.clone()) {
            continue;
        }
        match track_map::find(ctx.tx, &uid)? {
            None => ctx.record(Kind::Track, &uid, false, &BTreeMap::new(), None, ms)?,
            Some(id) => {
                let current: Option<String> =
                    ctx.tx
                        .query_row("SELECT uid FROM tracks WHERE id = ?1", [id], |r| r.get(0))?;
                if current.as_deref() == Some(uid.as_str()) {
                    let groups = track_map::read(ctx.tx, id)?;
                    ctx.record(Kind::Track, &uid, true, &groups, None, ms)?;
                } else if let Some(new_uid) = current {
                    ctx.record(
                        Kind::Track,
                        &uid,
                        false,
                        &BTreeMap::new(),
                        Some(&new_uid),
                        ms,
                    )?;
                    let groups = track_map::read(ctx.tx, id)?;
                    ctx.record(Kind::Track, &new_uid, true, &groups, None, ms)?;
                    done.insert(new_uid);
                }
            }
        }
    }
    Ok(())
}

/// The current registers of a record (a convenience for the merge side).
pub fn regs_of(conn: &Connection, kind: Kind, key: &str) -> Result<Regs> {
    db::load(conn, kind, key)
}
