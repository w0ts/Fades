//! From beat-by-beat times to the pins of a tempo map: the times smoothed,
//! the pins chosen by Douglas–Peucker, and their times fitted to the beats
//! between them by least squares.
//!
//! Each slice holds consecutive beats: index `k` is the `k`-th beat.

/// Beats on each side a beat is smoothed with (five in all).
const REACH: usize = 2;
/// The pins' tolerance is at least this many times the scatter of the
/// played beats, so a loose player does not get a pin every few beats.
const SPREADS: f64 = 2.5;

/// The pins of a tempo map for beat-by-beat `times`: the beats not heard
/// (`heard` false, not `fixed`) put evenly between their heard
/// neighbours, then smoothed, thinned to pins within `tolerance_s` (or
/// more, for a loose player) and the pins fitted. Each pin as (beat index,
/// time); `fixed` beats are pins at their own time.
pub fn pins(times: &[f64], heard: &[bool], fixed: &[bool], tolerance_s: f64) -> Vec<(usize, f64)> {
    let trusted: Vec<bool> = heard.iter().zip(fixed).map(|(h, f)| *h || *f).collect();
    let bridged = bridge(times, &trusted);
    let smoothed = smooth(&bridged, fixed);
    let tolerance_s = tolerance_s.max(SPREADS * spread(&bridged));
    let knots = simplify(&smoothed, fixed, tolerance_s);
    let held: Vec<bool> = knots.iter().map(|&k| fixed[k]).collect();
    knots
        .iter()
        .copied()
        .zip(fit_knots(&smoothed, &knots, &held))
        .collect()
}

/// The times with each run of untrusted beats between two trusted ones
/// put evenly between them.
fn bridge(times: &[f64], trusted: &[bool]) -> Vec<f64> {
    let mut out = times.to_vec();
    let marks: Vec<usize> = (0..times.len()).filter(|&k| trusted[k]).collect();
    for w in marks.windows(2) {
        let (a, b) = (w[0], w[1]);
        let step = (times[b] - times[a]) / (b - a) as f64;
        for (k, t) in out.iter_mut().enumerate().take(b).skip(a + 1) {
            *t = times[a] + (k - a) as f64 * step;
        }
    }
    out
}

/// How much beats scatter about their tempo, s: from the median size of their
/// second differences (which a steady or slowly changing tempo leaves
/// near zero).
fn spread(times: &[f64]) -> f64 {
    let mut second: Vec<f64> = times
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .collect();
    if second.is_empty() {
        return 0.0;
    }
    // A normal scatter σ gives second differences of σ·√6, their median
    // size 0.674 of that.
    median(&mut second) / (0.674 * 6f64.sqrt())
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        f64::midpoint(values[n / 2 - 1], values[n / 2])
    }
}

/// The times smoothed: at each beat the period is the median of the five
/// intervals around it, and the beat goes to the median of where it and
/// its two neighbours on each side put it at that period. Beats marked
/// `fixed` stay.
fn smooth(times: &[f64], fixed: &[bool]) -> Vec<f64> {
    let n = times.len();
    if n < 2 * REACH + 2 {
        return times.to_vec();
    }
    let intervals: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    (0..n)
        .map(|k| {
            if fixed[k] {
                return times[k];
            }
            let first = k
                .saturating_sub(REACH)
                .min(intervals.len() - (2 * REACH + 1));
            let mut around = intervals[first..=first + 2 * REACH].to_vec();
            let period = median(&mut around);
            let lo = k.saturating_sub(REACH);
            let hi = (k + REACH).min(n - 1);
            let mut guesses: Vec<f64> = (lo..=hi)
                .map(|j| times[j] + (k as f64 - j as f64) * period)
                .collect();
            median(&mut guesses)
        })
        .collect()
}

/// The beats kept as pins: those marked `keep` (the first and last always),
/// and as many more as it takes for every beat to lie within `tolerance_s`
/// of the line between the pins around it.
fn simplify(times: &[f64], keep: &[bool], tolerance_s: f64) -> Vec<usize> {
    let n = times.len();
    if n == 0 {
        return Vec::new();
    }
    let mut kept: Vec<bool> = keep.to_vec();
    kept[0] = true;
    kept[n - 1] = true;
    let marked: Vec<usize> = (0..n).filter(|&k| kept[k]).collect();
    let mut stack: Vec<(usize, usize)> = marked.windows(2).map(|w| (w[0], w[1])).collect();
    while let Some((lo, hi)) = stack.pop() {
        let slope = (times[hi] - times[lo]) / (hi - lo) as f64;
        let worst = (lo + 1..hi)
            .map(|k| (k, (times[k] - times[lo] - slope * (k - lo) as f64).abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((k, _)) = worst.filter(|w| w.1 > tolerance_s) {
            kept[k] = true;
            stack.push((lo, k));
            stack.push((k, hi));
        }
    }
    (0..n).filter(|&k| kept[k]).collect()
}

/// The times of the pins at beats `knots` (rising, the first and last beat
/// among them) that bring the lines between them nearest the beats, by
/// least squares. Pins marked `fixed` keep their beat's time.
fn fit_knots(times: &[f64], knots: &[usize], fixed: &[bool]) -> Vec<f64> {
    let m = knots.len();
    if m < 2 {
        return knots.iter().map(|&k| times[k]).collect();
    }
    // The normal equations: tridiagonal (below, on, above the diagonal).
    let (mut below, mut on, mut above) = (vec![0.0; m], vec![0.0; m], vec![0.0; m]);
    let mut rhs = vec![0.0; m];
    let mut add = |v: usize, w: f64, t: f64| {
        let u = 1.0 - w;
        on[v] += u * u;
        on[v + 1] += w * w;
        above[v] += u * w;
        below[v + 1] += u * w;
        rhs[v] += u * t;
        rhs[v + 1] += w * t;
    };
    for v in 0..m - 1 {
        let (a, b) = (knots[v], knots[v + 1]);
        for (k, &t) in times.iter().enumerate().take(b).skip(a) {
            add(v, (k - a) as f64 / (b - a) as f64, t);
        }
    }
    add(m - 2, 1.0, times[knots[m - 1]]);
    for v in 0..m {
        if fixed[v] {
            let t = times[knots[v]];
            if v > 0 {
                rhs[v - 1] -= above[v - 1] * t;
                above[v - 1] = 0.0;
            }
            if v + 1 < m {
                rhs[v + 1] -= below[v + 1] * t;
                below[v + 1] = 0.0;
            }
            (below[v], on[v], above[v], rhs[v]) = (0.0, 1.0, 0.0, t);
        }
    }
    solve_tridiagonal(&below, &on, &above, &rhs)
}

/// Thomas' algorithm; the system is diagonally dominant here.
fn solve_tridiagonal(below: &[f64], on: &[f64], above: &[f64], rhs: &[f64]) -> Vec<f64> {
    let m = on.len();
    let mut c = vec![0.0; m];
    let mut d = vec![0.0; m];
    c[0] = above[0] / on[0];
    d[0] = rhs[0] / on[0];
    for i in 1..m {
        let pivot = on[i] - below[i] * c[i - 1];
        c[i] = above[i] / pivot;
        d[i] = (rhs[i] - below[i] * d[i - 1]) / pivot;
    }
    let mut x = d;
    for i in (0..m - 1).rev() {
        x[i] -= c[i] * x[i + 1];
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothing_takes_out_a_stray_beat_and_keeps_fixed_ones() {
        let mut times: Vec<f64> = (0..12).map(|k| f64::from(k) * 0.5).collect();
        times[6] += 0.02;
        let fixed: Vec<bool> = (0..12).map(|k| k == 3).collect();
        let smooth = smooth(&times, &fixed);
        assert!((smooth[6] - 3.0).abs() < 1e-12, "{}", smooth[6]);
        assert_eq!(smooth[3], times[3]);
        assert_eq!(super::smooth(&times[..4], &fixed[..4]), times[..4]);
    }

    #[test]
    fn straight_beats_keep_their_ends_and_a_bend_adds_a_pin() {
        let straight: Vec<f64> = (0..40).map(|k| f64::from(k) * 0.5).collect();
        let keep = vec![false; 40];
        assert_eq!(simplify(&straight, &keep, 0.003), [0, 39]);
        let bent: Vec<f64> = (0..40)
            .map(|k| f64::from(k) * 0.5 - f64::from((k - 20).max(0)) * 0.02)
            .collect();
        assert_eq!(simplify(&bent, &keep, 0.003), [0, 20, 39]);
        let mut held = keep.clone();
        held[7] = true;
        assert_eq!(simplify(&straight, &held, 0.003), [0, 7, 39]);
    }

    #[test]
    fn fitted_pins_average_the_beats_and_fixed_pins_stay() {
        let noisy: Vec<f64> = (0..21)
            .map(|k| f64::from(k) * 0.5 + if k % 2 == 0 { 0.004 } else { -0.004 })
            .collect();
        let fitted = fit_knots(&noisy, &[0, 10, 20], &[false; 3]);
        for (got, want) in fitted.iter().zip([0.0, 5.0, 10.0]) {
            assert!((got - want).abs() < 0.002, "{got} vs {want}");
        }
        let held = fit_knots(&noisy, &[0, 10, 20], &[true, false, false]);
        assert_eq!(held[0], noisy[0]);
    }
}
