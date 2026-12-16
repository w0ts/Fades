//! One sound vector per track, for "sounds like" suggestions. Each vector
//! keeps the name of the model that made it, so vectors of different models
//! are never compared.

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::{Library, Result};

/// The model whose vectors this version uses (`fades_separate::embed` runs
/// it), and how many numbers one of them has.
pub const MODEL: &str = "clap-htsat-fused";
pub const LEN: usize = 512;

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

/// A vector as bytes: a step of its largest magnitude over 127, then each
/// number in that step as a signed byte (a cosine moves by well under a
/// percent). The step has 16 significant bits (rounded up), so the numbers
/// read back are exact and give the same step and bytes again.
pub(crate) fn quantised(vector: &[f32]) -> (f32, Vec<u8>) {
    let peak = vector.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let scale = if peak > 0.0 {
        f32::from_bits(((peak / 127.0).to_bits() + 0xff) & !0xff)
    } else {
        1.0
    };
    let bytes = vector
        .iter()
        .map(|x| (x / scale).round().clamp(-127.0, 127.0) as i8 as u8)
        .collect();
    (scale, bytes)
}

/// The numbers [`quantised`] gave as bytes.
pub(crate) fn dequantised(scale: f32, bytes: &[u8]) -> Vec<f32> {
    bytes.iter().map(|b| f32::from(*b as i8) * scale).collect()
}

/// A vector as the text that travels to another device: [`quantised`] in
/// base64, the step first. `None` for a vector that says nothing (empty, all
/// zero or not all numbers).
pub fn pack(vector: &[f32]) -> Option<String> {
    let says_something =
        vector.iter().all(|x| x.is_finite()) && vector.iter().any(|x| x.abs() > 0.0);
    let (scale, bytes) = quantised(vector);
    (says_something && scale.is_normal())
        .then(|| BASE64.encode([&scale.to_le_bytes()[..], &bytes].concat()))
}

/// The vector of a text [`pack`] made. `None` for any other text, so what is
/// read always packs to the same text again.
pub fn unpack(text: &str) -> Option<Vec<f32>> {
    let data = BASE64.decode(text).ok()?;
    let (scale, bytes) = data.split_first_chunk::<4>()?;
    let vector = dequantised(f32::from_le_bytes(*scale), bytes);
    (pack(&vector).as_deref() == Some(text)).then_some(vector)
}

/// Stores the vector of track `id`, over the one it has.
pub fn store(conn: &Connection, id: i64, model: &str, vector: &[f32]) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR REPLACE INTO sound_vectors (track_id, model, data) VALUES (?1, ?2, ?3)",
    )?
    .execute(params![id, model, encode(vector)])?;
    Ok(())
}

/// The vector of track `id` made by `model`, when there is one.
pub fn stored(conn: &Connection, id: i64, model: &str) -> Result<Option<Vec<f32>>> {
    let data: Option<Vec<u8>> = conn
        .prepare_cached("SELECT data FROM sound_vectors WHERE track_id = ?1 AND model = ?2")?
        .query_row(params![id, model], |r| r.get(0))
        .optional()?;
    Ok(data.and_then(|d| decode(&d)))
}

impl Library {
    pub fn save_sound(&mut self, id: i64, model: &str, vector: &[f32]) -> Result<()> {
        store(&self.conn, id, model, vector)
    }

    /// The vector of one track made by `model`, when there is one.
    pub fn sound(&self, id: i64, model: &str) -> Result<Option<Vec<f32>>> {
        stored(&self.conn, id, model)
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
        let one = |lib: &Library, model| stored(&lib.conn, id, model).unwrap();
        assert_eq!(one(&lib, "m1"), Some(vec![0.25, -1.0]));
        assert_eq!(one(&lib, "m2"), None, "another model's");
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

    /// Vectors of length 1 that share a part, as the model's do, the same on
    /// every run.
    fn vectors(count: usize) -> Vec<Vec<f32>> {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u32 << 24) as f32 - 0.5
        };
        let mut numbers = || -> Vec<f32> {
            let mut one = || (0..6).map(|_| next()).sum::<f32>();
            (0..LEN).map(|_| one()).collect()
        };
        let shared = numbers();
        (0..count)
            .map(|_| {
                let own = numbers();
                let raw: Vec<f32> = own.iter().zip(&shared).map(|(a, b)| a + b).collect();
                let norm = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
                raw.iter().map(|x| x / norm).collect()
            })
            .collect()
    }

    #[test]
    fn a_vector_that_travelled_packs_to_the_same_text_again() {
        for v in vectors(2_000) {
            let text = pack(&v).unwrap();
            assert_eq!(text.len(), 688, "what one track costs");
            let read = unpack(&text).unwrap();
            assert_eq!(pack(&read).unwrap(), text);
        }
        // Whatever the size of the numbers.
        for bits in (0x0600_0000..0x7e00_0000u32).step_by(99_991) {
            let peak = f32::from_bits(bits);
            let text = pack(&[peak, -peak / 3.0, 0.0]).unwrap();
            assert_eq!(pack(&unpack(&text).unwrap()).unwrap(), text, "{peak}");
        }
    }

    #[test]
    fn packing_barely_changes_how_alike_two_tracks_are() {
        let exact = vectors(300);
        let packed: Vec<Vec<f32>> = exact
            .iter()
            .map(|v| unpack(&pack(v).unwrap()).unwrap())
            .collect();
        let alike = crate::suggest::similarity;
        let (mut most, mut sum, mut pairs) = (0.0f32, 0.0, 0.0);
        for i in 0..exact.len() {
            let itself = alike(&exact[i], &packed[i]);
            assert!((itself - 1.0).abs() < 0.001, "{itself}");
            for j in 0..i {
                let off = (alike(&exact[i], &exact[j]) - alike(&packed[i], &packed[j])).abs();
                most = most.max(off);
                sum += off;
                pairs += 1.0;
            }
        }
        let mean = sum / pairs;
        eprintln!("likeness off by {mean:.5} on average, {most:.5} at most");
        assert!(most < 0.005, "{most}");
    }

    #[test]
    fn only_a_text_that_packs_to_itself_is_read() {
        for nothing in [
            &[][..],
            &[0.0, 0.0],
            &[f32::NAN, 1.0],
            &[f32::INFINITY, 1.0],
        ] {
            assert_eq!(pack(nothing), None, "{nothing:?}");
        }
        let with =
            |scale: f32, bytes: &[u8]| BASE64.encode([&scale.to_le_bytes()[..], bytes].concat());
        assert_eq!(unpack(&with(0.5, &[127, 1])), Some(vec![63.5, 0.5]));
        for bad in [
            String::new(),
            "?".to_owned(),
            BASE64.encode([1, 2]),
            with(0.5, &[]),
            with(0.5, &[3, 1]),
            with(0.1, &[127, 1]),
            with(f32::NAN, &[127, 1]),
            with(-0.5, &[127, 1]),
            with(f32::MAX, &[127, 1]),
        ] {
            assert_eq!(unpack(&bad), None, "{bad:?}");
        }
    }
}
