//! The sweep: every row whose file is still in a staging folder is placed
//! in the tree (what just arrived, what waited for the received folder to
//! be reachable, the audio a guest brought back and the intake linked),
//! and every sender's folder follows its name. Runs on a worker thread; the
//! library is locked only while it is read or written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fades_library::Library;

use super::placer::{self, Arrival, LibraryAccess as _, Locked, Placed, Source};

/// The files of one sender in staging: `<staging>/<dir>/<uid>/<file>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Staged {
    pub dir: String,
    pub source: Source,
}

/// One sweep's work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Job {
    pub staging: PathBuf,
    pub root: PathBuf,
    pub senders: Vec<Staged>,
    /// The places the senders gave: sender ID → track identity → place.
    pub places: BTreeMap<String, BTreeMap<String, String>>,
}

/// What a sweep did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub placed: usize,
    /// Left in staging until the received folder can be reached (or the
    /// sender is listed again).
    pub waiting: usize,
    pub failed: usize,
}

fn parts(rel: &Path) -> Vec<String> {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

/// Places what waits in `job.staging`.
pub(crate) fn run(lib: &Mutex<Library>, job: &Job) -> Report {
    let mut access = Locked(lib);
    let mut report = Report::default();
    if super::reachable(&job.root) {
        for staged in &job.senders {
            let known = access.with(|l| l.received_sender(&staged.source.id));
            if matches!(known, Ok(Some(s)) if s.name != staged.source.name)
                && let Err(e) = placer::folder_of(&mut access, &job.root, &staged.source)
            {
                log::warn!("received: {e}");
            }
        }
    }
    let staging = job.staging.to_string_lossy().into_owned();
    let rows = match access.with(|l| l.tracks_under_folder(&staging)) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("received: the waiting files cannot be read: {e}");
            return report;
        }
    };
    for (row, path) in rows {
        let file = PathBuf::from(&path);
        let Ok(rel) = file.strip_prefix(&job.staging) else {
            continue;
        };
        let parts = parts(rel);
        let ([dir, uid, ..], Some(name)) = (parts.as_slice(), parts.last()) else {
            continue;
        };
        if parts.len() < 3 || !file.is_file() {
            continue;
        }
        let Some(staged) = job.senders.iter().find(|s| &s.dir == dir) else {
            report.waiting += 1;
            continue;
        };
        let place = job
            .places
            .get(&staged.source.id)
            .and_then(|p| p.get(uid))
            .map(String::as_str);
        let arrival = Arrival {
            row,
            uid,
            staged: &file,
            source: &staged.source,
            place,
            fallback: name,
        };
        match placer::place(&mut access, &job.root, &arrival) {
            Ok(Placed::Waiting) => report.waiting += 1,
            Ok(Placed::Moved(_) | Placed::Joined(_)) => {
                report.placed += 1;
                // The track's folder in staging goes when it is empty (the
                // engine then lets nothing more in for it).
                if let Some(folder) = file.parent() {
                    let _ = std::fs::remove_dir(folder);
                }
            }
            Err(e) => {
                log::warn!("received: {e}");
                report.failed += 1;
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use fades_library::received::Origin;

    use super::*;

    fn source(id: &str, name: &str, origin: Origin) -> Source {
        Source {
            id: id.to_owned(),
            name: name.to_owned(),
            short: id.to_uppercase(),
            origin,
        }
    }

    fn stage(lib: &Mutex<Library>, staging: &Path, rel: &str) -> i64 {
        let path = staging.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, rel).expect("file");
        let uid = rel.split('/').nth(1).expect("uid");
        let mut lib = lib.lock().expect("lock");
        lib.sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES (?1, 'T', ?2)",
                rusqlite::params![path.to_string_lossy(), uid],
            )
            .expect("row");
        lib.sync_connection().last_insert_rowid()
    }

    #[test]
    fn a_sweep_places_each_senders_files_and_keeps_the_unknown_ones() {
        let dir = tempfile::tempdir().expect("dir");
        let lib = Mutex::new(Library::open_in_memory().expect("library"));
        let staging = dir.path().join("incoming");
        stage(&lib, &staging, "aaa/u1/one.mp3");
        stage(&lib, &staging, "share-from-bbb/u2/two.mp3");
        stage(&lib, &staging, "zzz/u3/three.mp3");
        let job = Job {
            staging: staging.clone(),
            root: dir.path().join("Received"),
            senders: vec![
                Staged {
                    dir: "aaa".to_owned(),
                    source: source("aaa", "Mac", Origin::Sync),
                },
                Staged {
                    dir: "share-from-bbb".to_owned(),
                    source: source("bbb", "Sam", Origin::Back),
                },
            ],
            places: [(
                "aaa".to_owned(),
                [("u1".to_owned(), "Techno/one.mp3".to_owned())].into(),
            )]
            .into(),
        };
        let report = run(&lib, &job);
        assert_eq!(
            report,
            Report {
                placed: 2,
                waiting: 1,
                failed: 0
            }
        );
        assert!(job.root.join("Mac/Techno/one.mp3").is_file());
        assert!(job.root.join("Sam/two.mp3").is_file());
        assert!(!staging.join("aaa/u1").exists(), "its staging folder went");
        assert!(
            staging.join("zzz/u3/three.mp3").is_file(),
            "no sender: kept"
        );
        // Nothing left to place for the listed senders: a second sweep is idle.
        assert_eq!(run(&lib, &job).placed, 0);
        // A sender renamed: its folder follows.
        let renamed = Job {
            senders: vec![Staged {
                dir: "aaa".to_owned(),
                source: source("aaa", "Studio", Origin::Sync),
            }],
            ..job.clone()
        };
        run(&lib, &renamed);
        assert!(job.root.join("Studio/Techno/one.mp3").is_file());
    }
}
