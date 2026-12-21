//! The two decks of a row in one strip above the decks, interleaved: a
//! line per stem when both have their stems there (the first deck's stem as
//! a half waveform above it, the second deck's below), else one line with
//! their whole waveforms; each stem's controls on the left, row by row in
//! the same order (A's, B's, A's, B's…).

use eframe::egui::{self, Align, Layout, Rect, Ui};
use fades_engine::{Command, DeckState, STEMS};

use super::big_view::BigView;
use super::parts::Area;
use super::stem_row::{self, CONTROLS_MAX, CONTROLS_WIDTH, LANE_GAP, stem_look};
use super::{DeckView, WaveAbove, ZoomKind, strip};
use crate::theme;
use crate::waveform::Edge;
use crate::waveform::sections::Sides;

/// The rows of a strip `whole` with two decks' stems interleaved: for the
/// first deck (`upper`) or the second, each stem's row, in display order
/// top to bottom. The rows of both decks alternate, one gap between them.
pub fn rows(whole: Rect, upper: bool) -> [Rect; STEMS] {
    placed_rows(whole, |k| 2 * k + usize::from(!upper))
}

/// The rows of a deck's stems' controls with the whole waveforms
/// interleaved: as on its own strip, the four together in front of its
/// half, the first deck's (`upper`) on top.
pub fn block_rows(whole: Rect, upper: bool) -> [Rect; STEMS] {
    placed_rows(whole, |k| k + if upper { 0 } else { STEMS })
}

/// Eight rows down the strip `whole`, one gap between them: stem `k`'s
/// row is row `at(k)`.
fn placed_rows(whole: Rect, at: impl Fn(usize) -> usize) -> [Rect; STEMS] {
    let count = 2 * STEMS;
    let lane = (whole.height() - (count - 1) as f32 * LANE_GAP) / count as f32;
    std::array::from_fn(|k| {
        let row = at(k);
        let top = whole.top() + row as f32 * (lane + LANE_GAP);
        Rect::from_x_y_ranges(whole.x_range(), top..=top + lane)
    })
}

/// Where a deck's half wave goes for its stem `k`, over `x`: `(area,
/// wave)`, the wave mirrored about `wave`'s middle (the stem's line, half
/// way between the two decks' rows) and cut to `area`, above the line for
/// the first deck (`upper`), below it for the second.
pub fn half(whole: Rect, k: usize, upper: bool, x: egui::Rangef) -> (Rect, Rect) {
    let (top, bottom) = (rows(whole, true)[k], rows(whole, false)[k]);
    let line = f32::midpoint(top.top(), bottom.bottom());
    if upper {
        let area = Rect::from_x_y_ranges(x, top.top()..=line);
        (
            area,
            Rect::from_x_y_ranges(x, top.top()..=2.0 * line - top.top()),
        )
    } else {
        let area = Rect::from_x_y_ranges(x, line..=bottom.bottom());
        (
            area,
            Rect::from_x_y_ranges(x, 2.0 * line - bottom.bottom()..=bottom.bottom()),
        )
    }
}

/// Where the two decks' waves start in the strip `whole`: after the
/// stems' controls when either deck shows them there (`controls`), the
/// same for both, so the decks line up across the width.
pub fn wave_left(whole: Rect, controls: bool) -> f32 {
    if controls {
        whole.left() + CONTROLS_WIDTH + ROW_SPACING
    } else {
        whole.left()
    }
}

/// The room between a row's controls and its wave.
const ROW_SPACING: f32 = 2.0;

/// A deck's half of the strip `whole` with the whole waveforms
/// interleaved, over `x`: `(area, wave)`, one line in the middle, the first
/// deck's (`upper`) above it, the second deck's below; each wave mirrored
/// about the line.
pub fn whole_half(whole: Rect, upper: bool, x: egui::Rangef) -> (Rect, Rect) {
    let line = whole.center().y;
    let ys = if upper {
        whole.top()..=line
    } else {
        line..=whole.bottom()
    };
    (
        Rect::from_x_y_ranges(x, ys),
        Rect::from_x_y_ranges(x, whole.y_range()),
    )
}

/// How the two decks of a row share their strip, the same for both: their
/// stems interleaved line by line (`stems`, both decks' stems there), or
/// their whole waveforms on one line; with a column of stem controls on
/// the left (`controls`, either deck shows them on the strip). In the
/// small strip (`small`) the whole waveforms only, and the controls on a
/// row of their own, the first deck's on top and the second deck's at the
/// bottom, as on each deck's own small strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shared {
    pub stems: bool,
    pub controls: bool,
    pub small: bool,
}

/// The small strip `whole` with the whole waveforms interleaved: the
/// first deck's controls row, the waves between, the second deck's
/// controls row; no rows without `controls`.
pub fn small_parts(whole: Rect, controls: bool) -> (Rect, Rect, Rect) {
    let row = if controls {
        stem_row::controls_height(false)
    } else {
        0.0
    };
    let gap = if controls { LANE_GAP } else { 0.0 };
    let (top, bottom) = (whole.top() + row, whole.bottom() - row);
    (
        Rect::from_x_y_ranges(whole.x_range(), whole.top()..=top),
        Rect::from_x_y_ranges(whole.x_range(), top + gap..=bottom - gap),
        Rect::from_x_y_ranges(whole.x_range(), bottom..=whole.bottom()),
    )
}

/// How far left of its place a deck's letter, `size` tall, goes: in halves
/// too short for it (`height`) the two letters stand side by side, the
/// `first` deck's on the left, and not one on the other.
fn letter_aside(height: f32, size: f32, first: bool) -> f32 {
    // (A capital takes about three quarters of its size.)
    if first && height < size * 0.75 {
        size
    } else {
        0.0
    }
}

/// Where a deck's sections go over its halves `areas`: at the strip's outer
/// edge, over the first deck's (`upper`) top half wave and under the second
/// deck's bottom one. The two decks' cue tags so meet on the line between
/// them; the bar numbers go next to the sections (`Sides::half`).
fn sections_at(areas: &[Rect], upper: bool) -> Option<(Rect, Edge)> {
    if upper {
        areas.first().map(|&area| (area, Edge::Top))
    } else {
        areas.last().map(|&area| (area, Edge::Foot))
    }
}

impl DeckView {
    /// Whether the deck shares the strip with the other deck of its row,
    /// interleaved: asked for, and its big view in the big strip above the
    /// decks.
    pub fn interleaves(&self) -> bool {
        self.parts.paired_lanes
            && self.parallel_strip().is_some()
            && self.strip_wave() != WaveAbove::Off
    }

    /// Whether the deck's strip above the decks is the small one.
    pub fn small_strip(&self) -> bool {
        self.strip_wave() == WaveAbove::Small
    }

    /// Whether the deck's stems can be interleaved line by line: its stem
    /// lanes are the big view and the stems are there.
    pub fn interleaves_stems(&self) -> bool {
        self.strip_wave() == WaveAbove::Big
            && self.shape().big_above() == BigView::StemLanes
            && self.lanes_ready()
    }

    /// Whether the deck shows its stems' controls on the strip.
    pub fn strip_controls(&self) -> bool {
        self.shape().stem_on_strip(self.split)
    }

    /// The deck's half of the interleaved strip `whole` (the first deck's,
    /// `upper`, or the second's), shared as `shared` says: its stems'
    /// controls in their rows, when it shows them there, and its half
    /// waves. The marks go over every half; the bar numbers, cue tags, zoom
    /// buttons and letter only over its first. A right-click opens the
    /// layout panel; on the whole waveform a drag moves the track and a
    /// track dropped loads to the deck, not on the stems' lines.
    pub fn strip_interleaved(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (whole, upper, shared): (Rect, bool, Shared),
        out: &mut Vec<Command>,
    ) {
        self.stem_block = None;
        self.wave_rect = Some(whole);
        let state = &self.scrolled(state);
        let window = self.zoom_window(state, ZoomKind::Strip);
        if shared.small {
            let (top, waves, bottom) = small_parts(whole, shared.controls);
            if shared.controls && self.strip_controls() {
                let row = if upper { top } else { bottom };
                let builder = egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(Layout::top_down(Align::Min));
                ui.scope_builder(builder, |ui| self.stem_controls_row(ui, false, out));
            }
            let (area, wave) = whole_half(waves, upper, waves.x_range());
            self.interleaved_wave(ui, (area, wave), window, state);
            self.interleaved_marks(ui, (&[area], upper), (window, state, false), out);
            return;
        }
        let left = wave_left(whole, shared.controls);
        let x = egui::Rangef::new(left, whole.right());
        if shared.controls && self.strip_controls() {
            let rows = if shared.stems {
                rows(whole, upper)
            } else {
                block_rows(whole, upper)
            };
            self.interleaved_controls(ui, rows, left, out);
        }
        let areas: Vec<Rect> = if shared.stems {
            let (info, _) = self.stem_info();
            let order = crate::stems::display_order().into_iter().rev();
            order
                .enumerate()
                .map(|(k, stem)| {
                    let (area, wave) = half(whole, k, upper, x);
                    let colour = stem_look(&info, stem).1;
                    self.lane_wave(ui, (area, wave), stem, (window, state), colour);
                    area
                })
                .collect()
        } else {
            let (area, wave) = whole_half(whole, upper, x);
            self.interleaved_wave(ui, (area, wave), window, state);
            vec![area]
        };
        self.interleaved_marks(ui, (&areas, upper), (window, state, shared.stems), out);
    }

    /// Over the deck's halves `areas` (the first deck's, `upper`, or the
    /// second's) showing `window`: a mouse area each
    /// (a right-click opens the panel; on the whole waveform, not on the
    /// stems' lines, `stems`, a drag moves the track and a track dropped
    /// loads to the deck), the marks over every half, and the bar numbers,
    /// cue tags, zoom buttons and letter over the first.
    fn interleaved_marks(
        &mut self,
        ui: &mut Ui,
        (areas, upper): (&[Rect], bool),
        (window, state, stems): ((f64, f64), &DeckState, bool),
        out: &mut Vec<Command>,
    ) {
        for (k, &area) in areas.iter().enumerate() {
            let id = ui.scope_id().with(("interleaved", self.index, k));
            let sense = if stems {
                egui::Sense::click()
            } else {
                super::waveforms::zoom_sense()
            };
            let response = ui.interact(area, id, sense);
            if !stems {
                self.drag_track(&response, area, window, state, out);
                // A track dropped on the deck's half loads to the deck.
                self.track_drop(ui, &response);
            }
            self.layout_popup(&response, Area::BigView);
            self.wheel_zoom(ui, (area, window), ZoomKind::Strip);
            if k > 0 {
                self.plain_marks(&ui.painter_at(area), (area, window), state);
            }
        }
        let Some(&area) = areas.first() else {
            return;
        };
        let starts = self.section_starts();
        let (outer, edge) = sections_at(areas, upper).unwrap_or((area, Edge::Foot));
        let sides = Sides::half(outer, edge);
        if let Some(id) = self.big_marks(ui, (area, window), (state, &starts), sides, out) {
            self.open_cue_menu(ui.ctx(), id);
        }
        self.zoom_buttons(ui, area, ZoomKind::Strip);
        let t = theme::get(ui.ctx());
        let playhead = crate::waveform::x_of(area, (0.0, 1.0), super::PLAYHEAD_AT);
        let size = strip::letter_size(2.0 * area.height());
        let aside = letter_aside(area.height(), size, self.index.is_multiple_of(2));
        ui.painter().text(
            strip::letter_end(area, playhead) - egui::vec2(aside, 0.0),
            egui::Align2::RIGHT_CENTER,
            self.letter(),
            egui::FontId::proportional(size),
            t.deck_ink(self.index),
        );
    }

    /// The deck's stems' controls in its `rows`, left of `left`, on the
    /// deck's colour.
    fn interleaved_controls(
        &mut self,
        ui: &mut Ui,
        rows: [Rect; STEMS],
        left: f32,
        out: &mut Vec<Command>,
    ) {
        let (info, there) = self.stem_info();
        let t = theme::get(ui.ctx());
        let order = crate::stems::display_order().into_iter().rev();
        for (row, stem) in rows.into_iter().zip(order) {
            let (name, colour) = stem_look(&info, stem);
            let place = Rect::from_x_y_ranges(row.left()..=left, row.y_range());
            ui.painter()
                .rect_filled(place, 0.0, t.deck_wash(self.index));
            let builder = egui::UiBuilder::new()
                .max_rect(place)
                .layout(Layout::left_to_right(Align::Center));
            ui.scope_builder(builder, |ui| {
                ui.spacing_mut().item_spacing.x = ROW_SPACING;
                let size = (row.height().min(CONTROLS_MAX), CONTROLS_MAX);
                ui.add_enabled_ui(there, |ui| {
                    self.lane_controls(ui, (stem, size), (&name, colour, t.text_dim), out);
                });
            });
        }
    }

    /// The deck's whole waveform as a half wave in `area`, mirrored about
    /// the middle of `wave`, with its playhead.
    fn interleaved_wave(
        &mut self,
        ui: &Ui,
        (area, wave): (Rect, Rect),
        window: (f64, f64),
        state: &DeckState,
    ) {
        let t = theme::get(ui.ctx());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, t.well);
        let mut texture = self.zoom_texture.take();
        let peaks = match self.loaded.as_ref().filter(|_| state.loaded) {
            Some(loaded) => Some(&loaded.peaks),
            None => self
                .recording()
                .map(crate::waveform::live::LivePeaks::peaks),
        };
        if let Some(peaks) = peaks {
            let place = (&painter, wave, window);
            self.paint_zoomed(
                ui,
                place,
                (peaks, state.position_s),
                ("strip", &mut texture),
            );
        }
        self.zoom_texture = texture;
        let x = crate::waveform::x_of(area, window, state.position_s);
        crate::waveform::marker(&painter, area, x, t.danger, 2.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn whole() -> Rect {
        // Eight rows of 10 with seven gaps of one.
        Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 8.0 * 10.0 + 7.0 * LANE_GAP))
    }

    #[test]
    fn letters_stand_side_by_side_only_in_halves_too_short_for_them() {
        // A computer's big strip: one over the other.
        assert!(letter_aside(22.0, 24.0, true).abs() < 1e-4);
        // A phone's: the first deck's goes left, the other stays.
        assert!((letter_aside(6.0, 14.0, true) - 14.0).abs() < 1e-4);
        assert!(letter_aside(6.0, 14.0, false).abs() < 1e-4);
    }

    #[test]
    fn the_sections_stay_at_the_strip_s_outer_edges() {
        let x = egui::Rangef::new(0.0, 100.0);
        let halves = |upper| std::array::from_fn::<_, STEMS, _>(|k| half(whole(), k, upper, x).0);
        let (above, top) = sections_at(&halves(true), true).unwrap();
        let (below, foot) = sections_at(&halves(false), false).unwrap();
        assert_eq!((above.top(), top), (whole().top(), Edge::Top));
        assert_eq!((below.bottom(), foot), (whole().bottom(), Edge::Foot));
        assert_eq!(sections_at(&[], true), None);
    }

    #[test]
    fn without_stems_the_whole_waves_share_one_line_in_the_middle() {
        let x = egui::Rangef::new(40.0, 100.0);
        let (above, up) = whole_half(whole(), true, x);
        let (below, down) = whole_half(whole(), false, x);
        let line = whole().center().y;
        assert_eq!((above.top(), above.bottom()), (whole().top(), line));
        assert_eq!((below.top(), below.bottom()), (line, whole().bottom()));
        assert_eq!(up.center().y, line);
        assert_eq!(down, up, "both mirrored about the same line");
    }

    #[test]
    fn without_stems_each_deck_s_controls_stay_together_by_its_half() {
        let (a, b) = (block_rows(whole(), true), block_rows(whole(), false));
        let line = whole().center().y;
        assert!(a.iter().all(|r| r.bottom() <= line), "A's four on top");
        assert!(b.iter().all(|r| r.top() >= line), "B's four below");
        assert!(a.windows(2).all(|w| w[0].top() < w[1].top()), "in order");
    }

    #[test]
    fn the_small_strip_has_a_deck_s_controls_row_at_each_end() {
        let (top, waves, bottom) = small_parts(whole(), true);
        assert_eq!(top.top(), whole().top());
        assert_eq!(bottom.bottom(), whole().bottom());
        assert_eq!(top.height(), bottom.height());
        assert!(top.bottom() < waves.top() && waves.bottom() < bottom.top());
        let (_, all, _) = small_parts(whole(), false);
        assert_eq!(all, whole(), "no rows without controls");
    }

    #[test]
    fn both_decks_waves_start_at_the_same_x() {
        assert_eq!(wave_left(whole(), false), whole().left());
        assert!(wave_left(whole(), true) > whole().left() + CONTROLS_WIDTH);
    }

    #[test]
    fn the_two_decks_rows_alternate_first_deck_first() {
        let (a, b) = (rows(whole(), true), rows(whole(), false));
        let step = 10.0 + LANE_GAP;
        for k in 0..STEMS {
            assert_eq!(a[k].top(), 2.0 * k as f32 * step);
            assert_eq!(b[k].top(), (2 * k + 1) as f32 * step);
            assert_eq!(a[k].height(), 10.0);
        }
        assert_eq!(b[STEMS - 1].bottom(), whole().bottom(), "the strip filled");
    }

    #[test]
    fn a_stem_s_line_has_the_first_deck_above_and_the_second_below() {
        let x = egui::Rangef::new(30.0, 100.0);
        let (above, up) = half(whole(), 1, true, x);
        let (below, down) = half(whole(), 1, false, x);
        let line = f32::midpoint(
            rows(whole(), true)[1].top(),
            rows(whole(), false)[1].bottom(),
        );
        assert_eq!(above.bottom(), line);
        assert_eq!(below.top(), line);
        assert_eq!(above.height(), below.height(), "two halves as tall");
        // Each wave mirrored about the line, its other side cut off.
        assert_eq!(up.center().y, line);
        assert_eq!(down.center().y, line);
        assert_eq!(above.x_range(), x);
    }
}
