//! Ranking the collection against the playing track, or against targets
//! alone when nothing is playing.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use super::dims::{DIMS, Dim, Kind, Scale, dim_of};
use super::meta;
use super::scores::{self, Factor, Wheel};
use super::sound::Common;
use crate::TrackRow;
use crate::measures::Measures;
use crate::retag::fields::Record;

/// The prefix of the stored style odds: `style:techno`.
pub const STYLE_PREFIX: &str = "style:";

/// What matching knows of each track, column by column.
#[derive(Debug, Clone, Default)]
pub struct Pool {
    pub ids: Vec<i64>,
    /// Each track's place in path order, for ties.
    place: Vec<usize>,
    pub bpm: Vec<f64>,
    pub key: Vec<Option<u8>>,
    genre: Vec<HashSet<String>>,
    label: Vec<String>,
    styles: Vec<Vec<(String, f64)>>,
    /// Each scalar dimension's stored numbers, by dimension key.
    raw: HashMap<&'static str, Vec<Option<f64>>>,
    /// The day the pool was built, as a day number (`meta::day_number`).
    today: f64,
}

/// The facts of the online release match, by track.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sources<'a> {
    pub matched: Option<&'a HashMap<i64, Record>>,
    /// The streaming service's release date, by track.
    pub streamed: Option<&'a HashMap<i64, String>>,
    /// Today, as a day number (`meta::today`).
    pub today: i64,
}

impl Pool {
    pub fn build(rows: &[TrackRow], measures: &Measures, sources: Sources) -> Self {
        let mut by_path: Vec<usize> = (0..rows.len()).collect();
        by_path.sort_by(|&a, &b| rows[a].path.cmp(&rows[b].path));
        let mut place = vec![0; rows.len()];
        for (p, &i) in by_path.iter().enumerate() {
            place[i] = p;
        }
        let matched = |id: i64| sources.matched.and_then(|m| m.get(&id));
        let mut raw: HashMap<&'static str, Vec<Option<f64>>> = HashMap::new();
        for d in DIMS.iter().filter(|d| d.kind == Kind::Scalar) {
            // A drive's track brings these three with its measures.
            let stored = |id: i64| measures.get(d.measure).and_then(|m| m.get(&id)).copied();
            let column = rows
                .iter()
                .map(|r| match d.key {
                    "rating" | "year" | "imported" if stored(r.id).is_some() => stored(r.id),
                    "rating" => Some(meta::stars(r)),
                    "year" => {
                        let streamed = sources.streamed.and_then(|s| s.get(&r.id));
                        meta::year(r, matched(r.id), streamed.map(String::as_str)).map(|y| y as f64)
                    }
                    "imported" => meta::import_day(r).map(|d| d as f64),
                    _ => stored(r.id),
                })
                .collect();
            raw.insert(d.key, column);
        }
        let mut styles: HashMap<i64, Vec<(String, f64)>> = HashMap::new();
        for (name, values) in measures {
            let Some(style) = name.strip_prefix(STYLE_PREFIX) else {
                continue;
            };
            for (id, p) in values.iter().filter(|(_, p)| **p > 0.0) {
                styles
                    .entry(*id)
                    .or_default()
                    .push((style.trim().to_lowercase(), *p));
            }
        }
        Self {
            ids: rows.iter().map(|r| r.id).collect(),
            place,
            bpm: rows.iter().map(|r| r.bpm.unwrap_or(0.0).max(0.0)).collect(),
            key: rows
                .iter()
                .map(|r| r.musical_key.filter(|k| *k < 24))
                .collect(),
            genre: rows
                .iter()
                .map(|r| scores::genre_words(&meta::genre(r, matched(r.id))))
                .collect(),
            label: rows.iter().map(|r| meta::label(r, matched(r.id))).collect(),
            styles: rows
                .iter()
                .map(|r| styles.remove(&r.id).unwrap_or_default())
                .collect(),
            raw,
            today: sources.today as f64,
        }
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The stored numbers of the scalar dimension `key`.
    pub fn raw(&self, key: &str) -> Option<&[Option<f64>]> {
        self.raw.get(key).map(Vec::as_slice)
    }

    /// Track `i`'s value of the scalar `dim`, on the 0..1 scale.
    pub fn value(&self, dim: &Dim, i: usize) -> Option<f64> {
        let v = (*self.raw.get(dim.key)?.get(i)?)?;
        Some(dim.scale.apply(match dim.scale {
            Scale::Day => v - self.today,
            _ => v,
        }))
    }

    fn wheel(&self, i: usize) -> Option<Wheel> {
        self.key[i].and_then(Wheel::of)
    }
}

/// A dimension as the cards set it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub key: &'static str,
    /// How much it counts, 0..1; 0 leaves it out.
    pub strength: f64,
    /// The target, 0..1 (scalars only).
    pub value: f64,
    /// Whether the target copies the playing track's.
    pub sync: bool,
    /// Key only: how many semitones the deck's key may shift; 0 is strict.
    pub shift_limit: u8,
}

/// The filters before the ranking.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Filters {
    /// Only tracks within this many percent of the tempo, as they are,
    /// doubled or halved; 0 keeps every tempo.
    pub tempo_window: f64,
    /// Only tracks that mix by the classic key rule.
    pub harmonic_only: bool,
}

/// One track's result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub score: f64,
    pub tempo_score: f64,
    /// The tempo it plays at against the source, and how.
    pub tempo: f64,
    pub factor: Factor,
    /// The key score, after the shift.
    pub key_score: f64,
    /// The semitones the deck's key should move.
    pub shift: i32,
}

/// The ranking: pool indices best first, and every track's result.
#[derive(Debug, Clone, Default)]
pub struct Ranked {
    pub order: Vec<usize>,
    pub cells: Vec<Cell>,
    /// Whether the scores compare with a playing track.
    pub relative: bool,
}

type Scores = (Vec<f64>, Vec<bool>);

fn genre_scores(pool: &Pool, source: usize, candidates: &[usize]) -> Scores {
    let src = &pool.genre[source];
    let mut counts: HashMap<String, usize> = HashMap::new();
    for &c in candidates {
        for w in &pool.genre[c] {
            *counts.entry(w.clone()).or_default() += 1;
        }
    }
    for w in src {
        *counts.entry(w.clone()).or_default() += 1;
    }
    let weights = scores::word_weights(&counts, candidates.len() + 1);
    pool.genre
        .iter()
        .map(|g| scores::shared_words(src, g, &weights))
        .map(|s| (s.unwrap_or(0.0) * 100.0, s.is_some()))
        .unzip()
}

fn label_scores(pool: &Pool, source: usize) -> Scores {
    let src = &pool.label[source];
    pool.label
        .iter()
        .map(|l| {
            let known = !src.is_empty() && !l.is_empty();
            (if known && l == src { 100.0 } else { 0.0 }, known)
        })
        .unzip()
}

fn style_scores(pool: &Pool, source: usize) -> Scores {
    let src = &pool.styles[source];
    if src.is_empty() {
        return (vec![0.0; pool.len()], vec![false; pool.len()]);
    }
    pool.styles
        .iter()
        .map(|s| scores::style_score(src, s).map_or((0.0, false), |v| (v, true)))
        .unzip()
}

fn sound_scores<S: BuildHasher>(
    pool: &Pool,
    source: usize,
    sounds: &HashMap<i64, Vec<f32>, S>,
    common: &Common,
) -> Scores {
    let Some(src) = sounds.get(&pool.ids[source]).and_then(|s| common.like(s)) else {
        return (vec![0.0; pool.len()], vec![false; pool.len()]);
    };
    pool.ids
        .iter()
        .map(|id| {
            sounds
                .get(id)
                .and_then(|v| src.score(v))
                .map_or((0.0, false), |s| (s, true))
        })
        .unzip()
}

fn scalar_scores(pool: &Pool, dim: &Dim, target: f64) -> Scores {
    let sigma = dim.sigma();
    (0..pool.len())
        .map(|i| {
            pool.value(dim, i).map_or((0.0, false), |v| {
                (scores::closeness(v, target, sigma), true)
            })
        })
        .unzip()
}

/// Best score first; ties in path order.
fn in_order(pool: &Pool, mut keep: Vec<usize>, cells: &[Cell]) -> Vec<usize> {
    keep.sort_by(|&a, &b| {
        cells[b]
            .score
            .total_cmp(&cells[a].score)
            .then(pool.place[a].cmp(&pool.place[b]))
    });
    keep
}

/// Ranks every track but `source` (a pool index) against it, its tempo
/// taken as `tempo` (the deck's) or else its own. `common` is what the
/// collection's `sounds` have in common.
pub fn rank<S: BuildHasher>(
    pool: &Pool,
    source: usize,
    tempo: Option<f64>,
    axes: &[Axis],
    filters: Filters,
    sounds: &HashMap<i64, Vec<f32>, S>,
    common: &Common,
) -> Ranked {
    let n = pool.len();
    let src_bpm = tempo.filter(|t| *t > 0.0).unwrap_or(pool.bpm[source]);
    let src_key = pool.wheel(source);
    let tempos: Vec<(f64, f64, Factor)> = pool
        .bpm
        .iter()
        .map(|&b| scores::best_tempo(src_bpm, b))
        .collect();
    let window = filters.tempo_window;
    // A track whose tempo is not known yet is not left out: the window
    // cannot judge it.
    let in_window = |i: usize| {
        if window <= 0.0 || src_bpm <= 0.0 || pool.bpm[i] <= 0.0 {
            return true;
        }
        (tempos[i].1 - src_bpm).abs() / src_bpm * 100.0 <= window
    };
    let candidates: Vec<usize> = (0..n)
        .filter(|&i| i != source && pool.ids[i] != pool.ids[source])
        .filter(|&i| in_window(i))
        .collect();
    let strict: Vec<Option<f64>> = (0..n)
        .map(|i| Some(scores::key_score(src_key?, pool.wheel(i)?)))
        .collect();
    let keep: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&i| {
            !filters.harmonic_only
                || src_key
                    .zip(pool.wheel(i))
                    .is_some_and(|(a, b)| scores::harmonic(a, b))
        })
        .collect();
    let mut cells: Vec<Cell> = (0..n)
        .map(|i| Cell {
            score: 50.0,
            tempo_score: tempos[i].0,
            tempo: tempos[i].1,
            factor: tempos[i].2,
            key_score: strict[i].unwrap_or(0.0),
            shift: 0,
        })
        .collect();
    let mut weighted = vec![0.0; n];
    let mut weight = vec![0.0; n];
    for a in axes.iter().filter(|a| a.strength > 0.0) {
        let Some(dim) = dim_of(a.key) else { continue };
        let (score, has): Scores = match dim.kind {
            Kind::Tempo => (0..n)
                .map(|i| (tempos[i].0, src_bpm > 0.0 && pool.bpm[i] > 0.0))
                .unzip(),
            Kind::Key => (0..n)
                .map(|i| match src_key.zip(pool.wheel(i)) {
                    Some((s, c)) if a.shift_limit > 0 => {
                        let (shift, score) = scores::best_shift(s, c, a.shift_limit);
                        cells[i].shift = shift;
                        cells[i].key_score = score;
                        (score, true)
                    }
                    Some(_) => (strict[i].unwrap_or(0.0), true),
                    None => (0.0, false),
                })
                .unzip(),
            Kind::Genre => genre_scores(pool, source, &candidates),
            Kind::Label => label_scores(pool, source),
            Kind::Style => style_scores(pool, source),
            Kind::Similarity => sound_scores(pool, source, sounds, common),
            Kind::Scalar => scalar_scores(pool, dim, a.value),
        };
        for i in 0..n {
            if has[i] {
                weighted[i] += score[i] * a.strength;
                weight[i] += a.strength;
            }
        }
    }
    for (i, c) in cells.iter_mut().enumerate() {
        if weight[i] > 0.0 {
            c.score = weighted[i] / weight[i];
        }
    }
    Ranked {
        order: in_order(pool, keep, &cells),
        cells,
        relative: true,
    }
}

/// The axes that rank with nothing playing: on, with a target of their
/// own.
pub fn absolute_axes(axes: &[Axis]) -> Vec<Axis> {
    axes.iter()
        .filter(|a| a.strength > 0.0 && !a.sync)
        .filter(|a| dim_of(a.key).is_some_and(|d| !d.kind.relational()))
        .copied()
        .collect()
}

/// Ranks every track on `axes` (from [`absolute_axes`]) alone.
pub fn rank_absolute(pool: &Pool, axes: &[Axis]) -> Ranked {
    let n = pool.len();
    let mut weighted = vec![0.0; n];
    let mut weight = vec![0.0; n];
    for a in axes {
        let Some(dim) = dim_of(a.key) else { continue };
        let (score, has) = scalar_scores(pool, dim, a.value);
        for i in 0..n {
            if has[i] {
                weighted[i] += score[i] * a.strength;
                weight[i] += a.strength;
            }
        }
    }
    let cells: Vec<Cell> = (0..n)
        .map(|i| Cell {
            score: if weight[i] > 0.0 {
                weighted[i] / weight[i]
            } else {
                50.0
            },
            tempo_score: 0.0,
            tempo: pool.bpm[i],
            factor: Factor::AsIs,
            key_score: 0.0,
            shift: 0,
        })
        .collect();
    Ranked {
        order: in_order(pool, (0..n).collect(), &cells),
        cells,
        relative: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: i64, bpm: f64, key: Option<u8>, genre: &str) -> TrackRow {
        TrackRow {
            id,
            path: format!("/m/{id:03}.mp3"),
            bpm: (bpm > 0.0).then_some(bpm),
            musical_key: key,
            genre: genre.into(),
            ..TrackRow::default()
        }
    }

    fn axis(key: &'static str, strength: f64) -> Axis {
        Axis {
            key,
            strength,
            value: 0.5,
            sync: true,
            shift_limit: 0,
        }
    }

    fn pool(rows: &[TrackRow], measures: &Measures) -> Pool {
        Pool::build(rows, measures, Sources::default())
    }

    #[test]
    fn what_all_sounds_share_is_taken_off_before_they_are_compared() {
        let rows = [1, 2, 3].map(|id| track(id, 120.0, None, ""));
        let sounds = HashMap::from([
            (1, vec![3.0, 1.0, 0.0]),
            (2, vec![3.0, 0.0, 1.0]),
            (3, vec![3.0, 1.0, 0.1]),
        ]);
        let p = pool(&rows, &Measures::new());
        let scored = |common: &Common| {
            let axes = [axis("similarity", 1.0)];
            let r = rank(&p, 0, None, &axes, Filters::default(), &sounds, common);
            let ids: Vec<i64> = r.order.iter().map(|&i| p.ids[i]).collect();
            assert_eq!(ids, [3, 2]);
            r.cells[2].score - r.cells[1].score
        };
        let common = Common::of(sounds.values().map(Vec::as_slice));
        assert!(scored(&common) > 1.5 * scored(&Common::default()));
    }

    #[test]
    fn the_top_of_the_import_scale_is_today_and_favours_the_newest_tracks() {
        let imported = |id, date: &str| TrackRow {
            import_date: date.into(),
            ..track(id, 120.0, None, "")
        };
        let rows = [
            imported(1, "2009/3/1"),
            imported(2, "2026/12/19"),
            imported(3, "2026/10/30"),
            imported(4, "2026/12/1"),
            imported(5, "1999/1/1"),
        ];
        let sources = Sources {
            today: meta::day_number(2026, 12, 19).unwrap(),
            ..Sources::default()
        };
        let p = Pool::build(&rows, &Measures::new(), sources);
        let dim = dim_of("imported").unwrap();
        assert_eq!(p.value(dim, 1), Some(1.0), "today is the right end");
        assert_eq!(p.value(dim, 4), Some(0.0), "over twenty years: the left");
        let newest = Axis {
            value: 1.0,
            sync: false,
            ..axis("imported", 1.0)
        };
        let r = rank_absolute(&p, &absolute_axes(&[newest]));
        let ids: Vec<i64> = r.order.iter().map(|&i| p.ids[i]).collect();
        assert_eq!(ids[..3], [2, 4, 3], "the newest first");
        assert!((r.cells[1].score - 100.0).abs() < 1e-9);
        assert!(r.cells[3].score > 80.0, "a few weeks ago still counts");
        assert!(r.cells[0].score < 1.0, "years ago does not");
    }

    #[test]
    fn tempo_and_key_rank_and_the_source_is_left_out() {
        let rows = [
            track(1, 120.0, Some(0), ""),
            track(2, 121.0, Some(7), ""),
            track(3, 150.0, Some(7), ""),
            track(4, 60.0, Some(0), ""),
            track(5, 0.0, None, ""),
        ];
        let p = pool(&rows, &Measures::new());
        let r = rank(
            &p,
            0,
            None,
            &[axis("bpm", 0.5), axis("key", 0.5)],
            Filters::default(),
            &HashMap::new(),
            &Common::default(),
        );
        let ids: Vec<i64> = r.order.iter().map(|&i| p.ids[i]).collect();
        assert_eq!(ids, [4, 2, 5, 3], "no data is neutral 50, not the worst");
        assert_eq!(r.cells[3].factor, Factor::Double);
        assert_eq!(r.cells[4].score, 50.0);
        let window = Filters {
            tempo_window: 10.0,
            harmonic_only: false,
        };
        let r = rank(
            &p,
            0,
            None,
            &[axis("bpm", 0.5)],
            window,
            &HashMap::new(),
            &Common::default(),
        );
        let ids: Vec<i64> = r.order.iter().map(|&i| p.ids[i]).collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
        assert!(
            [2, 4].iter().all(|id| ids.contains(id)),
            "within ten percent, halves and doubles included"
        );
        assert!(ids.contains(&5), "no tempo known: not left out");
        let r = rank(
            &p,
            0,
            Some(150.0),
            &[axis("bpm", 0.5)],
            Filters::default(),
            &HashMap::new(),
            &Common::default(),
        );
        assert_eq!(p.ids[r.order[0]], 3, "the deck's tempo counts");
    }

    #[test]
    fn a_key_shift_is_found_and_kept() {
        let rows = [
            track(1, 120.0, Some(0), ""),
            track(2, 120.0, Some(1), ""),
            track(3, 120.0, None, ""),
        ];
        let p = pool(&rows, &Measures::new());
        let mut key = axis("key", 1.0);
        key.shift_limit = 3;
        let r = rank(
            &p,
            0,
            None,
            &[key],
            Filters::default(),
            &HashMap::new(),
            &Common::default(),
        );
        assert_eq!((r.cells[1].shift, r.cells[1].score), (-1, 88.0));
        assert_eq!(r.cells[2].shift, 0, "a track without a key is not shifted");
        let keyless = rank(
            &p,
            2,
            None,
            &[key],
            Filters::default(),
            &HashMap::new(),
            &Common::default(),
        );
        assert!(
            keyless.cells.iter().all(|c| c.shift == 0),
            "nothing is shifted against a source without a key"
        );
        let only = Filters {
            tempo_window: 0.0,
            harmonic_only: true,
        };
        assert_eq!(
            rank(
                &p,
                0,
                None,
                &[key],
                only,
                &HashMap::new(),
                &Common::default()
            )
            .order,
            Vec::<usize>::new()
        );
    }

    #[test]
    fn genre_and_scalars_score_against_the_source() {
        let rows = [
            track(1, 120.0, None, "Techno, Dub"),
            track(2, 120.0, None, "Dub Techno"),
            track(3, 120.0, None, "House"),
            track(4, 120.0, None, "Other"),
        ];
        let mut m = Measures::new();
        m.insert(
            "mood_party".into(),
            HashMap::from([(1, 0.9), (2, 0.1), (3, 0.9)]),
        );
        let p = pool(&rows, &m);
        let r = rank(
            &p,
            0,
            None,
            &[axis("genre", 1.0)],
            Filters::default(),
            &HashMap::new(),
            &Common::default(),
        );
        assert_eq!(r.cells[1].score, 100.0);
        assert_eq!(r.cells[2].score, 0.0);
        assert_eq!(r.cells[3].score, 50.0, "junk genre counts as none");
        let mut party = axis("party", 1.0);
        party.value = 0.9;
        let r = rank(
            &p,
            0,
            None,
            &[party],
            Filters::default(),
            &HashMap::new(),
            &Common::default(),
        );
        assert_eq!(p.ids[r.order[0]], 3);
        let alone = rank_absolute(&p, &absolute_axes(&[party, axis("bpm", 1.0)]));
        assert!(alone.order.len() == 4 && !alone.relative);
        assert!(
            absolute_axes(&[party]).is_empty(),
            "a synced target has nothing to aim at"
        );
    }

    #[test]
    fn styles_come_from_their_measures() {
        let rows = [track(1, 120.0, None, ""), track(2, 120.0, None, "")];
        let mut m = Measures::new();
        m.insert("style:Techno".into(), HashMap::from([(1, 0.5), (2, 0.4)]));
        let p = pool(&rows, &m);
        let r = rank(
            &p,
            0,
            None,
            &[axis("style", 1.0)],
            Filters::default(),
            &HashMap::new(),
            &Common::default(),
        );
        assert!((r.cells[1].score - 100.0).abs() < 1e-9);
    }
}
