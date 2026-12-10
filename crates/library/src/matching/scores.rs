//! How close one track is to another on each dimension, 0 to 100.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

/// Full tempo score within this many percent.
pub const TEMPO_PLATEAU: f64 = 5.0;
/// No tempo score from this many percent.
pub const TEMPO_ZERO: f64 = 25.0;

/// How a candidate's tempo is played against the source's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factor {
    AsIs,
    Double,
    Half,
}

/// The tempo score of `bpm` against `source`: full on the plateau, then a
/// straight fall to nothing.
pub fn tempo_score(source: f64, bpm: f64) -> f64 {
    if source <= 0.0 || bpm <= 0.0 {
        return 0.0;
    }
    let pct = (bpm - source).abs() / source * 100.0;
    if pct <= TEMPO_PLATEAU {
        100.0
    } else {
        ((1.0 - (pct - TEMPO_PLATEAU) / (TEMPO_ZERO - TEMPO_PLATEAU)) * 100.0).max(0.0)
    }
}

/// The best of playing `bpm` as it is, doubled or halved (ties to the
/// first): the score, the tempo played and how.
pub fn best_tempo(source: f64, bpm: f64) -> (f64, f64, Factor) {
    if source <= 0.0 || bpm <= 0.0 {
        return (0.0, bpm.max(0.0), Factor::AsIs);
    }
    let mut best = (tempo_score(source, bpm), bpm, Factor::AsIs);
    for (played, factor) in [(bpm * 2.0, Factor::Double), (bpm / 2.0, Factor::Half)] {
        let s = tempo_score(source, played);
        if s > best.0 {
            best = (s, played, factor);
        }
    }
    best
}

/// A key's place on the wheel of fifths (0..12, the relative major and
/// minor sharing a place) and its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Wheel {
    pub place: u8,
    pub minor: bool,
}

impl Wheel {
    /// From a key number: 0..12 major from C, 12..24 minor from C.
    pub fn of(key: u8) -> Option<Self> {
        if key >= 24 {
            return None;
        }
        let minor = key >= 12;
        let tonic = key % 12;
        let major_tonic = if minor { (tonic + 3) % 12 } else { tonic };
        Some(Self {
            place: (major_tonic * 7) % 12,
            minor,
        })
    }

    /// The key `semitones` higher: seven places per semitone, same mode.
    #[must_use]
    pub fn shifted(self, semitones: i32) -> Self {
        Self {
            place: (i32::from(self.place) + semitones * 7).rem_euclid(12) as u8,
            ..self
        }
    }

    /// Places round the wheel the short way (0..6), and whether the mode is
    /// the same.
    pub fn gap(self, other: Self) -> (u8, bool) {
        let d = self.place.abs_diff(other.place);
        (d.min(12 - d), self.minor == other.minor)
    }
}

/// The key number `semitones` higher, same mode.
pub fn shifted_key(key: u8, semitones: i32) -> u8 {
    let base = if key >= 12 { 12 } else { 0 };
    base + (i32::from(key % 12) + semitones).rem_euclid(12) as u8
}

const SAME_MODE: [f64; 7] = [100.0, 90.0, 40.0, 32.0, 24.0, 16.0, 8.0];
const OTHER_MODE: [f64; 7] = [75.0, 50.0, 34.0, 27.0, 20.0, 13.0, 6.0];

/// Every key score there is, highest first.
pub fn key_levels() -> Vec<f64> {
    let mut all: Vec<f64> = SAME_MODE.iter().chain(&OTHER_MODE).copied().collect();
    all.sort_by(|a, b| b.total_cmp(a));
    all.dedup();
    all
}

/// What a semitone of key shift costs, in score: a neighbour on the wheel
/// that needs none (90) still beats a perfect match that needs one.
pub const SHIFT_COST: f64 = 12.0;
/// The most semitones a key shift may reach out of the box.
pub const MAX_SHIFT: u8 = 3;
/// The most semitones the setting allows.
pub const MAX_SHIFT_RANGE: u8 = 5;

/// How close two keys are, 0 to 100.
pub fn key_score(source: Wheel, candidate: Wheel) -> f64 {
    let (d, same) = source.gap(candidate);
    if same {
        SAME_MODE[d as usize]
    } else {
        OTHER_MODE[d as usize]
    }
}

/// The best shift of `candidate` within `limit` semitones (ties to the
/// smaller one, then to none) and its score, each semitone costing
/// [`SHIFT_COST`].
pub fn best_shift(source: Wheel, candidate: Wheel, limit: u8) -> (i32, f64) {
    let limit = i32::from(limit);
    let mut shifts: Vec<i32> = (-limit..=limit).collect();
    shifts.sort_by_key(|s| s.abs());
    let mut best = (0, -1.0);
    for s in shifts {
        let score = key_score(source, candidate.shifted(s)) - f64::from(s.abs()) * SHIFT_COST;
        if score > best.1 {
            best = (s, score);
        }
    }
    (best.0, best.1.max(0.0))
}

/// Whether two keys mix by the classic rule: the same place or a
/// neighbouring one, either mode.
pub fn harmonic(source: Wheel, candidate: Wheel) -> bool {
    source.gap(candidate).0 <= 1
}

/// How close `value` is to `target` (both 0..1): a bell of width `sigma`.
pub fn closeness(value: f64, target: f64, sigma: f64) -> f64 {
    let d = value - target;
    (-(d * d) / (2.0 * sigma * sigma)).exp() * 100.0
}

const STOPWORDS: [&str; 4] = ["and", "the", "of", "feat"];

/// The words of a genre: lower case, two letters or more, without the
/// little words.
pub fn genre_words(genre: &str) -> HashSet<String> {
    genre
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2 && !STOPWORDS.contains(w))
        .map(str::to_owned)
        .collect()
}

/// How much each word weighs among `documents` genres, counted in `counts`:
/// rare words weigh more, a word in every one still weighs about 1.
pub fn word_weights<S: BuildHasher>(
    counts: &HashMap<String, usize, S>,
    documents: usize,
) -> HashMap<String, f64> {
    if documents == 0 {
        return HashMap::new();
    }
    let n = documents as f64;
    counts
        .iter()
        .map(|(w, c)| (w.clone(), ((n + 1.0) / (*c as f64 + 1.0)).ln() + 1.0))
        .collect()
}

/// The weight of the source's words the candidate shares, 0..1; `None`
/// when either has no words.
pub fn shared_words<S: BuildHasher, W: BuildHasher>(
    source: &HashSet<String, S>,
    candidate: &HashSet<String, S>,
    weights: &HashMap<String, f64, W>,
) -> Option<f64> {
    if source.is_empty() || candidate.is_empty() {
        return None;
    }
    let weight = |w: &String| weights.get(w).copied().unwrap_or(1.0);
    let total: f64 = source.iter().map(weight).sum();
    if total <= 0.0 {
        return None;
    }
    let shared: f64 = source.intersection(candidate).map(weight).sum();
    Some((shared / total).clamp(0.0, 1.0))
}

/// How alike two style mixes are (name and odds), 0..100; `None` for a
/// candidate without styles.
pub fn style_score(source: &[(String, f64)], candidate: &[(String, f64)]) -> Option<f64> {
    if candidate.is_empty() {
        return None;
    }
    let norm = |v: &[(String, f64)]| v.iter().map(|(_, w)| w * w).sum::<f64>().sqrt();
    let dot: f64 = source
        .iter()
        .filter_map(|(n, a)| candidate.iter().find(|(m, _)| m == n).map(|(_, b)| a * b))
        .sum();
    let (ns, nc) = (norm(source), norm(candidate));
    if dot <= 0.0 || ns == 0.0 || nc == 0.0 {
        return Some(0.0);
    }
    Some((dot / (ns * nc)).clamp(0.0, 1.0) * 100.0)
}

/// How much alike two sounds are below which they count as nothing alike.
pub const SOUND_FLOOR: f64 = 0.20;

/// How alike two sound vectors are, 0..100, through [`SOUND_FLOOR`];
/// `None` when either has no length.
pub fn sound_score(source: &[f32], candidate: &[f32]) -> Option<f64> {
    if source.len() != candidate.len() {
        return None;
    }
    let norm = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    let (ns, nc) = (norm(source), norm(candidate));
    if ns == 0.0 || nc == 0.0 {
        return None;
    }
    let dot: f64 = source
        .iter()
        .zip(candidate)
        .map(|(a, b)| f64::from(*a) * f64::from(*b))
        .sum();
    let cos = dot / ns / nc;
    Some(((cos - SOUND_FLOOR) / (1.0 - SOUND_FLOOR)).max(0.0) * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_holds_then_falls_and_tries_half_and_double() {
        assert_eq!(tempo_score(120.0, 126.0), 100.0);
        assert!((tempo_score(100.0, 115.0) - 50.0).abs() < 1e-9);
        assert_eq!(tempo_score(100.0, 130.0), 0.0);
        assert_eq!(tempo_score(100.0, 0.0), 0.0);
        assert_eq!(best_tempo(140.0, 70.0), (100.0, 140.0, Factor::Double));
        assert_eq!(best_tempo(70.0, 140.0), (100.0, 70.0, Factor::Half));
        assert_eq!(best_tempo(0.0, 140.0).0, 0.0);
    }

    #[test]
    fn the_wheel_puts_relatives_together_and_fifths_next() {
        let c = Wheel::of(0).unwrap();
        let a_minor = Wheel::of(21).unwrap();
        let g = Wheel::of(7).unwrap();
        assert_eq!(c.gap(a_minor), (0, false));
        assert_eq!(c.gap(g), (1, true));
        assert_eq!(key_score(c, g), 90.0);
        assert_eq!(key_score(c, a_minor), 75.0);
        assert!(harmonic(c, g) && !harmonic(c, Wheel::of(2).unwrap()));
        assert_eq!(
            c.shifted(1),
            Wheel::of(1).unwrap(),
            "a semitone is seven places"
        );
        assert_eq!(shifted_key(23, 2), 13);
        assert_eq!(shifted_key(0, -1), 11);
    }

    #[test]
    fn a_shift_must_buy_something() {
        let c = Wheel::of(0).unwrap();
        assert_eq!(best_shift(c, Wheel::of(7).unwrap(), 3), (0, 90.0));
        assert_eq!(best_shift(c, Wheel::of(1).unwrap(), 3), (-1, 88.0));
        assert_eq!(best_shift(c, Wheel::of(1).unwrap(), 0).0, 0);
        assert_eq!(key_levels()[..3], [100.0, 90.0, 75.0]);
    }

    #[test]
    fn the_shift_found_for_several_key_pairs() {
        let key = |k| Wheel::of(k).unwrap();
        // A minor against B flat minor: a semitone down, same mode.
        assert_eq!(best_shift(key(21), key(22), 3), (-1, 88.0));
        // C major against B minor: two down lands on the relative minor.
        assert_eq!(best_shift(key(0), key(23), 3), (-2, 51.0));
        // Across the octave: B against C and C against B.
        assert_eq!(best_shift(key(11), key(0), 3), (-1, 88.0));
        assert_eq!(best_shift(key(0), key(11), 3), (1, 88.0));
        // A tritone away: one either way is as good, down wins; a wider
        // range does not reach further, the cost grows faster.
        assert_eq!(best_shift(key(0), key(6), 3), (-1, 78.0));
        assert_eq!(best_shift(key(0), key(6), 6), (-1, 78.0));
        // Already in key, major or minor: no shift.
        assert_eq!(best_shift(key(9), key(9), 3), (0, 100.0));
        assert_eq!(best_shift(key(21), key(0), 3), (0, 75.0));
        assert_eq!(Wheel::of(24), None, "no key, nothing to shift");
    }

    #[test]
    fn rare_genre_words_weigh_more() {
        let src = genre_words("Techno, Minimal & the Dub");
        assert_eq!(src.len(), 3);
        let counts = HashMap::from([("techno".to_owned(), 9), ("dub".to_owned(), 1)]);
        let w = word_weights(&counts, 10);
        let dub = shared_words(&src, &genre_words("dub"), &w).unwrap();
        let techno = shared_words(&src, &genre_words("techno"), &w).unwrap();
        assert!(dub > techno);
        assert_eq!(shared_words(&src, &HashSet::new(), &w), None);
        assert_eq!(shared_words(&src, &genre_words("Jazz"), &w), Some(0.0));
    }

    #[test]
    fn styles_and_sounds() {
        let a = vec![("techno".to_owned(), 0.5), ("house".to_owned(), 0.2)];
        assert!((style_score(&a, &a).unwrap() - 100.0).abs() < 1e-9);
        assert_eq!(style_score(&a, &[("jazz".to_owned(), 0.3)]), Some(0.0));
        assert_eq!(style_score(&a, &[]), None);
        assert_eq!(sound_score(&[1.0, 0.0], &[1.0, 0.0]), Some(100.0));
        assert_eq!(sound_score(&[1.0, 0.0], &[0.0, 1.0]), Some(0.0));
        assert_eq!(sound_score(&[0.0, 0.0], &[0.0, 1.0]), None);
        assert!((closeness(0.5, 0.5, 0.4) - 100.0).abs() < 1e-12);
    }
}
