//! The cut for someone else: what this device publishes to a guest.
//!
//! A guest is not one of this person's own devices, so it never gets the
//! library folder (which holds every record). It gets a folder of its own,
//! written here, that holds ONLY the ticked playlists: their list records,
//! their entries, the records of the tracks in them, and the folders above
//! them (name and place only). Nothing else is written, whatever the rest of
//! the library holds: not the other lists, the history, the plays, the
//! collections, the settings, the catalog, nor the audio paths (no record
//! carries a path). The folder is offered send-only (the guest never writes
//! into it), and what the guest does with it on its side is its own.
//!
//! The cut is whole, never incremental: the registers of the picked lists
//! are worked out from the register store each time and the files are
//! rewritten (with a new generation) only when that set changed, so a list
//! that is unticked simply leaves the files. `share.json` names the lists
//! the cut holds, so the other side can tell "unticked" from "not here yet".
//!
//! Whitelist, not blacklist: only the kinds and groups named here are
//! ever read from the store.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use fades_library::Library;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::db;
use crate::error::{Result, io};
use crate::record::{Kind, Register, Regs};
use crate::scope::{Catalog, ListKind};
use crate::scope_db;
use crate::shard;

/// The format of `share.json` this version writes.
pub const SHARE_FORMAT: u32 = 1;
/// The manifest's file name, at the root of a share folder.
pub const MANIFEST: &str = "share.json";

/// The kinds a cut holds, in the order they are written. Sessions and plays
/// are not among them, never.
const KINDS: [Kind; 3] = [Kind::Node, Kind::Entry, Kind::Track];

/// The field groups of a folder above a ticked list that come along: its
/// name and its place, nothing else (not its notes).
const ANCESTOR_GROUPS: [&str; 2] = ["info", "place"];

/// One ticked playlist or folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareList {
    /// Its sync identity (the key it has on every device).
    pub key: String,
    /// The access level, as text for the manifest (the other side shows it;
    /// nothing here trusts it).
    pub access: String,
    /// When it was ticked, for the manifest: the other side asks again about
    /// a list that was shared anew.
    pub since: u64,
}

/// What is shared with one guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestShare {
    /// The guest's device ID.
    pub guest: String,
    /// The name of this device, for the guest's screen.
    pub host_name: String,
    /// The engine folder this cut is offered as.
    pub folder: String,
    /// Where the cut is written (the folder's directory).
    pub dir: PathBuf,
    pub lists: Vec<ShareList>,
}

/// What the ticked lists come to in a catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shared {
    /// The ticked lists and everything under them (smart lists are not
    /// shareable: they are rules, not tracks).
    pub lists: BTreeSet<String>,
    /// The folders above them, which come along as names only.
    pub ancestors: BTreeSet<String>,
    /// The identities of the tracks in the playlists of `lists`.
    pub tracks: BTreeSet<String>,
    /// Ticked keys that are no longer in the library.
    pub missing: BTreeSet<String>,
}

/// Works out what ticking `picks` shares: the lists, the folders above and
/// the tracks.
pub fn resolve(catalog: &Catalog, picks: &[ShareList]) -> Shared {
    let mut out = Shared::default();
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for l in catalog.lists.values() {
        if let Some(p) = &l.parent {
            children.entry(p.as_str()).or_default().push(&l.key);
        }
    }
    let mut todo: Vec<&str> = Vec::new();
    for p in picks {
        match catalog.lists.get(&p.key) {
            Some(l) if l.kind != ListKind::Smart => todo.push(&l.key),
            Some(_) => {}
            None => {
                out.missing.insert(p.key.clone());
            }
        }
    }
    while let Some(key) = todo.pop() {
        let Some(list) = catalog.lists.get(key) else {
            continue;
        };
        if list.kind == ListKind::Smart || !out.lists.insert(key.to_owned()) {
            continue;
        }
        out.tracks.extend(list.tracks.iter().cloned());
        todo.extend(children.get(key).into_iter().flatten());
    }
    let mut above: Vec<String> = Vec::new();
    for key in &out.lists {
        let (mut at, mut steps) = (catalog.lists.get(key).and_then(|l| l.parent.clone()), 0);
        while let Some(parent) = at {
            steps += 1;
            if steps > catalog.lists.len() {
                break;
            }
            at = catalog.lists.get(&parent).and_then(|l| l.parent.clone());
            above.push(parent);
        }
    }
    out.ancestors = above
        .into_iter()
        .filter(|k| catalog.lists.contains_key(k) && !out.lists.contains(k))
        .collect();
    out
}

fn registers_of(kind: Kind, key: &str, regs: Regs, only: Option<&[&str]>) -> Vec<Register> {
    regs.into_iter()
        .filter(|(group, _)| {
            group == crate::record::EXISTS || only.is_none_or(|o| o.contains(&group.as_str()))
        })
        .map(|(group, (clock, value))| Register {
            kind,
            key: key.to_owned(),
            group,
            clock,
            value,
        })
        .collect()
}

/// The registers of the cut, ordered by kind, key and group.
pub fn cut(conn: &Connection, shared: &Shared) -> Result<Vec<Register>> {
    let mut out = Vec::new();
    for key in &shared.lists {
        out.extend(registers_of(
            Kind::Node,
            key,
            db::load(conn, Kind::Node, key)?,
            None,
        ));
        for (entry, regs) in db::load_prefix(conn, Kind::Entry, &format!("{key}/"))? {
            // The prefix is `<list>/`: a list whose key starts with this
            // one's and goes on after a slash is not this list's entry.
            if entry.split('/').next() == Some(key.as_str()) {
                out.extend(registers_of(Kind::Entry, &entry, regs, None));
            }
        }
    }
    for key in &shared.ancestors {
        out.extend(registers_of(
            Kind::Node,
            key,
            db::load(conn, Kind::Node, key)?,
            Some(&ANCESTOR_GROUPS),
        ));
    }
    for uid in &shared.tracks {
        out.extend(registers_of(
            Kind::Track,
            uid,
            db::load(conn, Kind::Track, uid)?,
            None,
        ));
    }
    out.sort_by(|a, b| {
        (a.kind, &a.key, &a.group)
            .cmp(&(b.kind, &b.key, &b.group))
            .then_with(|| a.clock.cmp(&b.clock))
    });
    Ok(out)
}

pub(crate) fn digest(registers: &[Register], manifest: &str) -> String {
    let mut h = Sha256::new();
    h.update(manifest.as_bytes());
    for r in registers {
        h.update(
            json!([r.kind.as_str(), r.key, r.group, r.clock.text(), r.value])
                .to_string()
                .as_bytes(),
        );
        h.update(b"\n");
    }
    shard::hex(&h.finalize())
}

#[derive(Serialize)]
struct ManifestList<'a> {
    key: &'a str,
    name: &'a str,
    access: &'a str,
    since: u64,
}

fn manifest(host: &str, share: &GuestShare, catalog: &Catalog, shared: &Shared) -> String {
    let lists: Vec<ManifestList<'_>> = share
        .lists
        .iter()
        .filter(|p| shared.lists.contains(&p.key))
        .map(|p| ManifestList {
            key: &p.key,
            name: catalog.lists.get(&p.key).map_or("", |l| l.name.as_str()),
            access: &p.access,
            since: p.since,
        })
        .collect();
    let v: Value = json!({
        "fades_share": SHARE_FORMAT,
        "host": host,
        "host_name": share.host_name,
        "lists": lists,
    });
    serde_json::to_string(&v).unwrap_or_default()
}

/// Replaces `path` with `text` when it differs, never half written (a
/// leading dot and `.part`: the engine neither announces nor sends it).
fn replace(path: &Path, text: &str) -> Result<()> {
    if fs::read(path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(());
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(io(dir))?;
    let part = dir.join(".share.part");
    fs::write(&part, text).map_err(io(&part))?;
    fs::rename(&part, path).map_err(io(path))
}

/// What writing a cut did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShareReport {
    /// The files were rewritten (the cut changed).
    pub written: bool,
    pub registers: usize,
    pub lists: usize,
    pub tracks: usize,
    pub missing: BTreeSet<String>,
}

/// Writes the cut for one guest under `share.dir` (`records/<host>/*.jsonl`
/// and `share.json`), when it changed. The registers must be current: run
/// it after the export, which captures the library's changes.
pub fn export(lib: &mut Library, host: &str, share: &GuestShare) -> Result<ShareReport> {
    let catalog = scope_db::catalog(lib)?;
    let conn = lib.sync_connection();
    let mut shared = resolve(&catalog, &share.lists);
    // What the guest brought, or added without being able to see it, is
    // never sent to it (see `share_intake`).
    for uid in crate::share_intake::kept_from(conn, &share.guest)? {
        shared.tracks.remove(&uid);
    }
    let registers = cut(conn, &shared)?;
    let text = manifest(host, share, &catalog, &shared);
    let now = digest(&registers, &text);
    let key = format!("share_cut:{}", shard::device_dir(&share.guest));
    let dir = shard::own_dir(&share.dir, host);
    let report = ShareReport {
        written: false,
        registers: registers.len(),
        lists: shared.lists.len(),
        tracks: shared.tracks.len(),
        missing: shared.missing.clone(),
    };
    let up_to_date = db::meta(conn, &key)?.as_deref() == Some(now.as_str())
        && share.dir.join(MANIFEST).is_file()
        && dir.is_dir();
    if up_to_date {
        return Ok(report);
    }
    rewrite_kinds(&dir, host, &registers)?;
    replace(&share.dir.join(MANIFEST), &text)?;
    db::set_meta(conn, &key, &now)?;
    Ok(ShareReport {
        written: true,
        ..report
    })
}

/// Rewrites a share directory to hold exactly `registers`, of the kinds a
/// share may carry.
pub(crate) fn rewrite_kinds(dir: &Path, device: &str, registers: &[Register]) -> Result<()> {
    for kind in KINDS {
        let of_kind: Vec<Register> = registers
            .iter()
            .filter(|r| r.kind == kind)
            .cloned()
            .collect();
        shard::rewrite(dir, device, kind, &of_kind)?;
    }
    for kind in Kind::ALL.into_iter().filter(|k| !KINDS.contains(k)) {
        remove_kind(dir, kind)?;
    }
    Ok(())
}

/// Removes the files of a kind a cut never holds, should some be there.
fn remove_kind(dir: &Path, kind: Kind) -> Result<()> {
    let prefix = format!("{}-", kind.as_str());
    for e in fs::read_dir(dir).map_err(io(dir))?.flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) {
            fs::remove_file(e.path()).map_err(io(&e.path()))?;
        }
    }
    Ok(())
}
