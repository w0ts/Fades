//! Numbers that describe each track's sound, for matching tracks with each
//! other: measured from the signal, or heard by the similarity model. Each
//! is kept by name with the family it belongs to, so a family can be
//! measured again without touching the others, and names this version does
//! not know are kept as they are.

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use crate::{Library, Result};

pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS track_measures (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    family TEXT NOT NULL,
    name TEXT NOT NULL,
    value REAL NOT NULL,
    PRIMARY KEY (track_id, name)
);
CREATE INDEX IF NOT EXISTS track_measures_family ON track_measures(family);
";

/// One track's measures of a family. The `+` keeps the index on the family out
/// of it: that one leads to the measures of every track, read through for each
/// track asked for.
const OF_TRACK: &str = "FROM track_measures WHERE track_id = ?1 AND +family = ?2";

/// Every stored value of every track, by name, then by track.
pub type Measures = HashMap<String, HashMap<i64, f64>>;

impl Library {
    /// Replaces the measures of `family` of track `id` with `values`.
    pub fn save_measures(&mut self, id: i64, family: &str, values: &[(&str, f64)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(&format!("DELETE {OF_TRACK}"), params![id, family])?;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO track_measures (track_id, family, name, value)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (name, value) in values.iter().filter(|(_, v)| v.is_finite()) {
                insert.execute(params![id, family, name, value])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every stored measure.
    pub fn measures(&self) -> Result<Measures> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, name, value FROM track_measures")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f64>(2)?,
            ))
        })?;
        let mut out = Measures::new();
        for row in rows {
            let (id, name, value) = row?;
            out.entry(name).or_default().insert(id, value);
        }
        Ok(out)
    }

    /// The tracks with at least one measure of `family`.
    pub fn measured(&self, family: &str) -> Result<HashSet<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT track_id FROM track_measures WHERE family = ?1")?;
        let rows = stmt.query_map(params![family], |r| r.get::<_, i64>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Those of `tracks` with at least one measure of `family`.
    pub fn measured_of(&self, family: &str, tracks: &[i64]) -> Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT EXISTS (SELECT 1 {OF_TRACK})"))?;
        let mut out = Vec::new();
        for &id in tracks {
            if stmt.query_row(params![id, family], |r| r.get::<_, bool>(0))? {
                out.push(id);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(lib: &mut Library, path: &str) -> i64 {
        lib.add_read_files(vec![(path.into(), crate::FileFacts::default())])
            .unwrap()[0]
            .unwrap()
    }

    #[test]
    fn a_family_is_replaced_without_touching_the_others() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = track(&mut lib, "/music/a.mp3");
        lib.save_measures(id, "signal", &[("loudness", 0.2), ("melodic", 0.5)])
            .unwrap();
        lib.save_measures(id, "words", &[("valence", 6.0)]).unwrap();
        lib.save_measures(id, "signal", &[("loudness", 0.3)])
            .unwrap();
        let m = lib.measures().unwrap();
        assert_eq!(m["loudness"][&id], 0.3);
        assert!(!m.contains_key("melodic"), "the old family is gone");
        assert_eq!(m["valence"][&id], 6.0);
        assert_eq!(lib.measured("words").unwrap(), HashSet::from([id]));
        assert!(lib.measured("other").unwrap().is_empty());
        assert_eq!(lib.measured_of("words", &[id, id + 1]).unwrap(), [id]);
        assert_eq!(lib.measured_of("other", &[id]).unwrap(), [0; 0]);
    }

    #[test]
    fn one_tracks_measures_are_looked_up_by_the_track() {
        let lib = Library::open_in_memory().unwrap();
        for what in ["SELECT 1", "DELETE"] {
            let plan: String = lib
                .conn
                .query_row(
                    &format!("EXPLAIN QUERY PLAN {what} {OF_TRACK}"),
                    params![1, "signal"],
                    |r| r.get(3),
                )
                .unwrap();
            assert!(plan.contains("(track_id=?)"), "{what}: {plan}");
        }
    }

    #[test]
    fn measures_leave_with_their_track_and_skip_non_numbers() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = track(&mut lib, "/music/a.mp3");
        lib.save_measures(id, "signal", &[("a", f64::NAN), ("b", 1.0)])
            .unwrap();
        assert_eq!(lib.measures().unwrap().len(), 1);
        lib.delete_tracks(&[id]).unwrap();
        assert!(lib.measures().unwrap().is_empty());
    }
}
