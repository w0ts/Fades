//! One step of an import: a transaction that takes in some records and
//! leaves the library whole, so that a stop after any step loses nothing.
//!
//! Between two steps the app may write, and an edit of the person is written
//! down (captured) before the next step merges anything. A capture compares
//! the library's rows with the registers, so after every step the two say the
//! same: whatever a step merges is in the rows when it ends. That is why a
//! track that arrives brings the lists that waited for it along at once
//! ([`Waiting`]), and a list that comes back comes with its entries.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};

use crate::capture::{CaptureStats, Ctx, capture_since};
use crate::db;
use crate::error::Result;
use crate::project::{Effects, project_track};
use crate::project_lists::{pending, project_entries, project_nodes, project_session};
use crate::record::{Cell, EXISTS, Kind, Register, is_alive, merge, visible};
use crate::scope_db;
use crate::track_map;
use crate::turns::Room;

/// Lists left to bring in line as a step ends, when its time is already
/// spent.
const LISTS: usize = 4;

/// Where the track of a register went, when it says that it moved.
pub(crate) fn moved_to(r: &Register) -> Option<&str> {
    (r.kind == Kind::Track && r.group == EXISTS && !is_alive(&r.value))
        .then(|| r.value.get("moved_to")?.as_str())
        .flatten()
}

/// The track named in the key of an entry (`<list>/u:<uid>/<n>`) or of a
/// play (`<session>␟<date>.<time>.<deck>.u:<uid>[#<n>]`).
fn named_track(kind: Kind, key: &str) -> Option<&str> {
    if kind == Kind::Play {
        let uid = key
            .split_once('\u{1f}')?
            .1
            .splitn(4, '.')
            .nth(3)?
            .strip_prefix("u:")?;
        return Some(uid.rsplit_once('#').map_or(uid, |(u, _)| u));
    }
    let uid = key.split_once('/')?.1.strip_prefix("u:")?;
    Some(uid.rsplit_once('/').map_or(uid, |(u, _)| u))
}

/// The lists and sessions with entries whose track was not here, by the
/// track they wait for.
#[derive(Debug, Default)]
pub(crate) struct Waiting(BTreeMap<String, BTreeSet<(Kind, String)>>);

impl Waiting {
    pub fn read(conn: &Connection) -> Result<Self> {
        let mut out = Self::default();
        for (kind, key) in pending(conn)? {
            let (of, whole, prefix) = if kind == "entries" {
                (Kind::Node, Kind::Entry, format!("{key}/"))
            } else {
                (Kind::Session, Kind::Play, format!("{key}\u{1f}"))
            };
            for (record, _) in db::load_prefix(conn, whole, &prefix)? {
                if let Some(uid) = named_track(whole, &record) {
                    let lists = out.0.entry(uid.to_owned()).or_default();
                    lists.insert((of, key.clone()));
                }
            }
        }
        Ok(out)
    }
}

/// A step under way. [`end`](Self::end) it before the transaction commits.
#[derive(Debug)]
pub(crate) struct Step<'a> {
    pub ctx: Ctx<'a>,
    room: Room,
    /// The lists' rows have to be brought in line.
    nodes: bool,
    /// The playlists and sessions whose entries have to be.
    lists: BTreeSet<String>,
    sessions: BTreeSet<String>,
    pub fx: Effects,
}

impl<'a> Step<'a> {
    /// Writes down what the person changed since the last step, and stops
    /// the journal: what follows is no edit.
    pub fn begin(tx: &'a Transaction<'a>, device: &'a str, room: Room) -> Result<Self> {
        let mut ctx = Ctx::new(tx, device)?;
        capture_since(&mut ctx)?;
        db::set_muted(tx, true)?;
        Ok(Self {
            ctx,
            room,
            nodes: false,
            lists: BTreeSet::new(),
            sessions: BTreeSet::new(),
            fx: Effects::default(),
        })
    }

    pub fn tx(&self) -> &'a Transaction<'a> {
        self.ctx.tx
    }

    /// Whether this step takes one more piece of work.
    pub fn take(&mut self) -> bool {
        self.lists.len() + self.sessions.len() < LISTS && self.room.take()
    }

    /// Merges registers of one record (or of a track and the identity it
    /// moved to). Gives how many changed.
    pub fn merge(&mut self, registers: &[&Register], waiting: &Waiting) -> Result<usize> {
        let mut tracks: Vec<&str> = Vec::new();
        let mut changed = 0;
        for r in registers {
            self.ctx.hlc.observe(&r.clock);
            if !merge_one(&mut self.ctx, r)? {
                continue;
            }
            changed += 1;
            match r.kind {
                Kind::Track if tracks.last() != Some(&r.key.as_str()) => tracks.push(&r.key),
                Kind::Track => {}
                Kind::Node => {
                    self.nodes = true;
                    self.lists.insert(r.key.clone());
                }
                Kind::Entry => {
                    let list = r.key.split('/').next().unwrap_or_default();
                    self.again(Kind::Node, list)?;
                }
                Kind::Session => {
                    self.sessions.insert(r.key.clone());
                }
                Kind::Play => {
                    let name = r.key.split('\u{1f}').next().unwrap_or_default();
                    self.again(Kind::Session, name)?;
                }
            }
        }
        for uid in tracks {
            project_track(self.tx(), uid, &mut self.fx)?;
        }
        for r in registers {
            let names = [Some(r.key.as_str()), moved_to(r)];
            for (kind, key) in names
                .into_iter()
                .flatten()
                .filter_map(|uid| waiting.0.get(uid))
                .flatten()
            {
                self.due(*kind, key);
            }
        }
        Ok(changed)
    }

    /// The entries of a list or a session have to be brought in line.
    fn due(&mut self, kind: Kind, key: &str) -> bool {
        let of = if kind == Kind::Session {
            &mut self.sessions
        } else {
            &mut self.lists
        };
        of.insert(key.to_owned())
    }

    /// Goes on to a list or a session: the one before it is complete, and
    /// is brought in line now, while the step counts its time.
    pub fn again(&mut self, kind: Kind, key: &str) -> Result<()> {
        if self.lists.contains(key) || self.sessions.contains(key) {
            return Ok(());
        }
        self.project()?;
        if self.due(kind, key) && kind == Kind::Node && !has_list(self.tx(), key)? {
            self.nodes = true;
        }
        Ok(())
    }

    /// Looks at the lists' rows again.
    pub fn all_nodes(&mut self) {
        self.nodes = true;
    }

    /// Brings the lists and sessions touched in line with the registers.
    /// Lists removed here at another device's request stay away.
    pub fn project(&mut self) -> Result<()> {
        let tx = self.tx();
        let held = scope_db::removed(tx)?;
        if std::mem::take(&mut self.nodes) {
            project_nodes(tx, &held, &mut self.fx)?;
        }
        for list in std::mem::take(&mut self.lists) {
            if !held.contains(&list) {
                project_entries(tx, &list, &mut self.fx)?;
            }
        }
        for name in std::mem::take(&mut self.sessions) {
            project_session(tx, &name, &mut self.fx)?;
        }
        Ok(())
    }

    pub fn end(mut self) -> Result<(CaptureStats, Effects, Room)> {
        self.project()?;
        self.ctx.finish()?;
        db::set_muted(self.tx(), false)?;
        Ok((self.ctx.stats, self.fx, self.room))
    }
}

/// Whether the list `key` has a row here.
pub(crate) fn has_list(conn: &Connection, key: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id \
             WHERE k.key = ?1)",
        )?
        .query_row([key], |r| r.get(0))?)
}

fn merge_one(ctx: &mut Ctx<'_>, r: &Register) -> Result<bool> {
    let current: Option<Cell> = {
        let mut stmt = ctx.tx.prepare_cached(
            "SELECT clock, value FROM sync_state WHERE kind = ?1 AND key = ?2 AND grp = ?3",
        )?;
        stmt.query_row(params![r.kind.as_str(), r.key, r.group], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .optional()?
        .and_then(|(c, v)| {
            Some((
                crate::clock::Clock::parse(&c)?,
                serde_json::from_str::<serde_json::Value>(&v).ok()?,
            ))
        })
    };
    match merge(
        &r.group,
        current.as_ref(),
        &(r.clock.clone(), r.value.clone()),
    ) {
        Some(cell) => {
            ctx.seq += 1;
            db::put(ctx.tx, r.kind, &r.key, &r.group, &cell, ctx.seq)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Whether the register `r` may take a row away here: it says its record is
/// gone, and the record is not gone yet (nor only goes by another identity
/// from now on).
pub(crate) fn may_remove(conn: &Connection, r: &Register) -> Result<bool> {
    if r.group != EXISTS || is_alive(&r.value) {
        return Ok(false);
    }
    if let Some(to) = moved_to(r)
        && track_map::find(conn, to)?.is_none()
    {
        return Ok(false);
    }
    let regs = db::load(conn, r.kind, &r.key)?;
    Ok(regs.is_empty() || visible(&regs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_track_an_entry_or_a_play_names_is_read_from_its_key() {
        assert_eq!(named_track(Kind::Entry, "list/u:ab12/0"), Some("ab12"));
        assert_eq!(named_track(Kind::Entry, "list/k:/a/b.mp3/0"), None);
        let play = |target: &str| format!("Set 1\u{1f}20260101.3600.1.{target}");
        assert_eq!(named_track(Kind::Play, &play("u:ab12")), Some("ab12"));
        assert_eq!(named_track(Kind::Play, &play("u:ab12#1")), Some("ab12"));
        assert_eq!(named_track(Kind::Play, &play("g:A|B")), None);
    }
}
