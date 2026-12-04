mod bench;
mod changes;
mod dryrun;
mod helpers;
mod unchanged;

use fades_formats::tempo::{Beats, TempoMap};

use super::signals::Clicks;

/// The farthest `map` puts a beat from where its line belongs, over beats
/// `beats` of `clicks`, s; the map's beat numbers are counted from its
/// beat nearest the first of them.
pub fn worst_miss(map: &TempoMap, clicks: &Clicks, beats: std::ops::Range<usize>) -> f64 {
    let start = beats.start;
    let first = map.beat_at(clicks.lines[start]).round();
    beats
        .map(|k| (map.time_of(first + (k - start) as f64) - clicks.lines[k]).abs())
        .fold(0.0, f64::max)
}

/// Every beat of the track.
pub fn all(clicks: &Clicks) -> std::ops::Range<usize> {
    0..clicks.lines.len()
}
