//! Scanning a folder against the index: a file whose size and modification
//! time are as recorded is unchanged (no read); otherwise it is hashed, and
//! a real content change gets a new version (our counter bumped), a change
//! of the time alone only updates the record. Names that vanished become
//! tombstones. Names being written by a pull are left alone.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use unicode_normalization::UnicodeNormalization as _;

use crate::config::CancelToken;
use crate::folder::Folder;
use crate::names;
use crate::proto::{FileInfo, FileInfoType, Vector};
use crate::scan::{self, LocalEntry};
use crate::vector::{self, bump};
use crate::{Error, Result};

const MAX_DEPTH: usize = 128;
/// The folder marker the other program also uses.
pub const MARKER: &str = ".stfolder";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanReport {
    /// Names whose record changed (new, changed, deleted).
    pub changed: Vec<String>,
    pub deleted: usize,
    pub skipped: Vec<String>,
}

fn mtime_of(meta: &fs::Metadata) -> (i64, i32) {
    let d = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    (d.as_secs() as i64, d.subsec_nanos() as i32)
}

fn is_dir_record(info: &FileInfo) -> bool {
    info.r#type == FileInfoType::Directory as i32
}

fn same_stat(rec: &FileInfo, meta: &fs::Metadata) -> bool {
    let (s, ns) = mtime_of(meta);
    rec.size == meta.len() as i64 && rec.modified_s == s && rec.modified_ns == ns
}

impl Folder {
    fn new_version(&self, old: Option<&FileInfo>, fresh: &FileInfo) -> Vector {
        let old_version = old.and_then(|o| o.version.as_ref());
        if self.cfg.stateless_versions {
            // Derived from the time: an unchanged file keeps its version, a
            // changed one gets a larger one.
            let derived = fresh.version.clone().unwrap_or_default();
            let merged = vector::merge(old_version, Some(&derived));
            if old.is_none()
                || vector::compare(Some(&merged), old_version) == vector::Order::Greater
            {
                return merged;
            }
        }
        bump(old_version, self.me.short(), vector::now_secs())
    }

    fn put_changed(&self, old: Option<&FileInfo>, mut info: FileInfo, report: &mut ScanReport) {
        info.version = Some(self.new_version(old, &info));
        info.modified_by = self.me.short();
        report.changed.push(info.name.clone());
        self.with_db(|db| db.put_local(info));
    }

    fn tombstone(&self, old: &FileInfo, report: &mut ScanReport) {
        let info = FileInfo {
            deleted: true,
            size: 0,
            blocks: Vec::new(),
            blocks_hash: Vec::new(),
            block_size: 0,
            modified_s: vector::now_secs() as i64,
            modified_ns: 0,
            version: Some(bump(
                old.version.as_ref(),
                self.me.short(),
                vector::now_secs(),
            )),
            modified_by: self.me.short(),
            ..old.clone()
        };
        report.changed.push(info.name.clone());
        report.deleted += 1;
        self.with_db(|db| db.put_local(info));
    }

    /// Decides what one existing entry on disk means for the index.
    fn consider(
        &self,
        path: &Path,
        parts: &[String],
        name: &str,
        meta: &fs::Metadata,
        cancel: &CancelToken,
        report: &mut ScanReport,
    ) -> Result<()> {
        let old = self.with_db(|db| db.files.get(name).cloned());
        let live = old.as_ref().filter(|o| !o.deleted);
        let fs_rel: PathBuf = parts.iter().collect();
        if meta.is_dir() {
            if live.is_some_and(is_dir_record) {
                return Ok(());
            }
            let (s, ns) = mtime_of(meta);
            let info = FileInfo {
                name: name.to_string(),
                r#type: FileInfoType::Directory as i32,
                modified_s: s,
                modified_ns: ns,
                no_permissions: true,
                version: Some(vector::single(self.me.short(), 1)),
                ..FileInfo::default()
            };
            self.put_changed(old.as_ref(), info, report);
            return Ok(());
        }
        if live.is_some_and(|o| !is_dir_record(o) && same_stat(o, meta)) {
            return Ok(());
        }
        let Some(entry) = scan::file_entry(path, name.to_string(), fs_rel, meta, cancel)? else {
            report.skipped.push(format!("{name} (kept changing)"));
            return Ok(());
        };
        self.file_changed(old.as_ref(), &entry, report);
        Ok(())
    }

    /// The version of a file found on disk with no record of ours, when a
    /// peer announced exactly this content (size and block hash): the file
    /// came from that peer (a pull whose record was lost in a crash, or a
    /// copy made by hand). Taking the peer's version keeps it from being a
    /// new edit that would beat the peer's later changes and deletions.
    fn version_from_peers(&self, info: &FileInfo) -> Option<(Vector, u64)> {
        self.with_db(|db| {
            let mut found: Option<(Vector, u64)> = None;
            for view in db.peers.values() {
                let Some(theirs) = view.files.get(&info.name) else {
                    continue;
                };
                let same = !theirs.deleted
                    && !is_dir_record(theirs)
                    && theirs.size == info.size
                    && theirs.blocks_hash == info.blocks_hash;
                if same {
                    let merged =
                        vector::merge(found.as_ref().map(|(v, _)| v), theirs.version.as_ref());
                    found = Some((merged, theirs.modified_by));
                }
            }
            found
        })
    }

    fn file_changed(&self, old: Option<&FileInfo>, entry: &LocalEntry, report: &mut ScanReport) {
        let info = entry.to_file_info(self.me.short());
        if old.is_none()
            && let Some((version, modified_by)) = self.version_from_peers(&info)
        {
            let adopted = FileInfo {
                version: Some(version),
                modified_by,
                ..info
            };
            report.changed.push(adopted.name.clone());
            self.with_db(|db| db.put_local(adopted));
            return;
        }
        let same_content = old.is_some_and(|o| {
            !o.deleted
                && !is_dir_record(o)
                && o.size == info.size
                && o.blocks_hash == info.blocks_hash
        });
        if same_content {
            // Only the time moved: keep the version, record the new time.
            let mut kept = old.cloned().unwrap_or_default();
            kept.modified_s = info.modified_s;
            kept.modified_ns = info.modified_ns;
            report.changed.push(kept.name.clone());
            self.with_db(|db| db.put_local(kept));
        } else {
            self.put_changed(old, info, report);
        }
    }

    fn check_marker(&self) -> Result<()> {
        if !self.cfg.marker {
            return Ok(());
        }
        let marker = self.cfg.path.join(MARKER);
        if marker.is_dir() {
            return Ok(());
        }
        let has_files = self.with_db(|db| db.files.values().any(|f| !f.deleted));
        if has_files {
            return Err(Error::Config(format!(
                "the folder \"{}\" lost its marker ({MARKER}): is the disk mounted? Nothing was changed",
                self.cfg.id
            )));
        }
        fs::create_dir_all(&marker)?;
        Ok(())
    }

    /// Scans the whole folder against the index.
    pub fn scan(&self, cancel: &CancelToken) -> Result<ScanReport> {
        if let Some(map) = &self.cfg.mapped {
            return self.scan_mapped(map, cancel);
        }
        if !self.cfg.path.is_dir() {
            return Err(Error::Config(format!(
                "the folder \"{}\" does not exist: {}",
                self.cfg.id,
                self.cfg.path.display()
            )));
        }
        self.check_marker()?;
        let mut report = ScanReport::default();
        let mut seen: HashSet<String> = HashSet::new();
        let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(self.cfg.path.clone(), Vec::new())];
        while let Some((dir, parts)) = stack.pop() {
            if parts.len() > MAX_DEPTH {
                report
                    .skipped
                    .push(format!("{} (too deep)", parts.join("/")));
                continue;
            }
            for item in fs::read_dir(&dir)? {
                let item = item?;
                if cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                self.visit(&item, &parts, cancel, &mut seen, &mut stack, &mut report)?;
            }
        }
        let gone: Vec<FileInfo> = self.with_db(|db| {
            db.files
                .values()
                .filter(|f| !f.deleted && !seen.contains(&f.name))
                .cloned()
                .collect()
        });
        for old in gone {
            let is_dir = is_dir_record(&old);
            if self.ignore.is_ignored(&old.name, is_dir) || self.is_claimed(&old.name) {
                continue;
            }
            self.tombstone(&old, &mut report);
        }
        if let Ok(mut t) = self.last_scan.lock() {
            *t = Some(std::time::Instant::now());
        }
        Ok(report)
    }

    /// Scans a mapped folder: each name's own file, wherever it is (read
    /// only). A name whose file is gone, or that left the map, becomes a
    /// tombstone; a file that cannot be read is left out and said.
    fn scan_mapped(
        &self,
        map: &std::collections::BTreeMap<String, PathBuf>,
        cancel: &CancelToken,
    ) -> Result<ScanReport> {
        let mut report = ScanReport::default();
        let mut seen: HashSet<String> = HashSet::new();
        for (name, path) in map {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if let Err(e) = names::check(name) {
                report.skipped.push(format!("{name} ({e})"));
                continue;
            }
            if self.ignore.is_ignored(name, false) {
                continue;
            }
            let meta = match fs::metadata(path) {
                Ok(meta) if meta.is_file() => meta,
                Ok(_) => {
                    report.skipped.push(format!("{name} (not a plain file)"));
                    continue;
                }
                Err(_) => continue,
            };
            seen.insert(name.clone());
            let parts: Vec<String> = name.split('/').map(str::to_owned).collect();
            self.consider(path, &parts, name, &meta, cancel, &mut report)?;
        }
        let gone: Vec<FileInfo> = self.with_db(|db| {
            db.files
                .values()
                .filter(|f| !f.deleted && !seen.contains(&f.name))
                .cloned()
                .collect()
        });
        for old in gone {
            self.tombstone(&old, &mut report);
        }
        if let Ok(mut t) = self.last_scan.lock() {
            *t = Some(std::time::Instant::now());
        }
        Ok(report)
    }

    fn visit(
        &self,
        item: &fs::DirEntry,
        parts: &[String],
        cancel: &CancelToken,
        seen: &mut HashSet<String>,
        stack: &mut Vec<(PathBuf, Vec<String>)>,
        report: &mut ScanReport,
    ) -> Result<()> {
        let Some(file_name) = item.file_name().to_str().map(str::to_owned) else {
            report
                .skipped
                .push(format!("{} (name is not UTF-8)", item.path().display()));
            return Ok(());
        };
        let nfc_part: String = file_name.nfc().collect();
        if names::is_reserved_component(&nfc_part) || names::is_reserved_component(&file_name) {
            return Ok(());
        }
        let mut here = parts.to_vec();
        here.push(file_name);
        let shown: String = here.join("/").nfc().collect();
        let kind = item.file_type()?;
        if kind.is_symlink() {
            report.skipped.push(format!("{shown} (a link)"));
            return Ok(());
        }
        if let Err(e) = names::check(&shown) {
            report.skipped.push(format!("{shown} ({e})"));
            return Ok(());
        }
        if self.ignore.is_ignored(&shown, kind.is_dir()) {
            return Ok(());
        }
        seen.insert(shown.clone());
        if self.is_claimed(&shown) {
            return Ok(());
        }
        let meta = item.metadata()?;
        if kind.is_dir() {
            self.consider(&item.path(), &here, &shown, &meta, cancel, report)?;
            stack.push((item.path(), here));
        } else if kind.is_file() {
            self.consider(&item.path(), &here, &shown, &meta, cancel, report)?;
        } else {
            report.skipped.push(format!("{shown} (not a plain file)"));
        }
        Ok(())
    }

    /// Looks at one name again, so a pull never overwrites or deletes
    /// something that changed on this device since the last scan.
    pub fn refresh_one(&self, name: &str, cancel: &CancelToken) -> Result<ScanReport> {
        let mut report = ScanReport::default();
        if names::check(name).is_err() {
            return Ok(report);
        }
        let parts: Vec<String> = name.split('/').map(str::to_string).collect();
        let rel: PathBuf = parts.iter().collect();
        if crate::pathsafe::refuse_links(&self.cfg.path, &rel).is_err() {
            return Ok(report);
        }
        let path = self.cfg.path.join(&rel);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() || meta.is_dir() => {
                self.consider(&path, &parts, name, &meta, cancel, &mut report)?;
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let old = self.with_db(|db| db.files.get(name).cloned());
                if let Some(old) = old.filter(|o| !o.deleted) {
                    self.tombstone(&old, &mut report);
                }
            }
            Err(e) => return Err(Error::Io(e)),
        }
        Ok(report)
    }
}
