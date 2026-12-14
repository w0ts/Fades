//! The counted beats ([`super::follow`]) made ready for the fit:
//! stray ones left out, and the numbers turned so that bar one falls where
//! the downbeats say.

/// A found beat with its number in the track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Numbered {
    pub beat: i64,
    pub time_s: f64,
}

/// A downbeat counts for the beat within this of it, s.
const DOWNBEAT_REACH_S: f64 = 0.035;
/// A beat further than this from where its neighbours put it is left out
/// of the fit, s.
const STRAY_S: f64 = 0.040;
/// Beat numbers either side whose beats judge a beat: about half a minute,
/// so that a passage where the model hears the off-beats is outweighed by
/// the beats around it.
const STRAY_REACH: i64 = 64;
/// Fewest neighbours it takes to judge a beat.
const STRAY_JUDGES: usize = 4;

/// Residuals past this weigh nothing in the neighbours' line, s.
const ROBUST_S: f64 = 0.1;
/// Rounds of reweighting the neighbours' line.
const ROUNDS: usize = 4;

/// Passes of [`without_strays`]: each pass leaves out what the one before
/// left in at the edges of a passage heard on the off-beats.
const PASSES: usize = 3;

/// `beats` without those far from where their neighbours put them, on
/// either side: the beats before put it somewhere, the beats after
/// somewhere else, and a beat near neither is a stray. Each side's line is
/// started from the median interval between its beats and the median of
/// their times carried to the beat's number, then refitted with the far
/// ones weighing less and less (so that a passage heard on the off-beats
/// does not pull it). Judging each side apart keeps the beats at a change
/// of tempo, which no single line through both sides would meet.
pub fn without_strays(beats: &[Numbered]) -> Vec<Numbered> {
    let mut kept = beats.to_vec();
    for _ in 0..PASSES {
        let next = one_pass(&kept);
        if next.len() == kept.len() {
            break;
        }
        kept = next;
    }
    kept
}

fn one_pass(beats: &[Numbered]) -> Vec<Numbered> {
    beats
        .iter()
        .enumerate()
        .filter(|&(i, b)| {
            let side = |range: std::ops::Range<usize>| -> Option<f64> {
                let others: Vec<(f64, f64)> = range
                    .map(|j| ((beats[j].beat - b.beat) as f64, beats[j].time_s))
                    .collect();
                (others.len() >= STRAY_JUDGES)
                    .then(|| neighbours_time(&others))
                    .flatten()
            };
            let lo = beats.partition_point(|o| o.beat < b.beat - STRAY_REACH);
            let hi = beats.partition_point(|o| o.beat <= b.beat + STRAY_REACH);
            let judged: Vec<f64> = [side(lo..i), side(i + 1..hi)]
                .into_iter()
                .flatten()
                .collect();
            judged.is_empty() || judged.iter().any(|t| (b.time_s - t).abs() <= STRAY_S)
        })
        .map(|(_, b)| *b)
        .collect()
}

/// Where the neighbours `(beats from it, time)` put a beat, s.
fn neighbours_time(others: &[(f64, f64)]) -> Option<f64> {
    let period = median(
        others
            .windows(2)
            .map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
            .collect(),
    )?;
    let mut line = (
        median(others.iter().map(|&(x, y)| y - period * x).collect())?,
        period,
    );
    for _ in 0..ROUNDS {
        let (mut sw, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for &(x, y) in others {
            let r = (y - line.0 - line.1 * x) / ROBUST_S;
            let w = if r.abs() < 1.0 {
                (1.0 - r * r).powi(2)
            } else {
                0.0
            };
            sw += w;
            sx += w * x;
            sy += w * y;
            sxx += w * x * x;
            sxy += w * x * y;
        }
        let det = sw * sxx - sx * sx;
        if det.abs() < 1e-12 {
            break;
        }
        let slope = (sw * sxy - sx * sy) / det;
        line = ((sy - slope * sx) / sw, slope);
    }
    Some(line.0)
}

/// The median of `v`, the upper one of an even count.
pub(super) fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[v.len() / 2])
}

/// Which beat of the bar (0 to 3) the first numbered beat is, by the
/// downbeats' vote, and the share of the downbeats that agree. `(0, 0.0)`
/// without downbeats.
pub fn bar_phase(beats: &[Numbered], downbeats: &[f64]) -> (i64, f64) {
    let mut votes = [0usize; 4];
    for &d in downbeats {
        let nearest = beats
            .iter()
            .min_by(|a, b| (a.time_s - d).abs().total_cmp(&(b.time_s - d).abs()));
        if let Some(b) = nearest.filter(|b| (b.time_s - d).abs() <= DOWNBEAT_REACH_S) {
            votes[b.beat.rem_euclid(4) as usize] += 1;
        }
    }
    let total: usize = votes.iter().sum();
    if total == 0 {
        return (0, 0.0);
    }
    let (best, &count) = votes
        .iter()
        .enumerate()
        .max_by_key(|&(i, &v)| (v, std::cmp::Reverse(i)))
        .expect("four counts");
    // The bar starts at the beat numbered `best`: the first beat is
    // `(4 - best) % 4` beats into its bar.
    ((4 - best as i64) % 4, count as f64 / total as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stray_beat_is_left_out() {
        let mut beats: Vec<Numbered> = (0..12)
            .map(|i| Numbered {
                beat: i,
                time_s: i as f64 * 0.5,
            })
            .collect();
        beats[6].time_s += 0.08;
        let kept = without_strays(&beats);
        assert_eq!(kept.len(), 11);
        assert!(kept.iter().all(|b| b.beat != 6));
    }

    #[test]
    fn a_passage_on_the_off_beats_is_outweighed() {
        // 200 beats at 0.5 s; beats 80 to 119 heard a half beat late.
        let beats: Vec<Numbered> = (0..200)
            .map(|i| Numbered {
                beat: i,
                time_s: i as f64 * 0.5 + if (80..120).contains(&i) { 0.25 } else { 0.0 },
            })
            .collect();
        let kept = without_strays(&beats);
        assert!(kept.iter().all(|b| !(80..120).contains(&b.beat)));
        assert_eq!(kept.len(), 160);
    }

    #[test]
    fn the_downbeats_vote_for_bar_one() {
        let beats: Vec<Numbered> = (0..16)
            .map(|i| Numbered {
                beat: i,
                time_s: i as f64 * 0.5,
            })
            .collect();
        // Downbeats on beats 1, 5, 9 and (wrongly) 10.
        let downbeats = [0.5, 2.5, 4.5, 5.0];
        let (phase, share) = bar_phase(&beats, &downbeats);
        assert_eq!(phase, 3, "the first beat is the last of its bar");
        assert!((share - 0.75).abs() < 1e-12);
        assert_eq!(bar_phase(&beats, &[]), (0, 0.0));
    }
}
