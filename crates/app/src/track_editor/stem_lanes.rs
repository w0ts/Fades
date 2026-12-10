//! The stems under the Track Editor's big waveform: the track's four stems
//! as lanes, each its own waveform over the same seconds with the grid
//! across it, and the same pointer as the big waveform; without stems, the
//! offer to separate them, or how far that is.

use crate::toolkit::{Type, Width};
use eframe::egui::{self, Align, Layout, Rect, Ui, pos2, vec2};
use fades_engine::STEMS;

use crate::i18n::tr;
use crate::toolkit::{self, Button};
use crate::{theme, waveform};

use super::lanes::Lane;
use super::{Act, Facts, Separation, StemFacts, TrackEditor};

/// What the place under the big waveform shows of the stems.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StemsShown {
    /// Nothing: the stems feature is off, or the track cannot have stems.
    Nothing,
    /// The four lanes.
    Lanes,
    /// The stem file is being read.
    Reading,
    /// Being separated, or queued.
    Separating(Separation),
    /// None yet: the offer to separate them.
    Offer,
}

/// What the stems' place shows: the lanes once read (`lanes`), else what
/// is under way, else the offer.
pub fn stems_shown(facts: &StemFacts, lanes: bool, reading: bool) -> StemsShown {
    if lanes {
        StemsShown::Lanes
    } else if reading {
        StemsShown::Reading
    } else if let Some(done) = facts.separating {
        StemsShown::Separating(done)
    } else if facts.can_generate {
        StemsShown::Offer
    } else {
        StemsShown::Nothing
    }
}

/// The share of the room the lanes take from the big waveform.
const LANES_SHARE: f32 = 0.45;
/// The least height of a lane, px.
const LEAST_LANE: f32 = 14.0;
/// The space between two lanes, px.
const LANE_GAP: f32 = 1.0;
/// The row of the offer or the progress, px.
const ROW: f32 = 22.0;
/// The space between the big waveform and the stems, px.
const SPACING: f32 = 2.0;
/// The least height of the big waveform, px.
const LEAST_WAVE: f32 = 60.0;

/// The big waveform's height and the stems' under it, out of `room` px
/// for both.
pub fn split(room: f32, shown: StemsShown) -> (f32, f32) {
    let stems = match shown {
        StemsShown::Nothing => return (room, 0.0),
        StemsShown::Lanes => {
            let least = STEMS as f32 * LEAST_LANE + (STEMS - 1) as f32 * LANE_GAP;
            (room * LANES_SHARE).max(least)
        }
        StemsShown::Reading | StemsShown::Separating(_) | StemsShown::Offer => ROW,
    };
    ((room - stems - SPACING).max(LEAST_WAVE), stems)
}

/// The four lanes in `place`, top to bottom, each with its stem: the
/// decks' order, the drums at the bottom.
pub fn lane_rects(place: Rect) -> [(usize, Rect); STEMS] {
    let lane = (place.height() - (STEMS - 1) as f32 * LANE_GAP) / STEMS as f32;
    let mut order = crate::stems::display_order();
    order.reverse();
    std::array::from_fn(|row| {
        let top = place.top() + row as f32 * (lane + LANE_GAP);
        let rect = Rect::from_x_y_ranges(place.x_range(), top..=top + lane);
        (order[row], rect)
    })
}

impl TrackEditor {
    /// The stems in their colours, for the big waveform's Stems mode, once
    /// their lanes are read.
    pub(super) fn stem_wave(&self) -> Option<waveform::StemWave<'_>> {
        let lanes = self.stem_lanes.lanes()?;
        Some(waveform::StemWave {
            peaks: &lanes.peaks,
            order: crate::stems::display_order(),
            colours: lanes.colours,
        })
    }

    /// Reads the lanes of the track's stem file when it has one, and says
    /// what the stems' place shows.
    pub(super) fn stems_shown(&mut self, facts: &Facts<'_>) -> StemsShown {
        self.stem_lanes.follow(facts.stems.file.as_deref());
        stems_shown(
            &facts.stems,
            self.stem_lanes.lanes().is_some(),
            self.stem_lanes.working(),
        )
    }

    /// The stems' place: the lanes, the progress, or the offer.
    pub(super) fn stems(
        &mut self,
        ui: &mut Ui,
        lane: &Lane<'_>,
        response: &egui::Response,
        shown: StemsShown,
        acts: &mut Vec<Act>,
    ) {
        let mut drawn = std::mem::take(&mut self.stems_drawn.1);
        drawn.clear();
        match shown {
            StemsShown::Lanes => {
                self.paint_lanes(ui, lane, &mut drawn);
                self.wave_input(ui, lane, response, acts);
            }
            StemsShown::Reading => note(ui, lane.rect, tr("Reading the stems…")),
            StemsShown::Separating(Separation::Queued) => note(ui, lane.rect, tr("Stems queued")),
            StemsShown::Separating(Separation::Running(done)) => progress(ui, lane.rect, done),
            StemsShown::Offer => {
                if offer(ui, lane.rect) {
                    acts.push(Act::GenerateStems);
                }
            }
            StemsShown::Nothing => {}
        }
        self.stems_drawn = (shown, drawn);
    }

    /// Each stem's waveform in its lane, in its colour, with the grid and
    /// the marks over it and its name in the corner.
    fn paint_lanes(&self, ui: &Ui, place: &Lane<'_>, drawn: &mut Vec<Rect>) {
        let Some(lanes) = self.stem_lanes.lanes() else {
            return;
        };
        let t = theme::get(ui.ctx());
        let position_s = place.facts.deck().position_s;
        for (stem, rect) in lane_rects(place.rect) {
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, t.well);
            let colour = lanes.colours[stem];
            let style = waveform::WaveStyle {
                mode: waveform::WaveMode::Mono,
                colors: [colour; 3],
                direct: false,
            };
            waveform::paint_fine(
                &painter,
                rect,
                (&lanes.peaks[stem], &lanes.fine[stem]),
                place.window,
                position_s,
                &style,
            );
            self.guides(&painter, &place.within(rect));
            painter.text(
                pos2(rect.left() + 4.0, rect.top() + 2.0),
                egui::Align2::LEFT_TOP,
                lanes.names[stem].to_uppercase(),
                toolkit::sans(Type::MICRO),
                colour,
            );
            drawn.push(rect);
        }
    }
}

/// A line of dim text in `rect`.
fn note(ui: &mut Ui, rect: Rect, text: &str) {
    let dim = theme::get(ui.ctx()).text_dim;
    ui.painter_at(rect).text(
        rect.left_center() + vec2(4.0, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        toolkit::sans(Type::CAPTION),
        dim,
    );
}

/// The separation's progress, as the browser shows it.
fn progress(ui: &mut Ui, rect: Rect, done: f32) {
    in_row(ui, rect, |ui| {
        ui.add(
            egui::ProgressBar::new(done)
                .desired_width(Width::FIELD)
                .text(format!(
                    "{} {:.0}%",
                    tr("Separating the stems"),
                    100.0 * done
                )),
        );
    });
}

/// The offer to separate the track's stems: whether it was taken.
fn offer(ui: &mut Ui, rect: Rect) -> bool {
    in_row(ui, rect, |ui| {
        ui.add(Button::new(tr("Generate Stems")))
            .on_hover_text(tr(
                "Separate the track into drums, bass, other and vocals, to see them here as lanes",
            ))
            .clicked()
    })
}

/// `add` on a row in `rect`.
fn in_row<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let row = egui::UiBuilder::new()
        .max_rect(rect.shrink2(vec2(4.0, 0.0)))
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(row, add).inner
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn the_lanes_show_once_read_else_what_is_under_way() {
        let none = StemFacts::default();
        let file = StemFacts {
            file: Some(PathBuf::from("a.fstem")),
            ..StemFacts::default()
        };
        assert_eq!(stems_shown(&file, true, false), StemsShown::Lanes);
        assert_eq!(stems_shown(&file, false, true), StemsShown::Reading);
        assert_eq!(
            stems_shown(&file, false, false),
            StemsShown::Nothing,
            "a stem file that cannot be read"
        );
        let offer = StemFacts {
            can_generate: true,
            ..StemFacts::default()
        };
        assert_eq!(stems_shown(&offer, false, false), StemsShown::Offer);
        let separating = StemFacts {
            separating: Some(Separation::Running(0.4)),
            ..StemFacts::default()
        };
        assert_eq!(
            stems_shown(&separating, false, false),
            StemsShown::Separating(Separation::Running(0.4))
        );
        assert_eq!(
            stems_shown(&separating, true, false),
            StemsShown::Lanes,
            "separated again: the lanes stay"
        );
        assert_eq!(stems_shown(&none, false, false), StemsShown::Nothing);
    }

    #[test]
    fn the_lanes_share_the_room_with_the_big_waveform() {
        assert_eq!(split(400.0, StemsShown::Nothing), (400.0, 0.0));
        let (wave, stems) = split(400.0, StemsShown::Lanes);
        assert!((stems - 180.0).abs() < 1e-3, "{stems}");
        assert!((wave + stems + SPACING - 400.0).abs() < 1e-3);
        assert_eq!(split(400.0, StemsShown::Offer), (376.0, ROW));
        assert_eq!(
            split(400.0, StemsShown::Separating(Separation::Queued)).1,
            ROW
        );
        let (wave, stems) = split(80.0, StemsShown::Lanes);
        assert_eq!(wave, LEAST_WAVE, "the big waveform keeps its least");
        assert!(stems >= 4.0 * LEAST_LANE, "and the lanes theirs");
    }

    #[test]
    fn four_lanes_fill_their_place_top_to_bottom_drums_last() {
        let place = Rect::from_min_size(pos2(10.0, 100.0), vec2(300.0, 83.0));
        let lanes = lane_rects(place);
        let stems: Vec<usize> = lanes.iter().map(|&(stem, _)| stem).collect();
        assert_eq!(stems, vec![3, 2, 1, 0]);
        assert_eq!(lanes[0].1.top(), place.top());
        assert!((lanes[3].1.bottom() - place.bottom()).abs() < 1e-3);
        for (_, rect) in lanes {
            assert!((rect.height() - 20.0).abs() < 1e-3);
            assert_eq!(rect.x_range(), place.x_range());
        }
        assert!((lanes[1].1.top() - lanes[0].1.bottom() - LANE_GAP).abs() < 1e-3);
    }
}
