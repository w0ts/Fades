//! One sound vector per track, for "sounds like" suggestions. Each vector
//! keeps the name of the model that made it, so vectors of different models
//! are never compared.

use std::collections::HashMap;

use rusqlite::params;

use crate::{Library, Result};

pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS sound_vectors (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    data BLOB NOT NULL
);
";

fn encode(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The vector stored in `data`, or `None` when it is not whole.
fn decode(data: &[u8]) -> Option<Vec<f32>> {
    let (chunks, rest) = data.as_chunks::<4>();
    rest.is_empty()
        .then(|| chunks.iter().map(|c| f32::from_le_bytes(*c)).collect())
}

impl Library {
    pub fn save_sound(&mut self, id: i64, model: &str, vector: &[f32]) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sound_vectors (track_id, model, data) VALUES (?1, ?2, ?3)",
            params![id, model, encode(vector)],
        )?;
        Ok(())
    }

    /// Every stored vector made by `model`, by track.
    pub fn sounds(&self, model: &str) -> Result<HashMap<i64, Vec<f32>>> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, data FROM sound_vectors WHERE model = ?1")?;
        let rows = stmt.query_map(params![model], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, data) = row?;
            if let Some(v) = decode(&data) {
                out.insert(id, v);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_round_trip_by_model_and_leave_with_their_track() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![("/music/a.mp3".into(), crate::FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        lib.save_sound(id, "m1", &[0.25, -1.0]).unwrap();
        assert_eq!(lib.sounds("m1").unwrap()[&id], [0.25, -1.0]);
        assert!(lib.sounds("m2").unwrap().is_empty(), "another model's");
        lib.save_sound(id, "m1", &[0.5]).unwrap();
        assert_eq!(lib.sounds("m1").unwrap()[&id], [0.5], "replaced");
        lib.delete_tracks(&[id]).unwrap();
        assert!(lib.sounds("m1").unwrap().is_empty());
    }

    #[test]
    fn a_cut_vector_is_not_read() {
        assert_eq!(decode(&[0, 0, 128, 63]), Some(vec![1.0]));
        assert_eq!(decode(&[0, 0, 128]), None);
    }
}
