//! The receiving side of a share: what came from whom.
//!
//! A host offers a folder with its cut (`share_export`) and `share.json`,
//! which names the lists in it. Taking it in is an import with a gate:
//!
//! - only what the person accepted (and what is under it) comes in, with the
//!   folders above it; before the first yes nothing at all does;
//! - only the host's own record directory is read, and only lists, entries
//!   and tracks;
//! - a list or a track this person already has as their own is left alone
//!   (their name, tags and cues stay theirs); one that arrives with the share
//!   is noted down as the host's and follows the host from then on;
//! - a list that leaves the cut and its manifest is noted as withdrawn, for
//!   the person to keep or delete (`share_answer`). Nothing is deleted on
//!   doubt: no manifest, an unreadable one or a half-arrived cut change
//!   nothing.
//!
//! Which records are whose is decided from this library, never from what the
//! host says.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::Value;

use crate::db;
use crate::error::Result;
use crate::project::Effects;
use crate::record::{Kind, Register};
use crate::shard;
use crate::share_check;
use crate::share_export::{MANIFEST, SHARE_FORMAT};
use crate::share_lock::{self, READ, READ_WRITE};
use crate::track_map;

/// A manifest larger than this is not read.
pub const MAX_MANIFEST_BYTES: u64 = 4 << 20;
/// A manifest naming more lists, or one with a longer key, is not read.
const MAX_LISTS: usize = 2_000;
const MAX_KEY_BYTES: usize = 200;

/// One list the manifest names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestList {
    pub key: String,
    pub access: String,
    /// Its name at the host, as one short line.
    pub name: String,
    /// When the host ticked it (0: an earlier version).
    pub since: u64,
}

/// What a host's `share.json` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub host: String,
    pub host_name: String,
    pub lists: Vec<ManifestList>,
}

fn one_line(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The manifest in `root`; `None` when there is none, it cannot be read or a
/// later version wrote it. An access this version does not know reads as
/// Read only.
pub fn read_manifest(root: &Path) -> Option<Manifest> {
    let path = root.join(MANIFEST);
    if fs::metadata(&path).ok()?.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let v: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    if v.get("fades_share")?.as_u64()? != u64::from(SHARE_FORMAT) {
        return None;
    }
    let named = v.get("lists")?.as_array()?;
    if named.len() > MAX_LISTS {
        return None;
    }
    let lists = named
        .iter()
        .filter_map(|l| {
            let key = l
                .get("key")?
                .as_str()
                .filter(|k| !k.is_empty() && k.len() <= MAX_KEY_BYTES)?;
            let access = match l.get("access").and_then(Value::as_str) {
                Some(READ_WRITE) => READ_WRITE,
                _ => READ,
            };
            Some(ManifestList {
                key: key.to_owned(),
                access: access.to_owned(),
                name: one_line(l.get("name").and_then(Value::as_str).unwrap_or("")),
                since: l.get("since").and_then(Value::as_u64).unwrap_or(0),
            })
        })
        .collect();
    Some(Manifest {
        host: v.get("host")?.as_str()?.to_owned(),
        host_name: one_line(v.get("host_name").and_then(Value::as_str).unwrap_or("")),
        lists,
    })
}

/// The manifest in `root` when it is `host`'s own: what that device offers.
/// The keys are the host's.
pub fn read_offer(root: &Path, host: &str) -> Option<Manifest> {
    read_manifest(root).filter(|m| shard::device_dir(&m.host) == shard::device_dir(host))
}

/// Of `host`'s lists `keys`, the ones already here as part of something the
/// person accepted (a list under a shared folder, say): there is nothing to
/// ask about those.
pub fn held(conn: &Connection, host: &str, keys: &[String]) -> Result<BTreeSet<String>> {
    if !has_tables(conn)? {
        return Ok(BTreeSet::new());
    }
    let mut stmt = conn.prepare(
        "WITH RECURSIVE taken(id) AS ( \
             SELECT k.node_id FROM sync_share_in s JOIN sync_node_keys k ON k.key = s.key \
             WHERE s.host = ?1 AND s.state = 'active' AND s.picked \
             UNION SELECT n.id FROM nodes n JOIN taken t ON n.parent = t.id) \
         SELECT s.key FROM sync_share_in s JOIN sync_node_keys k ON k.key = s.key \
         JOIN taken t ON t.id = k.node_id WHERE s.host = ?1 AND s.state = 'active'",
    )?;
    let here = stmt
        .query_map([host], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    Ok(keys
        .iter()
        .filter(|k| here.contains(&local_key(host, k)))
        .cloned()
        .collect())
}

/// The identities of the tracks in the lists `host` shares that are here:
/// the audio taken from it is theirs and no other.
pub fn track_uids(conn: &Connection, host: &str) -> Result<BTreeSet<String>> {
    if !has_tables(conn)? {
        return Ok(BTreeSet::new());
    }
    let mut stmt = conn.prepare(
        "SELECT t.uid FROM sync_share_in s JOIN sync_node_keys k ON k.key = s.key \
         JOIN playlist_entries e ON e.node_id = k.node_id JOIN tracks t ON t.id = e.track_id \
         WHERE s.host = ?1 AND s.state = 'active' AND t.uid IS NOT NULL",
    )?;
    let uids = stmt
        .query_map([host], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(uids)
}

/// A list here that came from someone else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// Its row in `nodes`.
    pub node: i64,
    pub host: String,
    pub host_name: String,
    pub access: String,
    /// The host stopped sharing it: waiting for keep or delete.
    pub withdrawn: bool,
}

/// What the screen needs to know about the shared lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub lists: Vec<Mark>,
    /// The local folder they show in (no more than one).
    pub folders: Vec<i64>,
}

fn has_tables(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sync_share_in')",
        [],
        |r| r.get(0),
    )?)
}

/// The shared lists of a library (nothing for one that never synced).
pub fn marks(conn: &Connection) -> Result<Marks> {
    if !has_tables(conn)? {
        return Ok(Marks::default());
    }
    let mut stmt = conn.prepare(
        "SELECT k.node_id, s.host, s.host_name, s.access, s.state FROM sync_share_in s \
         JOIN sync_node_keys k ON k.key = s.key JOIN nodes n ON n.id = k.node_id \
         ORDER BY k.node_id",
    )?;
    let lists = stmt
        .query_map([], |r| {
            Ok(Mark {
                node: r.get(0)?,
                host: r.get(1)?,
                host_name: r.get(2)?,
                access: r.get(3)?,
                withdrawn: r.get::<_, String>(4)? == "withdrawn",
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut stmt = conn.prepare("SELECT node_id FROM sync_local_nodes ORDER BY node_id")?;
    let folders = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Marks { lists, folders })
}

/// A list without an identity of its own is keyed by its place and name, so
/// the host's "Gigs" folder and this person's would be one list. What comes
/// with a share gets a key of the host's, which no list made here can have.
fn local_key(host: &str, key: &str) -> String {
    if key.starts_with("f:") || key.starts_with("p:") {
        format!("s:{}:{key}", shard::device_dir(host))
    } else {
        key.to_owned()
    }
}

/// Whose a share is, and who this person's own devices are.
#[derive(Debug, Clone)]
pub struct Gate {
    /// The host's device ID.
    pub host: String,
    /// This device and the person's other own devices: what they wrote is
    /// the person's, and a share never takes it over.
    pub mine: BTreeSet<String>,
    /// The host's keys of the lists the person accepted.
    pub accepted: BTreeSet<String>,
}

/// `key` and the folders above it, as the cut places them.
fn chain<'a>(parents: &BTreeMap<&'a str, Option<&'a str>>, key: &'a str) -> Vec<&'a str> {
    let mut out = vec![key];
    while let Some(next) = out.last().and_then(|k| parents.get(k).copied().flatten()) {
        if out.len() > parents.len() {
            break;
        }
        out.push(next);
    }
    out
}

/// The track an entry `<list>/u:<uid>[/<n>]` is of.
fn entry_uid(key: &str) -> Option<&str> {
    key.split('/').nth(1)?.strip_prefix("u:")
}

/// What one taking-in admits.
#[derive(Debug, Default)]
pub(crate) struct Admitted {
    manifest: Option<Manifest>,
    /// The list keys the cut holds now.
    cut: BTreeSet<String>,
    nodes: BTreeSet<String>,
    tracks: BTreeSet<String>,
    /// The list and entry records of the cut.
    lists: Vec<Register>,
}

impl Admitted {
    /// Whether a register of the cut is merged: a whitelist.
    pub(crate) fn allows(&self, r: &Register) -> bool {
        match r.kind {
            Kind::Node => self.nodes.contains(&r.key),
            Kind::Entry => r
                .key
                .split_once('/')
                .is_some_and(|(list, _)| self.nodes.contains(list)),
            Kind::Track => self.tracks.contains(&r.key),
            Kind::Session | Kind::Play => false,
        }
    }
}

/// Every register of the host's cut, read whole.
pub(crate) fn whole_cut(root: &Path, host: &str) -> Vec<Register> {
    let now = share_check::now_ms();
    let dir = shard::own_dir(root, host);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|p| shard::read(p, "", 0).ok())
        .flat_map(|r| r.registers)
        .filter(|r| share_check::host_record(r, now))
        .collect()
}

/// What was said and answered, to tell whether anything is new.
fn manifest_text(m: &Manifest, accepted: &BTreeSet<String>) -> String {
    let lists: Vec<String> = m
        .lists
        .iter()
        .map(|l| {
            let yes = if accepted.contains(&l.key) { "+" } else { "" };
            format!("{}={}{yes}", l.key, l.access)
        })
        .collect();
    format!("{}\n{}", m.host_name, lists.join("\n"))
}

fn meta_key(host: &str) -> String {
    format!("share_manifest:{}", shard::device_dir(host))
}

impl Gate {
    /// A record of the cut under the keys it has in this library.
    pub(crate) fn localise(&self, r: &Register) -> Register {
        let mut out = r.clone();
        match r.kind {
            Kind::Node => {
                out.key = local_key(&self.host, &r.key);
                let parent = r.value.get("parent").and_then(Value::as_str);
                if let Some(parent) = parent.filter(|_| r.group == "place") {
                    out.value["parent"] = Value::String(local_key(&self.host, parent));
                }
            }
            Kind::Entry => {
                if let Some((list, entry)) = r.key.split_once('/') {
                    out.key = format!("{}/{entry}", local_key(&self.host, list));
                }
            }
            Kind::Track | Kind::Session | Kind::Play => {}
        }
        out
    }

    /// The manifest, when it is this host's, with its lists under the keys
    /// they have here.
    fn manifest(&self, root: &Path) -> Option<Manifest> {
        let m = read_offer(root, &self.host)?;
        let lists = m
            .lists
            .into_iter()
            .map(|l| ManifestList {
                key: local_key(&self.host, &l.key),
                ..l
            })
            .collect();
        Some(Manifest { lists, ..m })
    }

    /// The accepted lists under the keys they have here.
    fn accepted_here(&self) -> BTreeSet<String> {
        self.accepted
            .iter()
            .map(|k| local_key(&self.host, k))
            .collect()
    }

    /// Nothing was accepted from this host and nothing of it is here: its
    /// share is only an offer, and nothing is taken in.
    pub(crate) fn idle(&self, conn: &Connection, root: &Path) -> Result<bool> {
        let here: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sync_share_in WHERE host = ?1)",
            [&self.host],
            |r| r.get(0),
        )?;
        let accepted = self.accepted_here();
        Ok(!here
            && !self
                .manifest(root)
                .is_some_and(|m| m.lists.iter().any(|l| accepted.contains(&l.key))))
    }

    /// Whether the manifest says something it did not say last time.
    pub(crate) fn news(&self, conn: &Connection, root: &Path) -> Result<bool> {
        let Some(m) = self.manifest(root) else {
            return Ok(false);
        };
        let before = db::meta(conn, &meta_key(&self.host))?;
        Ok(before.as_deref() != Some(manifest_text(&m, &self.accepted_here()).as_str()))
    }

    /// Whether any of the person's own devices wrote the record (`group`:
    /// only that field group).
    fn written_by_me(
        &self,
        conn: &Connection,
        kind: Kind,
        key: &str,
        group: Option<&str>,
    ) -> Result<bool> {
        let mut stmt = conn.prepare_cached(
            "SELECT author FROM sync_state WHERE kind = ?1 AND key = ?2 AND (?3 IS NULL OR grp = ?3)",
        )?;
        let authors = stmt
            .query_map(params![kind.as_str(), key, group], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(authors.iter().any(|a| self.mine.contains(a)))
    }

    /// Whether the list `key` is (or becomes) this host's.
    fn takes_list(&self, conn: &Connection, key: &str) -> Result<bool> {
        let from: Option<String> = conn
            .query_row(
                "SELECT host FROM sync_share_in WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        match from {
            Some(host) => Ok(host == self.host),
            None => Ok(!self.written_by_me(conn, Kind::Node, key, Some("info"))?),
        }
    }

    /// Whether the track `uid` is (or becomes) this host's: one the person
    /// has already is not.
    fn takes_track(&self, conn: &Connection, uid: &str) -> Result<bool> {
        let from: Option<String> = conn
            .query_row(
                "SELECT host FROM sync_share_tracks WHERE uid = ?1",
                [uid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(host) = from {
            return Ok(host == self.host);
        }
        if self.written_by_me(conn, Kind::Track, uid, None)? {
            return Ok(false);
        }
        let known = !db::load(conn, Kind::Track, uid)?.is_empty();
        Ok(known || track_map::find(conn, uid)?.is_none())
    }

    /// The lists everything under which comes in: the accepted ones that are
    /// still ticked, and what was accepted before and is still shared (it
    /// may be part of another tick now).
    fn roots(
        &self,
        conn: &Connection,
        manifest: &Manifest,
        parents: &BTreeMap<&str, Option<&str>>,
    ) -> Result<BTreeSet<String>> {
        let accepted = self.accepted_here();
        let ticked: BTreeSet<&str> = manifest.lists.iter().map(|l| l.key.as_str()).collect();
        let mut out: BTreeSet<String> = accepted
            .into_iter()
            .filter(|k| ticked.contains(k.as_str()))
            .collect();
        let mut stmt = conn.prepare(
            "SELECT key FROM sync_share_in WHERE host = ?1 AND state = 'active' AND picked",
        )?;
        for key in stmt.query_map([&self.host], |r| r.get::<_, String>(0))? {
            let key = key?;
            if chain(parents, &key).iter().any(|k| ticked.contains(k)) {
                out.insert(key);
            }
        }
        Ok(out)
    }

    /// Every record of the host's cut, under the keys it has here.
    pub(crate) fn cut(&self, root: &Path) -> Vec<Register> {
        whole_cut(root, &self.host)
            .iter()
            .map(|r| self.localise(r))
            .collect()
    }

    /// Works out what is admitted of `registers` (the [`cut`](Self::cut))
    /// and notes down, before anything is merged, which lists and tracks are
    /// the host's. The journal is muted.
    pub(crate) fn admit(
        &self,
        tx: &Transaction<'_>,
        root: &Path,
        registers: Vec<Register>,
    ) -> Result<Admitted> {
        let Some(manifest) = self.manifest(root) else {
            return Ok(Admitted::default());
        };
        // Nothing is listed: everything is withdrawn, whatever records are
        // still lying here.
        if manifest.lists.is_empty() {
            return Ok(Admitted {
                manifest: Some(manifest),
                ..Admitted::default()
            });
        }
        let mut parents: BTreeMap<&str, Option<&str>> = BTreeMap::new();
        let mut tracks: BTreeSet<&str> = BTreeSet::new();
        let mut entries: Vec<(&str, &str)> = Vec::new();
        for r in &registers {
            match r.kind {
                Kind::Node => {
                    let slot = parents.entry(&r.key).or_default();
                    if r.group == "place" {
                        *slot = r.value.get("parent").and_then(Value::as_str);
                    }
                }
                Kind::Track => {
                    tracks.insert(&r.key);
                }
                Kind::Entry => {
                    if let (Some((list, _)), Some(uid)) = (r.key.split_once('/'), entry_uid(&r.key))
                    {
                        entries.push((list, uid));
                    }
                }
                Kind::Session | Kind::Play => {}
            }
        }
        let mut out = Admitted {
            cut: parents.keys().map(|k| (*k).to_owned()).collect(),
            ..Admitted::default()
        };
        let roots = self.roots(tx, &manifest, &parents)?;
        let content: BTreeSet<&str> = parents
            .keys()
            .copied()
            .filter(|k| chain(&parents, k).iter().any(|a| roots.contains(*a)))
            .collect();
        // With the folders they are in.
        let wanted: BTreeSet<&str> = content
            .iter()
            .flat_map(|k| chain(&parents, k))
            .filter(|k| parents.contains_key(k))
            .collect();
        let uids: BTreeSet<&str> = entries
            .iter()
            .filter(|(list, uid)| content.contains(list) && tracks.contains(uid))
            .map(|(_, uid)| *uid)
            .collect();
        for key in &wanted {
            if !self.takes_list(tx, key)? {
                continue;
            }
            let picked = roots.contains(*key) && manifest.lists.iter().any(|l| l.key == *key);
            tx.execute(
                "INSERT INTO sync_share_in (key, host, host_name, access, state, picked) \
                 VALUES (?1, ?2, ?3, ?4, 'active', ?5) ON CONFLICT (key) DO UPDATE SET \
                 host_name = ?3, access = ?4, state = 'active', picked = MAX(picked, ?5)",
                params![
                    key,
                    self.host,
                    manifest.host_name,
                    access_of(&manifest, &parents, key),
                    picked
                ],
            )?;
            out.nodes.insert((*key).to_owned());
        }
        for uid in uids {
            if self.takes_track(tx, uid)? {
                tx.execute(
                    "INSERT OR IGNORE INTO sync_share_tracks (uid, host) VALUES (?1, ?2)",
                    params![uid, self.host],
                )?;
                out.tracks.insert(uid.to_owned());
            }
        }
        out.manifest = Some(manifest);
        out.lists = registers
            .into_iter()
            .filter(|r| matches!(r.kind, Kind::Node | Kind::Entry))
            .collect();
        Ok(out)
    }

    /// After the merge: lists that left the cut are noted as withdrawn (a
    /// ticked one and everything that goes with it) or, when the host just
    /// removed something inside a share, removed here as well. `true` when
    /// anything about the shared lists changed. The journal is muted.
    pub(crate) fn settle(&self, tx: &Transaction<'_>, admitted: &Admitted) -> Result<bool> {
        let Some(manifest) = &admitted.manifest else {
            return Ok(false);
        };
        let said = manifest_text(manifest, &self.accepted_here());
        let news = db::meta(tx, &meta_key(&self.host))?.as_deref() != Some(said.as_str());
        db::set_meta(tx, &meta_key(&self.host), &said)?;
        self.take_back(tx, admitted)?;
        // A list the manifest names whose records are not here yet: the cut
        // is still arriving.
        if manifest
            .lists
            .iter()
            .any(|l| !admitted.cut.contains(&l.key))
        {
            return Ok(news);
        }
        let gone = self.gone(tx, &admitted.cut)?;
        let asked = asked_about(tx, &gone)?;
        for key in &asked {
            tx.execute(
                "UPDATE sync_share_in SET state = 'withdrawn' WHERE key = ?1",
                [key],
            )?;
        }
        for key in gone.keys().filter(|k| !asked.contains(*k)) {
            crate::share_answer::forget_list(tx, key)?;
        }
        share_lock::drop_empty_folder(tx)?;
        Ok(news || !gone.is_empty())
    }

    /// A list that is Read only (again) is exactly what the host sends:
    /// what was changed here and never reached the host is undone. Only once
    /// the host's records of the list are here.
    fn take_back(&self, tx: &Transaction<'_>, admitted: &Admitted) -> Result<()> {
        let read: Vec<&String> = {
            let mut out = Vec::new();
            for (key, access) in share_lock::marked(tx)? {
                let Some(node) = admitted.nodes.get(&key) else {
                    continue;
                };
                let edited = self.written_by_me(tx, Kind::Node, &key, None)?
                    || db::load_prefix(tx, Kind::Entry, &format!("{key}/"))?
                        .iter()
                        .any(|(_, regs)| regs.values().any(|(c, _)| self.mine.contains(&c.device)));
                if !share_lock::entries_editable(&access) && edited {
                    out.push(node);
                }
            }
            out
        };
        for key in read {
            let sent = |kind: Kind| {
                admitted.lists.iter().filter(move |r| {
                    r.kind == kind && r.key.split('/').next() == Some(key.as_str())
                })
            };
            if !sent(Kind::Node).any(|r| r.group == "info") {
                continue;
            }
            tx.execute(
                "DELETE FROM sync_state WHERE (kind = 'node' AND key = ?1 AND grp IN ('info', 'notes')) \
                 OR (kind = 'entry' AND key >= ?1 || '/' AND key < ?1 || '0')",
                [key],
            )?;
            for r in sent(Kind::Node).chain(sent(Kind::Entry)) {
                let seq = db::next_seq(tx)?;
                db::put(
                    tx,
                    r.kind,
                    &r.key,
                    &r.group,
                    &(r.clock.clone(), r.value.clone()),
                    seq,
                )?;
            }
            let text = |group: &str, name: &str| {
                sent(Kind::Node)
                    .find(|r| r.group == group)
                    .and_then(|r| r.value.get(name))
                    .and_then(Value::as_str)
            };
            tx.execute(
                "UPDATE nodes SET name = COALESCE(?2, name), notes = ?3 WHERE id IN \
                 (SELECT node_id FROM sync_node_keys WHERE key = ?1)",
                params![
                    key,
                    text("info", "name"),
                    text("notes", "notes").filter(|n| !n.is_empty())
                ],
            )?;
            crate::project_lists::project_entries(tx, key, &mut Effects::default())?;
        }
        Ok(())
    }

    /// The host's lists that are active here and no longer in the cut, with
    /// whether each was one it had ticked.
    fn gone(&self, tx: &Transaction<'_>, cut: &BTreeSet<String>) -> Result<BTreeMap<String, bool>> {
        let mut stmt = tx.prepare(
            "SELECT key, picked FROM sync_share_in WHERE host = ?1 AND state = 'active'",
        )?;
        let rows = stmt
            .query_map([&self.host], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().filter(|(k, _)| !cut.contains(k)).collect())
    }
}

/// The access of list `key`: that of the nearest ticked list at or above it,
/// else Read only.
fn access_of(
    manifest: &Manifest,
    parents: &BTreeMap<&str, Option<&str>>,
    key: &str,
) -> &'static str {
    let (mut at, mut steps) = (Some(key), 0);
    while let Some(k) = at.filter(|_| steps <= parents.len()) {
        if let Some(l) = manifest.lists.iter().find(|l| l.key == k) {
            return if l.access == READ_WRITE {
                READ_WRITE
            } else {
                READ
            };
        }
        at = parents.get(k).copied().flatten();
        steps += 1;
    }
    READ
}

/// Of the lists that are gone, the ones the person is asked about: the
/// ticked ones, what is in them and the folders they are in.
fn asked_about(tx: &Transaction<'_>, gone: &BTreeMap<String, bool>) -> Result<BTreeSet<String>> {
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut stmt = tx.prepare(
        "SELECT k.key, p.key FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id \
         JOIN sync_node_keys p ON p.node_id = n.parent",
    )?;
    for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (key, above) = row?;
        parent.insert(key, above);
    }
    let chain = |from: &str| {
        let mut out = vec![from.to_owned()];
        while let Some(next) = out.last().and_then(|k| parent.get(k)) {
            if out.len() > parent.len() {
                break;
            }
            out.push(next.clone());
        }
        out
    };
    let ticked = |k: &String| gone.get(k) == Some(&true);
    let mut asked = BTreeSet::new();
    for key in gone.keys() {
        let up = chain(key);
        if up.iter().any(ticked) {
            asked.extend(up.into_iter().filter(|k| gone.contains_key(k)));
        }
    }
    Ok(asked)
}
