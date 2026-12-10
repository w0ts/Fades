//! Numbers that describe how a track sounds and how it is built, for
//! matching tracks with each other: where the energy sits in the spectrum
//! and how much it moves, how tonal the track is, how busy, how it repeats
//! and changes over the bars, and what its bassline does.
//!
//! Each measure has a stable name (the library keeps them by name). They
//! are read from the mono signal at the analysis rate; the ones counted in
//! bars need the track's tempo and are left out without one.

mod bassline;
mod cqt;
mod onsets;
mod rate;
mod separation;
mod spectra;
mod structure;
pub mod words;

use crate::signal::ANALYSIS_RATE;

/// Every measure [`measure`] can give, by name.
pub const NAMES: [&str; 24] = [
    "spectral_centroid",
    "hfc",
    "low_energy",
    "mid_energy",
    "bassiness",
    "low_dynamics",
    "mid_dynamics",
    "high_dynamics",
    "dynamic_complexity",
    "loudness",
    "danceability",
    "melodic",
    "onset_density",
    "loop_1bar",
    "loop_4bar",
    "sameness",
    "evolution",
    "sections_per_min",
    "bass_notes_per_bar",
    "bass_range",
    "bass_jump",
    "bass_rest",
    "bass_is_major",
    "bounce",
];

/// Where the bassline is read: two octaves up from C1 (32.7 Hz).
const BASS_LOW_HZ: f64 = 32.703_195_662_574_83;
const BASS_SEMITONES: usize = 24;
/// The stretch of the track the bassline is read from, around the middle.
const BASS_WINDOW_S: usize = 120;
/// Mel-cepstrum coefficients the bar structure is read from.
const CEPSTRUM: usize = 20;
/// Bands: below `LOW_HZ` is bass, from `HIGH_HZ` up is air.
const LOW_HZ: f64 = 200.0;
const HIGH_HZ: f64 = 5000.0;

pub use rate::{MonoStream, mono};

/// The measures of `track`, by name; see [`measure`].
pub fn measure_track(track: &fades_decode::Track, bpm: Option<f64>) -> Vec<(&'static str, f64)> {
    measure(&mono(track), bpm)
}

/// The measures of `mono` (at the analysis rate, from [`mono`]), by name. `bpm` is the
/// track's tempo; without one the bar-counted measures are left out.
pub fn measure(mono: &[f32], bpm: Option<f64>) -> Vec<(&'static str, f64)> {
    if mono.len() < spectra::FFT {
        return Vec::new();
    }
    let rate = f64::from(ANALYSIS_RATE);
    let mags = spectra::magnitudes(mono);
    let mut out = spectrum_measures(&mags, rate);
    out.extend(level_measures(mono));
    let mel = spectra::mel_db(&mags, rate);
    drop(mags);
    let envelope = onsets::envelope(&mel);
    if let Some(d) = onsets::pulse_regularity(&envelope, ANALYSIS_RATE) {
        out.push(("danceability", d));
    }
    out.push(("melodic", separation::tonal_share(mono, ANALYSIS_RATE)));
    if let Some(bpm) = bpm.filter(|b| *b > 0.0) {
        out.extend(shape_measures(mono, &mel, &envelope, bpm));
    }
    out
}

fn mean_std(values: &[f64]) -> (f64, f64) {
    let n = values.len().max(1) as f64;
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    (mean, var.sqrt())
}

/// Brightness and the energy and movement of the three bands.
fn spectrum_measures(mags: &[Vec<f32>], rate: f64) -> Vec<(&'static str, f64)> {
    let bins = spectra::FFT / 2 + 1;
    let hz: Vec<f64> = (0..bins)
        .map(|k| spectra::bin_hz(k, rate, spectra::FFT))
        .collect();
    let centroid: Vec<f64> = mags
        .iter()
        .map(|frame| {
            let total: f64 = frame.iter().map(|m| f64::from(*m)).sum();
            let scale = if total < f64::from(f32::MIN_POSITIVE) {
                1.0
            } else {
                total
            };
            frame
                .iter()
                .zip(&hz)
                .map(|(m, f)| f64::from(*m) / scale * f)
                .sum()
        })
        .collect();
    let band = |lo: f64, hi: f64| -> Vec<f64> {
        let ks: Vec<usize> = (0..bins).filter(|&k| hz[k] >= lo && hz[k] < hi).collect();
        mags.iter()
            .map(|frame| ks.iter().map(|&k| f64::from(frame[k])).sum::<f64>() / ks.len() as f64)
            .collect()
    };
    let (low, low_moves) = mean_std(&band(f64::NEG_INFINITY, LOW_HZ));
    let (mid, mid_moves) = mean_std(&band(LOW_HZ, HIGH_HZ));
    let (high, high_moves) = mean_std(&band(HIGH_HZ, f64::INFINITY));
    vec![
        ("spectral_centroid", mean_std(&centroid).0 / (rate / 2.0)),
        ("low_energy", low),
        ("mid_energy", mid),
        ("hfc", high),
        ("bassiness", low / (low + mid + high + 1e-8)),
        ("low_dynamics", low_moves),
        ("mid_dynamics", mid_moves),
        ("high_dynamics", high_moves),
    ]
}

/// The level of each frame (root mean square over the window, centred,
/// silence beyond the ends): how much it moves and its mean.
fn level_measures(y: &[f32]) -> Vec<(&'static str, f64)> {
    let half = (spectra::FFT / 2) as isize;
    let levels: Vec<f64> = (0..spectra::frame_count(y.len(), spectra::HOP))
        .map(|f| {
            let start = (f * spectra::HOP) as isize - half;
            let power: f64 = (start..start + spectra::FFT as isize)
                .filter_map(|i| usize::try_from(i).ok().and_then(|i| y.get(i)))
                .map(|s| f64::from(*s).powi(2))
                .sum();
            (power / spectra::FFT as f64).sqrt()
        })
        .collect();
    let (mean, std) = mean_std(&levels);
    vec![("dynamic_complexity", std), ("loudness", mean)]
}

/// The measures counted in bars: busyness, structure and bassline.
fn shape_measures(
    y: &[f32],
    mel: &[Vec<f32>],
    envelope: &[f32],
    bpm: f64,
) -> Vec<(&'static str, f64)> {
    let fps = f64::from(ANALYSIS_RATE) / spectra::HOP as f64;
    let mut out = Vec::new();
    let found = onsets::onsets(envelope, ANALYSIS_RATE).len();
    if let Some(d) = structure::onsets_per_bar(found, envelope.len(), bpm, fps) {
        out.push(("onset_density", d));
    }
    let cepstrum = spectra::cepstrum(mel, CEPSTRUM);
    if let Some(s) = structure::analyse(&cepstrum, bpm, fps) {
        out.extend([
            ("loop_1bar", s.loop_1),
            ("loop_4bar", s.loop_4),
            ("sameness", s.sameness),
            ("evolution", s.evolution),
            ("sections_per_min", s.sections_per_min),
        ]);
    }
    let rate = ANALYSIS_RATE as usize;
    let half = rate * BASS_WINDOW_S / 2;
    let mid = y.len() / 2;
    let segment = if y.len() > rate {
        &y[mid.saturating_sub(half)..(mid + half).min(y.len())]
    } else {
        y
    };
    let low = cqt::magnitudes(
        segment,
        f64::from(ANALYSIS_RATE),
        spectra::HOP,
        BASS_LOW_HZ,
        BASS_SEMITONES,
    );
    let low = separation::sustained_part(&low);
    let sixteenth = 60.0 / bpm / 4.0 * fps;
    let notes = bassline::notes(&low, sixteenth);
    let mut weight = [0.0f64; 12];
    for frame in &low {
        for (k, v) in frame.iter().enumerate() {
            weight[k % 12] += f64::from(*v);
        }
    }
    let line = bassline::analyse(&notes, &weight);
    out.extend([
        ("bass_notes_per_bar", line.notes_per_bar),
        ("bass_range", line.range),
        ("bass_jump", line.mean_jump),
        ("bass_rest", line.rest),
        ("bounce", line.notes_per_bar * line.range),
    ]);
    if let Some(major) = line.major {
        out.push(("bass_is_major", f64::from(u8::from(major))));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four seconds of a kick on every beat at 120 BPM over a held bass note.
    fn groove(seconds: usize) -> Vec<f32> {
        let rate = ANALYSIS_RATE as usize;
        (0..rate * seconds)
            .map(|i| {
                let t = i as f64 / rate as f64;
                let beat = (t * 2.0).fract();
                let kick = if beat < 0.05 {
                    (1.0 - beat / 0.05) * (2.0 * std::f64::consts::PI * 60.0 * t).sin()
                } else {
                    0.0
                };
                let bass = 0.3 * (2.0 * std::f64::consts::PI * 55.0 * t).sin();
                (0.5 * kick + bass) as f32
            })
            .collect()
    }

    #[test]
    fn every_named_measure_comes_out_and_only_those() {
        let got = measure(&groove(40), Some(120.0));
        for (name, value) in &got {
            assert!(NAMES.contains(name), "{name}");
            assert!(value.is_finite(), "{name} = {value}");
        }
        let names: Vec<&str> = got.iter().map(|(n, _)| *n).collect();
        for name in NAMES.iter().filter(|n| **n != "bass_is_major") {
            assert!(names.contains(name), "{name} missing");
        }
    }

    #[test]
    fn without_a_tempo_the_bar_measures_are_left_out() {
        let got = measure(&groove(10), None);
        let names: Vec<&str> = got.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"melodic") && names.contains(&"danceability"));
        assert!(!names.contains(&"loop_4bar") && !names.contains(&"bass_range"));
        assert_eq!(measure(&[0.0; 100], Some(120.0)), Vec::new());
    }

    #[test]
    fn a_held_bass_note_reads_as_one_note() {
        let got = measure(&groove(40), Some(120.0));
        let get = |n: &str| got.iter().find(|(k, _)| *k == n).unwrap().1;
        assert!(get("bass_range") < 1.0, "{}", get("bass_range"));
        assert!(get("bassiness") > 0.3, "{}", get("bassiness"));
        assert!(get("danceability") > 0.5, "{}", get("danceability"));
    }
}
