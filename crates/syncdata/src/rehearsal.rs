//! A copy of the library to try an import on: what it would remove is known
//! before anything of it is applied, and the library stays free for the app
//! to write to meanwhile.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::Result;

/// The copy; its file goes with it.
#[derive(Debug)]
pub(crate) struct Rehearsal {
    pub conn: Connection,
    _file: Temporary,
}

/// A file removed when this is dropped.
#[derive(Debug)]
struct Temporary(PathBuf);

impl Temporary {
    fn clear(&self) {
        match std::fs::remove_file(&self.0) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("{} was not removed: {e}", self.0.display());
            }
            _ => {}
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Rehearsal {
    /// Copies the library `conn` is open on. The copy lies beside it (nobody
    /// else can read it there), always under one name, so one left behind by
    /// a run that was killed goes with the next.
    pub fn of(conn: &Connection) -> Result<Self> {
        let path = match conn.path().filter(|p| !p.is_empty()) {
            Some(library) => beside(Path::new(library)),
            None => std::env::temp_dir().join(format!("{:032x}.rehearsal", rand::random::<u128>())),
        };
        let file = Temporary(path);
        file.clear();
        conn.execute("VACUUM INTO ?1", [file.0.to_string_lossy()])?;
        let copy = Connection::open(&file.0)?;
        // Nothing of it is kept: no need to wait for the disk.
        copy.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = OFF;")?;
        copy.query_row("PRAGMA journal_mode = MEMORY", [], |_| Ok(()))?;
        Ok(Self {
            conn: copy,
            _file: file,
        })
    }
}

fn beside(library: &Path) -> PathBuf {
    let mut name = library.file_name().unwrap_or_default().to_owned();
    name.push(".rehearsal");
    library.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_holds_what_the_library_holds_and_leaves_no_file() {
        let dir = tempfile::tempdir().expect("folder");
        let path = dir.path().join("library.sqlite");
        let conn = Connection::open(&path).expect("library");
        conn.execute_batch("CREATE TABLE t (n); INSERT INTO t VALUES (7)")
            .expect("filled");
        // Left behind by a run that was killed.
        std::fs::write(beside(&path), b"half a copy").expect("file");
        let copy = Rehearsal::of(&conn).expect("copied");
        copy.conn.execute("DELETE FROM t", []).expect("deleted");
        let here: i64 = conn
            .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
            .expect("read");
        assert_eq!(here, 1, "the library is not touched");
        drop(copy);
        assert!(!beside(&path).exists());
    }
}
