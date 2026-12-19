//! The tracks whose analysis was asked for and is not done yet: an app closed
//! in the middle goes on with them at its next start.

use rusqlite::params;

use crate::{Library, Result};

/// `parts`: what to analyse, in the app's own words.
pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS analysis_waiting (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    parts TEXT NOT NULL
);
";

impl Library {
    /// Notes that `tracks` wait for the analysis of `parts`.
    pub fn analysis_waits(&mut self, tracks: &[i64], parts: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO analysis_waiting (track_id, parts)
                 SELECT id, ?2 FROM tracks WHERE id = ?1",
            )?;
            for id in tracks {
                insert.execute(params![id, parts])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Track `id` waits no more: its analysis is done, or failed.
    pub fn analysis_ended(&mut self, id: i64) -> Result<()> {
        self.conn
            .prepare_cached("DELETE FROM analysis_waiting WHERE track_id = ?1")?
            .execute([id])?;
        Ok(())
    }

    /// No track waits any more: the analysis was stopped.
    pub fn analysis_stopped(&mut self) -> Result<()> {
        self.conn.execute("DELETE FROM analysis_waiting", [])?;
        Ok(())
    }

    /// The tracks that wait, by what to analyse of them.
    pub fn analysis_waiting(&self) -> Result<Vec<(String, Vec<i64>)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT parts, track_id FROM analysis_waiting ORDER BY parts, track_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out: Vec<(String, Vec<i64>)> = Vec::new();
        for row in rows {
            let (parts, id) = row?;
            match out.last_mut() {
                Some((same, ids)) if *same == parts => ids.push(id),
                _ => out.push((parts, vec![id])),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn tracks_wait_until_done_stopped_or_deleted() {
        let mut lib = Library::open_in_memory().unwrap();
        let ids =
            ["a", "b", "c", "d"].map(|n| lib.add_file(Path::new(&format!("/m/{n}.mp3"))).unwrap());
        lib.analysis_waits(&ids[..3], "all").unwrap();
        lib.analysis_waits(&[ids[3], 9_999], "key").unwrap();
        let waiting = |lib: &Library| lib.analysis_waiting().unwrap();
        assert_eq!(
            waiting(&lib),
            [
                ("all".to_owned(), ids[..3].to_vec()),
                ("key".to_owned(), vec![ids[3]])
            ],
            "a track that is not there does not wait"
        );
        lib.analysis_ended(ids[0]).unwrap();
        lib.analysis_waits(&[ids[1]], "key").unwrap();
        lib.conn
            .execute("DELETE FROM tracks WHERE id = ?1", [ids[2]])
            .unwrap();
        assert_eq!(waiting(&lib), [("key".to_owned(), vec![ids[1], ids[3]])]);
        lib.analysis_stopped().unwrap();
        assert_eq!(waiting(&lib), []);
    }
}
