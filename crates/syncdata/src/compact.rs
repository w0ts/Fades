//! Keeps the library file small.
//!
//! - The former identities of a track (`moved_to` tombstones) lose their old
//!   field registers ([`prune_moved`], also run by every export and import
//!   that touched tracks). The tombstone stays, and so does every register
//!   newer than it.
//! - [`run`] brings an existing library up to date: it empties the stored
//!   transients (they are worked out when needed now; the table stays, for
//!   earlier versions), turns `sync_state` into a table with row ids and
//!   hands the freed space back to the disk.
//!
//! [`run`] is made for a thread of its own beside the open app. Each step is
//! one transaction (or `VACUUM`, which is one too), so a run that is stopped
//! or killed leaves the library whole, and the next run takes up what is
//! left. [`Stop`] ends it at once, and so does any connection told to
//! [`ask_to_yield`] when it finds the library locked.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fades_library::Library;
use rusqlite::{Connection, InterruptHandle, OptionalExtension as _, TransactionBehavior, params};
use serde_json::Value;

use crate::clock::Clock;
use crate::db;
use crate::error::{Error, Result};
use crate::record::{EXISTS, Kind, is_alive};
use crate::track_map;

/// Free space in the file worth a `VACUUM`: at least this much...
const VACUUM_BYTES: u64 = 16 << 20;
/// ...and at least this share of the file (one part in ten).
const VACUUM_SHARE: u64 = 10;
/// Disk kept free beyond what the run itself writes.
const DISK_MARGIN: u64 = 128 << 20;
/// How long the run waits for another writer before it gives up for now.
const OWN_WAIT: Duration = Duration::from_millis(500);
/// How long a connection that asks the run to yield waits in all (the
/// library's usual patience with another writer).
const PATIENCE: Duration = Duration::from_secs(30);
const YIELD_NAP: Duration = Duration::from_millis(2);

// ---------------------------------------------------------------- former ids

/// Whether a register of a former identity can go: older than the move, and,
/// when this device wrote it, in its record files already (what was never
/// sent is still sent).
fn droppable(
    (clock, author, seq): (&Clock, &str, i64),
    moved_at: &Clock,
    own: &str,
    exported: i64,
) -> bool {
    clock < moved_at && (author != own || seq <= exported)
}

/// Where a tombstone says the track went.
fn moved_to(value: &Value) -> Option<&str> {
    if is_alive(value) {
        return None;
    }
    value.get("moved_to").and_then(Value::as_str)
}

/// Tests compare what happens with and without the dropping.
#[cfg(test)]
pub(crate) mod keep_all {
    use std::cell::Cell;

    thread_local!(pub(crate) static ON: Cell<bool> = const { Cell::new(false) });
}

fn has_table(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |r| r.get(0),
    )?)
}

/// The identities that entries of lists someone else shared still name: what
/// goes back to a host reads their records, so they stay.
fn named_in_shared_lists(conn: &Connection) -> Result<BTreeSet<String>> {
    if !has_table(conn, "sync_share_in")? {
        return Ok(BTreeSet::new());
    }
    let mut stmt = conn.prepare(
        "SELECT key FROM sync_state WHERE kind = 'entry' \
         AND substr(key, 1, instr(key, '/') - 1) IN (SELECT key FROM sync_share_in)",
    )?;
    let mut out = BTreeSet::new();
    for key in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let key = key?;
        let uid = key.split('/').nth(1).and_then(|t| t.strip_prefix("u:"));
        out.extend(uid.map(str::to_owned));
    }
    Ok(out)
}

/// The former identities: (old, when it moved, where to).
fn moves(conn: &Connection) -> Result<Vec<(String, Clock, String)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT key, clock, value FROM sync_state WHERE kind = ?1 AND grp = ?2 \
         AND instr(value, 'moved_to') > 0",
    )?;
    let rows = stmt.query_map(params![Kind::Track.as_str(), EXISTS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (key, clock, value) = row?;
        let (Some(clock), Ok(value)) = (Clock::parse(&clock), serde_json::from_str(&value)) else {
            continue;
        };
        if let Some(to) = moved_to(&value) {
            out.push((key, clock, to.to_owned()));
        }
    }
    Ok(out)
}

/// The field groups of `uid` that can go.
fn old_groups(
    conn: &Connection,
    uid: &str,
    moved_at: &Clock,
    own: &str,
    exported: i64,
) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT grp, clock, author, seq FROM sync_state \
         WHERE kind = ?1 AND key = ?2 AND grp <> ?3",
    )?;
    let rows = stmt.query_map(params![Kind::Track.as_str(), uid, EXISTS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (group, clock, author, seq) = row?;
        if Clock::parse(&clock)
            .is_some_and(|c| droppable((&c, &author, seq), moved_at, own, exported))
        {
            out.push(group);
        }
    }
    Ok(out)
}

/// Drops the old field registers of identities that moved to a track that is
/// here, and that no row carries any more. Gives how many went. A library
/// that never exported keeps everything.
pub fn prune_moved(conn: &Connection) -> Result<usize> {
    #[cfg(test)]
    if keep_all::ON.get() {
        return Ok(0);
    }
    if !has_table(conn, "sync_state")? {
        return Ok(0);
    }
    let Some(own) = db::meta(conn, "device")? else {
        return Ok(0);
    };
    let exported = db::meta(conn, "exported_seq")?
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let moves = moves(conn)?;
    if moves.is_empty() {
        return Ok(0);
    }
    let shared = named_in_shared_lists(conn)?;
    let mut dropped = 0;
    for (old, moved_at, to) in moves {
        let carried: bool = conn
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM tracks WHERE uid = ?1)")?
            .query_row([&old], |r| r.get(0))?;
        if carried || shared.contains(&old) || track_map::find(conn, &to)?.is_none() {
            continue;
        }
        for group in old_groups(conn, &old, &moved_at, &own, exported)? {
            dropped += conn
                .prepare_cached("DELETE FROM sync_state WHERE kind = ?1 AND key = ?2 AND grp = ?3")?
                .execute(params![Kind::Track.as_str(), old, group])?;
        }
    }
    Ok(dropped)
}

// --------------------------------------------------------------- the one run

/// Ends a running [`run`], from any thread.
#[derive(Default)]
pub struct Stop {
    asked: AtomicBool,
    running: Mutex<Option<InterruptHandle>>,
}

impl std::fmt::Debug for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stop")
            .field("asked", &self.asked())
            .finish_non_exhaustive()
    }
}

impl Stop {
    pub fn stop(&self) {
        self.asked.store(true, Ordering::SeqCst);
        if let Some(handle) = lock(&self.running).as_ref() {
            handle.interrupt();
        }
    }

    pub fn asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<()> {
        if self.asked() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The run in progress, for the connections that ask it to yield.
static CURRENT: Mutex<Option<Arc<Stop>>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn pretend_running(stop: Option<Arc<Stop>>) {
    *lock(&CURRENT) = stop;
}

fn yield_for_me(tries: i32) -> bool {
    if let Some(stop) = lock(&CURRENT).as_ref() {
        stop.stop();
    }
    std::thread::sleep(YIELD_NAP);
    YIELD_NAP * u32::try_from(tries).unwrap_or(u32::MAX) < PATIENCE
}

/// While a run is on: `lib`, finding the library locked, stops the run
/// instead of waiting for it to finish. [`stop_asking`] ends this.
pub fn ask_to_yield(lib: &mut Library) -> Result<()> {
    Ok(lib.sync_connection().busy_handler(Some(yield_for_me))?)
}

pub fn stop_asking(lib: &mut Library) -> Result<()> {
    Ok(fades_library::wait_for_writers(lib.sync_connection())?)
}

/// What a run did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    pub transients: usize,
    pub old_registers: usize,
    pub converted: bool,
    pub vacuumed: bool,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Everything is done (possibly there was nothing to do).
    Done(Report),
    /// The disk has too little free space; nothing was changed.
    NoRoom {
        needed: u64,
    },
    /// Stopped, or another writer was at work: try again later.
    Stopped,
    Failed(String),
}

/// The disk a run may need: the rewritten tables or file twice over (the
/// copy `VACUUM` builds and its journal), and a margin.
fn needed_disk(file_bytes: u64) -> u64 {
    file_bytes.saturating_mul(2).saturating_add(DISK_MARGIN)
}

fn worth_vacuum(free: u64, total: u64) -> bool {
    free >= VACUUM_BYTES && free.saturating_mul(VACUUM_SHARE) >= total
}

fn pragma(conn: &Connection, name: &str) -> Result<u64> {
    let n: i64 = conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))?;
    Ok(u64::try_from(n).unwrap_or(0))
}

fn holds_transients(conn: &Connection) -> Result<bool> {
    Ok(has_table(conn, "transients")?
        && conn.query_row("SELECT EXISTS (SELECT 1 FROM transients)", [], |r| r.get(0))?)
}

fn without_rowid(conn: &Connection) -> Result<bool> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'sync_state'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(sql.is_some_and(|s| s.to_ascii_uppercase().contains("WITHOUT ROWID")))
}

/// Whether anything of [`run`] is left to do (former identities aside: those
/// are dropped as they appear).
fn pending(conn: &Connection) -> Result<bool> {
    let free = pragma(conn, "freelist_count")? * pragma(conn, "page_size")?;
    let total = pragma(conn, "page_count")? * pragma(conn, "page_size")?;
    Ok(holds_transients(conn)? || without_rowid(conn)? || worth_vacuum(free, total))
}

/// `sync_state` copied into a table with row ids, in one transaction.
fn convert(conn: &mut Connection, stop: &Stop) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(&format!(
        "CREATE TABLE sync_state_rows ({columns});
         INSERT INTO sync_state_rows (kind, key, grp, clock, value, author, seq)
             SELECT kind, key, grp, clock, value, author, seq FROM sync_state
             ORDER BY kind, key, grp;
         DROP TABLE sync_state;
         ALTER TABLE sync_state_rows RENAME TO sync_state;
         {index}",
        columns = db::STATE_COLUMNS,
        index = db::STATE_INDEX,
    ))?;
    stop.check()?;
    tx.commit()?;
    Ok(())
}

fn steps(conn: &mut Connection, stop: &Stop) -> Result<Report> {
    let mut report = Report::default();
    stop.check()?;
    if holds_transients(conn)? {
        report.transients = conn.execute("DELETE FROM transients", [])?;
    }
    stop.check()?;
    {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        report.old_registers = prune_moved(&tx)?;
        tx.commit()?;
    }
    stop.check()?;
    if without_rowid(conn)? {
        convert(conn, stop)?;
        report.converted = true;
    }
    stop.check()?;
    let page = pragma(conn, "page_size")?;
    let free = pragma(conn, "freelist_count")? * page;
    if worth_vacuum(free, pragma(conn, "page_count")? * page) {
        conn.execute_batch("VACUUM")?;
        report.vacuumed = true;
        // The file shrinks when the journal is folded back into it. With a
        // reader about, that happens later by itself.
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    Ok(report)
}

fn attempt(path: &Path, stop: &Arc<Stop>, free: fn(&Path) -> Option<u64>) -> Result<Outcome> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(OWN_WAIT)?;
    if !pending(&conn)? {
        return Ok(Outcome::Done(Report::default()));
    }
    let needed = needed_disk(std::fs::metadata(path).map_or(0, |m| m.len()));
    let folder = path.parent().unwrap_or(path);
    // A system that cannot say goes ahead: a full disk only rolls back.
    if free(folder).is_some_and(|f| f < needed) {
        return Ok(Outcome::NoRoom { needed });
    }
    *lock(&stop.running) = Some(conn.get_interrupt_handle());
    let result = steps(&mut conn, stop);
    *lock(&stop.running) = None;
    Ok(Outcome::Done(result?))
}

/// Brings the library file at `path` up to date (see the module doc).
/// `free`: the free bytes on the disk holding a folder.
pub fn run(path: &Path, stop: &Arc<Stop>, free: fn(&Path) -> Option<u64>) -> Outcome {
    *lock(&CURRENT) = Some(Arc::clone(stop));
    let result = attempt(path, stop, free);
    *lock(&CURRENT) = None;
    match result {
        Ok(outcome) => outcome,
        Err(_) if stop.asked() => Outcome::Stopped,
        Err(Error::Db(e)) if is_locked(&e) => Outcome::Stopped,
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

fn is_locked(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_older_than_the_move_and_was_sent_goes() {
        let moved = Clock::new(10, 0, "A");
        let (old, new) = (Clock::new(9, 0, "A"), Clock::new(11, 0, "B"));
        let goes = |c: &Clock, author, seq| droppable((c, author, seq), &moved, "A", 5);
        assert!(goes(&old, "A", 5) && goes(&old, "B", 9));
        assert!(!goes(&old, "A", 6), "not in the record files yet");
        assert!(!goes(&new, "B", 1), "newer than the move");
    }

    #[test]
    fn vacuum_waits_for_enough_free_space() {
        assert!(worth_vacuum(400 << 20, 1100 << 20));
        assert!(!worth_vacuum(8 << 20, 20 << 20), "too little");
        assert!(!worth_vacuum(40 << 20, 1100 << 20), "too small a share");
        assert_eq!(needed_disk(1 << 30), (2 << 30) + DISK_MARGIN);
    }
}
