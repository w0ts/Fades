//! Stored tempos found at twice their speed, given at half once.

use crate::{Library, Result};

const FOLDED_KEY: &str = "tempos_folded_below_155";

impl Library {
    /// Halves, once per library, every stored tempo of `max` BPM or more
    /// (again until it is under `max`), so tempos stored before the
    /// automatic range was given within 78-155 BPM read like new ones. A
    /// halved tempo keeps its grid anchor, which stays on a beat. Locked
    /// grids and tracks whose tempo changes are kept; the automatic cues found
    /// on the same grid follow. Returns how many
    /// tracks changed; 0 on every later call.
    pub fn fold_fast_tempos(&mut self, max: f64) -> Result<usize> {
        let done: Option<String> = rusqlite::OptionalExtension::optional(self.conn.query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [FOLDED_KEY],
            |r| r.get(0),
        ))?;
        if done.is_some() || max <= 0.0 {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM tracks WHERE bpm >= ?1 AND locked = 0 AND grid_map IS NULL",
            )?;
            stmt.query_map([max], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        loop {
            // The drops and breaks found on the same grid follow it.
            tx.execute(
                "UPDATE automatic_cue_grids SET bpm = bpm / 2 WHERE track_id IN \
                 (SELECT id FROM tracks WHERE bpm >= ?1 AND locked = 0 AND grid_map IS NULL \
                  AND abs(tracks.bpm - automatic_cue_grids.bpm) < 1e-9)",
                [max],
            )?;
            let halved = tx.execute(
                "UPDATE tracks SET bpm = bpm / 2, dirty = 1 \
                 WHERE bpm >= ?1 AND locked = 0 AND grid_map IS NULL",
                [max],
            )?;
            if halved == 0 {
                break;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')",
            [FOLDED_KEY],
        )?;
        tx.commit()?;
        Ok(ids.len())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::{FileFacts, Library};

    fn with_tempos(tempos: &[f64]) -> (Library, Vec<i64>) {
        let mut lib = Library::open_in_memory().unwrap();
        let files = (0..tempos.len())
            .map(|i| (PathBuf::from(format!("/m/{i}.mp3")), FileFacts::default()))
            .collect();
        let ids: Vec<i64> = lib
            .add_read_files(files)
            .unwrap()
            .into_iter()
            .map(Option::unwrap)
            .collect();
        for (id, bpm) in ids.iter().zip(tempos) {
            lib.conn
                .execute(
                    "UPDATE tracks SET bpm = ?2, grid_anchor_s = 0.5 WHERE id = ?1",
                    rusqlite::params![id, bpm],
                )
                .unwrap();
        }
        (lib, ids)
    }

    fn bpm(lib: &Library, id: i64) -> f64 {
        lib.track(id).unwrap().unwrap().bpm.unwrap()
    }

    #[test]
    fn fast_tempos_are_halved_once_and_locked_grids_kept() {
        let (mut lib, ids) = with_tempos(&[210.0, 174.0, 128.0, 320.0, 200.0]);
        lib.set_locked(&[ids[4]], true).unwrap();
        assert_eq!(lib.fold_fast_tempos(155.0).unwrap(), 3);
        let now: Vec<f64> = ids.iter().map(|&id| bpm(&lib, id)).collect();
        assert_eq!(now, [105.0, 87.0, 128.0, 80.0, 200.0]);
        let anchor = lib.track(ids[0]).unwrap().unwrap().grid_anchor_s;
        assert_eq!(anchor, Some(0.5), "the grid anchor stays");
        lib.conn
            .execute("UPDATE tracks SET bpm = 180 WHERE id = ?1", [ids[2]])
            .unwrap();
        assert_eq!(lib.fold_fast_tempos(155.0).unwrap(), 0, "once per library");
        assert_eq!(bpm(&lib, ids[2]), 180.0);
    }

    #[test]
    fn the_automatic_cues_follow_their_grid() {
        use crate::automatic_cues::AutomaticCues;
        let (mut lib, ids) = with_tempos(&[480.0, 200.0]);
        let found = |bpm| AutomaticCues {
            grid: Some((bpm, 0.5)),
            map: None,
            cues: Vec::new(),
        };
        lib.save_automatic_cues(ids[0], &found(480.0)).unwrap();
        lib.save_automatic_cues(ids[1], &found(150.0)).unwrap();
        lib.fold_fast_tempos(155.0).unwrap();
        let grid = |id: i64| -> f64 {
            lib.conn
                .query_row(
                    "SELECT bpm FROM automatic_cue_grids WHERE track_id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!((bpm(&lib, ids[0]), grid(ids[0])), (120.0, 120.0));
        assert_eq!(grid(ids[1]), 150.0, "found on another grid: kept");
    }
}
