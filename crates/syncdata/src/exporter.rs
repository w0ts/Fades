//! Export: the library as record files, incrementally.

use std::path::{Path, PathBuf};

use fades_bep::CancelToken;
use fades_bep::pace::Pacer;
use fades_library::Library;
use rusqlite::{Connection, params};
use serde_json::Value;

use crate::capture::{CaptureStats, capture_in_turns};
use crate::clock::Clock;
use crate::compact;
use crate::db;
use crate::error::{Error, Result};
use crate::record::{Kind, Register};
use crate::scope_file::{self, Published};
use crate::shard;
use crate::sound_catch_up::{self, Caught};
use crate::turns::Turns;

/// Options of one export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    /// Work out the identity of tracks that have none yet (reads their
    /// files: the first time on a large library takes a while).
    pub identify: bool,
    /// Rewrite the files now even if they are not wasteful yet.
    pub compact: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            identify: true,
            compact: false,
        }
    }
}

/// What an export did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportReport {
    pub capture: CaptureStats,
    /// Lines appended to the record files.
    pub lines_written: usize,
    pub compacted: bool,
    /// What an updated library did about its sound vectors, once.
    pub sounds: Caught,
}

/// Writes a device's changes into its directory of a synced folder.
#[derive(Debug, Clone)]
pub struct Exporter {
    device: String,
    root: PathBuf,
    published: Option<Published>,
    turns: Turns,
}

impl Exporter {
    /// `device`: this device's ID; `root`: the synced folder's directory.
    pub fn new(device: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            device: device.into(),
            root: root.into(),
            published: None,
            turns: Turns::default(),
        }
    }

    /// While the export holds the library for writing, the thread goes at
    /// the speed `pacer` gives it then.
    #[must_use]
    pub fn with_pacer(mut self, pacer: Option<Pacer>) -> Self {
        self.turns.set_pacer(pacer);
        self
    }

    /// The catalog to publish beside the record files (this library's
    /// lists with their tracks, and what this device takes from each other
    /// one). Without it the catalog file there is kept.
    #[must_use]
    pub fn with_scope(mut self, published: Published) -> Self {
        self.published = Some(published);
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Captures what changed since the last run and appends it to the record
    /// files. Only registers written since the last export are written.
    pub fn run(
        &self,
        lib: &mut Library,
        opts: ExportOptions,
        cancel: &CancelToken,
    ) -> Result<ExportReport> {
        db::install(lib.sync_connection())?;
        check_device(lib.sync_connection(), &self.device)?;
        if opts.identify {
            identify(lib, cancel)?;
        }
        let mut report = ExportReport::default();
        let conn = lib.sync_connection();
        report.capture = capture_in_turns(conn, &self.device, &self.turns, cancel)?;
        report.sounds = sound_catch_up::run(conn, &self.device, cancel)?;
        if let Some(p) = &self.published {
            scope_file::write(&self.root, &self.device, p)?;
        }
        // Files written before scopes existed carry no scope mark in their
        // header: rewritten once (compacted).
        let mark_headers = db::meta(conn, "scope_headers")?.is_none();
        let dir = shard::own_dir(&self.root, &self.device);
        let after = db::meta(conn, "exported_seq")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let fresh = own_registers(conn, &self.device, Some(after))?;
        for kind in Kind::ALL {
            let batch: Vec<&Register> = fresh
                .iter()
                .map(|(_, r)| r)
                .filter(|r| r.kind == kind)
                .collect();
            shard::append(&dir, &self.device, kind, &batch)?;
            report.lines_written += batch.len();
        }
        if let Some(max) = fresh.iter().map(|(seq, _)| *seq).max() {
            db::set_meta(conn, "exported_seq", &max.to_string())?;
            // Everything is in the files now: a track that moved to a new
            // identity can let go of its old registers.
            if fresh.iter().any(|(_, r)| r.kind == Kind::Track) {
                let tx = conn.transaction()?;
                compact::prune_moved(&tx)?;
                tx.commit()?;
            }
        }
        let lines = db::meta(conn, "export_lines")?
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0)
            + report.lines_written;
        let live = usize::try_from(conn.query_row::<i64, _, _>(
            "SELECT COUNT(*) FROM sync_state WHERE author = ?1",
            [&self.device],
            |r| r.get(0),
        )?)
        .unwrap_or(0);
        if opts.compact || mark_headers || lines > 2 * live + 1000 {
            self.compact(conn)?;
            report.compacted = true;
            db::set_meta(conn, "export_lines", &live.to_string())?;
            db::set_meta(conn, "scope_headers", "1")?;
        } else {
            db::set_meta(conn, "export_lines", &lines.to_string())?;
        }
        Ok(report)
    }

    /// Rewrites this device's files to hold only the registers still current.
    fn compact(&self, conn: &Connection) -> Result<()> {
        let all = own_registers(conn, &self.device, None)?;
        let dir = shard::own_dir(&self.root, &self.device);
        for kind in Kind::ALL {
            let regs: Vec<Register> = all
                .iter()
                .map(|(_, r)| r.clone())
                .filter(|r| r.kind == kind)
                .collect();
            shard::rewrite(&dir, &self.device, kind, &regs)?;
        }
        Ok(())
    }
}

/// A library belongs to one device: a copy restored on another device would
/// write under the wrong identity.
fn check_device(conn: &Connection, device: &str) -> Result<()> {
    match db::meta(conn, "device")? {
        None => db::set_meta(conn, "device", device),
        Some(d) if d == device => Ok(()),
        Some(d) => Err(Error::Invalid(format!(
            "this library syncs as device {d}, not {device}"
        ))),
    }
}

fn identify(lib: &mut Library, cancel: &CancelToken) -> Result<()> {
    let ids: Vec<i64> = {
        let conn = lib.sync_connection();
        let mut stmt = conn
            .prepare("SELECT id FROM tracks WHERE uid IS NULL AND path NOT LIKE 'fades-sync:%'")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for id in ids {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        lib.track_uid(id)?;
    }
    Ok(())
}

/// The registers this device wrote, with their sequence numbers, in write
/// order (those after `after` when given).
fn own_registers(
    conn: &Connection,
    device: &str,
    after: Option<i64>,
) -> Result<Vec<(i64, Register)>> {
    // What this device changed in a list someone else shared goes back to
    // them (`share_back`), never to the own devices: they do not have it.
    let mut stmt = conn.prepare(
        "SELECT seq, kind, key, grp, clock, value FROM sync_state WHERE author = ?1 AND seq > ?2 \
         AND NOT (kind = 'node' AND key IN (SELECT key FROM sync_share_in)) \
         AND NOT (kind = 'entry' AND substr(key, 1, instr(key, '/') - 1) IN \
             (SELECT key FROM sync_share_in)) ORDER BY seq",
    )?;
    let rows = stmt.query_map(params![device, after.unwrap_or(0)], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (seq, kind, key, group, clock, value) = row?;
        let (Some(kind), Some(clock), Ok(value)) = (
            Kind::parse(&kind),
            Clock::parse(&clock),
            serde_json::from_str::<Value>(&value),
        ) else {
            continue;
        };
        out.push((
            seq,
            Register {
                kind,
                key,
                group,
                clock,
                value,
            },
        ));
    }
    Ok(out)
}
