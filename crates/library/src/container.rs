//! An iPad app's own folder changes its name when the app is reinstalled
//! with its data: the tracks saved under the earlier name are pointed at
//! the new one. Only this app's own earlier folder: a folder of another app
//! (picked in the Files app) has the same shape of path and is left alone.

use std::path::Path;

use rusqlite::OptionalExtension as _;

use crate::{Library, Result};

/// The app's own folder as it was last seen.
const HOME_KEY: &str = "container_home";

/// The part of a container path from its `/Documents/` on, and the
/// container before it.
fn split(path: &str) -> Option<(&str, &str)> {
    let at = path.find("/Documents/")?;
    let (container, rest) = path.split_at(at);
    container
        .contains("/Containers/Data/Application/")
        .then_some((container, rest))
}

impl Library {
    /// Tracks saved under this app's earlier folder now point into `home`.
    /// The earlier folder is the one remembered at the last start; with
    /// none remembered (the first start that keeps it), a track moves only
    /// when its file is in `home` at the same place (`exists`). Gives how
    /// many paths changed.
    pub fn rebase_container_paths(
        &mut self,
        home: &str,
        exists: impl Fn(&Path) -> bool,
    ) -> Result<usize> {
        let last: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [HOME_KEY], |r| {
                r.get(0)
            })
            .optional()?;
        let rows: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, path FROM tracks \
                 WHERE path LIKE '%/Containers/Data/Application/%/Documents/%'",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let moves: Vec<(i64, String)> = rows
            .into_iter()
            .filter_map(|(id, path)| {
                let (container, rest) = split(&path)?;
                if container == home {
                    return None;
                }
                let new = format!("{home}{rest}");
                let ours = match &last {
                    Some(last) => last != home && container == last,
                    None => exists(Path::new(&new)),
                };
                ours.then_some((id, new))
            })
            .collect();
        let tx = self.conn.transaction()?;
        let mut changed = 0;
        for (id, path) in &moves {
            // A row at the new path already keeps its own.
            changed += tx.execute(
                "UPDATE OR IGNORE tracks SET path = ?1 WHERE id = ?2",
                rusqlite::params![path, id],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            [HOME_KEY, home],
        )?;
        tx.commit()?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "/var/mobile/Containers/Data/Application/OLD";
    const NEW: &str = "/var/mobile/Containers/Data/Application/NEW";
    const OTHER: &str = "/var/mobile/Containers/Data/Application/OTHER";

    fn add(lib: &Library, path: &str) -> i64 {
        lib.conn
            .execute("INSERT INTO tracks (path, title) VALUES (?1, 'T')", [path])
            .expect("row");
        lib.conn.last_insert_rowid()
    }

    fn path(lib: &Library, id: i64) -> String {
        lib.conn
            .query_row("SELECT path FROM tracks WHERE id = ?1", [id], |r| r.get(0))
            .expect("path")
    }

    #[test]
    fn only_the_apps_own_earlier_folder_is_followed() {
        let mut lib = Library::open_in_memory().expect("library");
        let ours = add(&lib, &format!("{OLD}/Documents/Imported/a.mp3"));
        let theirs = add(&lib, &format!("{OTHER}/Documents/Music/b.mp3"));
        // No folder remembered yet: only what is in the new one moves.
        let here = format!("{NEW}/Documents/Imported/a.mp3");
        let n = lib
            .rebase_container_paths(NEW, |p| p == Path::new(&here))
            .expect("rebase");
        assert_eq!(n, 1);
        assert_eq!(path(&lib, ours), here);
        assert_eq!(path(&lib, theirs), format!("{OTHER}/Documents/Music/b.mp3"));
        // Reinstalled again: the remembered folder is followed, the other
        // app's is not, whatever exists.
        let later = "/var/mobile/Containers/Data/Application/LATER";
        let n = lib.rebase_container_paths(later, |_| true).expect("rebase");
        assert_eq!(n, 1);
        assert_eq!(
            path(&lib, ours),
            format!("{later}/Documents/Imported/a.mp3")
        );
        assert_eq!(path(&lib, theirs), format!("{OTHER}/Documents/Music/b.mp3"));
        assert_eq!(
            lib.rebase_container_paths(later, |_| true).expect("again"),
            0
        );
    }
}
