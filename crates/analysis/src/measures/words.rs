//! What the audio-similarity model hears in a track, in words: its sound
//! vector compared with the vectors of written descriptions ("energetic
//! party music…" against its opposite, nine moods from dark to euphoric,
//! fifty styles). The description vectors were made once by the text half
//! of the same model and ship in `data/sound_words.f32`.

/// The description vectors, 512 values each, little-endian: six pairs
/// (describes, opposite), nine drive levels, nine moods, then the styles.
const WORDS: &[u8] = include_bytes!("../../data/sound_words.f32");
/// Values in each vector.
const DIMENSIONS: usize = 512;
/// How sharply the likenesses are turned into odds.
const TEMPERATURE: f32 = 0.07;
/// How many styles a track keeps.
pub const TOP_STYLES: usize = 3;

/// The yes/no questions, in the order of their pairs.
pub const QUESTIONS: [&str; 6] = [
    "mood_party",
    "mood_aggressive",
    "mood_happy",
    "mood_relaxed",
    "is_vocal",
    "is_electronic",
];
/// The two scales from 1 to 9, in the order of their nine anchors.
pub const SCALES: [&str; 2] = ["arousal", "valence"];
const ANCHORS: usize = 9;

/// The styles, in the order of their vectors.
pub const STYLES: [&str; 50] = [
    "Techno",
    "House",
    "Tech House",
    "Deep House",
    "Minimal Techno",
    "Melodic Techno",
    "Acid Techno",
    "Industrial Techno",
    "Trance",
    "Progressive Trance",
    "Psytrance",
    "Ambient",
    "Drone",
    "Dark Ambient",
    "Noise",
    "Electro",
    "Electronica",
    "IDM",
    "Downtempo",
    "Trip Hop",
    "Drum n Bass",
    "Jungle",
    "Breakbeat",
    "UK Garage",
    "Dubstep",
    "Dub",
    "Reggae",
    "Hip Hop",
    "Funk",
    "Soul",
    "Disco",
    "Nu-Disco",
    "Italo Disco",
    "Afrobeat",
    "Afro House",
    "Latin",
    "Salsa",
    "Cumbia",
    "Electronic",
    "Experimental",
    "Pop",
    "Indie Pop",
    "Rock",
    "Punk",
    "Metal",
    "Jazz",
    "Blues",
    "Classical",
    "New Age",
    "World",
];

/// The `i`th description vector.
fn word(i: usize) -> impl Iterator<Item = f32> {
    let start = i * DIMENSIONS * 4;
    WORDS[start..start + DIMENSIONS * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
}

fn likeness(sound: &[f32], i: usize) -> f32 {
    sound.iter().zip(word(i)).map(|(a, b)| a * b).sum()
}

/// The odds of each of `likeness` (already divided by the temperature).
fn odds(logits: &[f32]) -> Vec<f32> {
    let top = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let e: Vec<f32> = logits.iter().map(|l| (l - top).exp()).collect();
    let sum: f32 = e.iter().sum();
    e.iter().map(|v| v / sum).collect()
}

/// What `sound` (a sound vector) says about the track: each question's
/// odds of "yes" (0 to 1), each scale's position (1 to 9), and the
/// `TOP_STYLES` likeliest styles with their odds, likeliest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    pub answers: Vec<(&'static str, f64)>,
    pub styles: Vec<(&'static str, f64)>,
}

pub fn heard(sound: &[f32]) -> Option<Heard> {
    if sound.len() != DIMENSIONS {
        return None;
    }
    let mut answers = Vec::new();
    for (q, name) in QUESTIONS.iter().enumerate() {
        let p = odds(&[
            likeness(sound, 2 * q) / TEMPERATURE,
            likeness(sound, 2 * q + 1) / TEMPERATURE,
        ]);
        answers.push((*name, f64::from(p[0])));
    }
    let scales_from = 2 * QUESTIONS.len();
    for (s, name) in SCALES.iter().enumerate() {
        let logits: Vec<f32> = (0..ANCHORS)
            .map(|a| likeness(sound, scales_from + s * ANCHORS + a) / TEMPERATURE)
            .collect();
        let position: f32 = odds(&logits)
            .iter()
            .enumerate()
            .map(|(a, w)| w * (1.0 + 8.0 * a as f32 / (ANCHORS - 1) as f32))
            .sum();
        answers.push((*name, f64::from(position)));
    }
    let styles_from = scales_from + SCALES.len() * ANCHORS;
    let logits: Vec<f32> = (0..STYLES.len())
        .map(|g| likeness(sound, styles_from + g) / TEMPERATURE)
        .collect();
    let p = odds(&logits);
    let mut order: Vec<usize> = (0..STYLES.len()).collect();
    order.sort_by(|&a, &b| p[a].total_cmp(&p[b]));
    let styles = order
        .iter()
        .rev()
        .take(TOP_STYLES)
        .map(|&g| (STYLES[g], f64::from(p[g])))
        .collect();
    Some(Heard { answers, styles })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_vectors_are_whole_and_of_unit_length() {
        let count = 2 * QUESTIONS.len() + SCALES.len() * ANCHORS + STYLES.len();
        assert_eq!(WORDS.len(), count * DIMENSIONS * 4);
        for i in 0..count {
            let norm: f32 = word(i).map(|v| v * v).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 1e-3, "vector {i}: {norm}");
        }
    }

    #[test]
    fn a_description_hears_itself() {
        let party: Vec<f32> = word(0).collect();
        let h = heard(&party).unwrap();
        assert_eq!(h.answers[0].0, "mood_party");
        assert!(h.answers[0].1 > 0.9, "{:?}", h.answers[0]);
        let techno: Vec<f32> = word(2 * QUESTIONS.len() + 18).collect();
        let h = heard(&techno).unwrap();
        assert_eq!(h.styles[0].0, "Techno");
        assert_eq!(h.styles.len(), TOP_STYLES);
        assert!(h.answers.iter().all(|(_, v)| v.is_finite()));
        assert!(heard(&[0.0; 3]).is_none());
    }
}
