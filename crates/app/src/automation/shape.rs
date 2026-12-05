//! A track's structure as the automatic transition reads it: its drops and
//! breaks (the automatic cues), where its sound starts and where its music
//! ends (a faded tail counts as outro). Everything is in bars on the
//! track's own grid: bar `b` starts at beat `4 b`.
//!
//! Pure rules; `app/automation/shapes.rs` reads them off the decks.

/// A drop or break weaker than this is a small change, not a section.
pub const MIN_STRENGTH: f32 = 0.3;
/// Sections come in phrases of this many bars from the grid's first beat.
pub const PHRASE_BARS: f64 = 8.0;
/// A change this close to a phrase line is taken as on it.
pub const SNAP_BARS: f64 = 1.0;
/// The track's loud level: the bar level this share of bars stay under.
const LOUD_RANK: f64 = 0.75;
/// The music ends after the last bar at or above this share of the loud
/// level.
const END_SHARE: f32 = 0.5;
/// The sound starts at the first bar at or above this share of it.
const SOUND_SHARE: f32 = 0.25;
/// Two bar positions closer than this are the same.
const SAME_BAR: f64 = 1e-6;

/// One drop or break the analysis found, in bars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub bar: f64,
    /// A drop (the bass comes in), else a break (the bass goes out).
    pub drop: bool,
    pub strength: f32,
}

/// A section change that counts: strong enough, snapped to its phrase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    pub bar: f64,
    pub drop: bool,
}

/// A track's structure.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    /// The changes that count, in time order, between the first sound and
    /// the music's end.
    pub changes: Vec<Change>,
    /// The first bar with sound.
    pub first_sound: f64,
    /// Where the music ends: after its last loud bar.
    pub music_end: f64,
    /// Where the audio ends.
    pub end: f64,
}

/// The incoming track's intro: from its first sound to its first drop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Intro {
    pub from: f64,
    pub drop: f64,
}

impl Intro {
    pub fn bars(self) -> f64 {
        self.drop - self.from
    }
}

/// Where the outgoing track hands over: the incoming's first drop lands on
/// `bar`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landing {
    pub bar: f64,
    /// Its outro has no bass: `bar` is its last break.
    pub bassless: bool,
    /// The section change before the landing: the transition fits after it.
    pub room_from: f64,
}

impl Landing {
    pub fn room(self) -> f64 {
        self.bar - self.room_from
    }
}

impl Shape {
    /// The structure from what the analysis found, the peak level of each
    /// bar from bar 0, and the bar where the audio ends.
    pub fn new(found: &[Found], levels: &[f32], end: f64) -> Self {
        let first_sound = first_sound(levels);
        let music_end = music_end(levels, end);
        let mut found: Vec<Found> = found
            .iter()
            .filter(|f| f.strength >= MIN_STRENGTH && f.bar.is_finite())
            .copied()
            .collect();
        found.sort_by(|a, b| a.bar.total_cmp(&b.bar));
        let mut changes: Vec<Change> = Vec::new();
        for f in found {
            let bar = snap(f.bar);
            if bar <= first_sound + SAME_BAR || bar >= music_end - SAME_BAR {
                continue;
            }
            match changes.last_mut() {
                Some(last) if (last.bar - bar).abs() < SAME_BAR => last.drop = f.drop,
                _ => changes.push(Change { bar, drop: f.drop }),
            }
        }
        Self {
            changes,
            first_sound,
            music_end,
            end,
        }
    }

    /// From the first sound to the first drop, when there is one.
    pub fn intro(&self) -> Option<Intro> {
        let drop = self.changes.iter().find(|c| c.drop)?;
        Some(Intro {
            from: self.first_sound,
            drop: drop.bar,
        })
        .filter(|i| i.bars() > 0.0)
    }

    /// The landing point: the last break when the track ends on one (its
    /// outro has no bass), else the end of its music.
    pub fn landing(&self) -> Option<Landing> {
        let last = self.changes.last()?;
        let (bar, bassless) = if last.drop {
            (self.music_end, false)
        } else {
            (last.bar, true)
        };
        let room_from = self
            .changes
            .iter()
            .rev()
            .find(|c| c.bar < bar - SAME_BAR)
            .map_or(self.first_sound, |c| c.bar);
        Some(Landing {
            bar,
            bassless,
            room_from,
        })
        .filter(|l| l.room() > 0.0)
    }
}

/// `bar` on its phrase line when it lies within [`SNAP_BARS`] of one, else
/// on its nearest bar.
pub fn snap(bar: f64) -> f64 {
    let line = (bar / PHRASE_BARS).round() * PHRASE_BARS;
    if (bar - line).abs() <= SNAP_BARS + SAME_BAR {
        line
    } else {
        bar.round()
    }
}

/// The level most bars of the track reach.
fn loud_level(levels: &[f32]) -> f32 {
    let mut sorted: Vec<f32> = levels.iter().copied().filter(|l| l.is_finite()).collect();
    if sorted.is_empty() {
        return 0.0;
    }
    sorted.sort_by(f32::total_cmp);
    let rank = ((sorted.len() - 1) as f64 * LOUD_RANK).round() as usize;
    sorted[rank]
}

/// The bar after the last one at or above half the loud level; `end`
/// without levels.
pub fn music_end(levels: &[f32], end: f64) -> f64 {
    let loud = loud_level(levels);
    if loud <= 0.0 {
        return end;
    }
    levels
        .iter()
        .rposition(|&l| l >= loud * END_SHARE)
        .map_or(end, |i| (i as f64 + 1.0).min(end))
}

/// The first bar with sound; bar 0 without levels.
pub fn first_sound(levels: &[f32]) -> f64 {
    let loud = loud_level(levels);
    if loud <= 0.0 {
        return 0.0;
    }
    levels
        .iter()
        .position(|&l| l >= loud * SOUND_SHARE)
        .map_or(0.0, |i| i as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(at: &[(f64, bool, f32)]) -> Vec<Found> {
        at.iter()
            .map(|&(bar, drop, strength)| Found {
                bar,
                drop,
                strength,
            })
            .collect()
    }

    fn flat(bars: usize) -> Vec<f32> {
        vec![0.8; bars]
    }

    #[test]
    fn changes_near_a_phrase_line_snap_to_it() {
        assert!((snap(33.0) - 32.0).abs() < 1e-9);
        assert!((snap(31.0) - 32.0).abs() < 1e-9);
        assert!((snap(30.0) - 30.0).abs() < 1e-9, "two bars off: kept");
        assert!((snap(29.6) - 30.0).abs() < 1e-9, "on its nearest bar");
        assert!((snap(-0.5)).abs() < 1e-9);
    }

    #[test]
    fn a_faded_tail_ends_the_music_earlier() {
        let mut levels = flat(100);
        for (i, l) in levels.iter_mut().enumerate().skip(90) {
            *l = 0.8 * (1.0 - (i - 89) as f32 / 10.0);
        }
        // Bar 94 is at 0.4 (half of 0.8), bar 95 under it.
        assert!((music_end(&levels, 100.0) - 95.0).abs() < 1e-9);
        assert!((music_end(&flat(100), 100.0) - 100.0).abs() < 1e-9);
        assert!((music_end(&[], 64.0) - 64.0).abs() < 1e-9, "no levels");
        assert!((music_end(&[0.0; 10], 10.0) - 10.0).abs() < 1e-9, "silence");
    }

    #[test]
    fn the_sound_starts_at_the_first_bar_with_a_quarter_of_the_loud_level() {
        let mut levels = flat(64);
        levels[0] = 0.0;
        levels[1] = 0.1;
        assert!((first_sound(&levels) - 2.0).abs() < 1e-9);
        assert!(first_sound(&[]).abs() < 1e-9);
    }

    #[test]
    fn weak_changes_and_those_outside_the_music_do_not_count() {
        let all = found(&[
            (16.0, true, 0.2),
            (32.0, true, 0.9),
            (0.0, true, 1.0),
            (130.0, false, 1.0),
        ]);
        let shape = Shape::new(&all, &flat(128), 128.0);
        assert_eq!(
            shape.changes,
            [Change {
                bar: 32.0,
                drop: true
            }]
        );
        assert_eq!(shape.intro().map(Intro::bars), Some(32.0));
    }

    #[test]
    fn a_bassless_outro_lands_on_its_last_break() {
        let all = found(&[
            (16.0, true, 1.0),
            (64.0, false, 1.0),
            (80.0, true, 1.0),
            (112.0, false, 0.8),
        ]);
        let landing = Shape::new(&all, &flat(128), 128.0).landing().unwrap();
        assert!(landing.bassless);
        assert!((landing.bar - 112.0).abs() < 1e-9);
        assert!((landing.room() - 32.0).abs() < 1e-9, "after the last drop");
    }

    #[test]
    fn an_outro_with_bass_lands_where_the_music_ends() {
        let all = found(&[(16.0, true, 1.0), (64.0, false, 1.0), (97.0, true, 1.0)]);
        let mut levels = flat(128);
        levels[120..].fill(0.1);
        let shape = Shape::new(&all, &levels, 128.0);
        let landing = shape.landing().unwrap();
        assert!(!landing.bassless);
        assert!(
            (landing.bar - 120.0).abs() < 1e-9,
            "the faded tail is outro"
        );
        assert!((landing.room_from - 96.0).abs() < 1e-9, "snapped");
    }

    #[test]
    fn a_track_without_sections_has_no_intro_nor_landing() {
        let shape = Shape::new(&[], &flat(64), 64.0);
        assert_eq!(shape.changes, []);
        assert_eq!(shape.intro(), None);
        assert_eq!(shape.landing(), None);
        let breaks_only = Shape::new(&found(&[(32.0, false, 1.0)]), &flat(64), 64.0);
        assert_eq!(breaks_only.intro(), None, "no drop: no intro");
        assert!(breaks_only.landing().is_some_and(|l| l.bassless));
    }
}
