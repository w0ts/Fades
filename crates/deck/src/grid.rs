use std::sync::Arc;

use fades_formats::tempo::{Beats, TempoMap};

/// The deck's beat grid: one tempo held by value (a sample deck sets one
/// while it plays, so it must cost no allocation), or a track's tempo map
/// shared with the app, which draws the same `Arc` the deck plays by. A
/// deck never frees a map: one it lets go of comes back through
/// `Deck::take_retired_grid`.
#[derive(Debug, Clone, PartialEq)]
pub enum Grid {
    /// One tempo from an anchor (beat 0).
    Fixed { bpm: f64, anchor_s: f64 },
    /// A tempo map: one tempo or several.
    Map(Arc<TempoMap>),
}

/// What the deck tells of its grid with its state (copied each block): the
/// grid itself is the `Arc` the app keeps.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GridSummary {
    /// Counts the grids the deck took (`Command::SetGrid`).
    pub generation: u64,
    /// The tempo at the playhead: 60 over the beat length there.
    pub local_bpm: f64,
    /// The beat at the playhead.
    pub beat: f64,
}

impl Grid {
    pub const FIXED: Self = Self::Fixed {
        bpm: 120.0,
        anchor_s: 0.0,
    };

    pub fn new(bpm: f64, anchor_s: f64) -> Self {
        Self::Fixed { bpm, anchor_s }
    }

    /// A track's map, to share between the app and the deck.
    pub fn shared(map: TempoMap) -> Self {
        Self::Map(Arc::new(map))
    }

    /// The grid with tempo markers, as earlier versions stored it
    /// (`TempoMap::from_legacy`); without markers, as it is.
    #[must_use]
    pub fn with_markers(self, markers: &[f64]) -> Self {
        if markers.is_empty() {
            return self;
        }
        TempoMap::from_legacy(self.bpm(), self.anchor_s(), markers).map_or(self, Self::shared)
    }

    /// The tempo map this grid holds. `None` without a usable tempo.
    pub fn to_map(&self) -> Option<TempoMap> {
        match self {
            Self::Fixed { bpm, anchor_s } => TempoMap::constant(*bpm, *anchor_s),
            Self::Map(map) => Some(TempoMap::clone(map)),
        }
    }

    /// The shared map, if the grid is one.
    pub fn map(&self) -> Option<&Arc<TempoMap>> {
        match self {
            Self::Fixed { .. } => None,
            Self::Map(map) => Some(map),
        }
    }

    /// The tempo given with the grid (a map's: its single pin's tempo).
    pub fn bpm(&self) -> f64 {
        match self {
            Self::Fixed { bpm, .. } => *bpm,
            Self::Map(map) => map.bpm(),
        }
    }

    /// Where beat 0 of the grid's first stretch lies (a map's first pin).
    pub fn anchor_s(&self) -> f64 {
        match self {
            Self::Fixed { anchor_s, .. } => *anchor_s,
            Self::Map(map) => map.anchors()[0].time_s,
        }
    }

    /// A tempo the deck can count beats with.
    pub fn is_usable(&self) -> bool {
        let bpm = self.bpm();
        bpm > 0.0 && bpm.is_finite()
    }

    pub fn period_s(&self) -> f64 {
        60.0 / self.bpm()
    }

    pub fn period_at(&self, t_s: f64) -> f64 {
        match self {
            Self::Fixed { .. } => self.period_s(),
            Self::Map(map) => map.period_at(t_s),
        }
    }

    /// The tempo at `t_s`: the grid's own with one tempo, else the
    /// stretch's there.
    pub fn local_bpm(&self, t_s: f64) -> f64 {
        match self {
            Self::Fixed { bpm, .. } => *bpm,
            Self::Map(map) => map.local_bpm(t_s),
        }
    }

    pub fn beat_at(&self, t_s: f64) -> f64 {
        match self {
            Self::Fixed { anchor_s, .. } => (t_s - anchor_s) / self.period_s(),
            Self::Map(map) => map.beat_at(t_s),
        }
    }

    pub fn time_of(&self, beat: f64) -> f64 {
        match self {
            Self::Fixed { anchor_s, .. } => anchor_s + beat * self.period_s(),
            Self::Map(map) => map.time_of(beat),
        }
    }

    /// The stretch of a map holding `t_s`, looked for from `hint` (the one
    /// last found: `TempoMap::anchor_index_near`); 0 for one tempo.
    pub fn stretch_near(&self, t_s: f64, hint: usize) -> usize {
        match self {
            Self::Fixed { .. } => 0,
            Self::Map(map) => map.anchor_index_near(t_s, hint),
        }
    }

    /// `beat_at`, the stretch found from `hint` (`stretch_near`): the same
    /// beat, mostly without a search.
    pub fn beat_near(&self, t_s: f64, hint: usize) -> f64 {
        match self {
            Self::Fixed { .. } => self.beat_at(t_s),
            Self::Map(map) => map.beat_from(map.anchor_index_near(t_s, hint), t_s),
        }
    }

    /// `period_at`, the stretch found from `hint` (`stretch_near`).
    pub fn period_near(&self, t_s: f64, hint: usize) -> f64 {
        match self {
            Self::Fixed { .. } => self.period_s(),
            Self::Map(map) => map.period_from(map.anchor_index_near(t_s, hint)),
        }
    }

    /// What a deck playing at `t_s` tells of this grid (`GridSummary`).
    pub fn summary_at(&self, t_s: f64, generation: u64) -> GridSummary {
        GridSummary {
            generation,
            local_bpm: 60.0 / self.period_at(t_s),
            beat: self.beat_at(t_s),
        }
    }

    pub fn beats_in(&self, from_s: f64, to_s: f64) -> impl Iterator<Item = (f64, bool)> + '_ {
        Beats::beats_in(self, from_s, to_s)
    }

    pub fn nearest_beat(&self, t_s: f64) -> f64 {
        Beats::nearest_beat(self, t_s)
    }

    pub fn offset_from_beat(&self, t_s: f64) -> f64 {
        Beats::offset_from_beat(self, t_s)
    }

    /// How long `beats` beats last from `from_s` (`Beats::span_s`).
    pub fn span_s(&self, from_s: f64, beats: f64) -> f64 {
        Beats::span_s(self, from_s, beats)
    }

    /// One tempo everywhere.
    pub fn is_constant(&self) -> bool {
        match self {
            Self::Fixed { .. } => true,
            Self::Map(map) => map.is_constant(),
        }
    }
}

impl Beats for Grid {
    fn beat_at(&self, t_s: f64) -> f64 {
        Grid::beat_at(self, t_s)
    }

    fn time_of(&self, beat: f64) -> f64 {
        Grid::time_of(self, beat)
    }

    fn period_at(&self, t_s: f64) -> f64 {
        Grid::period_at(self, t_s)
    }

    fn is_constant(&self) -> bool {
        Grid::is_constant(self)
    }
}

pub fn wrap_phase(beats: f64) -> f64 {
    (beats + 0.5).rem_euclid(1.0) - 0.5
}

#[cfg(test)]
mod tests;
