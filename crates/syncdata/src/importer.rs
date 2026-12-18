//! Import: other devices' record files merged into the library, in steps
//! that each leave it whole (`import_steps`), so the app can write in
//! between.
//!
//! The merge is idempotent (a file read twice changes nothing), commutative
//! (files in any order give the same library) and resumable: how far each
//! file was read is stored with the last step, and an import that was
//! stopped before it reads them again and goes on with what is left.
//! Safety: before the first import on a device, and before any import that
//! would remove more than 5 % of the rows or more than 200 rows, a copy of
//! the library is written to the backup folder; the large removal also needs
//! the caller's confirmation ([`ImportOptions::confirmed`]), and without it
//! nothing is applied: an import that may remove that much is tried on a
//! copy first (`rehearsal`). An import never touches audio files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fades_bep::CancelToken;
use fades_bep::pace::Pacer;
use fades_library::Library;
use fades_library::backup::{BackupBuilder, Day, KEEPS_BACKUPS, Meta, device_label};
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::arrived::{Shared, forget_uncovered, uncovered};
use crate::capture::{CaptureStats, capture_in_turns};
use crate::compact;
use crate::db;
use crate::error::{Error, Result};
use crate::import_steps::{Step, Waiting, has_list, may_remove, moved_to};
use crate::place_db;
use crate::project::Effects;
use crate::project_lists::pending;
use crate::record::{Kind, Register};
use crate::rehearsal::Rehearsal;
use crate::scope_db;
use crate::scope_file::{self, Filter, Local, SourceScope, Takes};
use crate::shard::{self, Read, Skip};
use crate::share_in::{Admitted, Gate};
use crate::turns::Turns;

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
    /// Where files sit on the other devices changed: what a smart list's
    /// file path rule matches may have.
    pub places_changed: bool,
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

    /// Whether the records of `device` are read: a device that showed up
    /// after the plan is read next time, from the start.
    fn reads(&self, device: &str) -> bool {
        !self.choosing || self.sources.contains_key(device)
    }

    /// Whether the list `key` comes back, were it removed here before.
    fn brings_back(&self, key: &str) -> bool {
        (self.all || self.grown.contains(key)) && !self.remove.contains(key)
    }

    fn filter(&self, device: &str) -> Filter {
        match self.sources.get(device) {
            Some(s) => s.filter.clone(),
            None if self.choosing => Filter::nothing(),
            None => Filter::Whole,
        }
    }
}

/// The removals of an import so far, held against what needs a yes.
#[derive(Debug, Clone, Copy)]
struct Guard {
    /// The rows the library had.
    rows: usize,
    /// A large removal was confirmed, or tried and found not to be one.
    settled: bool,
}

/// What an import has done so far.
#[derive(Debug, Default)]
struct Done {
    capture: CaptureStats,
    fx: Effects,
    seen: usize,
    changed: usize,
    tracks_changed: bool,
    shares_changed: bool,
    /// It stopped before a step that would have made the removals large.
    held: bool,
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
    turns: Turns,
}

impl Importer {
    pub fn new(device: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            device: device.into(),
            root: root.into(),
            takes: None,
            gate: None,
            copies: KEEPS_BACKUPS,
            turns: Turns::default(),
        }
    }

    /// While a step holds the library, the thread goes at the speed `pacer`
    /// gives it then.
    #[must_use]
    pub fn with_pacer(mut self, pacer: Option<Pacer>) -> Self {
        self.turns.set_pacer(pacer);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_turns(mut self, turns: Turns) -> Self {
        self.turns = turns;
        self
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
        // A share's places only say where its files go.
        if self.gate.is_none() {
            report.places_changed =
                place_db::follow(conn, &self.root, plan.sources.keys(), &plan.known())?;
        }
        let first = db::meta(conn, "imported_once")?.is_none();
        if reads.is_empty() && !plan.changed {
            return Ok(ImportOutcome::Applied(report));
        }
        // First, so that what is removed is told from what the person did.
        let captured = capture_in_turns(conn, &self.device, &self.turns, cancel)?;
        let records = records(&reads, &plan);
        let rows = count_rows(conn)?;
        let may_be_big = big_removal(self.may_remove(conn, &records, &plan)?, rows);
        if may_be_big && !opts.confirmed {
            let fx = self.rehearse(conn, &reads, &records, &plan, cancel)?;
            if big_removal(fx.removed(), rows) {
                return Ok(needs_confirm(rows, fx));
            }
        }
        if self.copies && (first || may_be_big && opts.confirmed) {
            report.backup = Some(self.backup(conn, opts)?);
        }
        let guard = Guard {
            rows,
            settled: opts.confirmed || may_be_big,
        };
        let mut done = self.apply(conn, &reads, &records, &plan, guard, cancel)?;
        if done.held {
            return Ok(needs_confirm(rows, done.fx));
        }
        done.capture.add(captured);
        report.registers_seen = done.seen;
        report.registers_changed = done.changed;
        report.shares_changed = done.shares_changed;
        report.effects = done.fx;
        report.capture = done.capture;
        Ok(ImportOutcome::Applied(report))
    }

    /// The most rows this import can take out of the library.
    fn may_remove(
        &self,
        conn: &Connection,
        records: &[Record<'_>],
        plan: &ScopePlan,
    ) -> Result<usize> {
        let mut rows = scope_db::rows_of(conn, &plan.remove)?;
        for (_, r) in records {
            rows += usize::from(may_remove(conn, r)?);
        }
        Ok(rows + self.let_go(conn, plan)?.map_or(0, |gone| gone.tracks.len()))
    }

    /// What the import would do, tried on a copy of the library.
    fn rehearse(
        &self,
        conn: &Connection,
        reads: &[FileRead],
        records: &[Record<'_>],
        plan: &ScopePlan,
        cancel: &CancelToken,
    ) -> Result<Effects> {
        let mut copy = Rehearsal::of(conn)?;
        let alone = Self {
            turns: Turns::alone(),
            ..self.clone()
        };
        let guard = Guard {
            rows: 0,
            settled: true,
        };
        let done = alone.apply(&mut copy.conn, reads, records, plan, guard, cancel)?;
        Ok(done.fx)
    }

    /// Merges `records` and follows `plan`, step by step.
    fn apply(
        &self,
        conn: &mut Connection,
        reads: &[FileRead],
        records: &[Record<'_>],
        plan: &ScopePlan,
        guard: Guard,
        cancel: &CancelToken,
    ) -> Result<Done> {
        let mut steps = Steps {
            device: &self.device,
            turns: &self.turns,
            guard,
            cancel,
            held: None,
            done: Done::default(),
        };
        let admitted = self.prepare(conn, plan, &mut steps)?;
        let waiting = Waiting::read(conn)?;
        let units = records.chunk_by(|(a, _), (b, _)| a.unit() == b.unit());
        let now = crate::share_check::now_ms();
        steps.run(conn, units, |step, done, unit| {
            let mine = |r: &Register| {
                admitted
                    .as_ref()
                    .is_none_or(|a| a.allows(r) && crate::share_check::host_record(r, now))
            };
            // A share's records go by keys of the host's here.
            let localised: Option<Vec<Register>> = self
                .gate
                .as_ref()
                .map(|gate| unit.iter().map(|(_, r)| gate.localise(r)).collect());
            let unit: Vec<&Register> = match &localised {
                Some(own) => own.iter().filter(|r| mine(r)).collect(),
                None => unit.iter().map(|(_, r)| *r).collect(),
            };
            let changed = step.merge(&unit, &waiting)?;
            done.seen += unit.len();
            done.changed += changed;
            done.tracks_changed |= changed > 0 && unit.iter().any(|r| r.kind == Kind::Track);
            Ok(())
        })?;
        let again = looked_at_again(conn, plan)?;
        steps.run(conn, again.into_iter(), |step, _, (kind, key)| {
            if kind == Kind::Node && plan.brings_back(&key) {
                scope_db::forget_removed(step.tx(), &key)?;
            }
            step.again(kind, &key)
        })?;
        if let Some(gone) = self.let_go(conn, plan)? {
            let shared = gone.shared(&self.device);
            steps.run(conn, gone.tracks.iter(), |step, _, id| {
                let went = forget_uncovered(step.tx(), &shared, *id)?;
                step.fx.tracks_removed += usize::from(went);
                Ok(())
            })?;
        }
        steps.run(conn, std::iter::once(()), |step, done, ()| {
            self.finish(step, done, reads, plan, admitted.as_ref())
        })?;
        Ok(steps.done)
    }

    /// What comes before the records: the lists to remove here go, and what
    /// a share may bring is worked out and noted down.
    fn prepare(
        &self,
        conn: &mut Connection,
        plan: &ScopePlan,
        steps: &mut Steps<'_>,
    ) -> Result<Option<Admitted>> {
        if self.gate.is_none() && plan.remove.is_empty() {
            return Ok(None);
        }
        let mut cut = self.gate.as_ref().map(|gate| gate.cut(&self.root));
        let mut admitted = None;
        steps.run(conn, std::iter::once(()), |step, _, ()| {
            scope_db::remove_lists(step.tx(), &plan.remove, &mut step.fx)?;
            if let (Some(gate), Some(cut)) = (&self.gate, cut.take()) {
                admitted = Some(gate.admit(step.tx(), &self.root, cut)?);
            }
            Ok(())
        })?;
        Ok(admitted)
    }

    /// The last step: how far each file was read, and what is kept of the
    /// choices, once everything they bring is in.
    fn finish(
        &self,
        step: &mut Step<'_>,
        done: &mut Done,
        reads: &[FileRead],
        plan: &ScopePlan,
        admitted: Option<&Admitted>,
    ) -> Result<()> {
        let tx = step.tx();
        for (device, file, read) in reads.iter().filter(|(d, _, _)| plan.reads(d)) {
            tx.execute(
                "INSERT OR REPLACE INTO sync_files (device, file, epoch, offset) VALUES (?1, ?2, ?3, ?4)",
                params![device, file, read.epoch, read.offset as i64],
            )?;
        }
        for (device, source) in &plan.sources {
            if let Some(collections) = &source.collections {
                scope_db::store_collections(tx, device, collections)?;
            }
            scope_db::set_seen(tx, device, &source.filter)?;
        }
        // A device that is gone, or has nothing chosen, keeps no collections
        // (a share says nothing about the own devices').
        if self.gate.is_none() {
            scope_db::forget_collections_except(tx, &plan.known())?;
        }
        if let (Some(gate), Some(admitted)) = (&self.gate, admitted) {
            step.all_nodes();
            step.project()?;
            done.shares_changed = gate.settle(tx, admitted)?;
        }
        // After the projection: the rows carry their new identities.
        if done.tracks_changed {
            compact::prune_moved(tx)?;
        }
        db::set_meta(tx, "imported_once", "1")
    }

    /// The stand-ins (rows without audio here) of the own devices' tracks
    /// that are no longer shared, which leave the library; a track with its
    /// audio here always stays.
    fn let_go(&self, conn: &Connection, plan: &ScopePlan) -> Result<Option<LetGo>> {
        let Some(takes) = self.takes.as_ref().filter(|_| self.gate.is_none()) else {
            return Ok(None);
        };
        let agreed = scope_file::agreed(&self.root, &self.device, takes);
        let Some(covered) = plan.covered(&agreed) else {
            return Ok(None);
        };
        let mut gone = LetGo {
            devices: plan.sources.keys().cloned().collect(),
            covered,
            tracks: Vec::new(),
        };
        gone.tracks = uncovered(conn, &gone.shared(&self.device), None)?;
        Ok(Some(gone))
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

/// A file whose size is the offset already read has nothing new.
fn known_complete(path: &Path, offset: u64) -> bool {
    offset > 0 && std::fs::metadata(path).is_ok_and(|m| m.len() == offset)
}

fn needs_confirm(rows_before: usize, fx: Effects) -> ImportOutcome {
    ImportOutcome::NeedsConfirm(ImportPlan {
        rows_before,
        would_remove: fx,
        reason: format!(
            "{} rows would be removed out of {rows_before}",
            fx.removed()
        ),
        friend: None,
    })
}

/// The stand-ins that are no longer shared, and what that goes by.
struct LetGo {
    devices: BTreeSet<String>,
    covered: BTreeSet<String>,
    tracks: Vec<i64>,
}

impl LetGo {
    fn shared<'a>(&'a self, own: &'a str) -> Shared<'a> {
        Shared {
            own,
            devices: &self.devices,
            covered: &self.covered,
        }
    }
}

/// Where a register comes in the order an import takes them: tracks before
/// the lists that name them, and all of one record together. The identity a
/// track had before comes right before the one it has now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place<'r> {
    kind: Kind,
    /// The record, or the identity its track moved to.
    unit: &'r str,
    moved: std::cmp::Reverse<bool>,
    key: &'r str,
}

impl Place<'_> {
    /// What one step takes whole: a step never ends between a track's two
    /// identities, nor with some of the lists in. A list whose folder is
    /// still to come stands at the top level, and a capture before the next
    /// step would take that for the person's doing.
    fn unit(&self) -> (Kind, &str) {
        let one = if self.kind == Kind::Node {
            ""
        } else {
            self.unit
        };
        (self.kind, one)
    }
}

type Record<'r> = (Place<'r>, &'r Register);

/// The registers `plan` takes of what was read, in the order they come in.
fn records<'r>(reads: &'r [FileRead], plan: &ScopePlan) -> Vec<Record<'r>> {
    let mut taken: Vec<&Register> = Vec::new();
    for (device, _, read) in reads.iter().filter(|(d, _, _)| plan.reads(d)) {
        let filter = plan.filter(device);
        let source = plan.sources.get(device);
        taken.extend(
            read.registers
                .iter()
                .filter(|r| !source.is_some_and(|s| s.keeps(r)) && filter.admits(r.kind, &r.key)),
        );
    }
    let moves: BTreeMap<&str, &str> = taken
        .iter()
        .filter_map(|r| Some((r.key.as_str(), moved_to(r)?)))
        .collect();
    let mut out: Vec<Record<'r>> = taken
        .into_iter()
        .map(|r| {
            let key = r.key.as_str();
            let to = moves.get(key).filter(|_| r.kind == Kind::Track);
            let place = Place {
                kind: r.kind,
                unit: to.copied().unwrap_or(key),
                moved: std::cmp::Reverse(to.is_some()),
                key,
            };
            (place, r)
        })
        .collect();
    out.sort_by_key(|(place, _)| *place);
    out
}

/// The lists and sessions to bring in line though no record of theirs
/// changed: those a scope holds again, and those still waiting for a track.
fn looked_at_again(conn: &Connection, plan: &ScopePlan) -> Result<BTreeSet<(Kind, String)>> {
    let mut out: BTreeSet<(Kind, String)> = plan
        .grown
        .iter()
        .map(|key| (Kind::Node, key.clone()))
        .collect();
    if plan.all {
        let known = db::load_prefix(conn, Kind::Node, "")?;
        let keys = known.into_iter().map(|(key, _)| key);
        out.extend(
            keys.chain(scope_db::removed(conn)?)
                .filter(|key| !plan.remove.contains(key))
                .map(|key| (Kind::Node, key)),
        );
    }
    for (kind, key) in pending(conn)? {
        let kind = if kind == "entries" {
            Kind::Node
        } else {
            Kind::Session
        };
        out.insert((kind, key));
    }
    Ok(out)
}

impl Guard {
    fn asks(&self, fx: &Effects) -> bool {
        !self.settled && big_removal(fx.removed(), self.rows)
    }
}

/// Runs the steps of one import.
struct Steps<'i> {
    device: &'i str,
    turns: &'i Turns,
    guard: Guard,
    cancel: &'i CancelToken,
    /// How long the library was held since the last pause, once it was.
    held: Option<Duration>,
    done: Done,
}

impl Steps<'_> {
    /// Takes in `items`, as many to a step as it has time for.
    fn run<T>(
        &mut self,
        conn: &mut Connection,
        items: impl Iterator<Item = T>,
        mut each: impl FnMut(&mut Step<'_>, &mut Done, T) -> Result<()>,
    ) -> Result<()> {
        let mut items = items.peekable();
        while !self.done.held && items.peek().is_some() {
            if let Some(held) = &mut self.held {
                self.turns.next(held, self.cancel)?;
            }
            let hurry = self.turns.hurry();
            let tx = conn.transaction()?;
            let mut step = Step::begin(&tx, self.device, self.turns.room())?;
            while items.peek().is_some() && step.take() {
                if let Some(item) = items.next() {
                    each(&mut step, &mut self.done, item)?;
                }
            }
            let (stats, fx, room) = step.end()?;
            self.done.capture.add(stats);
            self.done.fx.add(fx);
            if self.guard.asks(&self.done.fx) {
                // Not committed: this step takes nothing away.
                self.done.held = true;
                return Ok(());
            }
            tx.commit()?;
            drop(hurry);
            *self.held.get_or_insert_default() += room.lasted();
        }
        Ok(())
    }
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
