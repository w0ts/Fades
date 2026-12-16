//! Projection of playlists, their entries and history sessions.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::Value;

use crate::capture_lists::is_hidden_name;
use crate::db;
use crate::error::Result;
use crate::project::Effects;
use crate::record::{Kind, Regs, visible};
use crate::share_lock;
use crate::track_map;

struct NodeState {
    name: String,
    kind: String,
    query: Option<String>,
    notes: String,
    parent: Option<String>,
    order: String,
}

fn text(v: &Value, name: &str) -> Option<String> {
    v.get(name).and_then(Value::as_str).map(str::to_owned)
}

fn node_state(regs: &Regs) -> Option<NodeState> {
    let info = &regs.get("info")?.1;
    let place = regs.get("place").map(|c| &c.1);
    Some(NodeState {
        name: text(info, "name")?,
        kind: text(info, "kind")?,
        query: text(info, "query"),
        notes: regs
            .get("notes")
            .and_then(|c| text(&c.1, "notes"))
            .unwrap_or_default(),
        parent: place.and_then(|p| text(p, "parent")),
        order: place.and_then(|p| text(p, "order")).unwrap_or_default(),
    })
}

/// The uuid a list keeps locally for a sync key (keys made from a place
/// carry a `:`; folders have none).
fn uuid_for(key: &str, kind: &str) -> Option<String> {
    (kind != "folder" && !key.contains(':')).then(|| key.to_owned())
}

/// The parent each list ends up under: its own, unless that list is gone or
/// the parents form a loop, in which case the top level.
fn effective_parents(nodes: &BTreeMap<String, NodeState>) -> BTreeMap<String, Option<String>> {
    let mut eff: BTreeMap<String, Option<String>> = nodes
        .iter()
        .map(|(k, n)| {
            (
                k.clone(),
                n.parent.clone().filter(|p| p != k && nodes.contains_key(p)),
            )
        })
        .collect();
    for start in nodes.keys() {
        let mut path: Vec<String> = vec![start.clone()];
        while let Some(Some(next)) = eff.get(path.last().map_or("", String::as_str)).cloned() {
            if let Some(at) = path.iter().position(|p| *p == next) {
                for member in path.split_off(at) {
                    eff.insert(member, None);
                }
                break;
            }
            path.push(next);
        }
    }
    eff
}

/// Brings every synced list in line with the registers, but those in
/// `held` (removed here at another device's request), which are left alone.
pub fn project_nodes(
    tx: &Transaction<'_>,
    held: &BTreeSet<String>,
    fx: &mut Effects,
) -> Result<()> {
    let all = db::load_prefix(tx, Kind::Node, "")?;
    let state_keys: BTreeSet<String> = all
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !held.contains(k))
        .collect();
    let nodes: BTreeMap<String, NodeState> = all
        .iter()
        .filter(|(k, regs)| visible(regs) && !held.contains(k))
        .filter_map(|(k, regs)| node_state(regs).map(|n| (k.clone(), n)))
        .collect();
    let eff = effective_parents(&nodes);
    let mut ids: BTreeMap<String, i64> = BTreeMap::new();
    for (key, node_id) in local_keys(tx)? {
        ids.entry(key).or_insert(node_id);
    }
    for (key, n) in &nodes {
        if ids.contains_key(key) {
            continue;
        }
        tx.execute(
            "INSERT INTO nodes (parent, position, kind, name, uuid, query) VALUES (NULL, 0, ?1, ?2, ?3, ?4)",
            params![n.kind, n.name, uuid_for(key, &n.kind), n.query],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT OR REPLACE INTO sync_node_keys (node_id, key) VALUES (?1, ?2)",
            params![id, key],
        )?;
        ids.insert(key.clone(), id);
    }
    // The top of what someone else shared shows in a local folder of its
    // own, never among this person's lists.
    let theirs = share_lock::marked(tx)?;
    let shared_top: BTreeSet<&String> = nodes
        .keys()
        .filter(|k| theirs.contains_key(*k))
        .filter(|k| eff[*k].as_ref().is_none_or(|p| !theirs.contains_key(p)))
        .collect();
    let mut siblings: BTreeMap<Option<&String>, Vec<(&String, &String)>> = BTreeMap::new();
    for (key, n) in nodes.iter().filter(|(k, _)| !shared_top.contains(k)) {
        siblings
            .entry(eff[key].as_ref())
            .or_default()
            .push((&n.order, key));
    }
    let own_top = siblings.get(&None).map_or(0, Vec::len);
    for (parent, list) in siblings {
        let parent_id = parent.and_then(|p| ids.get(p).copied());
        place(tx, &nodes, &ids, parent_id, list)?;
    }
    if !shared_top.is_empty() {
        let folder = share_lock::folder(tx)?;
        tx.execute(
            "UPDATE nodes SET position = ?2 WHERE id = ?1 AND position < ?2",
            params![folder, own_top as i64],
        )?;
        let list = shared_top.iter().map(|k| (&nodes[*k].order, *k)).collect();
        place(tx, &nodes, &ids, Some(folder), list)?;
    }
    for (key, id) in &ids {
        if nodes.contains_key(key) || !state_keys.contains(key) {
            continue;
        }
        let name: Option<String> = tx
            .query_row("SELECT name FROM nodes WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        if name.is_some_and(|n| !is_hidden_name(&n)) {
            tx.execute("DELETE FROM nodes WHERE id = ?1", [id])?;
            tx.execute("DELETE FROM sync_node_keys WHERE node_id = ?1", [id])?;
            fx.nodes_removed += 1;
        }
    }
    Ok(())
}

/// Writes the lists of one parent, in their order.
fn place(
    tx: &Transaction<'_>,
    nodes: &BTreeMap<String, NodeState>,
    ids: &BTreeMap<String, i64>,
    parent_id: Option<i64>,
    mut list: Vec<(&String, &String)>,
) -> Result<()> {
    list.sort();
    for (position, (_, key)) in list.into_iter().enumerate() {
        let n = &nodes[key];
        let notes = (!n.notes.is_empty()).then_some(n.notes.as_str());
        tx.execute(
            "UPDATE nodes SET parent = ?2, position = ?3, name = ?4, kind = ?5, query = ?6, notes = ?7 \
             WHERE id = ?1 AND (parent IS NOT ?2 OR position <> ?3 OR name <> ?4 OR kind <> ?5 \
             OR query IS NOT ?6 OR notes IS NOT ?7)",
            params![ids[key], parent_id, position as i64, n.name, n.kind, n.query, notes],
        )?;
    }
    Ok(())
}

fn local_keys(tx: &Transaction<'_>) -> Result<Vec<(String, i64)>> {
    let mut stmt = tx.prepare(
        "SELECT k.key, k.node_id FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id ORDER BY k.node_id",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One playlist entry to write.
#[derive(Debug, Clone, PartialEq)]
struct Want {
    track: Option<i64>,
    key: Option<String>,
    comment: String,
}

/// Brings the entries of playlist `node` in line with the registers.
pub fn project_entries(tx: &Transaction<'_>, node: &str, fx: &mut Effects) -> Result<()> {
    let Some(node_id) = tx
        .query_row(
            "SELECT k.node_id FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id WHERE k.key = ?1 LIMIT 1",
            [node],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    else {
        return Ok(());
    };
    let mut entries: Vec<(String, String, Regs)> =
        db::load_prefix(tx, Kind::Entry, &format!("{node}/"))?
            .into_iter()
            .filter(|(_, regs)| visible(regs))
            .map(|(k, regs)| {
                let order = regs
                    .get("pos")
                    .and_then(|c| text(&c.1, "order"))
                    .unwrap_or_default();
                (order, k, regs)
            })
            .collect();
    entries.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let mut wants = Vec::new();
    let mut unresolved = false;
    for (_, key, regs) in &entries {
        let target = key.split_once('/').map_or("", |(_, rest)| rest);
        let target = target.rsplit_once('/').map_or(target, |(t, _)| t);
        let comment = regs
            .get("comment")
            .and_then(|c| text(&c.1, "comment"))
            .unwrap_or_default();
        if let Some(uid) = target.strip_prefix("u:") {
            match track_map::find(tx, uid)? {
                Some(track) => wants.push(Want {
                    track: Some(track),
                    key: None,
                    comment,
                }),
                None => unresolved = true,
            }
        } else {
            let key = target.strip_prefix("k:").unwrap_or(target).to_owned();
            wants.push(Want {
                track: None,
                key: Some(key),
                comment,
            });
        }
    }
    let have = local_wants(tx, node_id)?;
    if have != wants {
        fx.entries_removed += have.len().saturating_sub(wants.len());
        tx.execute("DELETE FROM playlist_entries WHERE node_id = ?1", [node_id])?;
        for (position, w) in wants.iter().enumerate() {
            let key = match (&w.key, w.track) {
                (Some(k), _) => k.clone(),
                (None, Some(t)) => fades_library::sync_access::entry_key_for_track(tx, t)?,
                (None, None) => String::new(),
            };
            tx.execute(
                "INSERT INTO playlist_entries (node_id, position, track_id, key, comment) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![node_id, position as i64, w.track, key, (!w.comment.is_empty()).then_some(&w.comment)],
            )?;
        }
    }
    set_pending(tx, "entries", node, unresolved)
}

fn local_wants(tx: &Transaction<'_>, node_id: i64) -> Result<Vec<Want>> {
    let mut stmt = tx.prepare(
        "SELECT track_id, key, comment FROM playlist_entries WHERE node_id = ?1 ORDER BY position, rowid",
    )?;
    let rows = stmt.query_map([node_id], |r| {
        let track: Option<i64> = r.get(0)?;
        Ok(Want {
            track,
            key: if track.is_none() {
                Some(r.get(1)?)
            } else {
                None
            },
            comment: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn set_pending(tx: &Transaction<'_>, kind: &str, key: &str, pending: bool) -> Result<()> {
    if pending {
        tx.execute(
            "INSERT OR IGNORE INTO sync_pending (kind, key) VALUES (?1, ?2)",
            params![kind, key],
        )?;
    } else {
        tx.execute(
            "DELETE FROM sync_pending WHERE kind = ?1 AND key = ?2",
            params![kind, key],
        )?;
    }
    Ok(())
}

/// Plays still waiting for a track or a list, to be tried again.
pub fn pending(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare("SELECT kind, key FROM sync_pending ORDER BY kind, key")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Brings history session `name` in line with the registers.
pub fn project_session(tx: &Transaction<'_>, name: &str, fx: &mut Effects) -> Result<()> {
    let regs = db::load(tx, Kind::Session, name)?;
    if !visible(&regs) {
        let removed = tx.execute("DELETE FROM history_sessions WHERE name = ?1", [name])?;
        fx.plays_removed += removed;
        return Ok(());
    }
    let existing = tx.query_row(
        "SELECT MIN(id) FROM history_sessions WHERE name = ?1",
        [name],
        |r| r.get::<_, Option<i64>>(0),
    )?;
    let id: i64 = if let Some(id) = existing {
        id
    } else {
        tx.execute("INSERT INTO history_sessions (name) VALUES (?1)", [name])?;
        tx.last_insert_rowid()
    };
    let mut plays: Vec<(([i64; 3], String), Value)> = Vec::new();
    let mut unresolved = false;
    for (key, regs) in db::load_prefix(tx, Kind::Play, &format!("{name}\u{1f}"))? {
        let (Some(row), true) = (regs.get("row"), visible(&regs)) else {
            continue;
        };
        let rest = key.split_once('\u{1f}').map_or("", |(_, r)| r);
        let mut parts = rest.splitn(4, '.');
        let nums: Vec<i64> = (0..3).filter_map(|_| parts.next()?.parse().ok()).collect();
        let (Ok(nums), Some(target)) = (<[i64; 3]>::try_from(nums), parts.next()) else {
            continue;
        };
        let mut row = row.1.clone();
        if let Some(uid) = target.strip_prefix("u:") {
            let uid = uid.rsplit_once('#').map_or(uid, |(u, _)| u);
            if let Some(t) = track_map::find(tx, uid)? {
                row["track"] = Value::from(t);
            } else {
                unresolved = true;
                continue;
            }
        }
        plays.push(((nums, key), row));
    }
    plays.sort_by(|a, b| a.0.cmp(&b.0));
    let rows: Vec<Value> = plays.into_iter().map(|(_, v)| v).collect();
    if local_plays(tx, id)? != rows {
        fx.plays_removed += local_plays(tx, id)?.len().saturating_sub(rows.len());
        tx.execute("DELETE FROM history_entries WHERE session_id = ?1", [id])?;
        write_plays(tx, id, &rows)?;
    }
    set_pending(tx, "session", name, unresolved)
}

fn local_plays(tx: &Transaction<'_>, id: i64) -> Result<Vec<Value>> {
    let mut stmt = tx.prepare(
        "SELECT track_id, duration, played_public, guest_artist, guest_title, guest_bpm, guest_key, guest_source, \
         start_date, start_time, deck FROM history_entries WHERE session_id = ?1 ORDER BY position",
    )?;
    let rows = stmt.query_map([id], |r| {
        let track: Option<i64> = r.get(0)?;
        let mut row = serde_json::json!({ "deck": r.get::<_, i64>(10)?, "start_date": r.get::<_, i64>(8)?,
            "start_time": r.get::<_, i64>(9)?, "duration": r.get::<_, f64>(1)?,
            "played_public": r.get::<_, bool>(2)?, "guest": Value::Null });
        if track.is_some() {
            row["track"] = Value::from(track);
        } else {
            row["guest"] = serde_json::json!({ "artist": r.get::<_, Option<String>>(3)?, "title": r.get::<_, Option<String>>(4)?,
                "bpm": r.get::<_, Option<f64>>(5)?, "key": r.get::<_, Option<String>>(6)?, "source": r.get::<_, Option<String>>(7)? });
        }
        Ok(row)
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn write_plays(tx: &Transaction<'_>, id: i64, rows: &[Value]) -> Result<()> {
    for (position, row) in rows.iter().enumerate() {
        let guest = row.get("guest").filter(|g| g.is_object());
        let g = |f: &str| guest.and_then(|g| g.get(f)).cloned().unwrap_or(Value::Null);
        tx.execute(
            "INSERT INTO history_entries (session_id, position, track_id, deck, start_date, start_time, duration, \
             played_public, guest_artist, guest_title, guest_bpm, guest_key, guest_source) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            rusqlite::params_from_iter([
                track_map::to_sql(&Value::from(id)),
                track_map::to_sql(&Value::from(position as i64)),
                track_map::to_sql(row.get("track").unwrap_or(&Value::Null)),
                track_map::to_sql(&row["deck"]),
                track_map::to_sql(&row["start_date"]),
                track_map::to_sql(&row["start_time"]),
                track_map::to_sql(&row["duration"]),
                track_map::to_sql(&row["played_public"]),
                track_map::to_sql(&g("artist")),
                track_map::to_sql(&g("title")),
                track_map::to_sql(&g("bpm")),
                track_map::to_sql(&g("key")),
                track_map::to_sql(&g("source")),
            ]),
        )?;
    }
    Ok(())
}
