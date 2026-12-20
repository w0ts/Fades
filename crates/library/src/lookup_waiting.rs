//! The tracks whose tag lookup was asked for and has no answer yet: an app
//! closed in the middle goes on with them at its next start.

use rusqlite::params;

use crate::{Library, Result};

/// `again`: the lookup asks again about tracks that already have an answer.
pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS lookup_waiting (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    again INTEGER NOT NULL DEFAULT 0
);
";

impl Library {
    /// Notes that `tracks` wait for a lookup.
    pub fn lookups_wait(&mut self, tracks: &[i64], again: bool) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO lookup_waiting (track_id, again)
                 SELECT id, ?2 FROM tracks WHERE id = ?1",
            )?;
            for id in tracks {
                insert.execute(params![id, again])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Tracks `ids` wait no more: answered, or their lookup ended without them.
    pub fn lookups_ended(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut delete = tx.prepare("DELETE FROM lookup_waiting WHERE track_id = ?1")?;
            for id in ids {
                delete.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The lookup was stopped: nothing waits any more.
    pub fn lookups_stopped(&mut self) -> Result<()> {
        self.conn.execute("DELETE FROM lookup_waiting", [])?;
        Ok(())
    }

    /// The tracks that wait, in the order they were noted, each with whether it
    /// is asked again.
    pub fn lookups_waiting(&self) -> Result<Vec<(i64, bool)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, again FROM lookup_waiting ORDER BY rowid")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn tracks_wait_for_a_lookup_until_answered_stopped_or_deleted() {
        let mut lib = Library::open_in_memory().unwrap();
        let ids =
            ["a", "b", "c", "d"].map(|n| lib.add_file(Path::new(&format!("/m/{n}.mp3"))).unwrap());
        lib.lookups_wait(&ids[..3], false).unwrap();
        lib.lookups_wait(&[ids[3], 9_999], true).unwrap();
        let waiting = |lib: &Library| lib.lookups_waiting().unwrap();
        assert_eq!(
            waiting(&lib),
            [
                (ids[0], false),
                (ids[1], false),
                (ids[2], false),
                (ids[3], true)
            ],
            "a track that is not there does not wait"
        );
        lib.lookups_ended(&[ids[0]]).unwrap();
        lib.conn
            .execute("DELETE FROM tracks WHERE id = ?1", [ids[2]])
            .unwrap();
        assert_eq!(waiting(&lib), [(ids[1], false), (ids[3], true)]);
        lib.lookups_stopped().unwrap();
        assert_eq!(waiting(&lib), []);
    }
}
