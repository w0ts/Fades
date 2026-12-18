//! Bar one of a grid that has none: the tempo analysis finds the beats and
//! takes the first one of the file. Two things tell where the bars start:
//! the downbeats the beat model finds, and the beats the low end comes in
//! and drops out on, which is at a bar line nearly always. Neither is good
//! enough alone: on real tracks the model alone moved more bar ones away
//! from where they belong than onto it. Where both say the same, they are
//! right. Where they do not, the bars of the grid the track had before are
//! the better guess ([`settled`]).

use fades_formats::tempo::{Beats as _, TempoMap};

use super::choose::renumbered;
use crate::section_map::low_end;
use crate::sections::HOP;
use crate::signal::ANALYSIS_RATE;

/// Downbeats within this of a beat of the track's grid vote for its bar
/// one, s.
const DOWNBEAT_REACH_S: f64 = 0.035;
/// The share of the model's downbeats that must be on one beat of the bar,
/// …
const MODEL_SHARE: f64 = 0.7;
/// … how many downbeats it takes, …
const MODEL_VOTES: usize = 8;
/// … and the share of the low end's changes that must be on it too.
const BASS_SHARE: f64 = 0.6;
/// The beats the low end is compared over, before and after a change.
const SPAN: usize = 4;
/// The least change of the low end that counts, of its usual loud level.
const CHANGE: f64 = 0.35;

/// `map` with its bar one where the model's `downbeats` (s) and the low end
/// of the track (`mono` at the analysis rate) both put it, every beat
/// staying where it is; `map` itself when it is there already. `None` when
/// they do not tell, or not the same.
pub fn bar_one(map: &TempoMap, downbeats: &[f64], mono: &[f32]) -> Option<TempoMap> {
    let shift = model_beat(&bar_votes(map, downbeats))?;
    (bass_beat(&bass_votes(map, mono)) == Some(shift)).then(|| starting_on(map, shift))
}

/// `map` with the bar one it should have: where [`bar_one`] puts it, else
/// where the bar lines of `before` are, the grid the track had first; as it
/// is when those do not fall on its beats.
pub fn settled(
    map: &TempoMap,
    downbeats: &[f64],
    mono: &[f32],
    before: Option<&TempoMap>,
) -> TempoMap {
    let end_s = mono.len() as f64 / f64::from(ANALYSIS_RATE);
    bar_one(map, downbeats, mono)
        .or_else(|| {
            let lines = bar_lines(&from_the_start(before?), end_s);
            model_beat(&bar_votes(map, &lines)).map(|shift| starting_on(map, shift))
        })
        .unwrap_or_else(|| map.clone())
}

/// The times of `map`'s bar lines up to `end_s`.
fn bar_lines(map: &TempoMap, end_s: f64) -> Vec<f64> {
    let first = (map.beat_at(0.0) / 4.0).ceil() as i64;
    let last = (map.beat_at(end_s) / 4.0).floor() as i64;
    (first..=last)
        .map(|bar| map.time_of((4 * bar) as f64))
        .collect()
}

/// A grid an earlier version's tempo analysis gave a track that starts on a
/// beat is pinned on the second beat, as the grid's lead put the first one
/// just before the file: it gets its bars from the first beat, as now.
fn from_the_start(map: &TempoMap) -> TempoMap {
    let early = 60.0 / map.bpm() - map.anchors()[0].time_s;
    if map.is_constant() && (0.0..=crate::tempo::GRID_LEAD_S).contains(&early) {
        starting_on(map, 3)
    } else {
        map.clone()
    }
}

/// The beat of the bar the model's downbeats are on.
fn model_beat(votes: &[usize; 4]) -> Option<usize> {
    let all: usize = votes.iter().sum();
    let most = (0..4).max_by_key(|&r| votes[r])?;
    (all >= MODEL_VOTES && votes[most] as f64 >= MODEL_SHARE * all as f64).then_some(most)
}

/// The beat of the bar the low end changes on.
fn bass_beat(votes: &[f64; 4]) -> Option<usize> {
    let all: f64 = votes.iter().sum();
    let most = (0..4).max_by(|&a, &b| votes[a].total_cmp(&votes[b]))?;
    (all > 0.0 && votes[most] >= BASS_SHARE * all).then_some(most)
}

/// `map` with beat `shift` of its bars as bar one.
fn starting_on(map: &TempoMap, shift: usize) -> TempoMap {
    if shift == 0 {
        return map.clone();
    }
    if !map.is_constant() {
        return renumbered(map, shift);
    }
    // One tempo: pinned on the first bar of the file. A bar that starts up
    // to the grid's lead before the file is that bar, at 0 s.
    let beat = map.period_at(0.0);
    let lead = crate::tempo::GRID_LEAD_S;
    let line = map.anchors()[0].time_s + (shift as i64 - map.anchors()[0].beat) as f64 * beat;
    let first = ((line + lead).rem_euclid(4.0 * beat) - lead).max(0.0);
    TempoMap::constant(map.bpm(), first)
        .map_or_else(|| map.clone(), |m| m.with_helpers(map.helpers().to_vec()))
}

/// How many `downbeats` fall on each beat of `map`'s bars (the first: bar
/// one); those off its beats are left out.
pub fn bar_votes(map: &TempoMap, downbeats: &[f64]) -> [usize; 4] {
    let mut votes = [0usize; 4];
    for &d in downbeats {
        let nearest = map.beat_at(d).round();
        if (map.time_of(nearest) - d).abs() <= DOWNBEAT_REACH_S {
            votes[nearest.rem_euclid(4.0) as usize] += 1;
        }
    }
    votes
}

/// How much the low end of the track changes on each beat of `map`'s bars
/// (the first: bar one): the parts where the bass or the kick comes in or
/// drops out, the bigger the change the more it counts.
pub fn bass_votes(map: &TempoMap, mono: &[f32]) -> [f64; 4] {
    let mut votes = [0.0; 4];
    let (first, levels) = beat_levels(map, &low_end(mono), mono.len());
    let mut sorted = levels.clone();
    sorted.sort_by(f64::total_cmp);
    let usual = sorted.get(sorted.len() * 95 / 100).copied().unwrap_or(0.0);
    if usual <= 0.0 || levels.len() < 2 * SPAN {
        return votes;
    }
    let levels: Vec<f64> = levels.iter().map(|l| (l / usual).min(1.5)).collect();
    let mean = |part: &[f64]| part.iter().sum::<f64>() / part.len() as f64;
    let mut changes = vec![0.0; levels.len() + 1];
    for i in SPAN..=levels.len() - SPAN {
        changes[i] = (mean(&levels[i..i + SPAN]) - mean(&levels[i - SPAN..i])).abs();
    }
    for (i, &change) in changes.iter().enumerate() {
        let near = &changes[i.saturating_sub(SPAN)..(i + SPAN + 1).min(changes.len())];
        if change >= CHANGE && near.iter().all(|&c| c <= change) {
            votes[(first + i as i64).rem_euclid(4) as usize] += change * change;
        }
    }
    votes
}

/// The mean level of each beat of the file, from the one it starts in, and
/// that beat's number.
fn beat_levels(map: &TempoMap, low: &[f32], samples: usize) -> (i64, Vec<f64>) {
    let rate = f64::from(ANALYSIS_RATE);
    let first = map.beat_at(0.0).ceil() as i64 - 1;
    let last = map.beat_at(samples as f64 / rate).floor() as i64;
    let frame = |beat: i64| {
        let at = map.time_of(beat as f64).max(0.0) * rate / HOP as f64;
        (at as usize).min(low.len().saturating_sub(1))
    };
    let levels = (first..last)
        .map(|beat| {
            let from = frame(beat);
            let part = &low[from..frame(beat + 1).max(from + 1).min(low.len())];
            part.iter().map(|&l| f64::from(l)).sum::<f64>() / part.len().max(1) as f64
        })
        .collect();
    (first, levels)
}

#[cfg(test)]
mod tests {
    use fades_formats::tempo::Anchor;

    use super::*;

    /// A minute of a 60 Hz bass that comes and goes every 8 bars, the first
    /// change on beat `from` of a 120 BPM grid that starts at 0.1 s.
    fn bass(from: u32) -> Vec<f32> {
        let rate = f64::from(ANALYSIS_RATE);
        (0..(60.0 * rate) as usize)
            .map(|i| {
                let t = i as f64 / rate;
                let beat = (t - 0.1) * 2.0 - f64::from(from);
                let on = beat >= 0.0 && (beat / 32.0).floor() as i64 % 2 == 0;
                let wave = (2.0 * std::f64::consts::PI * 60.0 * t).sin() as f32;
                if on { 0.5 * wave } else { 0.0 }
            })
            .collect()
    }

    fn grid() -> TempoMap {
        TempoMap::constant(120.0, 0.1).unwrap()
    }

    /// Downbeats on beat `beat` of `map`'s bars.
    fn downbeats(map: &TempoMap, beat: i32) -> Vec<f64> {
        (0..20)
            .map(|k| map.time_of(f64::from(beat + 4 * k)))
            .collect()
    }

    #[test]
    fn it_moves_where_the_model_and_the_bass_agree_and_no_beat_moves() {
        let map = grid();
        let moved = bar_one(&map, &downbeats(&map, 2), &bass(2)).expect("both say so");
        assert!((moved.first_bar_s() - 1.1).abs() < 1e-9);
        assert!((moved.bpm() - 120.0).abs() < f64::EPSILON);
        let there = bar_one(&map, &downbeats(&map, 0), &bass(0));
        assert_eq!(there, Some(map), "already there");
    }

    #[test]
    fn it_stays_when_one_of_them_does_not_say_so() {
        let map = grid();
        let clear = downbeats(&map, 2);
        assert_eq!(bar_one(&map, &clear, &bass(0)), None, "the bass says no");
        assert_eq!(bar_one(&map, &clear, &vec![0.0; 1 << 20]), None, "silence");
        assert_eq!(bar_one(&map, &clear, &[]), None, "no audio");
        assert_eq!(bar_one(&map, &clear[..7], &bass(2)), None, "few downbeats");
        let split = [downbeats(&map, 0), clear.clone()].concat();
        assert_eq!(bar_one(&map, &split, &bass(2)), None, "half and half");
        let off: Vec<f64> = clear.iter().map(|t| t + 0.2).collect();
        assert_eq!(bar_one(&map, &off, &bass(2)), None, "between the beats");
    }

    #[test]
    fn a_bar_that_starts_with_the_file_is_the_first_bar() {
        // The first kick at the file's start, taken for the beat before bar
        // one of the grid: the first bar starts at 0, not four beats on.
        let map = TempoMap::constant(136.0, 60.0 / 136.0 - 0.0003).unwrap();
        assert_eq!(starting_on(&map, 3).first_bar_s(), 0.0);
    }

    #[test]
    fn when_they_do_not_say_so_the_bars_of_the_grid_before_stay() {
        let map = grid();
        let clear = downbeats(&map, 2);
        let before = TempoMap::constant(120.0, 0.61).unwrap();
        let settle = |mono: &[f32]| settled(&map, &clear, mono, Some(&before)).first_bar_s();
        assert!((settle(&bass(2)) - 1.1).abs() < 1e-9, "both say so");
        assert!((settle(&bass(0)) - 0.6).abs() < 1e-9, "the grid before");
        assert_eq!(settled(&map, &clear, &bass(0), None), map);
        let other = TempoMap::constant(133.0, 0.3).unwrap();
        assert_eq!(settled(&map, &clear, &bass(0), Some(&other)), map);
    }

    #[test]
    fn a_grid_pinned_on_the_second_beat_of_the_file_starts_on_the_first() {
        let silence = vec![0.0; 1 << 21];
        let late = TempoMap::constant(136.0, 60.0 / 136.0 - 0.0003).unwrap();
        let moved = settled(&late, &[], &silence, Some(&late));
        assert_eq!(moved.first_bar_s(), 0.0);
        let placed = TempoMap::constant(136.0, 0.43).unwrap();
        assert_eq!(settled(&placed, &[], &silence, Some(&placed)), placed);
    }

    #[test]
    fn bar_one_moves_on_a_grid_with_tempo_changes_too() {
        let pin = |time_s, beat| Anchor { time_s, beat };
        let map = TempoMap::new(vec![pin(0.0, 0), pin(16.0, 32), pin(31.0, 64)], 120.0).unwrap();
        let at = downbeats(&map, 1);
        assert_eq!(bar_votes(&map, &at), [0, 20, 0, 0]);
        let moved = starting_on(&map, 1);
        assert_eq!(moved.beat_at(at[3]).round().rem_euclid(4.0), 0.0);
        assert!((moved.anchors()[1].time_s - 16.0).abs() < 1e-12);
    }
}
