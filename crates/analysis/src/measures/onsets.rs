//! Where the sound gets louder: the onset envelope (the rise of each mel
//! band from one frame to the next, averaged over the bands), its peaks,
//! and how regular its pulse is.

use super::spectra::{FFT, HOP};

/// The onset envelope of a mel spectrogram in dB (frame by frame): one value
/// per frame, delayed so a rise lines up with the frame it is heard in.
pub fn envelope(mel_db: &[Vec<f32>]) -> Vec<f32> {
    let n = mel_db.len();
    let delay = 1 + FFT / (2 * HOP);
    let mut out = vec![0.0f32; n];
    for t in delay..n {
        let (now, before) = (&mel_db[t - delay + 1], &mel_db[t - delay]);
        let rise: f64 = now
            .iter()
            .zip(before)
            .map(|(a, b)| f64::from((a - b).max(0.0)))
            .sum();
        out[t] = (rise / now.len() as f64) as f32;
    }
    out
}

/// How regular the pulse is: the highest peak of the envelope's
/// self-similarity within four seconds' worth of frames, the zero lag
/// counting 1.
pub fn pulse_regularity(envelope: &[f32], rate: u32) -> Option<f64> {
    let lags = (rate as usize / HOP * 4).min(envelope.len());
    if lags < 2 {
        return None;
    }
    let at = |lag: usize| -> f64 {
        envelope
            .iter()
            .zip(&envelope[lag..])
            .map(|(a, b)| f64::from(*a) * f64::from(*b))
            .sum()
    };
    let zero = at(0);
    let best = (1..lags).map(at).fold(f64::NEG_INFINITY, f64::max);
    Some(best / (zero + 1e-8))
}

/// The settings of [`pick_peaks`].
#[derive(Debug, Clone, Copy)]
pub struct PeakRule {
    pub pre_max: usize,
    pub post_max: usize,
    pub pre_avg: usize,
    pub post_avg: usize,
    pub delta: f32,
    pub wait: usize,
}

/// The frames that are the highest of their neighbourhood, stand `delta`
/// above its average, and come more than `wait` frames after the last peak.
pub fn pick_peaks(x: &[f32], r: PeakRule) -> Vec<usize> {
    let n = x.len();
    if n == 0 {
        return Vec::new();
    }
    let max_of = |a: usize, b: usize| x[a..b].iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mean_of = |a: usize, b: usize| {
        let mut sum = 0.0f32;
        for v in &x[a..b] {
            sum += v;
        }
        sum / (b - a) as f32
    };
    let mut peaks = Vec::new();
    let first =
        x[0] >= max_of(0, r.post_max.min(n)) && x[0] >= mean_of(0, r.post_avg.min(n)) + r.delta;
    let mut i = if first {
        peaks.push(0);
        r.wait + 1
    } else {
        1
    };
    while i < n {
        if x[i] < max_of(i.saturating_sub(r.pre_max), (i + r.post_max).min(n)) {
            i += 1;
            continue;
        }
        if x[i] < mean_of(i.saturating_sub(r.pre_avg), (i + r.post_avg).min(n)) + r.delta {
            i += 1;
            continue;
        }
        peaks.push(i);
        i += r.wait + 1;
    }
    peaks
}

/// The onsets of the envelope, as frames: its peaks once it is scaled to run
/// from 0 to 1, with windows of about 30 ms (maximum) and 100 ms (average).
pub fn onsets(envelope: &[f32], rate: u32) -> Vec<usize> {
    let low = envelope.iter().copied().fold(f32::INFINITY, f32::min);
    let shifted: Vec<f32> = envelope.iter().map(|v| v - low).collect();
    let high = shifted.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let scaled: Vec<f32> = shifted
        .iter()
        .map(|v| v / (high + f32::MIN_POSITIVE))
        .collect();
    if !scaled.iter().any(|v| *v != 0.0) || !scaled.iter().all(|v| v.is_finite()) {
        return Vec::new();
    }
    let frames = |seconds: f64| (seconds * f64::from(rate) / HOP as f64).floor() as usize;
    pick_peaks(
        &scaled,
        PeakRule {
            pre_max: frames(0.03),
            post_max: 1,
            pre_avg: frames(0.10),
            post_avg: frames(0.10) + 1,
            delta: 0.07,
            wait: frames(0.03),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rises_count_falls_do_not() {
        let db = vec![
            vec![0.0; 4],
            vec![2.0; 4],
            vec![1.0; 4],
            vec![1.0; 4],
            vec![5.0; 4],
        ];
        let env = envelope(&db);
        assert_eq!(env.len(), 5);
        assert_eq!(&env[..3], &[0.0; 3], "delayed by the frame overlap");
        assert_eq!(env[3], 2.0);
        assert_eq!(env[4], 0.0);
    }

    #[test]
    fn a_steady_pulse_is_regular() {
        let env: Vec<f32> = (0..2000)
            .map(|i| if i % 20 == 0 { 1.0 } else { 0.0 })
            .collect();
        let r = pulse_regularity(&env, 22_050).unwrap();
        assert!(r > 0.95, "{r}");
        let none = pulse_regularity(&[1.0, 0.0, 0.0, 0.0, 0.0], 22_050).unwrap();
        assert!(none.abs() < 1e-9);
    }

    #[test]
    fn peaks_wait_and_stand_out() {
        let x = [0.0, 1.0, 0.0, 0.9, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0];
        let rule = PeakRule {
            pre_max: 1,
            post_max: 1,
            pre_avg: 1,
            post_avg: 1,
            delta: 0.1,
            wait: 2,
        };
        assert_eq!(pick_peaks(&x, rule), [1, 8], "0.9 comes within the wait");
        let flat = [0.5f32; 6];
        assert!(pick_peaks(&flat, rule).is_empty(), "nothing stands out");
    }

    #[test]
    fn onsets_are_found_on_a_click_track() {
        let env: Vec<f32> = (0..400)
            .map(|i| if i % 25 == 10 { 1.0 } else { 0.05 })
            .collect();
        assert_eq!(onsets(&env, 22_050).len(), 16);
        assert_eq!(onsets(&[0.3; 50], 22_050), Vec::<usize>::new());
    }
}
