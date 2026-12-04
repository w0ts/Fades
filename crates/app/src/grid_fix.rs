//! Fixing a wrong beat grid from what the phase meter says.
//!
//! A track whose grid is off sounds wrong when the decks' grids agree. The
//! DJ nudges it until it sounds right, which leaves the two grids standing
//! apart: the sync's phase, a fraction of a beat in −0.5 … +0.5. With the
//! tempos locked that number holds still; with them apart it runs and
//! wraps, and means nothing. So only a settled reading is captured
//! ([`PhaseTracker`]).
//!
//! A capture is queued against the track ([`GridQueue`], kept between
//! sessions) and applied later, when the user says so: moving the grid of
//! a track that plays in a mix would move it out of time.
//!
//! There is no cap on a reading: ±0.5 looks ambiguous (half a beat early
//! or late?) but the two differ by a whole beat, and a grid moved by a
//! whole beat is the same grid.

use std::path::{Path, PathBuf};

use fades_formats::tempo::{Beats, TempoMap};
use serde::{Deserialize, Serialize};

/// How long a reading must hold, how many samples that needs, and how far
/// it may wander meanwhile (in beats). Sampled about once a second.
pub const SETTLE_SECONDS: f64 = 3.0;
pub const SETTLE_SAMPLES: usize = 3;
pub const SETTLE_TOLERANCE: f64 = 0.01;
/// A reading older than this says nothing about now.
pub const STALE_SECONDS: f64 = 5.0;
/// How often the phase is sampled.
pub const SAMPLE_SECONDS: f64 = 1.0;

/// A phase in beats as seconds at `bpm`; `None` without a tempo.
pub fn phase_to_s(phase: f64, bpm: f64) -> Option<f64> {
    (bpm > 0.0).then(|| phase * 60.0 / bpm)
}

/// One captured grid error, waiting to be applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridFix {
    pub track: i64,
    pub deck: String,
    pub phase: f64,
    pub bpm: f64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub captured_at: String,
    /// Where on the track it was captured: a grid whose tempo changes moves
    /// there. Fixes of earlier versions have none.
    #[serde(default)]
    pub at_s: Option<f64>,
}

impl GridFix {
    pub fn offset_s(&self) -> f64 {
        phase_to_s(self.phase, self.bpm).unwrap_or(0.0)
    }

    /// "+12 ms   (+0.025 beat @ 124.0)   Artist - Title   ·   deck A, when".
    pub fn line(&self) -> String {
        let name = if self.artist.is_empty() && self.title.is_empty() {
            format!("#{}", self.track)
        } else {
            format!("{} - {}", self.artist, self.title)
        };
        format!(
            "{:+.0} ms   ({:+.3} beat @ {:.1})   {name}   ·   deck {}, {}",
            self.offset_s() * 1000.0,
            self.phase,
            self.bpm,
            self.deck,
            self.captured_at
        )
    }
}

/// The grid moved by the fix, where it was captured.
pub fn moved_map(map: &TempoMap, fix: &GridFix) -> Option<TempoMap> {
    let at_s = fix.at_s.unwrap_or(map.anchors()[0].time_s);
    fixed_map(map, at_s, fix.phase, fix.bpm)
}

/// The map moved by `phase` beats at `bpm`: one tempo moves its anchor
/// ([`shifted_anchor`]); otherwise the stretch at `at_s` moves.
pub fn fixed_map(map: &TempoMap, at_s: f64, phase: f64, bpm: f64) -> Option<TempoMap> {
    if map.is_constant() {
        let anchor_s = shifted_anchor(map.anchors()[0].time_s, phase, bpm)?;
        return map.with_anchor_moved(0, anchor_s);
    }
    map.with_stretch_shifted(at_s, phase_to_s(phase, bpm)?)
}

/// The grid anchor moved by `phase` beats at `bpm`, never before the
/// file's start. `None` without a tempo.
pub fn shifted_anchor(anchor_s: f64, phase: f64, bpm: f64) -> Option<f64> {
    let offset = phase_to_s(phase, bpm)?;
    let beat = 60.0 / bpm;
    let mut moved = anchor_s + offset;
    while moved < 0.0 {
        moved += beat;
    }
    Some(moved)
}

/// The recent phase readings of each deck, and whether one has settled.
#[derive(Debug, Clone, Default)]
pub struct PhaseTracker {
    decks: [Vec<(f64, f64)>; 4],
}

impl PhaseTracker {
    pub fn add(&mut self, deck: usize, phase: f64, at: f64) {
        let Some(samples) = self.decks.get_mut(deck) else {
            return;
        };
        samples.push((at, phase));
        samples.retain(|&(t, _)| t >= at - STALE_SECONDS * 2.0);
    }

    pub fn clear(&mut self, deck: usize) {
        if let Some(samples) = self.decks.get_mut(deck) {
            samples.clear();
        }
    }

    pub fn latest(&self, deck: usize) -> Option<f64> {
        self.decks.get(deck)?.last().map(|&(_, p)| p)
    }

    /// Whether the deck's phase held still long enough to be the grid's
    /// error: a drifting phase (tempos apart) is not settled, nor a wrap.
    pub fn settled(&self, deck: usize, now: f64) -> bool {
        let Some(samples) = self.decks.get(deck) else {
            return false;
        };
        let Some(&(last, _)) = samples.last() else {
            return false;
        };
        if samples.len() < SETTLE_SAMPLES || now - last > STALE_SECONDS {
            return false;
        }
        let window: Vec<(f64, f64)> = samples
            .iter()
            .copied()
            .filter(|&(t, _)| now - t <= SETTLE_SECONDS)
            .collect();
        if window.len() < SETTLE_SAMPLES
            || window[window.len() - 1].0 - window[0].0 < SETTLE_SECONDS - 1.5
        {
            return false;
        }
        let (lo, hi) = window
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), &(_, p)| {
                (lo.min(p), hi.max(p))
            });
        hi - lo <= SETTLE_TOLERANCE
    }
}

/// The captured fixes, kept as JSON so they survive a restart. One entry
/// per track: capturing it again is a correction, not a second entry.
#[derive(Debug, Clone)]
pub struct GridQueue {
    path: PathBuf,
}

impl GridQueue {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn default_path() -> PathBuf {
        crate::dirs::data().join("grid-fixes.json")
    }

    /// The fixes; an unreadable file or entry is left out (and logged).
    pub fn entries(&self) -> Vec<GridFix> {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&text) else {
            log::warn!("grid fixes: {} is unreadable", self.path.display());
            return Vec::new();
        };
        items
            .into_iter()
            .filter_map(|item| {
                serde_json::from_value(item.clone())
                    .inspect_err(|e| log::warn!("grid fixes: dropping {item}: {e}"))
                    .ok()
            })
            .collect()
    }

    pub fn add(&self, fix: GridFix) -> std::io::Result<()> {
        let mut fixes: Vec<GridFix> = self
            .entries()
            .into_iter()
            .filter(|f| f.track != fix.track)
            .collect();
        fixes.push(fix);
        self.write(&fixes)
    }

    pub fn remove(&self, tracks: &[i64]) -> std::io::Result<()> {
        let fixes: Vec<GridFix> = self
            .entries()
            .into_iter()
            .filter(|f| !tracks.contains(&f.track))
            .collect();
        self.write(&fixes)
    }

    fn write(&self, fixes: &[GridFix]) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(fixes).map_err(std::io::Error::other)?;
        write_atomically(&self.path, &text)
    }
}

fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(track: i64, phase: f64) -> GridFix {
        GridFix {
            track,
            deck: "B".into(),
            phase,
            bpm: 120.0,
            title: "Song".into(),
            artist: "Artist".into(),
            captured_at: "22:10".into(),
            at_s: None,
        }
    }

    #[test]
    fn a_phase_moves_the_anchor_by_that_much_of_a_beat() {
        assert!((fix(1, 0.25).offset_s() - 0.125).abs() < 1e-12);
        let anchor = |anchor_s, fix: &GridFix| {
            let map = TempoMap::constant(120.0, anchor_s).unwrap();
            moved_map(&map, fix).map(|m| m.anchors()[0].time_s)
        };
        assert!((anchor(1.0, &fix(1, 0.25)).unwrap() - 1.125).abs() < 1e-12);
        // Before the start: a whole beat later.
        assert!((anchor(0.1, &fix(1, -0.4)).unwrap() - 0.4).abs() < 1e-12);
        let no_tempo = GridFix {
            bpm: 0.0,
            ..fix(1, 0.1)
        };
        assert_eq!(anchor(1.0, &no_tempo), None);
        assert!(
            fix(1, 0.25)
                .line()
                .starts_with("+125 ms   (+0.250 beat @ 120.0)   Artist - Song")
        );
    }

    #[test]
    fn a_phase_that_holds_still_settles() {
        let mut t = PhaseTracker::default();
        for s in 0..4 {
            t.add(1, 0.12 + f64::from(s) * 0.001, f64::from(s));
        }
        assert!(t.settled(1, 3.0));
        assert_eq!(t.latest(1), Some(0.123));
        // Gone quiet.
        assert!(!t.settled(1, 9.0));
        assert!(!t.settled(0, 3.0));
    }

    #[test]
    fn a_drifting_phase_does_not_settle() {
        let mut t = PhaseTracker::default();
        for s in 0..5 {
            t.add(0, f64::from(s) * 0.05, f64::from(s));
        }
        assert!(!t.settled(0, 4.0));
        let mut short = PhaseTracker::default();
        short.add(0, 0.1, 0.0);
        short.add(0, 0.1, 0.5);
        assert!(!short.settled(0, 0.5));
    }

    #[test]
    fn the_queue_keeps_one_fix_per_track_across_restarts() {
        let dir = std::env::temp_dir().join(format!("fades-grid-{}", std::process::id()));
        let queue = GridQueue::new(dir.join("grid-fixes.json"));
        queue.add(fix(1, 0.1)).unwrap();
        queue.add(fix(2, 0.2)).unwrap();
        queue.add(fix(1, -0.3)).unwrap();
        let again = GridQueue::new(dir.join("grid-fixes.json"));
        let phases: Vec<(i64, f64)> = again.entries().iter().map(|f| (f.track, f.phase)).collect();
        assert_eq!(phases, [(2, 0.2), (1, -0.3)]);
        again.remove(&[2]).unwrap();
        assert_eq!(again.entries().len(), 1);
        std::fs::write(
            dir.join("grid-fixes.json"),
            r#"[{"track": 5}, {"track": 6, "deck": "A", "phase": 0.1, "bpm": 128.0}]"#,
        )
        .unwrap();
        assert_eq!(again.entries().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
