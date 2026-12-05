use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{self, Align, Color32, Layout, Ui, vec2};
use fades_control::feedback::StemFeedback;
use fades_control::{StemPart, Trigger};
use fades_engine::DeckState;
use fades_engine::{Command, GrowingStems, STEMS, StemCommand};

use super::{DeckView, StemPeaks, ZoomKind};
use crate::toolkit::{self, palette};
use crate::waveform::Peaks;
use crate::{theme, waveform};

/// The lanes of stems still being separated: their outlines grow block by
/// block, the rest of the lane stays grey.
pub(super) struct GrowingLanes {
    growing: Arc<GrowingStems>,
    peaks: Box<StemPeaks>,
    filled: Vec<bool>,
}

impl GrowingLanes {
    fn new(growing: Arc<GrowingStems>) -> Self {
        let (frames, rate) = (growing.mix().frames(), growing.mix().sample_rate());
        Self {
            peaks: Box::new(std::array::from_fn(|_| Peaks::silent(frames, rate))),
            filled: vec![false; growing.blocks()],
            growing,
        }
    }

    /// Takes in the blocks separated since the last look.
    fn update(&mut self) {
        for (b, filled) in self.filled.iter_mut().enumerate() {
            let Some(block) = self.growing.block(b).filter(|_| !*filled) else {
                continue;
            };
            let first = self.growing.block_frames(b).start;
            for (peaks, stem) in self.peaks.iter_mut().zip(&block.0) {
                peaks.fill(first, stem);
            }
            *filled = true;
        }
    }

    /// The blocks the lanes have taken in.
    fn separated(&self) -> usize {
        self.filled.iter().filter(|&&f| f).count()
    }

    /// The stretches (seconds) separated (`separated`), or not yet.
    fn spans_s(&self, separated: bool) -> Vec<(f64, f64)> {
        let rate = f64::from(self.growing.mix().sample_rate());
        runs(&self.filled, separated)
            .into_iter()
            .map(|blocks| {
                let (first, last) = (blocks.start, blocks.end - 1);
                let from = self.growing.block_frames(first).start as f64 / rate;
                let to = self.growing.block_frames(last).end as f64 / rate;
                (from, to)
            })
            .collect()
    }
}

/// The runs of blocks in `filled` that are separated (`separated`), or not
/// yet, each as the range of its blocks.
pub(super) fn runs(filled: &[bool], separated: bool) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for b in (0..filled.len()).filter(|&b| filled[b] == separated) {
        match runs.last_mut() {
            Some(last) if last.end == b => last.end = b + 1,
            _ => runs.push(b..b + 1),
        }
    }
    runs
}

/// Where the stretches `spans` (seconds) fall across a lane `rect` that
/// shows the seconds `window`: their x ranges, cut to the lane, the ones
/// outside it left out.
pub(super) fn across_lane(
    rect: egui::Rect,
    window: (f64, f64),
    spans: &[(f64, f64)],
) -> Vec<(f32, f32)> {
    spans
        .iter()
        .filter(|s| s.1 > window.0 && s.0 < window.1)
        .map(|&(from, to)| {
            let x0 = waveform::x_of(rect, window, from).max(rect.left());
            let x1 = waveform::x_of(rect, window, to).min(rect.right());
            (x0, x1)
        })
        .collect()
}

const FALLBACK: [[u8; 3]; STEMS] = [
    [230, 80, 80],
    [230, 90, 220],
    [70, 200, 140],
    [240, 150, 60],
];

/// Whether the place of the stem lanes shows the lanes, or else the
/// track's one waveform: the lanes as soon as stems are there. `separated`:
/// the blocks separated so far, while the stems are separated as the track
/// plays (the lanes fill in as more arrive); else `stem_peaks`: the stems'
/// waveforms have arrived.
pub(super) fn lanes_ready(stem_peaks: bool, separated: Option<usize>) -> bool {
    match separated {
        Some(done) => done > 0,
        None => stem_peaks,
    }
}

pub(crate) fn stem_colour(info: &[fades_formats::stem::StemInfo], stem: usize) -> [u8; 3] {
    info.get(stem)
        .and_then(fades_formats::stem::StemInfo::rgb)
        .unwrap_or(FALLBACK[stem])
}

/// A stem's name as its file gives it, else its number.
pub(crate) fn stem_name(info: &[fades_formats::stem::StemInfo], stem: usize) -> String {
    info.get(stem)
        .map_or_else(|| format!("Stem {}", stem + 1), |i| i.name.clone())
}

impl DeckView {
    /// Shows a track's stems while they are being separated. False when the
    /// deck does not play that mix (any more).
    pub fn attach_growing(&mut self, growing: Arc<GrowingStems>, out: &mut Vec<Command>) -> bool {
        let Some(loaded) = &mut self.loaded else {
            return false;
        };
        if !loaded
            .audio
            .as_ref()
            .is_some_and(|a| Arc::ptr_eq(a, growing.mix_arc()))
        {
            return false;
        }
        loaded.stems = Some(fades_encode::generated_stems());
        loaded.growing = Some(Box::new(GrowingLanes::new(growing)));
        for (stem, controls) in self.stem_controls.iter().enumerate() {
            out.push(Command::Stem(
                self.index,
                StemCommand::Controls(stem, *controls),
            ));
        }
        true
    }

    /// Gives the loaded track generated stems (tests).
    #[cfg(test)]
    pub(crate) fn give_stems(&mut self) {
        if let Some(loaded) = &mut self.loaded {
            loaded.stems = Some(fades_encode::generated_stems());
        }
    }

    /// The mix the deck plays, while it has no stems of its own.
    pub fn plain_audio(&self) -> Option<&Arc<fades_decode::Track>> {
        self.loaded
            .as_ref()
            .filter(|l| l.stems.is_none())
            .and_then(|l| l.audio.as_ref())
    }

    /// The stems separating for this deck.
    pub fn growing(&self) -> Option<&Arc<GrowingStems>> {
        self.loaded.as_ref()?.growing.as_ref().map(|g| &g.growing)
    }

    /// Whether the lanes show the stems, or the track's one waveform until
    /// the first stems are there (`lanes_ready`).
    pub(crate) fn lanes_ready(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| {
            lanes_ready(
                l.stem_peaks.is_some(),
                l.growing.as_deref().map(GrowingLanes::separated),
            )
        })
    }

    pub fn stem_feedback(&self) -> Option<[StemFeedback; STEMS]> {
        let info = self.loaded.as_ref()?.stems.as_ref()?;
        Some(std::array::from_fn(|stem| {
            let c = self.stem_controls[stem];
            StemFeedback {
                colour: stem_colour(info, stem),
                muted: c.mute,
                filter_on: c.filter_on,
            }
        }))
    }

    pub fn stem_overlay(&self, stem: usize) -> Option<crate::screen::StemOverlay> {
        let info = self.loaded.as_ref()?.stems.as_ref()?;
        let c = self.stem_controls.get(stem)?;
        let [r, g, b] = stem_colour(info, stem);
        Some(crate::screen::StemOverlay {
            name: info
                .get(stem)
                .map_or_else(|| format!("Stem {}", stem + 1), |i| i.name.clone()),
            colour: Color32::from_rgb(r, g, b),
            volume: c.volume,
            muted: c.mute,
            filter: c.filter,
            filter_on: c.filter_on,
        })
    }

    /// Takes in the stems separated since the last frame, whether or not
    /// the lanes show (the waveforms draw them too).
    pub(super) fn update_growing(&mut self) {
        if let Some(lanes) = self.loaded.as_mut().and_then(|l| l.growing.as_mut()) {
            lanes.update();
        }
    }

    /// The stems' waveforms in their colours (a muted stem in grey), while
    /// the track has stems.
    pub(super) fn stem_wave(&self, muted: Color32) -> Option<waveform::StemWave<'_>> {
        let loaded = self.loaded.as_ref()?;
        let info = loaded.stems.as_ref()?;
        let peaks = loaded
            .growing
            .as_deref()
            .map(|g| &*g.peaks)
            .or(loaded.stem_peaks.as_deref())?;
        Some(waveform::StemWave {
            peaks,
            order: crate::stems::display_order(),
            colours: std::array::from_fn(|stem| {
                if self.stem_controls[stem].mute {
                    muted
                } else {
                    let [r, g, b] = stem_colour(info, stem);
                    Color32::from_rgb(r, g, b)
                }
            }),
        })
    }

    /// All four stems for the screens, once the track has them.
    pub fn stem_overlays(&self) -> Option<[crate::screen::StemOverlay; 4]> {
        let all: Vec<_> = (0..4).filter_map(|stem| self.stem_overlay(stem)).collect();
        <[crate::screen::StemOverlay; 4]>::try_from(all).ok()
    }

    /// The stems' names and colours, and whether the stems are there: while
    /// they are to come (`stems_coming`), the names they will have, with
    /// their controls greyed.
    fn stem_info(&self) -> (Vec<fades_formats::stem::StemInfo>, bool) {
        match self.loaded.as_ref().and_then(|l| l.stems.clone()) {
            Some(info) => (info, true),
            None => (fades_encode::generated_stems(), false),
        }
    }

    /// The stems as lanes `lane` tall: each its own waveform over the
    /// seconds of that zoom `kind`, with its controls in front of it when
    /// they are asked there (`controls`; a click on the name mutes the
    /// stem), else over the whole width (the deck's row has the controls).
    /// The lanes are the big view: the top one carries the zoom's − / +.
    /// With the waveform as the big view (`lanes` false), and until the
    /// first stems are there (`lanes_ready`), the place of the lanes'
    /// waveforms shows the track's one zoomed waveform; the controls stay
    /// in front of it. Returns where the lanes' waveforms are.
    pub(super) fn stem_row(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (lane, kind): (f32, ZoomKind),
        (lanes, controls): (bool, bool),
        out: &mut Vec<Command>,
    ) -> Option<egui::Rect> {
        let (info, there) = self.stem_info();
        let state = &self.scrolled(state);
        let window = self.zoom_window(state, kind);
        let ready = lanes && self.lanes_ready();
        let t = theme::get(ui.ctx());
        ui.spacing_mut().item_spacing.y = LANE_GAP;
        let mut top_lane = None;
        // The lanes' waveforms together.
        let mut waves: Option<egui::Rect> = None;
        for stem in crate::stems::display_order().into_iter().rev() {
            let name = info
                .get(stem)
                .map_or_else(|| format!("Stem {}", stem + 1), |i| i.name.clone());
            let [r, g, b] = stem_colour(&info, stem);
            let colour = Color32::from_rgb(r, g, b);
            // Exactly a lane tall: a plain row would be at least the
            // interact height.
            let row = vec2(ui.available_width(), lane);
            ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // Without their controls the lanes are whole-width
                // waveforms: the deck's row has the controls.
                if controls {
                    // Taller lanes keep their controls at their largest;
                    // shorter ones shrink them in the same width.
                    let controls = (lane.min(CONTROLS_MAX), CONTROLS_MAX);
                    ui.add_enabled_ui(there, |ui| {
                        self.lane_controls(ui, (stem, controls), (&name, colour, t.text_dim), out);
                    });
                }
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), lane), egui::Sense::hover());
                if ready {
                    let drawn = self.lane_wave(ui, rect, stem, (window, state), colour);
                    if kind == ZoomKind::Deck {
                        self.lanes_drawn.push((rect, drawn));
                    }
                }
                top_lane.get_or_insert(rect);
                waves = Some(waves.map_or(rect, |shown| shown.union(rect)));
            });
        }
        if ready {
            if let Some(shown) = waves {
                self.paint_grid(&ui.painter_at(shown), (shown, window), state);
            }
            if let Some(rect) = top_lane {
                self.zoom_buttons(ui, rect, kind);
            }
        } else if let Some(shown) = waves {
            let id = ui.scope_id().with(("stems to come", self.index));
            let response = ui.interact(shown, id, super::waveforms::zoom_sense(kind));
            self.zoom_wave(ui, (shown, &response), (window, kind), state, out);
        }
        waves
    }

    /// The stems' controls on a row of their own, where the big view would
    /// be, when the deck shows none of its own: the four side by side, or
    /// two by two in a narrow deck (`two_rows`).
    pub(super) fn stem_controls_row(
        &mut self,
        ui: &mut Ui,
        two_rows: bool,
        out: &mut Vec<Command>,
    ) {
        let (info, there) = self.stem_info();
        let dim = theme::get(ui.ctx()).text_dim;
        let per_row = if two_rows { STEMS / 2 } else { STEMS };
        ui.spacing_mut().item_spacing.y = LANE_GAP;
        for stems in crate::stems::display_order().chunks(per_row) {
            let row = vec2(ui.available_width(), LANE);
            ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = CONTROLS_GAP;
                let gaps = CONTROLS_GAP * (per_row - 1) as f32;
                let cell = vec2((ui.available_width() - gaps) / per_row as f32, LANE);
                for &stem in stems {
                    let name = info
                        .get(stem)
                        .map_or_else(|| format!("Stem {}", stem + 1), |i| i.name.clone());
                    let [r, g, b] = stem_colour(&info, stem);
                    let colour = Color32::from_rgb(r, g, b);
                    ui.allocate_ui_with_layout(cell, Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.add_enabled_ui(there, |ui| {
                            self.lane_controls(ui, (stem, (LANE, LANE)), (&name, colour, dim), out);
                        });
                    });
                }
            });
        }
    }

    /// A stem's controls `lane` tall, as wide as the `tallest` they get.
    fn lane_controls(
        &mut self,
        ui: &mut Ui,
        (stem, (lane, tallest)): (usize, (f32, f32)),
        (name, colour, dim): (&str, Color32, Color32),
        out: &mut Vec<Command>,
    ) {
        let c = self.stem_controls[stem];
        let shown = if c.mute { dim } else { colour };
        if name_box(ui, name, (shown, lane), c.mute)
            .on_hover_text(if c.mute {
                "Muted: click to unmute"
            } else {
                "Click to mute"
            })
            .clicked()
        {
            self.apply_stem(stem, StemPart::Mute, Trigger::Press, out);
        }
        let mut volume = c.volume;
        let bar = ui.vertical(|ui| {
            ui.add_space((lane - 4.0 - BAR.y) / 2.0);
            ui.add(toolkit::Level::new(&mut volume, 1.0, shown, BAR).horizontal())
                .on_hover_text(crate::i18n::tr("Stem volume (double-click: full)"))
        });
        if bar.inner.changed() {
            self.apply_stem(stem, StemPart::Volume, Trigger::Set(volume), out);
        }
        let sound = palette().sound;
        if dot(ui, (c.filter_on, lane), sound, "Filter on / off").clicked() {
            self.apply_stem(stem, StemPart::FilterOn, Trigger::Press, out);
        }
        let mut filter = c.filter;
        let knob = lane_knob(&mut filter, (0.5, lane), "FLTR").arc(sound);
        if knob_in_place(ui, knob, (lane, tallest)).changed() {
            self.apply_stem(stem, StemPart::Filter, Trigger::Set(filter), out);
        }
        if dot(ui, (c.fx_on, lane), sound, "Send to the effects on / off").clicked() {
            self.apply_stem(stem, StemPart::FxOn, Trigger::Press, out);
        }
        let mut send = c.fx_send;
        let knob = lane_knob(&mut send, (1.0, lane), "FX").arc(sound);
        if knob_in_place(ui, knob, (lane, tallest)).changed() {
            self.apply_stem(stem, StemPart::FxAmount, Trigger::Set(send), out);
        }
    }

    /// The stem's waveform in `rect`, over the same seconds as the zoomed
    /// waveform; the x ranges where it is drawn.
    fn lane_wave(
        &self,
        ui: &Ui,
        rect: egui::Rect,
        stem: usize,
        (window, state): ((f64, f64), &DeckState),
        colour: Color32,
    ) -> Vec<(f32, f32)> {
        let position_s = state.position_s;
        let painter = ui.painter_at(rect);
        let t = theme::get(ui.ctx());
        painter.rect_filled(rect, 2.0, t.well);
        let growing = self.loaded.as_ref().and_then(|l| l.growing.as_deref());
        // While the stems are separated, only what is there draws; the rest
        // of the lane stays grey and fills in as separation moves ahead.
        let drawn = growing.map_or_else(
            || vec![(rect.left(), rect.right())],
            |g| across_lane(rect, window, &g.spans_s(true)),
        );
        let peaks = growing
            .map(|g| &*g.peaks)
            .or_else(|| self.loaded.as_ref().and_then(|l| l.stem_peaks.as_deref()))
            .map(|p| &p[stem]);
        if let Some(peaks) = peaks {
            let style = self.lane_style(stem, colour, t.text_faint);
            for &(x0, x1) in &drawn {
                let part = egui::Rect::from_x_y_ranges(x0..=x1, rect.y_range());
                let at = |x| waveform::time_at(rect, window, egui::pos2(x, rect.top()));
                let seconds = (at(x0), at(x1));
                waveform::paint(&painter, part, peaks, seconds, position_s, &style);
            }
        }
        // The loop over the lane, as on the main waveform; the grid goes
        // over the lanes together (`stem_row`).
        if let (Some(start), Some(end)) = (state.loop_start_s, state.loop_end_s) {
            waveform::loop_region(&painter, rect, window, (start, end), state.loop_active);
        }
        if let Some(growing) = growing {
            let spans = across_lane(rect, window, &growing.spans_s(false));
            missing(&painter, rect, &spans, t.text_faint);
        }
        let x = waveform::x_of(rect, window, position_s);
        waveform::marker(&painter, rect, x, t.danger, 1.5);
        drawn
    }

    /// A lane's waveform: in the stem's colour as loud as its volume, grey
    /// (`muted`) when the stem is muted.
    fn lane_style(&self, stem: usize, colour: Color32, muted: Color32) -> waveform::WaveStyle {
        let controls = self.stem_controls[stem];
        let shade = if controls.mute {
            muted
        } else {
            colour.gamma_multiply(controls.volume.max(0.15))
        };
        waveform::WaveStyle {
            mode: waveform::WaveMode::Mono,
            colors: [shade; 3],
            direct: false,
        }
    }
}

/// Greys the stretches not separated yet (`spans`, x ranges: the mix plays
/// there), with a line where separation has got to.
fn missing(painter: &egui::Painter, rect: egui::Rect, spans: &[(f32, f32)], grey: Color32) {
    for &(x0, x1) in spans {
        let span = egui::Rect::from_x_y_ranges(x0..=x1, rect.y_range());
        painter.rect_filled(span, 0.0, grey.gamma_multiply(0.45));
        if x0 > rect.left() {
            waveform::marker(painter, rect, x0, grey, 1.0);
        }
    }
}

/// The shortest lane in the deck, and the stem controls' row.
pub(super) const LANE: f32 = 20.0;
/// The tallest lane controls: in taller lanes they stay centred.
const CONTROLS_MAX: f32 = 26.0;
/// The space between two lanes.
const LANE_GAP: f32 = 1.0;
/// The width of a lane's name.
const NAME_WIDTH: f32 = 64.0;
/// A thin volume bar, centred in the lane.
const BAR: egui::Vec2 = egui::vec2(52.0, 6.0);

/// Between two stems' controls side by side.
const CONTROLS_GAP: f32 = 8.0;
/// One stem's controls side by side with the others': name, volume, filter
/// and FX.
pub(super) const CONTROLS_WIDTH: f32 = 207.0;

/// The height of the stems' controls on rows of their own.
pub(super) fn controls_height(two_rows: bool) -> f32 {
    if two_rows {
        2.0 * LANE + LANE_GAP
    } else {
        LANE
    }
}

/// The waveform's height in a strip `height` tall under a row of the
/// stems' controls (the small strip, the controls on its big view).
pub(super) fn under_controls(height: f32) -> f32 {
    (height - controls_height(false) - LANE_GAP).max(0.0)
}

/// The deck body's width the four stems' controls need side by side.
pub(super) fn controls_one_row() -> f32 {
    let stems = fades_engine::STEMS as f32;
    stems * CONTROLS_WIDTH + (stems - 1.0) * CONTROLS_GAP
}

/// One of four lanes that fill `height`, one under the other.
pub(super) fn lane_in(height: f32) -> f32 {
    let stems = fades_engine::STEMS as f32;
    (height - (stems - 1.0) * LANE_GAP) / stems
}

/// A small knob without a caption, to fit in a lane `lane` tall.
fn lane_knob<'a>(
    value: &'a mut f32,
    (default, lane): (f32, f32),
    label: &'a str,
) -> toolkit::Knob<'a> {
    toolkit::Knob::new(value, 0.0..=1.0, default, label)
        .caption(toolkit::knob::Caption::None)
        .diameter(knob_diameter(lane))
}

/// A lane knob's diameter in a lane `lane` tall.
fn knob_diameter(lane: f32) -> f32 {
    lane - 4.0
}

/// The room on each side of a lane knob `lane` tall, so that it takes the
/// width of the knob of the `tallest` lane: the controls after it stay
/// where they are when the lanes get shorter (with a second row of decks).
fn knob_side(lane: f32, tallest: f32) -> f32 {
    let width = |lane| toolkit::knob::width(knob_diameter(lane));
    ((width(tallest) - width(lane)) / 2.0).max(0.0)
}

/// Adds a lane knob `lane` tall in the place of the `tallest` one.
fn knob_in_place(
    ui: &mut Ui,
    knob: toolkit::Knob<'_>,
    (lane, tallest): (f32, f32),
) -> egui::Response {
    let side = knob_side(lane, tallest);
    ui.add_space(side);
    let response = ui.add(knob);
    ui.add_space(side);
    response
}

fn dot(ui: &mut Ui, (on, lane): (bool, f32), colour: Color32, hint: &str) -> egui::Response {
    ui.vertical(|ui| {
        ui.add_space((lane - crate::widgets::DOT) / 2.0);
        crate::widgets::dot(ui, on, colour, hint)
    })
    .inner
}

/// A stem's name: a dark box with the stem's colour as a stripe on its
/// left, the name faint when the stem is muted. A click mutes.
fn name_box(
    ui: &mut Ui,
    name: &str,
    (colour, lane): (Color32, f32),
    muted: bool,
) -> egui::Response {
    let p = palette();
    let (rect, response) =
        ui.allocate_exact_size(vec2(NAME_WIDTH, lane - 4.0), egui::Sense::click());
    let fill = if response.hovered() {
        p.control_hover
    } else {
        p.control
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, fill);
    painter.rect_filled(
        egui::Rect::from_min_size(rect.min, vec2(4.0, rect.height())),
        egui::CornerRadius {
            nw: 2,
            sw: 2,
            ne: 0,
            se: 0,
        },
        colour,
    );
    painter.text(
        rect.left_center() + vec2(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        name.to_uppercase(),
        toolkit::sans(10.0),
        if muted { p.text_faint } else { p.text },
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controls_fit_the_strips_above_the_decks() {
        let big = crate::deck_view::DeckSize::ParallelFull
            .parallel_wave()
            .unwrap();
        let small = crate::deck_view::DeckSize::ParallelSlim
            .parallel_wave()
            .unwrap();
        // The big strip's lanes: a little taller than the deck's row of
        // controls, a little shorter than the deck's own lanes.
        let lane = lane_in(big);
        assert!((lane - 22.0).abs() < 1e-3, "{lane}");
        assert!(lane > LANE && lane < CONTROLS_MAX);
        assert!((knob_diameter(lane) - 18.0).abs() < 1e-3);
        assert!(
            lane - 4.0 >= crate::widgets::DOT,
            "the name and the dots fit"
        );
        assert!(
            knob_side(lane, CONTROLS_MAX) > 0.0,
            "the deck's lanes' width"
        );
        // The small strip: a row of the deck's controls over the waveform.
        assert!((under_controls(small) - 14.0).abs() < 1e-3);
        assert!(under_controls(10.0).abs() < f32::EPSILON, "none left");
    }

    #[test]
    fn the_lanes_show_from_the_first_separated_block() {
        assert!(!lanes_ready(false, Some(0)), "nothing separated yet");
        assert!(lanes_ready(false, Some(1)), "the first block");
        assert!(lanes_ready(false, Some(4)), "all separated");
        assert!(!lanes_ready(false, None), "the stems' waveforms to come");
        assert!(lanes_ready(true, None), "stems of their own");
    }

    #[test]
    fn a_lane_draws_the_runs_of_separated_blocks() {
        let filled = [true, true, false, true, false, false];
        assert_eq!(runs(&filled, true), vec![0..2, 3..4]);
        assert_eq!(runs(&filled, false), vec![2..3, 4..6]);
        assert_eq!(
            runs(&[false; 3], true),
            Vec::<Range<usize>>::new(),
            "nothing separated"
        );
        assert_eq!(runs(&[true; 3], true), vec![0..3], "all separated");
        assert_eq!(runs(&[], true), Vec::<Range<usize>>::new(), "no blocks");
    }

    #[test]
    fn a_lane_draws_what_is_separated_within_its_seconds() {
        // 100 px showing seconds 10 to 20.
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(100.0, 20.0));
        let window = (10.0, 20.0);
        assert_eq!(
            across_lane(rect, window, &[(0.0, 15.0)]),
            vec![(0.0, 50.0)],
            "separated up to the middle"
        );
        assert_eq!(
            across_lane(rect, window, &[(0.0, 18.0)]),
            vec![(0.0, 80.0)],
            "further on, more of the lane"
        );
        assert_eq!(
            across_lane(rect, window, &[(0.0, 5.0), (12.0, 14.0), (19.0, 40.0)]),
            vec![(20.0, 40.0), (90.0, 100.0)],
            "outside the window left out, cut to the lane"
        );
        assert_eq!(across_lane(rect, window, &[]), Vec::new(), "nothing yet");
    }

    #[test]
    fn a_shorter_lane_s_knob_keeps_the_tallest_knob_s_width() {
        let width = |lane| toolkit::knob::width(knob_diameter(lane));
        for lane in [16.25, 20.0, 22.0, CONTROLS_MAX] {
            assert_eq!(
                width(lane) + 2.0 * knob_side(lane, CONTROLS_MAX),
                width(CONTROLS_MAX),
                "a lane {lane} tall"
            );
        }
        assert_eq!(knob_side(LANE, LANE), 0.0, "the controls' own row");
    }

    #[test]
    fn four_lanes_fill_their_band() {
        assert_eq!(lane_in(4.0 * LANE + 3.0 * LANE_GAP), LANE);
        assert_eq!(lane_in(91.0), 22.0, "the big strip above the decks");
    }
}
