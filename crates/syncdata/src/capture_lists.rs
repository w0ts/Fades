//! Capture for playlists (nodes), their entries and history sessions.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension as _, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::capture::{Ctx, captured, take_dirty};
use crate::db;
use crate::error::Result;
use crate::fracindex;
use crate::record::{Kind, Regs, visible};
use crate::share_lock;
use crate::track_map;
use crate::turns::Room;

type Groups = BTreeMap<String, Value>;

/// Every dirty row of a kind.
const ALL: i64 = -1;

/// Lists whose name starts with `_` (recordings, loops) stay on their device.
pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('_')
}

/// The sync identity of node `id`: its uuid, else a key worked out from its
/// place the first time and kept. `None` for a list that stays local.
pub fn node_key(tx: &Transaction<'_>, id: i64) -> Result<Option<String>> {
    if let Some(key) = tx
        .query_row(
            "SELECT key FROM sync_node_keys WHERE node_id = ?1",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(key));
    }
    // The folder of the lists someone else shared is of this device only.
    if share_lock::is_local(tx, id)? {
        return Ok(None);
    }
    let row: Option<(Option<i64>, String, String, Option<String>)> = tx
        .query_row(
            "SELECT parent, name, kind, uuid FROM nodes WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((parent, name, kind, uuid)) = row else {
        return Ok(None);
    };
    if is_hidden_name(&name) {
        return Ok(None);
    }
    let parent_key = match parent {
        Some(p) => match node_key(tx, p)? {
            Some(k) => k,
            None => return Ok(None),
        },
        None => String::new(),
    };
    let key = uuid.filter(|u| !u.is_empty()).unwrap_or_else(|| {
        let digest = Sha256::digest(format!("{parent_key}/{name}").as_bytes());
        let hex = crate::shard::hex(&digest[..8]);
        format!("{}:{hex}", if kind == "folder" { "f" } else { "p" })
    });
    tx.execute(
        "INSERT OR REPLACE INTO sync_node_keys (node_id, key) VALUES (?1, ?2)",
        params![id, key],
    )?;
    Ok(Some(key))
}

fn local_node_id(tx: &Transaction<'_>, key: &str) -> Result<Option<i64>> {
    Ok(tx
        .query_row(
            "SELECT k.node_id FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id WHERE k.key = ?1 \
             ORDER BY k.node_id LIMIT 1",
            [key],
            |r| r.get(0),
        )
        .optional()?)
}

struct NodeRow {
    parent: Option<i64>,
}

pub fn capture_nodes(ctx: &mut Ctx<'_>) -> Result<()> {
    // Lists someone else shared are never written as this device's, but
    // for the name and notes of one shared Read and write.
    let theirs = share_lock::marked(ctx.tx)?;
    let mut shared: BTreeMap<String, u64> = BTreeMap::new();
    let mut keys: BTreeMap<String, u64> = BTreeMap::new();
    for (k, ms) in take_dirty(ctx.tx, "node", ALL)? {
        captured(ctx.tx, "node", &k)?;
        let key = if let Some(id) = k.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) {
            node_key(ctx.tx, id)?
        } else {
            Some(k.trim_start_matches('=').to_owned())
        };
        let Some(key) = key else { continue };
        let slot = match theirs.get(&key) {
            None => keys.entry(key).or_insert(0),
            Some(access) if share_lock::entries_editable(access) => shared.entry(key).or_insert(0),
            Some(_) => continue,
        };
        *slot = (*slot).max(ms);
    }
    capture_shared_words(ctx, &shared)?;
    let mut groups: BTreeMap<String, Groups> = BTreeMap::new();
    let mut rows: BTreeMap<String, NodeRow> = BTreeMap::new();
    let mut dead: Vec<(String, u64)> = Vec::new();
    for (key, ms) in &keys {
        let Some(id) = local_node_id(ctx.tx, key)? else {
            dead.push((key.clone(), *ms));
            continue;
        };
        let (name, kind, query, notes, parent): (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<i64>,
        ) = ctx.tx.query_row(
            "SELECT name, kind, query, notes, parent FROM nodes WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        let mut g = Groups::new();
        g.insert(
            "info".into(),
            json!({ "name": name, "kind": kind, "query": query }),
        );
        g.insert(
            "notes".into(),
            json!({ "notes": notes.unwrap_or_default() }),
        );
        groups.insert(key.clone(), g);
        rows.insert(key.clone(), NodeRow { parent });
    }
    let parents: BTreeSet<Option<i64>> = rows.values().map(|r| r.parent).collect();
    let mut stamp: BTreeMap<String, u64> = keys.clone();
    for parent in parents {
        let ms = rows
            .iter()
            .filter(|(_, r)| r.parent == parent)
            .filter_map(|(k, _)| keys.get(k))
            .max()
            .copied()
            .unwrap_or(0);
        place_siblings(ctx, parent, ms, &mut groups, &mut stamp)?;
    }
    for (key, g) in &groups {
        let ms = stamp.get(key).copied().unwrap_or(0);
        ctx.record(Kind::Node, key, true, g, None, ms)?;
    }
    for (key, ms) in dead {
        ctx.record(Kind::Node, &key, false, &Groups::new(), None, ms)?;
    }
    Ok(())
}

/// The name and notes of playlists shared Read and write: never their
/// place, and never that one is gone (only the host removes it).
fn capture_shared_words(ctx: &mut Ctx<'_>, keys: &BTreeMap<String, u64>) -> Result<()> {
    for (key, ms) in keys {
        let Some(id) = local_node_id(ctx.tx, key)? else {
            continue;
        };
        let row: (String, String, Option<String>, Option<String>) = ctx.tx.query_row(
            "SELECT name, kind, query, notes FROM nodes WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let (name, kind, query, notes) = row;
        if kind != "playlist" {
            continue;
        }
        let mut g = Groups::new();
        g.insert(
            "info".into(),
            json!({ "name": name, "kind": kind, "query": query }),
        );
        g.insert(
            "notes".into(),
            json!({ "notes": notes.unwrap_or_default() }),
        );
        ctx.record(Kind::Node, key, true, &g, None, *ms)?;
    }
    Ok(())
}

/// Works out the `place` group (parent and fractional order) of every list
/// under `parent`.
fn place_siblings(
    ctx: &mut Ctx<'_>,
    parent: Option<i64>,
    ms: u64,
    groups: &mut BTreeMap<String, Groups>,
    stamp: &mut BTreeMap<String, u64>,
) -> Result<()> {
    let parent_key = match parent {
        Some(p) => node_key(ctx.tx, p)?,
        None => None,
    };
    let ids: Vec<i64> = {
        let mut stmt = ctx
            .tx
            .prepare("SELECT id FROM nodes WHERE parent IS ?1 ORDER BY position, id")?;
        let rows = stmt.query_map([parent], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let theirs = share_lock::marked(ctx.tx)?;
    let mut siblings: Vec<String> = Vec::new();
    for id in ids {
        if let Some(key) = node_key(ctx.tx, id)?.filter(|k| !theirs.contains_key(k)) {
            siblings.push(key);
        }
    }
    let existing: Vec<Option<String>> = siblings
        .iter()
        .map(|key| {
            let regs = db::load(ctx.tx, Kind::Node, key).unwrap_or_default();
            let place = regs.get("place")?.1.clone();
            let same_parent = place.get("parent").and_then(Value::as_str) == parent_key.as_deref();
            same_parent
                .then(|| {
                    place
                        .get("order")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .flatten()
        })
        .collect();
    let orders = fracindex::assign(&existing);
    for (key, order) in siblings.into_iter().zip(orders) {
        groups.entry(key.clone()).or_default().insert(
            "place".into(),
            json!({ "parent": parent_key, "order": order }),
        );
        stamp.entry(key).or_insert(ms);
    }
    Ok(())
}

/// One entry of a playlist as the library holds it.
struct LocalEntry {
    key: String,
    comment: String,
}

fn local_entries(tx: &Transaction<'_>, node_id: i64, node: &str) -> Result<Vec<LocalEntry>> {
    let mut stmt = tx.prepare(
        "SELECT e.track_id, e.key, e.comment, t.uid FROM playlist_entries e \
         LEFT JOIN tracks t ON t.id = e.track_id WHERE e.node_id = ?1 ORDER BY e.position, e.rowid",
    )?;
    let rows = stmt.query_map([node_id], |r| {
        Ok((
            r.get::<_, Option<i64>>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for row in rows {
        let (track, key, comment, uid) = row?;
        let target = match (track, uid) {
            (Some(_), Some(uid)) => format!("u:{uid}"),
            (Some(_), None) => continue,
            (None, _) => format!("k:{key}"),
        };
        let n = seen.entry(target.clone()).or_insert(0);
        out.push(LocalEntry {
            key: format!("{node}/{target}/{n}"),
            comment: comment.unwrap_or_default(),
        });
        *n += 1;
    }
    Ok(out)
}

/// Captures the changed playlists there is `room` for; whether that is all
/// of them.
pub fn capture_entries(ctx: &mut Ctx<'_>, room: &mut Room) -> Result<bool> {
    let theirs = share_lock::marked(ctx.tx)?;
    let mut done: BTreeSet<String> = BTreeSet::new();
    for (k, ms) in take_dirty(ctx.tx, "entries", ALL)? {
        if !room.take() {
            return Ok(false);
        }
        captured(ctx.tx, "entries", &k)?;
        let Some(id) = k.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) else {
            continue;
        };
        let exists: bool = ctx
            .tx
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM nodes WHERE id = ?1)")?
            .query_row([id], |r| r.get(0))?;
        if !exists {
            continue;
        }
        let Some(node) = node_key(ctx.tx, id)?.filter(|k| !done.contains(k)) else {
            continue;
        };
        // Two rows with one identity: the first speaks for both, as of the
        // later edit.
        let also: Option<i64> = ctx.tx.query_row(
            "SELECT MAX(ms) FROM sync_dirty WHERE kind = 'entries' \
             AND key IN (SELECT '#' || node_id FROM sync_node_keys WHERE key = ?1)",
            [&node],
            |r| r.get(0),
        )?;
        let ms = ms.max(also.and_then(|ms| ms.try_into().ok()).unwrap_or(0));
        ctx.tx.execute(
            "DELETE FROM sync_dirty WHERE kind = 'entries' \
             AND key IN (SELECT '#' || node_id FROM sync_node_keys WHERE key = ?1)",
            [&node],
        )?;
        let editable = theirs
            .get(&node)
            .is_none_or(|access| share_lock::entries_editable(access));
        if editable {
            capture_list(ctx, &node, id, ms)?;
        }
        done.insert(node);
    }
    Ok(true)
}

/// Captures the entries of the playlist `node`, whose row is `id`.
fn capture_list(ctx: &mut Ctx<'_>, node: &str, id: i64, ms: u64) -> Result<()> {
    let entries = local_entries(ctx.tx, id, node)?;
    let state: BTreeMap<String, Regs> = db::load_prefix(ctx.tx, Kind::Entry, &format!("{node}/"))?
        .into_iter()
        .collect();
    let order_of = |key: &str| -> Option<String> {
        let place = &state.get(key)?.get("pos")?.1;
        place.get("order")?.as_str().map(str::to_owned)
    };
    let existing: Vec<Option<String>> = entries.iter().map(|e| order_of(&e.key)).collect();
    let orders = fracindex::assign(&existing);
    let mut here: BTreeSet<&str> = BTreeSet::new();
    for (e, order) in entries.iter().zip(orders) {
        here.insert(&e.key);
        let mut g = Groups::new();
        g.insert("pos".into(), json!({ "order": order }));
        g.insert("comment".into(), json!({ "comment": e.comment }));
        ctx.record(Kind::Entry, &e.key, true, &g, None, ms)?;
    }
    for (key, regs) in &state {
        if here.contains(key.as_str()) || !visible(regs) {
            continue;
        }
        if entry_target_resolvable(ctx.tx, key)? {
            ctx.record(Kind::Entry, key, false, &Groups::new(), None, ms)?;
        }
    }
    Ok(())
}

/// Whether the entry's target is on this device, so its absence from the
/// list means it was removed (an entry whose track is not here yet is left
/// alone).
fn entry_target_resolvable(tx: &Transaction<'_>, entry_key: &str) -> Result<bool> {
    let target = entry_key.split_once('/').map_or("", |(_, rest)| rest);
    let target = target.rsplit_once('/').map_or(target, |(t, _)| t);
    Ok(match target.strip_prefix("u:") {
        Some(uid) => track_known(tx, uid)?,
        None => true,
    })
}

/// Whether the track is in the library, or is known to be deleted (so a
/// missing track is not just one that has not arrived yet).
fn track_known(tx: &Transaction<'_>, uid: &str) -> Result<bool> {
    if track_map::find(tx, uid)?.is_some() {
        return Ok(true);
    }
    let regs = db::load(tx, Kind::Track, uid)?;
    Ok(!regs.is_empty() && !visible(&regs))
}

/// Captures the changed history sessions there is `room` for; whether that
/// is all of them.
pub fn capture_sessions(ctx: &mut Ctx<'_>, room: &mut Room) -> Result<bool> {
    for (k, ms) in take_dirty(ctx.tx, "session", ALL)? {
        if !room.take() {
            return Ok(false);
        }
        captured(ctx.tx, "session", &k)?;
        let name = if let Some(id) = k.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) {
            ctx.tx
                .query_row(
                    "SELECT name FROM history_sessions WHERE id = ?1",
                    [id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
        } else {
            Some(k.trim_start_matches('=').to_owned())
        };
        let Some(name) = name else { continue };
        let id: Option<i64> = ctx.tx.query_row(
            "SELECT MIN(id) FROM history_sessions WHERE name = ?1",
            [&name],
            |r| r.get(0),
        )?;
        let Some(id) = id else {
            ctx.record(Kind::Session, &name, false, &Groups::new(), None, ms)?;
            continue;
        };
        ctx.record(Kind::Session, &name, true, &Groups::new(), None, ms)?;
        capture_plays(ctx, &name, id, ms)?;
    }
    Ok(true)
}

fn capture_plays(ctx: &mut Ctx<'_>, name: &str, id: i64, ms: u64) -> Result<()> {
    let prefix = format!("{name}\u{1f}");
    let mut stmt = ctx.tx.prepare(
        "SELECT e.start_date, e.start_time, e.deck, e.duration, e.played_public, t.uid, e.track_id, \
         e.guest_artist, e.guest_title, e.guest_bpm, e.guest_key, e.guest_source \
         FROM history_entries e LEFT JOIN tracks t ON t.id = e.track_id WHERE e.session_id = ?1 \
         ORDER BY e.position",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok((
            [r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?],
            r.get::<_, f64>(3)?,
            r.get::<_, bool>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<i64>>(6)?,
            [
                r.get::<_, Option<String>>(7)?,
                r.get(8)?,
                r.get(10)?,
                r.get(11)?,
            ],
            r.get::<_, Option<f64>>(9)?,
        ))
    })?;
    let mut local: BTreeMap<String, Value> = BTreeMap::new();
    for row in rows {
        let ([date, time, deck], duration, public, uid, track, guest, bpm) = row?;
        let (target, guest_value) = match (track, uid, &guest[1]) {
            (Some(_), Some(uid), _) => (format!("u:{uid}"), Value::Null),
            (None, _, Some(title)) => (
                format!("g:{}|{title}", guest[0].clone().unwrap_or_default()),
                json!({ "artist": guest[0], "title": title, "bpm": bpm, "key": guest[2], "source": guest[3] }),
            ),
            (Some(_), None, _) | (None, _, None) => continue,
        };
        let base = format!("{prefix}{date}.{time}.{deck}.{target}");
        let mut key = base.clone();
        let mut n = 1;
        while local.contains_key(&key) {
            key = format!("{base}#{n}");
            n += 1;
        }
        local.insert(key, json!({ "deck": deck, "start_date": date, "start_time": time, "duration": duration, "played_public": public, "guest": guest_value }));
    }
    drop(stmt);
    for (key, row) in &local {
        let mut g = Groups::new();
        g.insert("row".into(), row.clone());
        ctx.record(Kind::Play, key, true, &g, None, ms)?;
    }
    for (key, regs) in db::load_prefix(ctx.tx, Kind::Play, &prefix)? {
        if local.contains_key(&key) || !visible(&regs) {
            continue;
        }
        let target = key
            .split('\u{1f}')
            .nth(1)
            .and_then(|r| r.splitn(4, '.').nth(3))
            .unwrap_or("");
        let resolvable = match target.strip_prefix("u:") {
            Some(uid) => track_known(ctx.tx, uid.rsplit_once('#').map_or(uid, |(u, _)| u))?,
            None => true,
        };
        if resolvable {
            ctx.record(Kind::Play, &key, false, &Groups::new(), None, ms)?;
        }
    }
    Ok(())
}
