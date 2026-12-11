//! The guest's side of Read and write: what goes back to a host. Only for
//! the playlists it shares Read and write:
//!
//! - the changes this device itself made to their entries, name and notes
//!   (under the host's keys);
//! - the data of the tracks added to them that the host's cut does not hold
//!   (their audio is offered beside, see the app's folders).
//!
//! Nothing else of this library is written: not the edits of the host's
//! tracks (tags, cues and the rest stay here), no other list, no history.
//! The files are rewritten whole, and only when they changed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use fades_library::Library;
use rusqlite::{Connection, params};

use crate::db;
use crate::error::Result;
use crate::record::{Kind, Register, visible};
use crate::shard;
use crate::share_export::{digest, rewrite_kinds};
use crate::share_in::whole_cut;
use crate::share_lock::{READ_WRITE, has_tables};

/// What to send back to one host.
#[derive(Debug, Clone)]
pub struct BackOut {
    /// The host's device ID.
    pub host: String,
    /// Where the host's cut arrives.
    pub received: PathBuf,
    /// Where what goes back is written (the folder's directory).
    pub dir: PathBuf,
    /// The engine folder it is offered as.
    pub folder: String,
}

/// The playlists `host` shares Read and write with this device, by the keys
/// they have here.
pub fn writable(conn: &Connection, host: &str) -> Result<Vec<String>> {
    if !has_tables(conn)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT DISTINCT s.key FROM sync_share_in s JOIN sync_node_keys k ON k.key = s.key \
         JOIN nodes n ON n.id = k.node_id WHERE s.host = ?1 AND s.state = 'active' \
         AND s.access = ?2 AND n.kind = 'playlist' ORDER BY s.key",
    )?;
    let rows = stmt.query_map(params![host, READ_WRITE], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The key a list has at the host (see `share_in`'s keys for lists without
/// an identity of their own).
fn host_key(host: &str, key: &str) -> String {
    let prefix = format!("s:{}:", shard::device_dir(host));
    key.strip_prefix(&prefix).unwrap_or(key).to_owned()
}

/// The tracks in the writable playlists that the host's cut does not hold:
/// the ones this device brings.
pub fn added(conn: &Connection, host: &str, received: &Path) -> Result<BTreeSet<String>> {
    let lists = writable(conn, host)?;
    if lists.is_empty() {
        return Ok(BTreeSet::new());
    }
    // Without the host's records whole, its tracks cannot be told from his
    // own, and nothing is brought.
    let cut = whole_cut(received, host);
    if cut.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut theirs: BTreeSet<String> = cut
        .into_iter()
        .filter(|r| r.kind == Kind::Track)
        .map(|r| r.key)
        .collect();
    let mut stmt = conn.prepare("SELECT uid FROM sync_share_tracks WHERE host = ?1")?;
    for uid in stmt.query_map([host], |r| r.get(0))? {
        theirs.insert(uid?);
    }
    let mut out = BTreeSet::new();
    for list in lists {
        for (key, regs) in db::load_prefix(conn, Kind::Entry, &format!("{list}/"))? {
            let uid = key
                .split('/')
                .nth(1)
                .and_then(|t| t.strip_prefix("u:"))
                .filter(|u| visible(&regs) && !theirs.contains(*u));
            out.extend(uid.map(str::to_owned));
        }
    }
    Ok(out)
}

/// The registers that go back to `host`.
fn registers(conn: &Connection, own: &str, back: &BackOut) -> Result<Vec<Register>> {
    let mut out = Vec::new();
    for list in writable(conn, &back.host)? {
        let at_host = host_key(&back.host, &list);
        for (group, (clock, value)) in db::load(conn, Kind::Node, &list)? {
            if clock.device == own && matches!(group.as_str(), "info" | "notes") {
                out.push(Register {
                    kind: Kind::Node,
                    key: at_host.clone(),
                    group,
                    clock,
                    value,
                });
            }
        }
        for (key, regs) in db::load_prefix(conn, Kind::Entry, &format!("{list}/"))? {
            let Some((_, target)) = key.split_once('/').filter(|(_, t)| t.starts_with("u:")) else {
                continue;
            };
            for (group, (clock, value)) in regs {
                if clock.device == own {
                    out.push(Register {
                        kind: Kind::Entry,
                        key: format!("{at_host}/{target}"),
                        group,
                        clock,
                        value,
                    });
                }
            }
        }
    }
    for uid in added(conn, &back.host, &back.received)? {
        for (group, (clock, value)) in db::load(conn, Kind::Track, &uid)? {
            out.push(Register {
                kind: Kind::Track,
                key: uid.clone(),
                group,
                clock,
                value,
            });
        }
    }
    out.sort_by(|a, b| (a.kind, &a.key, &a.group).cmp(&(b.kind, &b.key, &b.group)));
    Ok(out)
}

/// Writes what goes back to the host, when it changed. Run after the export,
/// which captured the library's changes. `true`: the files were rewritten.
pub fn export(lib: &mut Library, own: &str, back: &BackOut) -> Result<bool> {
    let conn = lib.sync_connection();
    db::install(conn)?;
    let registers = registers(conn, own, back)?;
    let dir = shard::own_dir(&back.dir, own);
    // Nothing to say and nothing said before.
    if registers.is_empty() && !dir.is_dir() {
        return Ok(false);
    }
    let now = digest(&registers, &back.folder);
    let key = format!("share_back:{}", shard::device_dir(&back.host));
    if db::meta(conn, &key)?.as_deref() == Some(now.as_str()) && dir.is_dir() {
        return Ok(false);
    }
    rewrite_kinds(&dir, own, &registers)?;
    db::set_meta(conn, &key, &now)?;
    Ok(true)
}
