//! The track's sections on a deck (rules in `crate::track_sections`): on
//! the big waveform a named tag where each starts and the bar numbers
//! within each, the waveform tinted in each section's colour when the
//! preference asks for it, the strip of blocks under the overview and the
//! bars left to the next section beside the time. A section's tag is
//! clicked to go there and right-clicked for its cue menu: a section the
//! analysis found becomes a cue for the menu, kept only if the menu edits
//! it; the rest of the map stays the analysis's.

use eframe::egui::{self, Rect, Sense, Ui};
use fades_engine::{Command, CueKind, DeckCommand, DeckState, Grid, HOTCUES};

use super::DeckView;
use crate::automatic_cues::Request;
use crate::track_sections::{self, Section};
use crate::waveform::{self, sections as paint};
use crate::{cue_look, theme, toolkit};

/// A beat's length when the deck has no grid: 120 BPM.
const DEFAULT_BEAT_S: f64 = 0.5;

impl DeckView {
    /// The section starts of the deck's track: its section cues and the
    /// found sections they leave standing (`track_sections::starts`).
    pub(crate) fn section_starts(&self) -> Vec<Section> {
        track_sections::starts(self.cues(), &self.automatic.cues, self.section_near_s())
    }

    /// Each hotcue pad's colour as its cue in the deck's list shows
    /// (`cue_look::colour`: a section start's is its part's), for the
    /// controllers' pad lights; `None` for a slot the list has no cue on.
    pub(crate) fn hotcue_colours(&self) -> [Option<[u8; 3]>; HOTCUES] {
        std::array::from_fn(|slot| {
            let (_, c) = self.cues()?.on_slot(slot)?;
            Some(cue_look::colour_rgb(CueKind::from(c.kind), &c.name))
        })
    }

    /// How near a found section yields to one of the user's: a bar of the
    /// deck's grid (`track_sections::near_s`).
    pub(crate) fn section_near_s(&self) -> f64 {
        let beat_s = self.grid.as_ref().map_or(DEFAULT_BEAT_S, Grid::period_s);
        track_sections::near_s(beat_s)
    }

    /// Whether the deck's track plays from stems, which give the finer map.
    pub(super) fn has_stem_file(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.stems.is_some())
    }

    /// The tags of the sections that start in `window` on a big waveform
    /// in `rect`; a click goes there, a right-click asks for the menu of
    /// its cue: the cue it returns, when it already is one.
    pub(super) fn section_marks(
        &self,
        ui: &Ui,
        (rect, window): (Rect, (f64, f64)),
        starts: &[Section],
        out: &mut Vec<Command>,
    ) -> Option<u32> {
        let painter = ui.painter_at(rect);
        let mut menu = None;
        for (n, start) in starts.iter().enumerate() {
            let x = waveform::x_of(rect, window, start.start_s);
            let colour = theme::section(start.kind);
            let Some(tag) = paint::start_mark(&painter, rect, x, colour, &start.name) else {
                continue;
            };
            let id = ui.scope_id().with(("section", self.index, n));
            let response = ui
                .interact(tag, id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(start.name.clone());
            if response.clicked() {
                out.push(self.deck(DeckCommand::Seek {
                    seconds: start.start_s,
                }));
            }
            if response.secondary_clicked() {
                match start.cue {
                    Some(cue) => menu = Some(cue),
                    None => self.automatic.ask(Request::EditSection(n)),
                }
            }
        }
        menu
    }

    /// Each bar line of `window` numbered within its section.
    pub(super) fn bar_numbers(
        &self,
        painter: &egui::Painter,
        (rect, window): (Rect, (f64, f64)),
        state: &DeckState,
        starts: &[Section],
    ) {
        let Some(grid) = self.grid(state) else { return };
        let bars: Vec<f64> = grid
            .beats_in(window.0, window.1)
            .filter(|&(_, bar)| bar)
            .map(|(at, _)| at)
            .collect();
        let spacing = match bars.as_slice() {
            [a, b, ..] => waveform::x_of(rect, window, *b) - waveform::x_of(rect, window, *a),
            _ => f32::INFINITY,
        };
        let ink = theme::get(painter.ctx()).well_dim;
        for at in bars {
            let Some(section) = track_sections::index_at(starts, at) else {
                return;
            };
            let number = track_sections::bar_number(grid, starts[section].start_s, at);
            let x = waveform::x_of(rect, window, at);
            paint::bar_number(painter, rect, (x, spacing), number, ink);
        }
    }

    /// The waveform of `window` tinted in each section's colour: whether
    /// it was painted (the preference is on and the track has sections).
    pub(super) fn paint_tinted(
        painter: &egui::Painter,
        (rect, window): (Rect, (f64, f64)),
        (peaks, position_s): (&waveform::Peaks, f64),
        starts: &[Section],
    ) -> bool {
        if starts.is_empty() || !waveform::section_tint(painter.ctx()) {
            return false;
        }
        let style = waveform::WaveStyle::get(painter.ctx());
        let end = window.1.max(starts.last().map_or(0.0, |s| s.start_s));
        for (start, span) in starts.iter().zip(track_sections::spans(starts, end + 1.0)) {
            let Some(part) = paint::span_rect(rect, window, span) else {
                continue;
            };
            let tint = paint::tinted(&style, theme::section(start.kind));
            let clipped = painter.with_clip_rect(part.intersect(painter.clip_rect()));
            waveform::paint(&clipped, rect, peaks, window, position_s, &tint);
        }
        true
    }

    /// The strip of section blocks in `strip`, which shows the seconds of
    /// `window` (the whole track under the overview) of a track
    /// `duration_s` long.
    pub(super) fn section_strip(
        painter: &egui::Painter,
        (strip, window): (Rect, (f64, f64)),
        duration_s: f64,
        starts: &[Section],
    ) {
        let spans = track_sections::spans(starts, duration_s);
        let blocks: Vec<paint::Block<'_>> = starts
            .iter()
            .zip(spans)
            .map(|(s, span)| paint::Block {
                span,
                colour: theme::section(s.kind),
                name: &s.name,
            })
            .collect();
        paint::strip(painter, strip, window, &blocks);
    }

    /// The track's sections on a lane of their own showing `window` (the
    /// Track Editor's section lane) of a track `duration_s` long: a block
    /// in each section's colour with its name, as under the overview.
    pub(crate) fn section_lane(
        &self,
        painter: &egui::Painter,
        (rect, window): (Rect, (f64, f64)),
        duration_s: f64,
    ) {
        Self::section_strip(painter, (rect, window), duration_s, &self.section_starts());
    }

    /// The bars left to the next section and its name, for beside the
    /// time left ("-2 Drop"), with the ink it reads in; nothing without
    /// sections or after the last.
    pub(super) fn section_ahead(
        &self,
        ui: &Ui,
        state: &DeckState,
    ) -> Option<(String, egui::Color32)> {
        let grid = self.grid(state)?;
        let starts = self.section_starts();
        let (bars, next) = track_sections::ahead(&starts, grid, state.position_s)?;
        let t = theme::get(ui.ctx());
        let ink = toolkit::ink::readable_on(theme::section(next.kind), t.surface);
        Some((track_sections::ahead_text(bars, &next.name), ink))
    }
}
