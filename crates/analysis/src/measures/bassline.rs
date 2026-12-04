//! What the bassline does: read one note per sixteenth off the beat grid
//! (the loudest semitone of the low end in that slot, or a rest), then how
//! often it changes, how far it travels and whether its third is major.

/// A pitch class must carry this share of the notes to count as played.
const PRESENT: f64 = 0.05;
/// The third must weigh this much of the root to call the line major or minor.
const THIRD_MIN: f64 = 0.15;
/// A slot quieter than this share of the median slot is a rest.
const REST_BELOW: f64 = 0.45;

/// The shape of a bassline, in semitones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BassLine {
    /// Note changes per bar.
    pub notes_per_bar: f64,
    /// Pitch classes that carry real weight.
    pub distinct: usize,
    /// How far the line travels, 5th to 95th percentile.
    pub range: f64,
    /// The mean interval when it moves.
    pub mean_jump: f64,
    /// Share of slots with no bass.
    pub rest: f64,
    /// Whether the third above the root is major; `None` without one.
    pub major: Option<bool>,
}

fn median(values: &[f64]) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        return f64::NAN;
    }
    if n % 2 == 1 {
        v[n / 2]
    } else {
        f64::midpoint(v[n / 2 - 1], v[n / 2])
    }
}

/// The value below which `q` percent of `sorted` lies, interpolating.
fn percentile(sorted: &[f64], q: f64) -> f64 {
    let at = q / 100.0 * (sorted.len() - 1) as f64;
    let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (at - lo as f64)
}

/// One note per slot of `frames_per_slot` frames of `cqt` (frames of
/// semitone bins): the loudest bin of the slot's mean, or a rest.
pub fn notes(cqt: &[Vec<f32>], frames_per_slot: f64) -> Vec<Option<usize>> {
    if cqt.is_empty() || cqt[0].is_empty() || frames_per_slot <= 0.0 {
        return Vec::new();
    }
    let energy: Vec<f64> = cqt
        .iter()
        .map(|f| f.iter().map(|v| f64::from(*v)).sum())
        .collect();
    let floor = median(&energy) * REST_BELOW;
    let slots = ((cqt.len() as f64 / frames_per_slot) as usize).max(1);
    let bins = cqt[0].len();
    (0..slots)
        .map(|i| {
            let a = (i as f64 * frames_per_slot) as usize;
            let b = (a + 1).max(((i + 1) as f64 * frames_per_slot) as usize);
            let span = &cqt[a.min(cqt.len())..b.min(cqt.len())];
            let mean: Vec<f64> = (0..bins)
                .map(|k| span.iter().map(|f| f64::from(f[k])).sum::<f64>() / span.len() as f64)
                .collect();
            let loudest = (0..bins).fold(0, |best, k| if mean[k] > mean[best] { k } else { best });
            (mean.iter().sum::<f64>() > floor).then_some(loudest)
        })
        .collect()
}

/// Major, minor, or no third worth the name, from the weight of each pitch
/// class (12 values).
fn third(weight: &[f64]) -> Option<bool> {
    if weight.len() != 12 || weight.iter().sum::<f64>() <= 0.0 {
        return None;
    }
    let root = (0..12).fold(0, |best, k| if weight[k] > weight[best] { k } else { best });
    let (minor, major) = (weight[(root + 3) % 12], weight[(root + 4) % 12]);
    if minor.max(major) < weight[root] * THIRD_MIN {
        return None;
    }
    Some(major > minor)
}

/// The shape of the line `notes` (one per sixteenth), with `pitch_weight`
/// the low end's weight per pitch class.
pub fn analyse(notes: &[Option<usize>], pitch_weight: &[f64]) -> BassLine {
    let played: Vec<usize> = notes.iter().flatten().copied().collect();
    let rest = if notes.is_empty() {
        1.0
    } else {
        1.0 - played.len() as f64 / notes.len() as f64
    };
    if played.len() < 4 {
        return BassLine {
            notes_per_bar: 0.0,
            distinct: 0,
            range: 0.0,
            mean_jump: 0.0,
            rest,
            major: None,
        };
    }
    let changes = notes
        .windows(2)
        .filter(|w| w[1].is_some() && w[0] != w[1])
        .count();
    let bars = (notes.len() as f64 / 16.0).max(1e-9);
    let mut sorted: Vec<f64> = played.iter().map(|&n| n as f64).collect();
    sorted.sort_by(f64::total_cmp);
    let jumps: Vec<f64> = played
        .windows(2)
        .map(|w| w[0].abs_diff(w[1]) as f64)
        .filter(|j| *j > 0.0)
        .collect();
    let top = played.iter().copied().max().unwrap_or(0);
    let mut counts = vec![0usize; top + 1];
    for &n in &played {
        counts[n] += 1;
    }
    let distinct = counts
        .iter()
        .filter(|&&c| c as f64 / played.len() as f64 > PRESENT)
        .count();
    BassLine {
        notes_per_bar: changes as f64 / bars,
        distinct,
        range: percentile(&sorted, 95.0) - percentile(&sorted, 5.0),
        mean_jump: if jumps.is_empty() {
            0.0
        } else {
            jumps.iter().sum::<f64>() / jumps.len() as f64
        },
        rest,
        major: third(pitch_weight),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_note_is_one_note_and_no_range() {
        let notes = vec![Some(5); 64];
        let line = analyse(&notes, &[0.0; 12]);
        assert_eq!((line.notes_per_bar, line.range, line.rest), (0.0, 0.0, 0.0));
        assert_eq!(line.distinct, 1);
        assert_eq!(line.major, None);
    }

    #[test]
    fn a_rolling_octave_line_moves_every_slot() {
        let notes: Vec<Option<usize>> = (0..64)
            .map(|i| Some(if i % 2 == 0 { 0 } else { 12 }))
            .collect();
        let line = analyse(&notes, &[0.0; 12]);
        assert!((line.notes_per_bar - 63.0 / 4.0).abs() < 1e-9);
        assert_eq!(line.range, 12.0);
        assert_eq!(line.mean_jump, 12.0);
    }

    #[test]
    fn rests_and_thirds() {
        let notes = [Some(0), None, Some(0), None, Some(0), None, Some(0), None];
        let mut weight = [0.0; 12];
        weight[0] = 1.0;
        weight[4] = 0.5;
        let line = analyse(&notes, &weight);
        assert_eq!(line.rest, 0.5);
        assert_eq!(line.major, Some(true));
        weight[3] = 0.6;
        assert_eq!(third(&weight), Some(false));
        weight[3] = 0.1;
        weight[4] = 0.1;
        assert_eq!(third(&weight), None);
    }

    #[test]
    fn quiet_slots_are_rests() {
        let loud = vec![0.0, 1.0, 0.0];
        let quiet = vec![0.0, 0.1, 0.0];
        let cqt = vec![
            loud.clone(),
            loud.clone(),
            quiet.clone(),
            quiet,
            loud.clone(),
            loud,
        ];
        let cqt: Vec<Vec<f32>> = cqt
            .into_iter()
            .map(|f| f.into_iter().map(|v: f64| v as f32).collect())
            .collect();
        assert_eq!(notes(&cqt, 2.0), [Some(1), None, Some(1)]);
    }
}
