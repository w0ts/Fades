//! Test harness: simulated devices, each with its own library and its own
//! copy of the synced folder, and a fake transport that copies record
//! directories between them.

mod basic;
mod compact;
mod conflicts;
mod coordinator;
mod floats;
mod given;
mod perf;
mod property;
mod safety;
mod same_identity;
mod scope;
mod share;
mod share_in;
mod share_write;
mod sound;
mod steps;

use std::fs;
use std::path::{Path, PathBuf};

use fades_bep::CancelToken;
use fades_library::{Library, NodeKind};
use rusqlite::params;
use tempfile::TempDir;

use crate::exporter::{ExportOptions, Exporter};
use crate::importer::{ImportOptions, ImportOutcome, ImportReport, Importer};
use crate::shard;
use crate::snapshot::snapshot;
use crate::turns::Turns;

pub struct Dev {
    pub id: String,
    pub lib: Library,
    pub dir: TempDir,
    /// How its imports share the library with other writers.
    pub turns: Turns,
}

impl Dev {
    pub fn new(id: &str) -> Self {
        let mut lib = Library::open_in_memory().expect("library");
        crate::db::install(lib.sync_connection()).expect("install");
        Self {
            id: id.to_owned(),
            lib,
            dir: tempfile::tempdir().expect("tempdir"),
            turns: Turns::default(),
        }
    }

    /// A device whose library is a file, which other connections can open.
    pub fn in_file(id: &str) -> Self {
        let mut d = Self::new(id);
        d.lib = Library::open(d.library()).expect("library");
        crate::db::install(d.lib.sync_connection()).expect("install");
        d
    }

    /// Where the library of a device [`in_file`](Self::in_file) is.
    pub fn library(&self) -> PathBuf {
        self.root().join("library.sqlite")
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    fn sql(&mut self, sql: &str, args: &[&dyn rusqlite::ToSql]) {
        self.lib.sync_connection().execute(sql, args).expect("sql");
    }

    /// Adds a track row with a known identity and no file.
    pub fn add_track(&mut self, uid: &str, title: &str) -> i64 {
        self.sql(
            "INSERT INTO tracks (path, title, uid) VALUES (?1, ?2, ?3)",
            params![format!("/music/{}/{uid}.mp3", self.id), title, uid],
        );
        self.lib.sync_connection().last_insert_rowid()
    }

    pub fn track_id(&mut self, uid: &str) -> Option<i64> {
        self.lib.track_by_uid(uid).expect("lookup")
    }

    pub fn set_title(&mut self, uid: &str, title: &str) {
        self.sql(
            "UPDATE tracks SET title = ?2 WHERE uid = ?1",
            params![uid, title],
        );
    }

    pub fn set_rating(&mut self, uid: &str, rating: u8) {
        let id = self.track_id(uid).expect("track");
        self.lib.set_rating(id, rating).expect("rating");
    }

    pub fn delete_track(&mut self, uid: &str) {
        self.sql("DELETE FROM tracks WHERE uid = ?1", params![uid]);
    }

    pub fn playlist(&mut self, name: &str) -> i64 {
        self.lib
            .create_node(None, NodeKind::Playlist, name, None)
            .expect("playlist")
    }

    pub fn export(&mut self) -> crate::exporter::ExportReport {
        let ex = Exporter::new(&self.id, self.root());
        ex.run(
            &mut self.lib,
            ExportOptions {
                identify: false,
                compact: false,
            },
            &CancelToken::new(),
        )
        .expect("export")
    }

    pub fn import(&mut self) -> ImportReport {
        match self.try_import(&ImportOptions {
            backup_dir: Some(self.root().join("backups")),
            confirmed: true,
            device_name: self.id.clone(),
        }) {
            ImportOutcome::Applied(r) => r,
            ImportOutcome::NeedsConfirm(p) => panic!("needs confirm: {p:?}"),
        }
    }

    pub fn try_import(&mut self, opts: &ImportOptions) -> ImportOutcome {
        Importer::new(&self.id, self.root())
            .with_turns(self.turns.clone())
            .run(&mut self.lib, opts, &CancelToken::new())
            .expect("import")
    }

    pub fn snap(&mut self) -> String {
        snapshot(&mut self.lib).expect("snapshot")
    }
}

/// Copies `from`'s record directory into `to`'s synced folder (the fake
/// transport: what the engine would deliver).
pub fn deliver(from: &Dev, to: &Dev) {
    copy_records(from.root(), to.root(), &from.id);
}

pub fn copy_records(from_root: &Path, to_root: &Path, device: &str) {
    let src = shard::own_dir(from_root, device);
    let dst = shard::own_dir(to_root, device);
    if !src.exists() {
        return;
    }
    fs::create_dir_all(&dst).expect("dir");
    let src_names: Vec<String> = fs::read_dir(&src)
        .expect("read")
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    for name in &src_names {
        fs::copy(src.join(name), dst.join(name)).expect("copy");
    }
    for old in fs::read_dir(&dst).expect("read").flatten() {
        let name = old.file_name().into_string().unwrap_or_default();
        if !src_names.contains(&name) {
            fs::remove_file(old.path()).expect("remove");
        }
    }
}

/// Every device exports, then every device receives all the others' files
/// and imports.
pub fn sync_all(devs: &mut [Dev]) {
    for d in devs.iter_mut() {
        d.export();
    }
    for i in 0..devs.len() {
        for j in 0..devs.len() {
            if i != j {
                let (a, b) = (copy_src(&devs[j]), devs[i].root().to_path_buf());
                copy_records(&a.0, &b, &a.1);
            }
        }
        devs[i].import();
    }
}

fn copy_src(d: &Dev) -> (PathBuf, String) {
    (d.root().to_path_buf(), d.id.clone())
}

/// Syncs until a round changes nothing, at most `max` rounds.
pub fn settle(devs: &mut [Dev]) {
    for _ in 0..6 {
        sync_all(devs);
    }
}
