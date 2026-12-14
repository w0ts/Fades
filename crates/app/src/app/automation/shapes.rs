//! The decks as the automatic mix reads them: each track's structure (its
//! section map as the deck shows it, the level of each bar), its mix-out
//! cue, its bar now, and the channels a transition mixes out.

use fades_analysis::section_map::PartKind;
use fades_engine::{DECKS, EngineState, Grid};
use fades_library::CuePoint;

use crate::automation::shape::{Shape, Start};
use crate::automation::transition::Channel;
use crate::automation::{self as auto, DeckLook, Next, ON_AIR_FADER};
use crate::{App, track_sections};

impl App {
    /// Deck `d`'s grid: the one the deck plays on, else a steady one at
    /// the master tempo.
    pub(super) fn deck_grid(&self, d: usize, state: &EngineState) -> Grid {
        self.decks[d]
            .grid(&state.decks[d])
            .cloned()
            .unwrap_or_else(|| {
                let bpm = super::master_bpm(state);
                Grid::new(if bpm > 20.0 { bpm } else { auto::FALLBACK_BPM }, 0.0)
            })
    }

    /// Deck `d`'s bar now.
    pub(super) fn bar_now(&self, d: usize, state: &EngineState) -> Option<f64> {
        let s = &state.decks[d];
        s.loaded
            .then(|| self.deck_grid(d, state).beat_at(s.position_s) / 4.0)
    }

    /// The structure of deck `d`'s track and the grid it is counted on;
    /// `None` without a track.
    pub(super) fn deck_shape(&self, d: usize, state: &EngineState) -> Option<(Shape, Grid)> {
        let s = &state.decks[d];
        if !s.loaded || s.duration_s <= 0.0 {
            return None;
        }
        let view = &self.decks[d];
        let grid = self.deck_grid(d, state);
        let bar = |t: f64| grid.beat_at(t) / 4.0;
        let end = bar(s.duration_s);
        let bars = end.ceil().max(0.0) as usize;
        let levels: Vec<f32> = view.screen_info().map_or_else(Vec::new, |(_, peaks)| {
            (0..bars)
                .map(|b| {
                    let first = b as f64 * 4.0;
                    peaks.amplitude(grid.time_of(first), grid.time_of(first + 4.0))
                })
                .collect()
        });
        let starts: Vec<Start> = self
            .deck_sections(d)
            .into_iter()
            .map(|(start_s, kind)| Start {
                bar: bar(start_s),
                kind,
            })
            .collect();
        Some((Shape::new(&starts, &levels, end), grid))
    }

    /// Deck `d`'s section starts as the deck shows them, the user's edits
    /// included, in seconds, each with the kind it stands for
    /// (`track_sections::standing_for`); none until the deck has read its
    /// track's found map.
    pub(super) fn deck_sections(&self, d: usize) -> Vec<(f64, Option<PartKind>)> {
        let view = &self.decks[d];
        if view.automatic.stale(view.track_id()) {
            return Vec::new();
        }
        let near_s = view.section_near_s();
        view.section_starts()
            .iter()
            .map(|s| {
                let kind = track_sections::standing_for(s, &view.automatic.cues, near_s);
                (s.start_s, kind)
            })
            .collect()
    }

    /// Deck `d`'s mix-out cue in seconds: its fade out cue, else its last
    /// hotcue in the second half.
    fn mix_cue_s(&self, d: usize, state: &EngineState) -> Option<(f64, &'static str)> {
        let all = || {
            self.decks[d]
                .cues()
                .into_iter()
                .flat_map(|l| l.cues().map(|c| (c.kind, c.start_s, c.hotcue.is_some())))
        };
        let hotcues = all().filter(|c| c.2).map(|(kind, start, _)| (kind, start));
        let fade_out = auto::first_of(
            CuePoint::FADE_OUT,
            all().map(|(kind, start, _)| (kind, start)),
        );
        auto::mix_cue_s(
            state.decks[d].duration_s,
            auto::last_hotcue_s(hotcues),
            fade_out,
        )
    }

    /// Deck `d`'s mix-out cue, in its bars.
    pub(super) fn mix_cue_bar(&self, d: usize, grid: &Grid, state: &EngineState) -> Option<f64> {
        self.mix_cue_s(d, state).map(|(s, _)| grid.beat_at(s) / 4.0)
    }

    /// Deck `d`'s fade in cue, in seconds.
    pub(super) fn fade_in_s(&self, d: usize) -> Option<f64> {
        self.decks[d]
            .cues()
            .and_then(|l| auto::first_of(CuePoint::FADE_IN, l.cues().map(|c| (c.kind, c.start_s))))
    }

    /// The deck on air (playing, fader up) a load onto `deck` mixes out of:
    /// the loudest.
    pub(super) fn lead_deck(&self, deck: usize, state: &EngineState) -> Option<usize> {
        let faders = self.mixer.status().fader;
        (0..self.settings.deck_count.min(DECKS))
            .filter(|&d| d != deck && state.decks[d].playing && faders[d] > ON_AIR_FADER)
            .max_by(|&a, &b| faders[a].total_cmp(&faders[b]))
    }

    /// The channels a transition onto `deck` mixes out, `out` first, as
    /// they are now.
    pub(super) fn channels(&self, deck: usize, out: usize, state: &EngineState) -> Vec<Channel> {
        let m = self.mixer.status();
        let channel = |d: usize| Channel {
            deck: d,
            fader: m.fader[d],
            bass: m.eq[d][0],
            filter: f32::midpoint(m.filter[d], 1.0),
        };
        let others = (0..self.settings.deck_count.min(DECKS)).filter(|&d| {
            d != deck && d != out && state.decks[d].playing && m.fader[d] > ON_AIR_FADER
        });
        std::iter::once(out).chain(others).map(channel).collect()
    }

    /// The decks as Auto DJ's tick sees them.
    pub(super) fn deck_looks(&self, state: &EngineState) -> Vec<DeckLook> {
        let faders = self.mixer.status().fader;
        (0..self.settings.deck_count.min(DECKS))
            .map(|d| {
                let view = &self.decks[d];
                let s = &state.decks[d];
                DeckLook {
                    usable: !view.live && view.sample_deck.is_none(),
                    playing: s.playing,
                    fader: faders[d],
                    length_s: if s.loaded { s.duration_s } else { 0.0 },
                    next: if view.is_busy() {
                        Next::Loading
                    } else if s.loaded && !self.deck_used(d, s.generation) {
                        Next::Ready
                    } else {
                        Next::Nothing
                    },
                }
            })
            .collect()
    }
}
