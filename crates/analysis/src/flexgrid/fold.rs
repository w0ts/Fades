//! The counted beats brought into the range tempos are shown in
//! ([`BpmRange::shown`]): the beat model often counts twice as many beats
//! as a listener taps (the hi-hats of a half-time track), and the grid
//! keeps the beat the rest of the app counts. Halving keeps every other
//! beat, those the downbeats fall on; doubling puts a beat between each
//! two.

use super::number::{Numbered, median};
use crate::tempo::BpmRange;

/// A downbeat counts for the beat within this of it, s.
const REACH_S: f64 = 0.035;

/// `beats` (numbered) at the beat level of `range`, with `downbeats` (s)
/// on the beats kept.
pub fn folded(beats: &[Numbered], downbeats: &[f64], range: BpmRange) -> Vec<Numbered> {
    let mut beats = beats.to_vec();
    // Two rounds at most each way: four times off is as far as it goes.
    for _ in 0..2 {
        let Some(bpm) = tempo(&beats) else {
            return beats;
        };
        if bpm >= range.max {
            beats = halved(&beats, downbeats);
        } else if bpm < range.min {
            beats = doubled(&beats);
        } else {
            break;
        }
    }
    beats
}

/// The usual tempo of `beats`: from the median length of one beat between
/// beats counted one after the other.
fn tempo(beats: &[Numbered]) -> Option<f64> {
    let lengths: Vec<f64> = beats
        .windows(2)
        .filter(|w| w[1].beat - w[0].beat == 1)
        .map(|w| w[1].time_s - w[0].time_s)
        .collect();
    median(lengths).map(|period| 60.0 / period)
}

/// Every other beat of `beats`: those of the parity most downbeats are on.
fn halved(beats: &[Numbered], downbeats: &[f64]) -> Vec<Numbered> {
    let mut votes = [0usize; 2];
    for &d in downbeats {
        let at = beats.partition_point(|b| b.time_s < d);
        let near = [at.checked_sub(1), Some(at)]
            .into_iter()
            .flatten()
            .filter_map(|i| beats.get(i))
            .min_by(|a, b| (a.time_s - d).abs().total_cmp(&(b.time_s - d).abs()));
        if let Some(b) = near.filter(|b| (b.time_s - d).abs() <= REACH_S) {
            votes[b.beat.rem_euclid(2) as usize] += 1;
        }
    }
    let parity = i64::from(votes[1] > votes[0]);
    beats
        .iter()
        .filter(|b| b.beat.rem_euclid(2) == parity)
        .map(|b| Numbered {
            beat: (b.beat - parity) / 2,
            ..*b
        })
        .collect()
}

/// `beats` with a beat halfway between each two counted one after the
/// other.
fn doubled(beats: &[Numbered]) -> Vec<Numbered> {
    let mut out = Vec::with_capacity(2 * beats.len());
    for (i, b) in beats.iter().enumerate() {
        out.push(Numbered {
            beat: 2 * b.beat,
            ..*b
        });
        if let Some(next) = beats.get(i + 1).filter(|n| n.beat - b.beat == 1) {
            out.push(Numbered {
                beat: 2 * b.beat + 1,
                time_s: f64::midpoint(b.time_s, next.time_s),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steady(bpm: f64, count: i64) -> Vec<Numbered> {
        (0..count)
            .map(|k| Numbered {
                beat: k,
                time_s: 0.1 + k as f64 * 60.0 / bpm,
            })
            .collect()
    }

    #[test]
    fn a_tempo_in_range_stays_as_it_is() {
        let beats = steady(124.0, 200);
        assert_eq!(folded(&beats, &[], BpmRange::AUTOMATIC_SHOWN), beats);
    }

    #[test]
    fn twice_the_tempo_keeps_the_beats_the_downbeats_are_on() {
        // 170 BPM counted, the downbeats on the odd beats (every eighth).
        let beats = steady(170.0, 400);
        let downbeats: Vec<f64> = beats.iter().skip(1).step_by(8).map(|b| b.time_s).collect();
        let half = folded(&beats, &downbeats, BpmRange::AUTOMATIC_SHOWN);
        assert_eq!(half.len(), 200);
        assert_eq!(half[0].time_s, beats[1].time_s);
        assert!(half.iter().enumerate().all(|(i, b)| b.beat == i as i64));
        assert!((tempo(&half).unwrap() - 85.0).abs() < 1e-6);
    }

    #[test]
    fn half_the_tempo_gets_a_beat_between_each_two() {
        let beats = steady(70.0, 100);
        let double = folded(&beats, &[], BpmRange::AUTOMATIC_SHOWN);
        assert_eq!(double.len(), 199);
        assert!((tempo(&double).unwrap() - 140.0).abs() < 1e-6);
        assert_eq!(folded(&[], &[], BpmRange::AUTOMATIC_SHOWN), Vec::new());
    }
}
