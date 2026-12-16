//! Import: other devices' record files merged into the library in one
//! transaction.
//!
//! The merge is idempotent (a file read twice changes nothing), commutative
//! (files in any order give the same library) and resumable (how far each
//! file was read is stored in the same transaction as what it changed).
//! Safety: before the first import on a device, and before any import that
//! would remove more than 5 % of the rows or more than 200 rows, a copy of
//! the library is written to the backup folder; the large removal also needs
//! the caller's confirmation ([`ImportOptions::confirmed`]), and without it
//! nothing is applied. An import never touches audio files.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fades_bep::CancelToken;
use fades_library::Library;
use fades_library::backup::{BackupBuilder, Day, KEEPS_BACKUPS, Meta, device_label};
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::Value;

use crate::capture::{CaptureStats, Ctx, capture};
use crate::compact;
use crate::db;
use crate::error::{Error, Result};
use crate::project::{Effects, project_track};
use crate::project_lists::{pending, project_entries, project_nodes, project_session};
use crate::record::{Cell, Kind, Register, merge};
use crate::scope_db;
use crate::scope_file::{self, Filter, Local, SourceScope, Takes};
use crate::shard::{self, Read, Skip};
use crate::share_in::{Admitted, Gate};

/// More rows than this removed needs confirmation.
pub const MAX_REMOVED_ROWS: usize = 200;
/// A larger share of the rows removed needs confirmation: 1 in 20.
pub const MAX_REMOVED_SHARE: usize = 20;

/// Whether removing `removed` of `rows` rows waits for a yes.
pub(crate) fn big_removal(removed: usize, rows: usize) -> bool {
    removed > MAX_REMOVED_ROWS || removed * MAX_REMOVED_SHARE > rows
}

/// Options of one import.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// Where the safety copy goes. Without it an import that needs a copy
    /// stops with an error instead of running unprotected (unless the
    /// device keeps no copies, see [`Importer::with_copies`]).
    pub backup_dir: Option<PathBuf>,
    /// The caller confirmed the [`ImportPlan`] it was shown.
    pub confirmed: bool,
    /// The device's name, for the backup's file name.
    pub device_name: String,
}

/// An import that would remove a lot, waiting for a yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    pub rows_before: usize,
    pub would_remove: Effects,
    pub reason: String,
    /// The removal is a guest's (its device ID), not the own devices'.
    pub friend: Option<String>,
}

/// A file that was left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportIssue {
    pub device: String,
    pub file: String,
    pub skip: Skip,
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub files_read: usize,
    pub registers_seen: usize,
    pub registers_changed: usize,
    pub effects: Effects,
    pub issues: Vec<ImportIssue>,
    /// The safety copy, when one was written.
    pub backup: Option<PathBuf>,
    /// What capturing the local edits found first.
    pub capture: CaptureStats,
    /// What came from someone else's share changed (its lists, who from,
    /// or that some are no longer shared).
    pub shares_changed: bool,
}

/// The result of an import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    Applied(ImportReport),
    /// Nothing was applied: the caller must confirm this plan and import
    /// again with `confirmed` set.
    NeedsConfirm(ImportPlan),
}

type FileRead = (String, String, Read);

/// What this device's choices ask of this import.
#[derive(Debug, Default)]
struct ScopePlan {
    /// How each other device's records are taken, by its records
    /// directory (devices whose choice is not made are not here).
    sources: BTreeMap<String, SourceScope>,
    /// Devices not chosen yet: nothing of their records is read.
    held: BTreeSet<String>,
    /// Those of them that are only held until their catalog is here.
    waiting: BTreeSet<String>,
    /// Every list must be projected again (a scope grew to the whole
    /// library).
    all: bool,
    /// Lists a scope holds now that it did not before.
    grown: BTreeSet<String>,
    /// Lists to remove here: asked by a device whose scope no longer holds
    /// them, and still here.
    remove: BTreeSet<String>,
    /// Something of the scopes changed (a filter, collections, a removal),
    /// so an import is due even with no new record line.
    changed: bool,
    /// Choices are made per device: a device that showed up after the plan
    /// was worked out gives nothing this time.
    choosing: bool,
}

impl ScopePlan {
    /// The devices whose collections are kept: those taken from, and those
    /// whose catalog is only not here yet.
    fn known(&self) -> BTreeSet<String> {
        let taken = self.sources.keys().chain(&self.waiting);
        taken.cloned().collect()
    }

    /// The tracks still shared with any device, or whose audio is here;
    /// `None` (nothing is let go) unless all of it is known: every listed
    /// device's list settled on both sides (`agreed`: as their catalogs
    /// have it), its catalog here and read, and none taken whole.
    fn covered(&self, agreed: &Takes) -> Option<BTreeSet<String>> {
        let known = |(id, l): (&String, &Local)| {
            l.settled && !l.held && self.sources.contains_key(&shard::device_dir(id))
        };
        if agreed.is_empty() || !self.held.is_empty() || !agreed.iter().all(known) {
            return None;
        }
        let mut out: BTreeSet<String> = agreed
            .values()
            .flat_map(|l| l.audio_here.iter().cloned())
            .collect();
        for s in self.sources.values() {
            match &s.filter {
                Filter::Parts { tracks, .. } if s.problem.is_none() => {
                    out.extend(tracks.iter().cloned());
                }
                _ => return None,
            }
        }
        Some(out)
    }

    fn filter(&self, device: &str) -> Filter {
        match self.sources.get(device) {
            Some(s) => s.filter.clone(),
            None if self.choosing => Filter::nothing(),
            None => Filter::Whole,
        }
    }
}

enum Attempt {
    Committed(CaptureStats, Effects),
    Held(CaptureStats, usize, Effects),
}

/// Merges the record files of the other devices under `root` into a library.
#[derive(Debug, Clone)]
pub struct Importer {
    device: String,
    root: PathBuf,
    /// What this device takes from each listed device; `None`: everything
    /// of every device (no choices, as before scopes).
    takes: Option<Takes>,
    /// The folder is someone else's share: what of it is taken in.
    gate: Option<Gate>,
    /// A safety copy is made before the imports that need one.
    copies: bool,
}

impl Importer {
    pub fn new(device: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            device: device.into(),
            root: root.into(),
            takes: None,
            gate: None,
            copies: KEEPS_BACKUPS,
        }
    }

    /// Whether a safety copy is made before the imports that need one (as
    /// [`KEEPS_BACKUPS`] says, unless set). A large removal asks either way.
    #[must_use]
    pub fn with_copies(mut self, copies: bool) -> Self {
        self.copies = copies;
        self
    }

    /// The folder under the root is a host's share (see `share_in`): only
    /// the host's records are read, and what the person already has stays
    /// theirs.
    #[must_use]
    pub fn with_gate(mut self, gate: Gate) -> Self {
        self.gate = Some(gate);
        self
    }

    /// This device's choices of what it takes from each other device
    /// (resolved against the catalogs they publish in the same folder).
    #[must_use]
    pub fn with_takes(mut self, takes: Takes) -> Self {
        self.takes = Some(takes);
        self
    }

    pub fn run(
        &self,
        lib: &mut Library,
        opts: &ImportOptions,
        cancel: &CancelToken,
    ) -> Result<ImportOutcome> {
        let conn = lib.sync_connection();
        db::install(conn)?;
        let plan = match &self.gate {
            // Only an offer so far: nothing is taken in.
            Some(gate) if gate.idle(conn, &self.root)? => {
                return Ok(ImportOutcome::Applied(ImportReport::default()));
            }
            // A share has no choices of this device: the host cut it.
            Some(gate) => {
                let changed = gate.news(conn, &self.root)?;
                if changed {
                    // What was left out before may be wanted now.
                    conn.execute(
                        "DELETE FROM sync_files WHERE device = ?1",
                        [shard::device_dir(&gate.host)],
                    )?;
                }
                ScopePlan {
                    changed,
                    ..ScopePlan::default()
                }
            }
            None => self.scope_plan(conn)?,
        };
        let (mut reads, mut issues) = self.read_files(conn, &plan.held, cancel)?;
        if let Some(gate) = &self.gate {
            let host = shard::device_dir(&gate.host);
            reads.retain(|(device, _, _)| *device == host);
            issues.retain(|i| i.device == host);
        }
        issues.extend(plan.sources.values().filter_map(|s| {
            Some(ImportIssue {
                device: s.device.clone(),
                file: scope_file::CATALOG_FILE.to_owned(),
                skip: Skip::Scope(s.problem.clone()?),
            })
        }));
        let mut report = ImportReport {
            issues,
            files_read: reads.len(),
            ..ImportReport::default()
        };
        let first = db::meta(conn, "imported_once")?.is_none();
        if reads.is_empty() && !plan.changed {
            return Ok(ImportOutcome::Applied(report));
        }
        let may_commit = !first || !self.copies;
        let attempt = self.attempt(conn, &reads, &plan, &mut report, may_commit, false)?;
        let (stats, rows_before, fx) = match attempt {
            Attempt::Committed(stats, fx) => {
                report.effects = fx;
                report.capture = stats;
                return Ok(ImportOutcome::Applied(report));
            }
            Attempt::Held(stats, rows_before, fx) => (stats, rows_before, fx),
        };
        let big = big_removal(fx.removed(), rows_before);
        if big && !opts.confirmed {
            return Ok(ImportOutcome::NeedsConfirm(ImportPlan {
                rows_before,
                would_remove: fx,
                reason: format!(
                    "{} rows would be removed out of {rows_before}",
                    fx.removed()
                ),
                friend: None,
            }));
        }
        let _ = stats;
        if self.copies {
            report.backup = Some(self.backup(conn, opts)?);
        }
        match self.attempt(conn, &reads, &plan, &mut report, true, true)? {
            Attempt::Committed(stats, fx) | Attempt::Held(stats, _, fx) => {
                report.effects = fx;
                report.capture = stats;
            }
        }
        Ok(ImportOutcome::Applied(report))
    }

    /// Merges in a transaction. It is committed when  and the
    /// import removes nothing that needs confirmation; otherwise it is
    /// rolled back and what it would do is reported.
    fn attempt(
        &self,
        conn: &mut Connection,
        reads: &[FileRead],
        plan: &ScopePlan,
        report: &mut ImportReport,
        may_commit: bool,
        removal_ok: bool,
    ) -> Result<Attempt> {
        let tx = conn.transaction()?;
        let (stats, (rows_before, fx)) = self.merge_in(&tx, reads, plan, report)?;
        let big = big_removal(fx.removed(), rows_before);
        if may_commit && (!big || removal_ok) {
            db::set_meta(&tx, "imported_once", "1")?;
            tx.commit()?;
            return Ok(Attempt::Committed(stats, fx));
        }
        Ok(Attempt::Held(stats, rows_before, fx))
    }

    fn merge_in(
        &self,
        tx: &Transaction<'_>,
        reads: &[FileRead],
        plan: &ScopePlan,
        report: &mut ImportReport,
    ) -> Result<(CaptureStats, (usize, Effects))> {
        let mut ctx = Ctx::new(tx, &self.device)?;
        capture(&mut ctx)?;
        let stats = ctx.stats;
        let rows_before = count_rows(tx)?;
        db::set_muted(tx, true)?;
        let admitted: Option<Admitted> = match &self.gate {
            Some(gate) => Some(gate.admit(tx, &self.root)?),
            None => None,
        };
        if plan.all {
            scope_db::forget_removed(tx, None)?;
        } else {
            scope_db::forget_removed(tx, Some(&plan.grown))?;
        }
        let mut changed: BTreeSet<(Kind, String)> = BTreeSet::new();
        let (mut seen, mut changed_regs) = (0, 0);
        for (device, file, read) in reads {
            if plan.choosing && !plan.sources.contains_key(device) {
                // Showed up after the plan: read next time, from the start.
                continue;
            }
            let filter = plan.filter(device);
            for r in &read.registers {
                // A share's records go by keys of the host's here.
                let r = match &self.gate {
                    Some(gate) => Cow::Owned(gate.localise(r)),
                    None => Cow::Borrowed(r),
                };
                let r = r.as_ref();
                let refused = admitted.as_ref().is_some_and(|a| !a.allows(r));
                let kept = plan.sources.get(device).is_some_and(|s| s.keeps(r));
                if refused || kept || !filter.admits(r.kind, &r.key) {
                    continue;
                }
                seen += 1;
                ctx.hlc.observe(&r.clock);
                if merge_one(&mut ctx, r)? {
                    changed_regs += 1;
                    changed.insert((r.kind, r.key.clone()));
                }
            }
            tx.execute(
                "INSERT OR REPLACE INTO sync_files (device, file, epoch, offset) VALUES (?1, ?2, ?3, ?4)",
                params![device, file, read.epoch, read.offset as i64],
            )?;
        }
        let mut fx = Effects::default();
        scope_db::remove_lists(tx, &plan.remove, &mut fx)?;
        for (device, source) in &plan.sources {
            if let Some(collections) = &source.collections {
                scope_db::store_collections(tx, device, collections)?;
            }
            scope_db::set_seen(tx, device, &source.filter)?;
        }
        // A device that is gone, or has nothing chosen, keeps no collections
        // (a share says nothing about the own devices').
        if self.gate.is_none() {
            let keep = plan.known();
            scope_db::forget_collections_except(tx, &keep)?;
        }
        let projected = project_all(tx, &changed, plan, self.gate.is_some())?;
        fx.tracks_added += projected.tracks_added;
        fx.tracks_removed += projected.tracks_removed;
        fx.nodes_removed += projected.nodes_removed;
        fx.entries_removed += projected.entries_removed;
        fx.plays_removed += projected.plays_removed;
        self.let_go(tx, plan, &mut fx)?;
        // After the projection: the rows carry their new identities.
        if changed.iter().any(|(kind, _)| *kind == Kind::Track) {
            compact::prune_moved(tx)?;
        }
        if let (Some(gate), Some(admitted)) = (&self.gate, &admitted) {
            report.shares_changed = gate.settle(tx, admitted)?;
        }
        ctx.finish()?;
        db::set_muted(tx, false)?;
        report.registers_seen = seen;
        report.registers_changed = changed_regs;
        Ok((stats, (rows_before, fx)))
    }

    /// The stand-ins (rows without audio here) of the own devices' tracks
    /// that are no longer shared leave the library; a track with its audio
    /// here always stays.
    fn let_go(&self, tx: &Transaction<'_>, plan: &ScopePlan, fx: &mut Effects) -> Result<()> {
        let Some(takes) = self.takes.as_ref().filter(|_| self.gate.is_none()) else {
            return Ok(());
        };
        let agreed = scope_file::agreed(&self.root, &self.device, takes);
        if let Some(covered) = plan.covered(&agreed) {
            let devices: BTreeSet<String> = plan.sources.keys().cloned().collect();
            fx.tracks_removed +=
                crate::arrived::forget_uncovered(tx, &self.device, &devices, &covered)?;
        }
        Ok(())
    }

    /// Works out what this device's choices change. A choice that grew
    /// makes that device's files read again from the start (their lines
    /// left out before are wanted now).
    fn scope_plan(&self, conn: &Connection) -> Result<ScopePlan> {
        let mut plan = ScopePlan {
            choosing: self.takes.is_some(),
            ..ScopePlan::default()
        };
        let removed = scope_db::removed(conn)?;
        let all = scope_file::sources(&self.root, self.takes.as_ref(), &self.device);
        for source in all {
            if source.held {
                if source.problem.is_some() {
                    plan.waiting.insert(source.device.clone());
                }
                plan.held.insert(source.device);
                continue;
            }
            let before = scope_db::seen(conn, &source.device)?.unwrap_or(Filter::Whole);
            if before != source.filter {
                plan.changed = true;
            }
            match source.filter.grown_from(&before) {
                Some(None) => plan.all = true,
                Some(Some(keys)) => plan.grown.extend(keys),
                None => {}
            }
            if source.filter.grown_from(&before).is_some() {
                conn.execute("DELETE FROM sync_files WHERE device = ?1", [&source.device])?;
            }
            if let Some(collections) = &source.collections {
                let text = serde_json::to_string(collections).unwrap_or_default();
                let key = format!("scope_collections:{}", source.device);
                if db::meta(conn, &key)?.as_deref().unwrap_or("{}") != text.as_str() {
                    plan.changed = true;
                }
            }
            for key in &source.remove {
                if !source.filter.admits(Kind::Node, key)
                    && !removed.contains(key)
                    && has_list(conn, key)?
                {
                    plan.remove.insert(key.clone());
                    plan.changed = true;
                }
            }
            plan.sources.insert(source.device.clone(), source);
        }
        let keep = plan.known();
        if !scope_db::stale_collection_sources(conn, &keep)?.is_empty() {
            plan.changed = true;
        }
        if !plan.grown.is_empty() || plan.all {
            plan.changed = true;
        }
        Ok(plan)
    }

    fn read_files(
        &self,
        conn: &Connection,
        held: &BTreeSet<String>,
        cancel: &CancelToken,
    ) -> Result<(Vec<FileRead>, Vec<ImportIssue>)> {
        let mut reads = Vec::new();
        let mut issues = Vec::new();
        for (device, file, path) in shard::other_devices_files(&self.root, &self.device)? {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if held.contains(&device) {
                continue;
            }
            let known: Option<(String, i64)> = conn
                .query_row(
                    "SELECT epoch, offset FROM sync_files WHERE device = ?1 AND file = ?2",
                    params![device, file],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let (epoch, offset) = known.unwrap_or_default();
            let offset = u64::try_from(offset).unwrap_or(0);
            if known_complete(&path, offset) {
                continue;
            }
            match shard::read(&path, &epoch, offset) {
                Ok(read)
                    if read.registers.is_empty()
                        && read.offset == offset
                        && read.epoch == epoch => {}
                Ok(read) => reads.push((device, file, read)),
                Err(skip) => issues.push(ImportIssue { device, file, skip }),
            }
        }
        Ok((reads, issues))
    }

    fn backup(&self, conn: &Connection, opts: &ImportOptions) -> Result<PathBuf> {
        let dir = opts.backup_dir.as_deref().ok_or_else(|| {
            Error::Invalid(
                "a backup is needed before this import, and no backup folder is set".into(),
            )
        })?;
        write_backup(conn, dir, &self.device, &opts.device_name)
    }
}

/// Whether the list `key` has a row here.
fn has_list(conn: &Connection, key: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id WHERE k.key = ?1)",
        [key],
        |r| r.get(0),
    )?)
}

/// A file whose size is the offset already read has nothing new.
fn known_complete(path: &Path, offset: u64) -> bool {
    offset > 0 && std::fs::metadata(path).is_ok_and(|m| m.len() == offset)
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
                serde_json::from_str::<Value>(&v).ok()?,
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

/// Projects every changed record and every list a scope holds again, then
/// retries what waited for a track. Lists removed here at another device's
/// request stay away.
fn project_all(
    tx: &Transaction<'_>,
    changed: &BTreeSet<(Kind, String)>,
    plan: &ScopePlan,
    share: bool,
) -> Result<Effects> {
    let mut fx = Effects::default();
    let mut by_kind: BTreeMap<Kind, BTreeSet<String>> = BTreeMap::new();
    for (kind, key) in changed {
        by_kind.entry(*kind).or_default().insert(key.clone());
    }
    let empty = BTreeSet::new();
    for uid in by_kind.get(&Kind::Track).unwrap_or(&empty) {
        project_track(tx, uid, &mut fx)?;
    }
    let held = scope_db::removed(tx)?;
    let forced = plan.all || !plan.grown.is_empty() || share;
    if by_kind.contains_key(&Kind::Node) || by_kind.contains_key(&Kind::Entry) || forced {
        project_nodes(tx, &held, &mut fx)?;
    }
    let mut lists: BTreeSet<String> = by_kind.get(&Kind::Node).cloned().unwrap_or_default();
    lists.extend(plan.grown.iter().cloned());
    if plan.all {
        lists.extend(
            crate::db::load_prefix(tx, Kind::Node, "")?
                .into_iter()
                .map(|(k, _)| k),
        );
    }
    lists.extend(
        by_kind
            .get(&Kind::Entry)
            .unwrap_or(&empty)
            .iter()
            .filter_map(|k| k.split('/').next().map(str::to_owned)),
    );
    let mut sessions: BTreeSet<String> = by_kind.get(&Kind::Session).cloned().unwrap_or_default();
    sessions.extend(
        by_kind
            .get(&Kind::Play)
            .unwrap_or(&empty)
            .iter()
            .filter_map(|k| k.split('\u{1f}').next().map(str::to_owned)),
    );
    if by_kind.contains_key(&Kind::Track) {
        for (kind, key) in pending(tx)? {
            if kind == "entries" {
                lists.insert(key);
            } else {
                sessions.insert(key);
            }
        }
    }
    for node in lists.iter().filter(|k| !held.contains(*k)) {
        project_entries(tx, node, &mut fx)?;
    }
    for name in &sessions {
        project_session(tx, name, &mut fx)?;
    }
    Ok(fx)
}

pub(crate) fn count_rows(conn: &Connection) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM tracks) + (SELECT COUNT(*) FROM nodes) \
         + (SELECT COUNT(*) FROM playlist_entries) + (SELECT COUNT(*) FROM history_entries)",
        [],
        |r| r.get(0),
    )?;
    Ok(usize::try_from(n).unwrap_or(0))
}

/// Writes a copy of the library into `dir` (a backup archive) and gives its
/// path.
pub fn write_backup(
    conn: &Connection,
    dir: &Path,
    device: &str,
    device_name: &str,
) -> Result<PathBuf> {
    let bytes = conn.serialize(rusqlite::MAIN_DB)?;
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let (now, millis) = (since.as_secs(), since.as_millis());
    let today = fades_library::clock::LocalTime::from_unix(now);
    let day = Day::new(today.year, today.month, today.day)
        .ok_or_else(|| Error::Invalid("no date".into()))?;
    let label = format!(
        "{} before-sync-{}",
        device_label(device_name, device),
        millis % 86_400_000
    );
    let mut builder = BackupBuilder::create(dir, &label, day)?;
    builder.add_bytes("library/library.sqlite", &bytes)?;
    let counts: BTreeMap<String, u64> = [("tracks", "tracks"), ("playlists", "nodes")]
        .into_iter()
        .filter_map(|(name, table)| {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .ok()?;
            Some((name.to_owned(), u64::try_from(n).unwrap_or(0)))
        })
        .collect();
    let listed = builder.finish(Meta {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        device_id: device.to_owned(),
        device_name: device_name.to_owned(),
        created_unix: now,
        waveforms: true,
        counts,
    })?;
    Ok(listed.path)
}
