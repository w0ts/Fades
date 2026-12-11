//! The host's side of Read and write: what a guest sends back, filtered and
//! applied. This is not the import of the person's own devices; nothing a
//! guest writes is merged without passing here, and the guest is never
//! trusted:
//!
//! - nothing at all is read unless the host's own settings give this guest
//!   Read and write on a list;
//! - only the guest's own record directory is read, and only under its own
//!   clock;
//! - only the entries, the name and the notes of the playlists marked Read
//!   and write; no list is made, moved or deleted;
//! - a removal takes an entry out of the playlist, never a track or a file;
//! - the data of a track is taken only for a track this library does not
//!   have, brought with an entry that was admitted; a track it has is never
//!   changed;
//! - a track the guest adds that this library has but the guest could not
//!   see is never sent to it;
//! - a copy of the library is written before changes are applied, and a
//!   large removal waits for a yes.
//!
//! What is applied becomes this device's own records, so its other devices
//! and the guest's next cut carry it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fades_library::Library;
use fades_library::identity::is_burned_shape;
use fades_library::playlists::unique_name;
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::{Value, json};

use crate::capture::{Ctx, capture};
use crate::clock::Clock;
use crate::db;
use crate::error::Result;
use crate::importer::{ImportPlan, big_removal, count_rows, write_backup};
use crate::project::{Effects, project_track};
use crate::project_lists::project_entries;
use crate::record::{EXISTS, Kind, Register, Regs, exists_value, visible};
use crate::scope::{Catalog, ListKind};
use crate::scope_db;
use crate::shard;
use crate::share_check::{self, MAX_BROUGHT, MAX_CHANGES, MAX_ENTRIES, MAX_RECORD_BYTES};
use crate::share_export::{ShareList, resolve};
use crate::share_lock::{READ_WRITE, has_tables};
use crate::track_map::{self, PLACEHOLDER_PREFIX};

/// What to take back from one guest, as the host's settings say now.
#[derive(Debug, Clone)]
pub struct Intake {
    /// The guest's device ID.
    pub guest: String,
    /// Where its records arrive (the folder's directory).
    pub dir: PathBuf,
    /// Where the audio of the tracks it brings arrives.
    pub audio: Option<PathBuf>,
    /// The lists ticked for it, with the access of each.
    pub lists: Vec<ShareList>,
    /// The file extensions a track's audio may have.
    pub extensions: &'static [&'static str],
    /// The person said yes to a large removal an earlier round reported.
    pub confirmed: bool,
}

/// What taking in from one guest did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntakeReport {
    pub guest: String,
    /// Changes applied.
    pub changes: usize,
    /// Tracks it brought, new to this library.
    pub tracks: usize,
    /// Entries it removed.
    pub removed: usize,
    /// Audio files that joined their track.
    pub linked: usize,
    /// Records refused (told once for the same number).
    pub dropped: usize,
    /// The safety copy, when one was written.
    pub backup: Option<PathBuf>,
    /// A large removal that waits for a yes: nothing was applied.
    pub needs: Option<ImportPlan>,
}

impl IntakeReport {
    /// Whether rows of the library changed.
    pub fn changed_library(&self) -> bool {
        self.changes > 0 || self.linked > 0
    }
}

/// The lists a guest may write: the playlists whose nearest ticked list (at
/// or above them) is Read and write.
pub fn writable_lists(catalog: &Catalog, picks: &[ShareList]) -> BTreeSet<String> {
    let shared = resolve(catalog, picks);
    shared
        .lists
        .iter()
        .filter(|key| {
            let Some(list) = catalog.lists.get(*key) else {
                return false;
            };
            if list.kind != ListKind::Playlist {
                return false;
            }
            let (mut at, mut steps) = (Some(*key), 0);
            while let Some(k) = at.filter(|_| steps <= catalog.lists.len()) {
                if let Some(pick) = picks.iter().find(|p| p.key == *k) {
                    return pick.access == READ_WRITE;
                }
                at = catalog.lists.get(k).and_then(|l| l.parent.as_ref());
                steps += 1;
            }
            false
        })
        .cloned()
        .collect()
}

/// The tracks never sent to `guest`: those it brought, and those it added
/// without being able to see them.
pub fn kept_from(conn: &Connection, guest: &str) -> Result<BTreeSet<String>> {
    if !has_tables(conn)? {
        return Ok(BTreeSet::new());
    }
    let mut stmt = conn.prepare_cached("SELECT uid FROM sync_share_theirs WHERE guest = ?1")?;
    let rows = stmt.query_map([guest], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The tracks `guest` brought whose audio has not arrived: the only files
/// that are fetched from it.
pub fn awaited(conn: &Connection, guest: &str) -> Result<BTreeSet<String>> {
    if !has_tables(conn)? {
        return Ok(BTreeSet::new());
    }
    let mut stmt = conn.prepare_cached(
        "SELECT s.uid FROM sync_share_theirs s JOIN tracks t ON t.uid = s.uid \
         WHERE s.guest = ?1 AND s.brought = 1 AND t.path = ?2 || s.uid",
    )?;
    let rows = stmt.query_map(params![guest, PLACEHOLDER_PREFIX], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What a guest's record files hold.
#[derive(Debug, Default)]
struct Sent {
    registers: Vec<Register>,
    refused: usize,
}

fn is_plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Reads the guest's own record directory: no other directory, no link, no
/// other file, and nothing when it is too big in all.
fn read_sent(dir: &Path, guest: &str) -> Sent {
    let records = dir.join(shard::RECORDS_DIR);
    let own = shard::own_dir(dir, guest);
    let mut out = Sent::default();
    if !is_plain_dir(&records) || !is_plain_dir(&own) {
        return out;
    }
    let Ok(entries) = fs::read_dir(&own) else {
        return out;
    };
    let mut files = Vec::new();
    let mut bytes = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = ["node-", "entry-", "track-"]
            .iter()
            .any(|p| name.starts_with(p))
            && Path::new(&name).extension().is_some_and(|e| e == "jsonl");
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if ours && meta.is_file() {
            bytes += meta.len();
            files.push(entry.path());
        }
    }
    if bytes > MAX_RECORD_BYTES {
        out.refused = 1;
        return out;
    }
    files.sort();
    for file in files {
        match shard::read(&file, "", 0) {
            Ok(read) => out.registers.extend(read.registers),
            Err(_) => out.refused += 1,
        }
    }
    out
}

/// The records sent, by what they are about (the latest of each field).
#[derive(Debug, Default)]
struct Grouped<'a> {
    nodes: BTreeMap<&'a str, BTreeMap<&'a str, &'a Register>>,
    entries: BTreeMap<&'a str, BTreeMap<&'a str, &'a Register>>,
    tracks: BTreeMap<&'a str, BTreeMap<&'a str, &'a Register>>,
    refused: usize,
}

fn grouped(registers: &[Register]) -> Grouped<'_> {
    let mut out = Grouped::default();
    for r in registers {
        let map = match r.kind {
            Kind::Node => &mut out.nodes,
            Kind::Entry => &mut out.entries,
            Kind::Track => &mut out.tracks,
            Kind::Session | Kind::Play => {
                out.refused += 1;
                continue;
            }
        };
        let slot = map.entry(&r.key).or_default().entry(&r.group).or_insert(r);
        if r.clock > slot.clock {
            *slot = r;
        }
    }
    out
}

/// What one pass over the records works with.
struct Pass<'t, 'a> {
    ctx: Ctx<'t>,
    guest: &'a str,
    now: u64,
    writable: &'a BTreeSet<String>,
    /// The tracks the guest can see now.
    seen: &'a BTreeSet<String>,
    report: IntakeReport,
}

/// Whether the guest's edit is later than what is here (the device part of
/// the clock does not count: what was applied before keeps the guest's time
/// under this device's name).
fn later(sent: &Clock, here: &Clock) -> bool {
    (sent.wall, sent.counter) > (here.wall, here.counter)
}

impl Pass<'_, '_> {
    fn full(&self) -> bool {
        self.report.changes >= MAX_CHANGES
    }

    fn tx(&self) -> &Transaction<'_> {
        self.ctx.tx
    }

    /// Writes one register as this device's own, at the guest's time when
    /// the value is the one it sent, else at a new time.
    fn adopt(
        &mut self,
        kind: Kind,
        key: &str,
        group: &str,
        sent: &Register,
        value: Value,
    ) -> Result<()> {
        self.ctx.hlc.observe(&sent.clock);
        let clock = if value == sent.value || kind == Kind::Entry {
            Clock::new(sent.clock.wall, sent.clock.counter, self.ctx.device)
        } else {
            self.ctx.hlc.tick(self.now, self.ctx.device)
        };
        self.ctx.seq += 1;
        db::put(self.ctx.tx, kind, key, group, &(clock, value), self.ctx.seq)?;
        self.report.changes += 1;
        Ok(())
    }

    fn row_of_list(&self, key: &str) -> Result<Option<i64>> {
        Ok(self
            .tx()
            .query_row(
                "SELECT n.id FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id \
                 WHERE k.key = ?1 AND n.kind = 'playlist' LIMIT 1",
                [key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The name and notes of the writable playlists; nothing else of a list.
    fn lists(&mut self, nodes: &BTreeMap<&str, BTreeMap<&str, &Register>>) -> Result<()> {
        for (&key, groups) in nodes {
            for (&group, &sent) in groups {
                let allowed = self.writable.contains(key)
                    && matches!(group, "info" | "notes")
                    && share_check::clock_ok(&sent.clock, self.guest, self.now);
                let here = db::load(self.tx(), Kind::Node, key)?.remove(group);
                let (Some((at, current)), Some(row), true) =
                    (here, self.row_of_list(key)?, allowed)
                else {
                    // An existence record says nothing new for a list that
                    // is there; everything else is not the guest's.
                    self.report.dropped +=
                        usize::from(group != EXISTS || !self.writable.contains(key));
                    continue;
                };
                if !later(&sent.clock, &at) || self.full() {
                    continue;
                }
                if group == "info" {
                    self.rename(key, row, sent, current)?;
                } else {
                    self.set_notes(key, row, sent, &current)?;
                }
            }
        }
        Ok(())
    }

    fn rename(&mut self, key: &str, row: i64, sent: &Register, current: Value) -> Result<()> {
        let Some(name) = share_check::name(&sent.value) else {
            self.report.dropped += 1;
            return Ok(());
        };
        if current.get("name").and_then(Value::as_str) == Some(name) {
            return Ok(());
        }
        let taken: Vec<String> = {
            let mut stmt = self.tx().prepare(
                "SELECT name FROM nodes WHERE parent IS (SELECT parent FROM nodes WHERE id = ?1) \
                 AND id <> ?1",
            )?;
            let rows = stmt.query_map([row], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
        let name = unique_name(name, &taken);
        self.tx().execute(
            "UPDATE nodes SET name = ?2 WHERE id = ?1",
            params![row, name],
        )?;
        let mut value = current;
        value["name"] = Value::String(name);
        self.adopt(Kind::Node, key, "info", sent, value)
    }

    fn set_notes(&mut self, key: &str, row: i64, sent: &Register, current: &Value) -> Result<()> {
        let Some(notes) = share_check::notes(&sent.value) else {
            self.report.dropped += 1;
            return Ok(());
        };
        if current.get("notes").and_then(Value::as_str) == Some(notes.as_str()) {
            return Ok(());
        }
        self.tx().execute(
            "UPDATE nodes SET notes = ?2 WHERE id = ?1",
            params![row, (!notes.is_empty()).then_some(&notes)],
        )?;
        self.adopt(Kind::Node, key, "notes", sent, json!({ "notes": notes }))
    }

    /// Whether every entry of the list can be told apart by its records: one
    /// whose track has no identity would be lost when the list is rewritten.
    fn rewritable(&self, row: i64) -> Result<bool> {
        Ok(!self.tx().query_row(
            "SELECT EXISTS (SELECT 1 FROM playlist_entries e JOIN tracks t ON t.id = e.track_id \
             WHERE e.node_id = ?1 AND t.uid IS NULL)",
            [row],
            |r| r.get::<_, bool>(0),
        )?)
    }

    /// Brings a track the library does not have: its data, as this device's
    /// records, and a row waiting for the audio. `false`: not yet.
    fn bring(&mut self, uid: &str, groups: Option<&BTreeMap<&str, &Register>>) -> Result<bool> {
        let Some(groups) = groups else {
            return Ok(false);
        };
        let good: Vec<(&str, &Value)> = groups
            .iter()
            .filter(|(g, r)| share_check::track_value(g, &r.value))
            .map(|(g, r)| (*g, &r.value))
            .collect();
        self.report.dropped += groups.keys().filter(|g| **g != EXISTS).count() - good.len();
        if !good.iter().any(|(g, _)| *g == "tags") {
            return Ok(false);
        }
        let alive = exists_value(true);
        for (group, value) in good.into_iter().chain([(EXISTS, &alive)]) {
            let clock = self.ctx.hlc.tick(self.now, self.ctx.device);
            self.ctx.seq += 1;
            db::put(
                self.ctx.tx,
                Kind::Track,
                uid,
                group,
                &(clock, value.clone()),
                self.ctx.seq,
            )?;
        }
        project_track(self.ctx.tx, uid, &mut Effects::default())?;
        self.keep_from_guest(uid, true)?;
        self.report.tracks += 1;
        Ok(true)
    }

    fn keep_from_guest(&self, uid: &str, brought: bool) -> Result<()> {
        self.tx().execute(
            "INSERT OR IGNORE INTO sync_share_theirs (guest, uid, brought) VALUES (?1, ?2, ?3)",
            params![self.guest, uid, brought],
        )?;
        Ok(())
    }

    /// Whether an entry of `uid` may appear in a list: a track this library
    /// has (kept from the guest when it could not see it), or a new one that
    /// came with its data.
    fn admit_track(
        &mut self,
        uid: &str,
        tracks: &BTreeMap<&str, BTreeMap<&str, &Register>>,
    ) -> Result<bool> {
        if let Some(row) = track_map::find(self.tx(), uid)? {
            // Under the name given and under the track's own: an earlier
            // identity of a track must not be a way to be sent it.
            let own: Option<String> =
                self.tx()
                    .query_row("SELECT uid FROM tracks WHERE id = ?1", [row], |r| r.get(0))?;
            for uid in [Some(uid), own.as_deref()].into_iter().flatten() {
                if !self.seen.contains(uid) {
                    self.keep_from_guest(uid, false)?;
                }
            }
            return Ok(true);
        }
        let brought: i64 = self.tx().query_row(
            "SELECT COUNT(*) FROM sync_share_theirs WHERE guest = ?1 AND brought = 1",
            [self.guest],
            |r| r.get(0),
        )?;
        let room = usize::try_from(brought).is_ok_and(|n| n < MAX_BROUGHT);
        if !is_burned_shape(uid) || !room {
            self.report.dropped += 1;
            return Ok(false);
        }
        self.bring(uid, tracks.get(uid))
    }

    /// One entry: what the guest changed of it, if anything. The list it is
    /// in when something was applied.
    fn entry(
        &mut self,
        key: &str,
        sent: &BTreeMap<&str, &Register>,
        tracks: &BTreeMap<&str, BTreeMap<&str, &Register>>,
    ) -> Result<Option<String>> {
        let target = share_check::entry_key(key).filter(|(list, _)| self.writable.contains(*list));
        let Some((list, uid)) = target else {
            self.report.dropped += sent.len();
            return Ok(None);
        };
        let row = self.row_of_list(list)?;
        let Some(row) = row else {
            return Ok(None);
        };
        if !self.rewritable(row)? {
            self.report.dropped += sent.len();
            return Ok(None);
        }
        let current = db::load(self.tx(), Kind::Entry, key)?;
        let mut next: Regs = current.clone();
        let mut admitted: Vec<(&str, &Register, Value)> = Vec::new();
        for (&group, &r) in sent {
            let value = share_check::entry_value(group, &r.value)
                .filter(|_| share_check::clock_ok(&r.clock, self.guest, self.now));
            let Some(value) = value else {
                self.report.dropped += 1;
                continue;
            };
            let news = current
                .get(group)
                .is_none_or(|(at, v)| later(&r.clock, at) && *v != value);
            if news {
                next.insert(group.to_owned(), (r.clock.clone(), value.clone()));
                admitted.push((group, r, value));
            }
        }
        if admitted.is_empty() || self.full() {
            return Ok(None);
        }
        let was = !current.is_empty() && visible(&current);
        let is = visible(&next);
        if !was && is {
            let entries: i64 = self.tx().query_row(
                "SELECT COUNT(*) FROM playlist_entries WHERE node_id = ?1",
                [row],
                |r| r.get(0),
            )?;
            if !next.contains_key("pos") || usize::try_from(entries).is_ok_and(|n| n >= MAX_ENTRIES)
            {
                self.report.dropped += admitted.len();
                return Ok(None);
            }
            if !self.admit_track(uid, tracks)? {
                return Ok(None);
            }
        }
        self.report.removed += usize::from(was && !is);
        for (group, r, value) in admitted {
            self.adopt(Kind::Entry, key, group, r, value)?;
        }
        Ok(Some(list.to_owned()))
    }
}

/// One pass over what was sent, in an open transaction: what it does and the
/// number of rows before it.
fn apply(
    tx: &Transaction<'_>,
    host: &str,
    guest: &str,
    sent: &Grouped<'_>,
    writable: &BTreeSet<String>,
    seen: &BTreeSet<String>,
) -> Result<(IntakeReport, usize)> {
    let mut ctx = Ctx::new(tx, host)?;
    capture(&mut ctx)?;
    let rows_before = count_rows(tx)?;
    db::set_muted(tx, true)?;
    let mut pass = Pass {
        ctx,
        guest,
        now: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0)),
        writable,
        seen,
        report: IntakeReport {
            guest: guest.to_owned(),
            ..IntakeReport::default()
        },
    };
    pass.lists(&sent.nodes)?;
    let mut touched = BTreeSet::new();
    for (key, groups) in &sent.entries {
        touched.extend(pass.entry(key, groups, &sent.tracks)?);
    }
    let mut fx = Effects::default();
    for list in &touched {
        project_entries(tx, list, &mut fx)?;
    }
    pass.ctx.finish()?;
    db::set_muted(tx, false)?;
    Ok((pass.report, rows_before))
}

/// Gives each awaited track the audio file that arrived in its directory.
fn link_audio(lib: &mut Library, intake: &Intake) -> Result<usize> {
    let Some(root) = &intake.audio else {
        return Ok(0);
    };
    let mut linked = 0;
    for uid in awaited(lib.sync_connection(), &intake.guest)? {
        let Some(file) = audio_file(root, &uid, intake.extensions) else {
            continue;
        };
        linked += usize::from(track_map::link_file(lib, &uid, &file.to_string_lossy())?);
    }
    Ok(linked)
}

/// The audio file of `uid` under `root`: a plain file in a plain directory
/// named for it, with an audio extension.
fn audio_file(root: &Path, uid: &str, extensions: &[&str]) -> Option<PathBuf> {
    let dir = root.join(uid);
    if !is_burned_shape(uid) || !is_plain_dir(&dir) {
        return None;
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let hidden = p
                .file_name()
                .is_none_or(|n| n.to_string_lossy().starts_with('.'));
            let audio = p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.contains(&e.to_ascii_lowercase().as_str()));
            !hidden && audio && fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
        })
        .collect();
    files.sort();
    files.into_iter().next()
}

/// The safety copy: one before the first change of a day from this guest,
/// and one before every large removal. None where no copies are kept.
fn safety_copy(
    conn: &Connection,
    guest: &str,
    backup_dir: Option<&Path>,
    host: &str,
    device_name: &str,
    big: bool,
) -> Result<Option<PathBuf>> {
    let Some(backup_dir) = backup_dir else {
        return Ok(None);
    };
    let day = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400)
        .to_string();
    let key = format!("share_copy:{}", shard::device_dir(guest));
    if !big && db::meta(conn, &key)?.as_deref() == Some(day.as_str()) {
        return Ok(None);
    }
    let path = write_backup(conn, backup_dir, host, device_name)?;
    db::set_meta(conn, &key, &day)?;
    Ok(Some(path))
}

/// Keeps a count of refused records from being told round after round.
fn news_of_dropped(conn: &Connection, guest: &str, dropped: usize) -> Result<usize> {
    let key = format!("share_dropped:{}", shard::device_dir(guest));
    let before = db::meta(conn, &key)?;
    let now = dropped.to_string();
    if before.as_deref() == Some(now.as_str()) {
        return Ok(0);
    }
    db::set_meta(conn, &key, &now)?;
    Ok(dropped)
}

/// Takes in what one guest sent back. `host`: this device's ID.
/// `backup_dir`: where the safety copy goes; `None`: this device keeps none.
pub fn run(
    lib: &mut Library,
    host: &str,
    intake: &Intake,
    backup_dir: Option<&Path>,
    device_name: &str,
) -> Result<IntakeReport> {
    let mut report = IntakeReport {
        guest: intake.guest.clone(),
        ..IntakeReport::default()
    };
    if !intake.lists.iter().any(|l| l.access == READ_WRITE) || intake.guest == host {
        return Ok(report);
    }
    let catalog = scope_db::catalog(lib)?;
    let writable = writable_lists(&catalog, &intake.lists);
    if writable.is_empty() {
        return Ok(report);
    }
    let files = read_sent(&intake.dir, &intake.guest);
    let sent = grouped(&files.registers);
    let conn = lib.sync_connection();
    let mut seen = resolve(&catalog, &intake.lists).tracks;
    for uid in kept_from(conn, &intake.guest)? {
        seen.remove(&uid);
    }
    let (dry, rows_before) = {
        let tx = conn.transaction()?;
        apply(&tx, host, &intake.guest, &sent, &writable, &seen)?
    };
    let big = friend_removal_asks(dry.removed, rows_before);
    if big && !intake.confirmed {
        report.needs = Some(ImportPlan {
            rows_before,
            would_remove: Effects {
                entries_removed: dry.removed,
                ..Effects::default()
            },
            reason: format!("{} entries would be removed", dry.removed),
            friend: Some(intake.guest.clone()),
        });
    } else if dry.changes > 0 {
        let backup = safety_copy(conn, &intake.guest, backup_dir, host, device_name, big)?;
        let tx = conn.transaction()?;
        report = apply(&tx, host, &intake.guest, &sent, &writable, &seen)?.0;
        tx.commit()?;
        report.backup = backup;
    }
    let dropped = files.refused + sent.refused + dry.dropped;
    report.dropped = news_of_dropped(lib.sync_connection(), &intake.guest, dropped)?;
    report.linked = link_audio(lib, intake)?;
    Ok(report)
}

/// The fewest removals by a friend that ever wait for a yes: below it they
/// go through (the safety copy is still made), however small the library.
const FRIEND_ASKS_FROM: usize = 10;

/// Whether `removed` entries a friend takes out, of `rows` in this library,
/// wait for a yes: a large removal that is also not a handful.
fn friend_removal_asks(removed: usize, rows: usize) -> bool {
    removed >= FRIEND_ASKS_FROM && big_removal(removed, rows)
}

#[cfg(test)]
mod friend_removal_tests {
    use super::friend_removal_asks;

    #[test]
    fn a_handful_goes_through_and_a_large_removal_asks() {
        assert!(!friend_removal_asks(1, 3), "one of a tiny library");
        assert!(!friend_removal_asks(9, 9));
        assert!(friend_removal_asks(10, 20));
        assert!(
            !friend_removal_asks(10, 10_000),
            "a small share of a big one"
        );
        assert!(friend_removal_asks(201, 10_000));
    }
}
