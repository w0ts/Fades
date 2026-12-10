//! A canonical text of everything that syncs, by identity and not by row id
//! or path: two libraries that hold the same synced data give the same text.
//! Used by the tests and useful for diagnostics ("are these two devices in
//! step?").

use std::collections::BTreeMap;

use fades_library::Library;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::error::Result;
use crate::track_map;

/// The synced content of the library as pretty JSON text.
pub fn snapshot(lib: &mut Library) -> Result<String> {
    let conn = lib.sync_connection();
    let doc = json!({
        "tracks": tracks(conn)?,
        "nodes": nodes(conn)?,
        "sessions": sessions(conn)?,
    });
    Ok(serde_json::to_string_pretty(&doc).unwrap_or_default())
}

fn uid_of(conn: &Connection, track: Option<i64>) -> Value {
    track
        .and_then(|t| {
            conn.query_row("SELECT uid FROM tracks WHERE id = ?1", [t], |r| {
                r.get::<_, Option<String>>(0)
            })
            .ok()
            .flatten()
        })
        .map_or(Value::Null, Value::String)
}

fn tracks(conn: &Connection) -> Result<Value> {
    let rows: Vec<(i64, String)> = {
        let mut stmt =
            conn.prepare("SELECT id, uid FROM tracks WHERE uid IS NOT NULL ORDER BY uid, id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut out = BTreeMap::new();
    for (id, uid) in rows {
        out.entry(uid)
            .or_insert(serde_json::to_value(track_map::read(conn, id)?).unwrap_or_default());
    }
    Ok(serde_json::to_value(out).unwrap_or_default())
}

fn nodes(conn: &Connection) -> Result<Value> {
    let mut stmt = conn.prepare(
        "SELECT n.id, k.key, p.key, n.position, n.name, n.kind, n.query, n.notes FROM nodes n \
         JOIN sync_node_keys k ON k.node_id = n.id LEFT JOIN sync_node_keys p ON p.node_id = n.parent \
         ORDER BY p.key IS NOT NULL, p.key, n.position, k.key",
    )?;
    let rows: Vec<(i64, Value)> = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                json!({ "key": r.get::<_, String>(1)?, "parent": r.get::<_, Option<String>>(2)?, "name": r.get::<_, String>(4)?,
                    "kind": r.get::<_, String>(5)?, "query": r.get::<_, Option<String>>(6)?, "notes": r.get::<_, Option<String>>(7)?.unwrap_or_default() }),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for (id, mut node) in rows {
        let mut stmt = conn.prepare("SELECT track_id, key, comment FROM playlist_entries WHERE node_id = ?1 ORDER BY position, rowid")?;
        let entries: Vec<Value> = stmt
            .query_map([id], |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|(t, k, c)| {
                let target = if t.is_some() {
                    uid_of(conn, t)
                } else {
                    Value::String(format!("k:{k}"))
                };
                json!([target, c.unwrap_or_default()])
            })
            .collect();
        node["entries"] = Value::Array(entries);
        out.push(node);
    }
    Ok(Value::Array(out))
}

fn sessions(conn: &Connection) -> Result<Value> {
    let mut stmt = conn.prepare("SELECT id, name FROM history_sessions ORDER BY name, id")?;
    let sessions: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for (id, name) in sessions {
        let mut stmt = conn.prepare(
            "SELECT track_id, deck, start_date, start_time, duration, played_public, guest_artist, guest_title \
             FROM history_entries WHERE session_id = ?1 ORDER BY position",
        )?;
        let plays: Vec<Value> = stmt
            .query_map([id], |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?,
                    json!([
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                        r.get::<_, bool>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?
                    ]),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|(t, row)| json!([uid_of(conn, t), row]))
            .collect();
        out.push(json!({ "name": name, "plays": plays }));
    }
    Ok(Value::Array(out))
}
