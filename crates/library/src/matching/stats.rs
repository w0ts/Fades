//! How the collection spreads on each dimension, and which dimensions say
//! the same thing: for choosing the cards that separate tracks best.

use super::dims::{DIMS, Dim, Kind};
use super::rank::Pool;
use super::scores::Wheel;

/// Bars in each distribution.
pub const BINS: usize = 24;
/// The spread of values evenly spread over 0..1, the yardstick for 100.
const EVEN_SPREAD: f64 = 0.5;

/// One dimension's distribution.
#[derive(Debug, Clone, PartialEq)]
pub struct Spread {
    pub key: &'static str,
    pub n: usize,
    pub mean: f64,
    pub median: f64,
    pub min: f64,
    pub max: f64,
    /// Tracks per bar, from `min` to `max`.
    pub counts: Vec<usize>,
    /// The middle half's width on the 0..1 scale.
    pub spread: f64,
    /// 0..100: how well it separates the collection.
    pub score: f64,
}

/// The dimensions with numbers, in card order: tempo, then the scalars.
pub fn numeric_dims() -> Vec<&'static Dim> {
    DIMS.iter()
        .filter(|d| matches!(d.kind, Kind::Tempo | Kind::Scalar))
        .collect()
}

/// The stored numbers of `dim`, by pool index.
pub fn values(pool: &Pool, dim: &Dim) -> Vec<Option<f64>> {
    if dim.kind == Kind::Tempo {
        return pool.bpm.iter().map(|b| (*b > 0.0).then_some(*b)).collect();
    }
    pool.raw(dim.key).map_or_else(Vec::new, <[_]>::to_vec)
}

/// The value below which `q` percent of `sorted` lies, interpolating.
pub fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let at = q / 100.0 * (sorted.len() - 1) as f64;
    let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (at - lo as f64)
}

/// `values` on 0..1: through the dimension's own scale when it means the
/// same everywhere, else over the collection's own range (2nd to 98th
/// percentile), so a scale that saturates does not hide the spread.
fn unit_values(dim: &Dim, sorted: &[f64]) -> Vec<f64> {
    if dim.kind == Kind::Scalar && dim.absolute {
        return sorted.iter().map(|v| dim.scale.apply(*v)).collect();
    }
    let (lo, hi) = (percentile(sorted, 2.0), percentile(sorted, 98.0));
    if hi <= lo {
        return vec![0.0; sorted.len()];
    }
    sorted
        .iter()
        .map(|v| ((v - lo) / (hi - lo)).clamp(0.0, 1.0))
        .collect()
}

/// The distribution of `dim` over the pool; `None` without a value.
pub fn spread(pool: &Pool, dim: &'static Dim) -> Option<Spread> {
    let mut v: Vec<f64> = values(pool, dim).into_iter().flatten().collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let (min, max) = (v[0], v[v.len() - 1]);
    let mut counts = vec![0usize; BINS];
    let width = (max - min) / BINS as f64;
    for x in &v {
        let bin = if width > 0.0 {
            (((x - min) / width) as usize).min(BINS - 1)
        } else {
            BINS / 2
        };
        counts[bin] += 1;
    }
    let mut unit = unit_values(dim, &v);
    unit.sort_by(f64::total_cmp);
    let spread = percentile(&unit, 75.0) - percentile(&unit, 25.0);
    Some(Spread {
        key: dim.key,
        n: v.len(),
        mean: v.iter().sum::<f64>() / v.len() as f64,
        median: percentile(&v, 50.0),
        min,
        max,
        counts,
        spread,
        score: (spread / EVEN_SPREAD * 100.0).min(100.0),
    })
}

/// Tracks per key on the wheel: the twelve minor places, then the twelve
/// major ones.
pub fn key_counts(pool: &Pool) -> [usize; 24] {
    let mut counts = [0usize; 24];
    for w in pool.key.iter().flatten().filter_map(|k| Wheel::of(*k)) {
        counts[usize::from(w.place) + if w.minor { 0 } else { 12 }] += 1;
    }
    counts
}

/// 0..100: how evenly the collection uses the wheel.
pub fn key_spread(counts: &[usize; 24]) -> f64 {
    let total: usize = counts.iter().sum();
    let used = counts.iter().filter(|c| **c > 0).count();
    if total == 0 || used < 2 {
        return 0.0;
    }
    let entropy: f64 = counts
        .iter()
        .filter(|c| **c > 0)
        .map(|&c| {
            let p = c as f64 / total as f64;
            -p * p.ln()
        })
        .sum();
    (entropy / 24f64.ln() * 100.0).min(100.0)
}

/// How two columns rise and fall together, over the tracks with both;
/// 0 with fewer than three or with one flat.
pub fn correlation(a: &[Option<f64>], b: &[Option<f64>]) -> f64 {
    let pairs: Vec<(f64, f64)> = a.iter().zip(b).filter_map(|(x, y)| x.zip(*y)).collect();
    if pairs.len() < 3 {
        return 0.0;
    }
    let n = pairs.len() as f64;
    let (ma, mb) = (
        pairs.iter().map(|p| p.0).sum::<f64>() / n,
        pairs.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in &pairs {
        sab += (x - ma) * (y - mb);
        saa += (x - ma).powi(2);
        sbb += (y - mb).powi(2);
    }
    if saa <= 0.0 || sbb <= 0.0 {
        return 0.0;
    }
    (sab / (saa * sbb).sqrt()).clamp(-1.0, 1.0)
}

/// Every pair's correlation, as a square of `keys.len()`.
pub fn correlations(pool: &Pool, dims: &[&'static Dim]) -> Vec<Vec<f64>> {
    let columns: Vec<Vec<Option<f64>>> = dims.iter().map(|d| values(pool, d)).collect();
    let k = dims.len();
    let mut m = vec![vec![0.0; k]; k];
    for i in 0..k {
        m[i][i] = 1.0;
        for j in i + 1..k {
            let r = correlation(&columns[i], &columns[j]);
            m[i][j] = r;
            m[j][i] = r;
        }
    }
    m
}

/// The pairs at or above `threshold` (either sign), strongest first.
pub fn related(keys: &[&'static str], m: &[Vec<f64>], threshold: f64) -> Vec<(usize, usize, f64)> {
    let mut out = Vec::new();
    for i in 0..keys.len() {
        for j in i + 1..keys.len() {
            if m[i][j].abs() >= threshold {
                out.push((i, j, m[i][j]));
            }
        }
    }
    out.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
    out
}

/// What the automatic pick would do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pick {
    pub keep: Vec<&'static str>,
    pub drop: Vec<&'static str>,
}

/// The root of `x`'s group, shortening the path on the way.
fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// Groups the dimensions that move together (at or above `threshold`,
/// through any chain) and keeps one of each group: the locked ones when the
/// group has some, else the one that spreads most. Locked ones are in
/// neither list.
pub fn auto_pick(
    keys: &[&'static str],
    m: &[Vec<f64>],
    spread: impl Fn(&str) -> f64,
    locked: impl Fn(&str) -> bool,
    threshold: f64,
) -> Pick {
    let n = keys.len();
    if n < 2 {
        return Pick::default();
    }
    let mut parent: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in i + 1..n {
            if m[i][j].abs() >= threshold {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                if ri != rj {
                    parent[ri] = rj;
                }
            }
        }
    }
    let mut groups: Vec<(usize, Vec<&'static str>)> = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let root = find(&mut parent, i);
        match groups.iter_mut().find(|(r, _)| *r == root) {
            Some((_, members)) => members.push(key),
            None => groups.push((root, vec![key])),
        }
    }
    let mut pick = Pick::default();
    for (_, members) in groups.into_iter().filter(|(_, m)| m.len() >= 2) {
        let locked_here: Vec<&str> = members.iter().copied().filter(|k| locked(k)).collect();
        let keepers: Vec<&str> = if locked_here.is_empty() {
            members
                .iter()
                .copied()
                .reduce(|a, b| if spread(b) > spread(a) { b } else { a })
                .into_iter()
                .collect()
        } else {
            locked_here
        };
        for k in members.into_iter().filter(|k| !locked(k)) {
            if keepers.contains(&k) {
                pick.keep.push(k);
            } else {
                pick.drop.push(k);
            }
        }
    }
    pick
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TrackRow;
    use crate::matching::rank::Sources;
    use crate::measures::Measures;
    use std::collections::HashMap;

    fn pool() -> Pool {
        let rows: Vec<TrackRow> = (0..10)
            .map(|i| TrackRow {
                id: i,
                path: format!("/{i}"),
                bpm: Some(120.0 + i as f64),
                musical_key: Some((i % 3) as u8),
                ..TrackRow::default()
            })
            .collect();
        let mut m = Measures::new();
        m.insert(
            "mood_party".into(),
            (0..10).map(|i| (i, i as f64 / 9.0)).collect(),
        );
        m.insert(
            "arousal".into(),
            (0..10).map(|i| (i, 1.0 + i as f64 * 8.0 / 9.0)).collect(),
        );
        m.insert("melodic".into(), HashMap::from([(0, 0.5), (1, 0.5)]));
        Pool::build(&rows, &m, Sources::default())
    }

    #[test]
    fn spreads_count_every_value_and_measure_the_middle_half() {
        let p = pool();
        let party = spread(&p, super::super::dims::dim_of("party").unwrap()).unwrap();
        assert_eq!(party.n, 10);
        assert_eq!(party.counts.iter().sum::<usize>(), 10);
        assert!((party.spread - 0.5).abs() < 1e-9 && (party.score - 100.0).abs() < 1e-9);
        let melodic = spread(&p, super::super::dims::dim_of("melodic").unwrap()).unwrap();
        assert_eq!(melodic.score, 0.0);
        assert!(spread(&p, super::super::dims::dim_of("bounce").unwrap()).is_none());
        let keys = key_counts(&p);
        assert_eq!(keys.iter().sum::<usize>(), 10);
        assert!(key_spread(&keys) > 0.0 && key_spread(&[0; 24]) == 0.0);
    }

    #[test]
    fn related_dimensions_keep_one() {
        let p = pool();
        let dims: Vec<&'static Dim> = ["bpm", "party", "valence", "arousal", "melodic"]
            .iter()
            .filter_map(|k| super::super::dims::dim_of(k))
            .collect();
        let keys: Vec<&'static str> = dims.iter().map(|d| d.key).collect();
        let m = correlations(&p, &dims);
        assert!(
            (m[1][3] - 1.0).abs() < 1e-9,
            "party and arousal rise together"
        );
        assert_eq!(m[1][4], 0.0, "too few pairs");
        assert_eq!(related(&keys, &m, 0.85).len(), 3);
        let spread = |k: &str| if k == "arousal" { 0.9 } else { 0.5 };
        let pick = auto_pick(&keys, &m, spread, |_| false, 0.85);
        assert_eq!(pick.keep, ["arousal"]);
        assert_eq!(pick.drop.len(), 2);
        let pick = auto_pick(&keys, &m, spread, |k| k == "bpm", 0.85);
        assert!(pick.keep.is_empty() && pick.drop.len() == 2, "{pick:?}");
    }
}
