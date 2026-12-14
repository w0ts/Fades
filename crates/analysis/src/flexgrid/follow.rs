//! Counting the found beats by following their phase: a line `time =
//! a + period·beat` is carried along the track window by window: its
//! beat length set from the intervals there, its phase from the beats
//! near it. A beat
//! gets the number of the line's beat it sits on; beats far from every
//! line beat (extra hits, a passage where the model hears the off-beats)
//! get none. Where no beat is near, the line goes on as it was and picks
//! the beats up again when they come back on its beats; so a passage on
//! the off-beats neither moves the count nor the grid.

use super::number::Numbered;

/// Window length and step, in beats.
const WINDOW_BEATS: f64 = 16.0;
const STEP_BEATS: f64 = 8.0;
/// Residuals past this share of a beat weigh nothing in the fit.
const REACH: f64 = 0.15;
/// A beat this close to the line (share of a beat) gets its number.
const KEEP: f64 = 0.1;
/// Fewest intervals for a window to set the beat length, and fewest beats
/// for a window to tell a phase.
const FIT_BEATS: usize = 6;
/// The most the beat length may change from one window to the next, and
/// how near the current length an interval must be to count for it.
const MAX_CHANGE: f64 = 0.03;
const INTERVAL_NEAR: f64 = 0.1;
/// Fewest beats near the line for a window to set its phase (and at
/// least a quarter of the window's beats).
const NEAR_BEATS: usize = 3;
/// A window with no beat near the line moves the line onto its beats when
/// they agree (mean resultant length) and are less than this share of a
/// beat away; further, the beats might be off-beats.
const AGREE: f64 = 0.7;
const MOVE: f64 = 0.3;
/// Rounds of reweighting in each window.
const ROUNDS: usize = 3;
/// Width of the bins the intervals are counted in, s, and the share of
/// the most common interval the usual beat length is taken within.
const BIN_S: f64 = 0.01;
const NEAR: f64 = 0.08;
/// Found beats the line's first beat length is taken from.
const HEAD_BEATS: usize = 32;

/// The beats at `times` (s, rising) that sit on the followed line, with
/// their numbers (from 0 at the line's first beat). Empty with too few
/// beats to tell a beat length.
pub fn follow(times: &[f64]) -> Vec<Numbered> {
    // The beat length the line starts with is the one at the start: the
    // usual one of the whole track may be another tempo's.
    let head = &times[..times.len().min(HEAD_BEATS)];
    let Some(period) = usual_interval(head).or_else(|| usual_interval(times)) else {
        return Vec::new();
    };
    let mut line = Line {
        a: times[0],
        period,
    }
    .started(times);
    let mut best: Vec<Option<(f64, f64)>> = Vec::new();
    let end = times[times.len() - 1];
    let mut start = times[0] - 0.5 * period;
    while start <= end {
        let span = (start, start + WINDOW_BEATS * line.period);
        let lo = times.partition_point(|&t| t < span.0);
        let hi = times.partition_point(|&t| t < span.1);
        line = line.refit(start, &times[lo..hi]);
        let step_end = start + STEP_BEATS * line.period;
        for &t in times[lo..hi].iter().filter(|&&t| t < step_end) {
            let (k, r) = line.place(t);
            if r.abs() <= KEEP * line.period
                && let Ok(k) = usize::try_from(k)
            {
                if best.len() <= k {
                    best.resize(k + 1, None);
                }
                if best[k].is_none_or(|(_, old)| r.abs() < old.abs()) {
                    best[k] = Some((t, r));
                }
            }
        }
        start = step_end;
    }
    best.into_iter()
        .enumerate()
        .filter_map(|(k, b)| {
            b.map(|(time_s, _)| Numbered {
                beat: k as i64,
                time_s,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
struct Line {
    /// The time of beat 0, s.
    a: f64,
    period: f64,
}

impl Line {
    /// The nearest beat number to `t` and how far `t` is from it, s.
    fn place(self, t: f64) -> (i64, f64) {
        let k = ((t - self.a) / self.period).round();
        (k as i64, t - self.a - k * self.period)
    }

    /// The line refitted to the beats of the window from `start`: its beat
    /// length from the median interval between them (intervals near the
    /// current length only: off-beats have the same intervals as beats, so
    /// a passage on the off-beats leaves the length as it is), turned about
    /// `start`; then its phase from the beats near it, the far ones
    /// weighing nothing; moved onto the window's beats when none are near
    /// but they agree on a phase close by.
    fn refit(self, start: f64, window: &[f64]) -> Self {
        let mut intervals: Vec<f64> = window
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|d| (d / self.period - 1.0).abs() <= INTERVAL_NEAR)
            .collect();
        let mut line = self;
        if intervals.len() >= FIT_BEATS {
            intervals.sort_by(f64::total_cmp);
            let period = intervals[intervals.len() / 2].clamp(
                self.period * (1.0 - MAX_CHANGE),
                self.period * (1.0 + MAX_CHANGE),
            );
            let at = (start - self.a) / self.period;
            line = Self {
                a: self.a + at * (self.period - period),
                period,
            };
        }
        let c = REACH * line.period;
        let near = window
            .iter()
            .filter(|&&t| line.place(t).1.abs() < c)
            .count();
        if near < NEAR_BEATS.max(window.len() / 4) {
            return line.moved(window);
        }
        for _ in 0..ROUNDS {
            let (mut sw, mut sr) = (0.0, 0.0);
            for &t in window {
                let u = line.place(t).1 / c;
                let w = if u.abs() < 1.0 {
                    (1.0 - u * u).powi(2)
                } else {
                    0.0
                };
                sw += w;
                sr += w * u * c;
            }
            if sw <= 0.0 {
                break;
            }
            line.a += sr / sw;
        }
        line
    }

    /// The line moved onto the phase of the first window whose beats agree
    /// on one, however far.
    fn started(self, times: &[f64]) -> Self {
        let mut start = times[0];
        let end = times[times.len() - 1];
        while start <= end {
            let lo = times.partition_point(|&t| t < start);
            let hi = times.partition_point(|&t| t < start + WINDOW_BEATS * self.period);
            if let Some((agree, shift)) = self.phase_of(&times[lo..hi])
                && agree >= AGREE
            {
                return Self {
                    a: self.a + shift * self.period,
                    ..self
                };
            }
            start += STEP_BEATS * self.period;
        }
        self
    }

    /// How much the beats of `window` agree on a phase against the line
    /// (mean resultant length), and that phase (share of a beat, ±½).
    fn phase_of(self, window: &[f64]) -> Option<(f64, f64)> {
        if window.len() < FIT_BEATS {
            return None;
        }
        let (mut c, mut s) = (0.0, 0.0);
        for &t in window {
            let phase = std::f64::consts::TAU * self.place(t).1 / self.period;
            c += phase.cos();
            s += phase.sin();
        }
        let n = window.len() as f64;
        Some((c.hypot(s) / n, s.atan2(c) / std::f64::consts::TAU))
    }

    /// The line moved onto the phase `window`'s beats agree on, when they
    /// agree and it is close; as it is otherwise.
    fn moved(self, window: &[f64]) -> Self {
        let Some((agree, shift)) = self.phase_of(window) else {
            return self;
        };
        if agree >= AGREE && shift.abs() <= MOVE {
            Self {
                a: self.a + shift * self.period,
                ..self
            }
        } else {
            self
        }
    }
}

/// The usual interval between `times`, s: the median of the intervals near
/// the most common one (extra beats the model hears in busy passages make
/// many short intervals, which a plain median would follow).
pub fn usual_interval(times: &[f64]) -> Option<f64> {
    let d: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    if d.len() < 4 {
        return None;
    }
    let longest = d.iter().copied().fold(0.0, f64::max);
    let mut bins = vec![0usize; (longest / BIN_S) as usize + 3];
    for &x in &d {
        bins[(x / BIN_S) as usize] += 1;
    }
    // Each bin counted with its neighbours, so a beat length on a bin edge
    // is not split in two.
    let mode = (1..bins.len() - 1)
        .max_by_key(|&i| (bins[i - 1] + bins[i] + bins[i + 1], std::cmp::Reverse(i)))?;
    let centre = (mode as f64 + 0.5) * BIN_S;
    let mut near: Vec<f64> = d
        .into_iter()
        .filter(|x| (x / centre - 1.0).abs() <= NEAR)
        .collect();
    near.sort_by(f64::total_cmp);
    near.get(near.len() / 2).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers_match(found: &[Numbered], first: f64, period: f64) {
        for b in found {
            let expected = first + period * b.beat as f64;
            assert!((b.time_s - expected).abs() < 0.02, "{b:?} vs {expected}");
        }
    }

    #[test]
    fn steady_beats_are_counted_one_by_one() {
        let times: Vec<f64> = (0..300).map(|k| 0.3 + 0.5 * f64::from(k)).collect();
        let found = follow(&times);
        assert_eq!(found.len(), 300);
        numbers_match(&found, 0.3, 0.5);
    }

    #[test]
    fn a_passage_on_the_off_beats_moves_nothing() {
        // Beats 100 to 170 heard a half beat late, extra hits here and
        // there, and a quiet stretch of 40 beats.
        let mut times: Vec<f64> = (0..400)
            .filter(|k| !(250..290).contains(k))
            .map(|k| 0.3 + 0.5 * f64::from(k) + if (100..170).contains(&k) { 0.25 } else { 0.0 })
            .collect();
        times.extend((0..30).map(|k| 7.37 + 3.0 * f64::from(k)));
        times.sort_by(f64::total_cmp);
        let found = follow(&times);
        numbers_match(&found, 0.3, 0.5);
        assert!(found.iter().all(|b| !(100..170).contains(&b.beat)));
        assert_eq!(found.last().unwrap().beat, 399);
    }

    #[test]
    fn a_tempo_step_is_followed() {
        // 120 BPM for 200 beats, then 126.
        let times: Vec<f64> = (0..400)
            .map(|k| {
                let k = f64::from(k);
                if k < 200.0 {
                    0.5 * k
                } else {
                    100.0 + (k - 200.0) * 60.0 / 126.0
                }
            })
            .collect();
        let found = follow(&times);
        assert!(found.len() >= 380, "{}", found.len());
        assert!(found.iter().enumerate().all(|(i, b)| b.beat >= i as i64));
        assert_eq!(found.last().unwrap().beat, 399);
    }

    #[test]
    fn the_usual_interval_passes_over_extra_beats() {
        let mut beats: Vec<f64> = (0..200).map(|k| f64::from(k) * 0.5).collect();
        beats.extend((40..120).map(|k| f64::from(k) * 0.5 + 0.21));
        beats.sort_by(f64::total_cmp);
        let usual = usual_interval(&beats).unwrap();
        assert!((usual - 0.5).abs() < 1e-9, "{usual}");
        assert_eq!(usual_interval(&[0.0, 1.0]), None);
        assert_eq!(follow(&[0.0, 1.0]), Vec::new());
    }
}
