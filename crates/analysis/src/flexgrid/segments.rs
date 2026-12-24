//! Where the tempo changes: the fewest stretches of steady tempo, each
//! starting and ending on a bar line, that keep every bar's beats within a
//! tolerance of a straight line; then one line per stretch, joined at the
//! bar lines, fitted to all the beats at once.

use super::number::Numbered;

/// Bars in a row whose mean beat is judged against a steady tempo: the
/// found beats wobble by several milliseconds, two bars of them less.
const JUDGED_BARS: usize = 2;

/// The sums a straight line through a run of beats is fitted from.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    n: f64,
    x: f64,
    y: f64,
    xx: f64,
    xy: f64,
}

impl Sums {
    fn add(self, x: f64, y: f64) -> Self {
        Self {
            n: self.n + 1.0,
            x: self.x + x,
            y: self.y + y,
            xx: self.xx + x * x,
            xy: self.xy + x * y,
        }
    }

    fn minus(self, o: Self) -> Self {
        Self {
            n: self.n - o.n,
            x: self.x - o.x,
            y: self.y - o.y,
            xx: self.xx - o.xx,
            xy: self.xy - o.xy,
        }
    }

    /// `(a, b)` of `y = a + b·x`.
    fn line(self) -> Option<(f64, f64)> {
        let det = self.n * self.xx - self.x * self.x;
        (self.n >= 2.0 && det > 1e-9).then(|| {
            let b = (self.n * self.xy - self.x * self.y) / det;
            ((self.y - b * self.x) / self.n, b)
        })
    }
}

/// The beats bar by bar: bar `m` holds the beats numbered `4m..4m+3`
/// (numbers counted from bar one).
#[derive(Debug)]
pub struct Bars {
    first: i64,
    /// Sums over the beats of each bar.
    each: Vec<Sums>,
    /// `prefix[m]`: sums over the bars before `m`.
    prefix: Vec<Sums>,
}

impl Bars {
    /// `beats` numbered so that beat 0 starts a bar.
    pub fn new(beats: &[Numbered]) -> Option<Self> {
        let first = beats.first()?.beat.div_euclid(4);
        let last = beats.last()?.beat.div_euclid(4);
        let mut each = vec![Sums::default(); usize::try_from(last - first + 1).ok()?];
        for b in beats {
            let m = (b.beat.div_euclid(4) - first) as usize;
            each[m] = each[m].add(b.beat as f64, b.time_s);
        }
        let mut prefix = vec![Sums::default()];
        for s in &each {
            let last = prefix[prefix.len() - 1];
            prefix.push(Sums {
                n: last.n + s.n,
                x: last.x + s.x,
                y: last.y + s.y,
                xx: last.xx + s.xx,
                xy: last.xy + s.xy,
            });
        }
        Some(Self {
            first,
            each,
            prefix,
        })
    }

    /// Bars in all.
    pub fn len(&self) -> usize {
        self.each.len()
    }

    /// The beat number of bar line `m` (the start of bar `m`).
    pub fn line_beat(&self, m: usize) -> i64 {
        4 * (self.first + m as i64)
    }

    /// The line through the beats of bars `from..to`.
    pub fn line(&self, from: usize, to: usize) -> Option<(f64, f64)> {
        self.prefix[to].minus(self.prefix[from]).line()
    }

    /// Where the line of slope `period` through all the beats crosses beat
    /// 0, s.
    pub fn intercept(&self, period: f64) -> Option<f64> {
        let s = self.prefix[self.each.len()];
        (s.n > 0.0).then_some((s.y - period * s.x) / s.n)
    }

    /// How far the mean beat of the worst [`JUDGED_BARS`] bars in a row
    /// in `from..to` is from `line`, s (fewer than three beats are not
    /// judged: one beat heard late is no change of tempo).
    pub fn worst_bar(&self, from: usize, to: usize, (a, b): (f64, f64)) -> f64 {
        let run = JUDGED_BARS.min(to - from).max(1);
        (from..=to - run)
            .map(|m| self.prefix[m + run].minus(self.prefix[m]))
            .filter(|s| s.n >= 3.0)
            .map(|s| ((s.y - a * s.n - b * s.x) / s.n).abs())
            .fold(0.0, f64::max)
    }

    /// Whether one steady tempo holds bars `from..to` within `tolerance_s`.
    fn holds(&self, from: usize, to: usize, tolerance_s: f64) -> bool {
        self.line(from, to)
            .is_none_or(|line| self.worst_bar(from, to, line) <= tolerance_s)
    }
}

/// The bar lines where the tempo may change (first and last included):
/// the fewest stretches that each hold within `tolerance_s`, stretches
/// shorter than `min_bars` counting twice (so the grid does not chase the
/// playing bar by bar) and, among equal counts, the one with the least
/// squared error.
pub fn knots(bars: &Bars, tolerance_s: f64, min_bars: usize) -> Vec<usize> {
    let m = bars.len();
    if bars.holds(0, m, tolerance_s) {
        return vec![0, m];
    }
    // best[j]: (cost, error, previous knot) of the bars before line j.
    let mut best: Vec<(usize, f64, usize)> = vec![(usize::MAX, f64::INFINITY, 0); m + 1];
    best[0] = (0, 0.0, 0);
    for j in 1..=m {
        for i in 0..j {
            if best[i].0 == usize::MAX {
                continue;
            }
            // A single bar always holds: the grid then just follows it.
            if j - i > 1 && !bars.holds(i, j, tolerance_s) {
                continue;
            }
            let cost = best[i].0 + if j - i < min_bars { 2 } else { 1 };
            let error = best[i].1 + squared_error(bars, i, j);
            if (cost, error) < (best[j].0, best[j].1) {
                best[j] = (cost, error, i);
            }
        }
    }
    let mut out = vec![m];
    let mut j = m;
    while j > 0 {
        j = best[j].2;
        out.push(j);
    }
    out.reverse();
    out
}

fn squared_error(bars: &Bars, from: usize, to: usize) -> f64 {
    let s = bars.prefix[to].minus(bars.prefix[from]);
    s.line().map_or(0.0, |(a, b)| {
        // Σ(y − a − bx)², from the sums: Σy² is not kept, so only the
        // part that depends on the line is compared; the same beats give
        // the same Σy² whatever the split.
        a * a * s.n + b * b * s.xx + 2.0 * a * b * s.x - 2.0 * a * s.y - 2.0 * b * s.xy
    })
}

/// The times of the bar lines `knots` (bar numbers) for one line per
/// stretch, joined at the knots, by least squares over `beats`. Every
/// stretch needs beats in it ([`with_beats`]); `None` otherwise.
pub fn fit_knots(beats: &[Numbered], knot_beats: &[i64]) -> Option<Vec<f64>> {
    let k = knot_beats.len();
    if k < 2 {
        return None;
    }
    // Normal equations of the hat basis: tridiagonal.
    let mut diag = vec![0.0; k];
    let mut off = vec![0.0; k - 1];
    let mut rhs = vec![0.0; k];
    for b in beats {
        let x = b.beat as f64;
        let s = knot_beats
            .partition_point(|&kb| kb as f64 <= x)
            .clamp(1, k - 1)
            - 1;
        let (x0, x1) = (knot_beats[s] as f64, knot_beats[s + 1] as f64);
        let w1 = (x - x0) / (x1 - x0);
        let w0 = 1.0 - w1;
        diag[s] += w0 * w0;
        diag[s + 1] += w1 * w1;
        off[s] += w0 * w1;
        rhs[s] += w0 * b.time_s;
        rhs[s + 1] += w1 * b.time_s;
    }
    solve_tridiagonal(&off, &diag, &rhs)
}

/// `knots` (beat numbers) without the inner ones next to a stretch of
/// fewer than two beats: their neighbours' line carries over them.
pub fn with_beats(beats: &[Numbered], knots: &[i64]) -> Vec<i64> {
    let count = |from: i64, to: i64| {
        beats
            .iter()
            .filter(|b| b.beat >= from && b.beat < to)
            .count()
    };
    let mut kept = knots.to_vec();
    let mut i = 1;
    while i + 1 < kept.len() {
        if count(kept[i - 1], kept[i]) < 2 || count(kept[i], kept[i + 1]) < 2 {
            kept.remove(i);
        } else {
            i += 1;
        }
    }
    kept
}

/// `A·x = rhs` for the symmetric tridiagonal `A` (`off` above and below
/// `diag`), by elimination. `None` when a pivot vanishes.
fn solve_tridiagonal(off: &[f64], diag: &[f64], rhs: &[f64]) -> Option<Vec<f64>> {
    let k = diag.len();
    let mut c = vec![0.0; k];
    let mut d = vec![0.0; k];
    let mut pivot = diag[0];
    if pivot.abs() < 1e-12 {
        return None;
    }
    c[0] = off.first().copied().unwrap_or(0.0) / pivot;
    d[0] = rhs[0] / pivot;
    for i in 1..k {
        pivot = diag[i] - off[i - 1] * c[i - 1];
        if pivot.abs() < 1e-12 {
            return None;
        }
        c[i] = off.get(i).copied().unwrap_or(0.0) / pivot;
        d[i] = (rhs[i] - off[i - 1] * d[i - 1]) / pivot;
    }
    let mut x = vec![0.0; k];
    x[k - 1] = d[k - 1];
    for i in (0..k - 1).rev() {
        x[i] = d[i] - c[i] * x[i + 1];
    }
    Some(x)
}
