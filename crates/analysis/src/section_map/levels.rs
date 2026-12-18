//! The bar levels of a track ([`BarLevels`]), from its four stems (drums,
//! bass, other, vocals) when it has them, else from bands of the mix.
//!
//! The kick is the low end's rise from frame to frame (a kick hits, a bass
//! line holds), the rest of the drums the high end's rise; the bass, the
//! other instruments and the voice are how loud they are.
//!
//! With stems too, the bass is the low end of the drums and the bass stem
//! together: on hard kicks with a rumble the separator leaves the whole low
//! end in the drums, and the bass stem holds only spill, which says nothing
//! about the parts.

use fades_decode::Track;

use super::BarLevels;
use crate::sections::{HOP, bar_energy, bar_means};
use crate::signal::{ANALYSIS_RATE, mono_at_analysis_rate};
use crate::stft::Stft;

const FFT: usize = 2048;
/// The low end: kick and bass.
const LOW: (f32, f32) = (30.0, 150.0);
/// The middle: chords, leads, the voice in a mix.
const MID: (f32, f32) = (200.0, 2000.0);
/// The high end: hats, snares, noise rises.
const HIGH: (f32, f32) = (5000.0, 10_000.0);

/// The low end (kick and bass) of each frame of `mono`, every [`HOP`].
pub fn low_end(mono: &[f32]) -> Vec<f32> {
    let [low] = bands(mono, [LOW]);
    low
}

/// The bar levels of a track from its mix, on `bars` ([`super::bar_starts`]):
/// no voice.
pub fn from_mix(track: &Track, bars: &[f64]) -> Vec<BarLevels> {
    let mono = mono_at_analysis_rate(track);
    let [low, mid, high, all] = bands(&mono, [LOW, MID, HIGH, (LOW.0, HIGH.1)]);
    let kick = bar_energy(&rises(&low), bars);
    let bass = bar_energy(&low, bars);
    let drums = bar_energy(&rises(&high), bars);
    let other = bar_energy(&mid, bars);
    let loud = bar_energy(&all, bars);
    (0..kick.len())
        .map(|i| BarLevels {
            kick: kick[i],
            bass: bass[i],
            drums: drums[i],
            other: other[i],
            vocal: None,
            loud: loud[i],
        })
        .collect()
}

/// The bar levels of a track from its four stems in their usual order
/// (drums, bass, other, vocals), on `bars`. `None` without four stems.
pub fn from_stems(stems: &[Track], bars: &[f64]) -> Option<Vec<BarLevels>> {
    let [drums, bass, other, vocals] = stems else {
        return None;
    };
    let level = |t: &Track| {
        let mono = mono_at_analysis_rate(t);
        let [all] = bands(&mono, [(LOW.0, HIGH.1)]);
        all
    };
    let (drums_low, hits, beat) = {
        let mono = mono_at_analysis_rate(drums);
        let [low, high, all] = bands(&mono, [LOW, (2000.0, HIGH.1), (LOW.0, HIGH.1)]);
        (low, rises(&high), all)
    };
    let kick = rises(&drums_low);
    let (bass_low, bass_all) = {
        let mono = mono_at_analysis_rate(bass);
        let [low, all] = bands(&mono, [LOW, (LOW.0, HIGH.1)]);
        (low, all)
    };
    let other = level(other);
    let vocal = level(vocals);
    let n = kick
        .len()
        .min(bass_all.len())
        .min(other.len())
        .min(vocal.len());
    let bass: Vec<f32> = (0..n).map(|i| drums_low[i] + bass_low[i]).collect();
    let loud: Vec<f32> = (0..n)
        .map(|i| beat[i] + bass_all[i] + other[i] + vocal[i])
        .collect();
    // The hits on their own scale; the stems' levels on one scale, so how
    // much of the whole the voice is still shows.
    let hits_per_bar = |frames: &[f32]| bar_energy(&frames[..n.min(frames.len())], bars);
    let per_bar = |frames: &[f32]| bar_means(&frames[..n.min(frames.len())], bars);
    let (kick, hits, bass, other, vocal, loud) = (
        hits_per_bar(&kick),
        hits_per_bar(&hits),
        per_bar(&bass),
        per_bar(&other),
        per_bar(&vocal),
        per_bar(&loud),
    );
    Some(
        (0..kick.len())
            .map(|i| BarLevels {
                kick: kick[i],
                bass: bass[i],
                drums: hits[i],
                other: other[i],
                vocal: Some(vocal[i]),
                loud: loud[i],
            })
            .collect(),
    )
}

/// The mean magnitude of each band in each analysis frame (frame `i`
/// centred on sample `i * HOP`), all bands in one pass.
fn bands<const N: usize>(mono: &[f32], ranges: [(f32, f32); N]) -> [Vec<f32>; N] {
    let bin_hz = ANALYSIS_RATE as f32 / FFT as f32;
    let bins = ranges.map(|(lo, hi)| {
        let from = (lo / bin_hz).ceil() as usize;
        let to = ((hi / bin_hz).floor() as usize).min(FFT / 2);
        from..=to.max(from)
    });
    let frames = mono.len().div_ceil(HOP);
    let mut out: [Vec<f32>; N] = std::array::from_fn(|_| Vec::with_capacity(frames));
    let mut stft = Stft::hann(FFT);
    let mut frame = vec![0.0f32; FFT];
    for i in 0..frames {
        frame.fill(0.0);
        let centre = i * HOP;
        for (k, x) in frame.iter_mut().enumerate() {
            if let Some(&s) = (centre + k)
                .checked_sub(FFT / 2)
                .and_then(|at| mono.get(at))
            {
                *x = s;
            }
        }
        let spectrum = stft.spectrum(&frame);
        for (series, range) in out.iter_mut().zip(&bins) {
            let count = range.clone().count().max(1) as f32;
            series.push(range.clone().map(|b| spectrum[b].norm()).sum::<f32>() / count);
        }
    }
    out
}

/// How much each frame rises over the one before (0 when it falls): hits
/// show, held notes do not.
fn rises(series: &[f32]) -> Vec<f32> {
    std::iter::once(0.0)
        .chain(series.windows(2).map(|w| (w[1] - w[0]).max(0.0)))
        .collect()
}
