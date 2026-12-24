use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{self, Align, Color32, Layout, Ui, vec2};
use fades_control::feedback::StemFeedback;
use fades_control::{Action, StemPart, Trigger};
use fades_engine::DeckState;
use fades_engine::{Command, DeckCommand, GrowingStems, STEMS, StemCommand};

use super::{DeckView, StemPeaks, ZoomKind};
use crate::toolkit::{self, palette};
use crate::waveform::Peaks;
use crate::{theme, waveform};

/// How much taller than its lane a stem's wave is drawn.
const LANE_GAIN: f32 = 2.0;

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

    /// The stems being separated.
    pub(super) fn stems(&self) -> Arc<GrowingStems> {
        Arc::clone(&self.growing)
    }

    /// Takes in the blocks separated since the last look.
    fn update(&mut self) {
        for (b, filled) in self.filled.iter_mut().enumerate() {
            // A block taken in already is not read again (from flash, when
            // the stems stream).
            if *filled {
                continue;
            }
            let Some(block) = self.growing.block(b) else {
                continue;
            };
            let first = self.growing.block_frames(b).start;
            for (s, peaks) in self.peaks.iter_mut().enumerate() {
                peaks.fill(first, &block.dequantised(s));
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
/// A stem's name and colour as its lane shows them.
pub(super) fn stem_look(info: &[fades_formats::stem::StemInfo], stem: usize) -> (String, Color32) {
    let name = info
        .get(stem)
        .map_or_else(|| format!("Stem {}", stem + 1), |i| i.name.clone());
    let [r, g, b] = stem_colour(info, stem);
    (name, Color32::from_rgb(r, g, b))
}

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
        self.send_stem_controls(out);
        true
    }

    /// Sends the deck's stem controls as they are set.
    pub(super) fn send_stem_controls(&self, out: &mut Vec<Command>) {
        for (stem, controls) in self.stem_controls.iter().enumerate() {
            out.push(Command::Stem(
                self.index,
                StemCommand::Controls(stem, *controls),
            ));
        }
    }

    /// The stems being separated moved to another store (flash): the lanes
    /// keep what they took in, the same blocks. False when the deck does
    /// not show stems of that mix.
    pub fn swap_growing(&mut self, growing: Arc<GrowingStems>) -> bool {
        let Some(lanes) = self.loaded.as_mut().and_then(|l| l.growing.as_mut()) else {
            return false;
        };
        if !Arc::ptr_eq(lanes.growing.mix_arc(), growing.mix_arc()) {
            return false;
        }
        lanes.growing = growing;
        true
    }

    /// Lets go of the stems still being separated: the deck shows and plays
    /// the plain track again (`Command::Ungrow`). False when it had none.
    pub fn detach_growing(&mut self, out: &mut Vec<Command>) -> bool {
        let Some(loaded) = &mut self.loaded else {
            return false;
        };
        if loaded.growing.take().is_none() {
            return false;
        }
        loaded.stems = None;
        out.push(self.deck(DeckCommand::Ungrow));
        true
    }

    fn squares_id(&self) -> egui::Id {
        egui::Id::unique("stems' colour squares").with(self.index)
    }

    /// Notes where a stem's colour square was drawn this frame (tests read
    /// them with `stem_squares`).
    fn note_square(&self, ctx: &egui::Context, rect: egui::Rect) {
        let id = self.squares_id();
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<egui::Rect>>(id).push(rect));
    }

    fn strip_lanes_id(&self) -> egui::Id {
        egui::Id::unique("stem lanes drawn in the strip").with(self.index)
    }

    /// The stem lanes in the strip above the decks drawn with their stem's
    /// waveform, the last time the strip drew them (tests).
    #[cfg(test)]
    pub(crate) fn strip_lanes_drawn(&self, ctx: &egui::Context) -> usize {
        ctx.data(|d| d.get_temp(self.strip_lanes_id()))
            .unwrap_or_default()
    }

    /// Forgets the squares of the last frame.
    pub(super) fn clear_stem_squares(&self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.remove::<Vec<egui::Rect>>(self.squares_id()));
    }

    /// The stems' colour squares as drawn in the last frame (tests).
    #[cfg(test)]
    pub(crate) fn stem_squares(&self, ctx: &egui::Context) -> Vec<egui::Rect> {
        ctx.data(|d| d.get_temp(self.squares_id()))
            .unwrap_or_default()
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
    /// the first stems are there (`lanes_ready`). An Overbridge deck's
    /// lanes are there while its box's stems are recorded.
    pub(crate) fn lanes_ready(&self) -> bool {
        if self.recording().is_some() {
            return self.recorded_stems().is_some();
        }
        self.loaded.as_ref().is_some_and(|l| {
            lanes_ready(
                l.stem_peaks.is_some(),
                l.growing.as_deref().map(GrowingLanes::separated),
            )
        })
    }

    /// The Overbridge deck's stems as recorded (a box whose track groups
    /// are its stems).
    fn recorded_stems(&self) -> Option<&StemPeaks> {
        self.recording().and_then(waveform::live::LivePeaks::stems)
    }

    /// The stems' waveforms the deck draws: a track's (as far as they are
    /// separated), else what an Overbridge deck's box's stems played.
    fn shown_stem_peaks(&self) -> Option<&StemPeaks> {
        if self.recording().is_some() {
            return self.recorded_stems();
        }
        let l = self.loaded.as_ref()?;
        l.growing
            .as_deref()
            .map(|g| &*g.peaks)
            .or(l.stem_peaks.as_deref())
    }

    /// Whether the stems' controls do something: the deck has its stems or,
    /// while they are separated, at least a first part of them. Until then
    /// every stem control is greyed.
    pub(crate) fn stems_usable(&self) -> bool {
        // An Overbridge box's four groups are its stems while it is there.
        self.plays_a_box() && !self.box_absent()
            || self.loaded.as_ref().is_some_and(|l| {
                l.stems.is_some() && l.growing.as_deref().is_none_or(|g| g.separated() > 0)
            })
    }

    pub fn stem_feedback(&self) -> Option<[StemFeedback; STEMS]> {
        let info = self.loaded.as_ref()?.stems.as_ref()?;
        Some(std::array::from_fn(|stem| {
            let c = self.stem_controls[stem];
            StemFeedback {
                colour: stem_colour(info, stem),
                muted: c.mute,
                filter_on: c.filter_active(),
                fx_on: c.fx_active(),
            }
        }))
    }

    pub fn stem_overlay(&self, stem: usize) -> Option<crate::screen::StemOverlay> {
        let groups;
        let info: &[fades_formats::stem::StemInfo] = if self.dn2.look.is_some() {
            groups = crate::dn2::group_stems();
            &groups
        } else {
            self.loaded.as_ref()?.stems.as_ref()?
        };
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
            filter_on: c.filter_active(),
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
        let peaks = self.shown_stem_peaks()?;
        let groups;
        let info: &[fades_formats::stem::StemInfo] = if self.recording().is_some() {
            groups = crate::dn2::group_stems();
            &groups
        } else {
            self.loaded.as_ref()?.stems.as_deref()?
        };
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

    /// The stems' names and colours, and whether their controls do something
    /// (`stems_usable`): while the stems are to come (`stems_coming`), the
    /// names they will have, with their controls greyed.
    pub(super) fn stem_info(&self) -> (Vec<fades_formats::stem::StemInfo>, bool) {
        if self.dn2.look.is_some() {
            return (crate::dn2::group_stems(), self.stems_usable());
        }
        let info = self.loaded.as_ref().and_then(|l| l.stems.clone());
        (
            info.unwrap_or_else(fades_encode::generated_stems),
            self.stems_usable(),
        )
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
        // An Overbridge deck's lanes in its panel come in from the right,
        // the newest at its edge, as its one waveform (the User,
        // 2026-12-23).
        let window = match self.recorded_head() {
            Some(head) if kind == ZoomKind::Deck && self.plays_a_box() => {
                (head - 2.0 * self.zoom_of(ZoomKind::Deck), head)
            }
            _ => self.zoom_window(state, kind),
        };
        let ready = lanes && self.lanes_ready();
        let t = theme::get(ui.ctx());
        ui.spacing_mut().item_spacing.y = LANE_GAP;
        let mut top_lane = None;
        // The lanes' waveforms together.
        let mut waves: Option<egui::Rect> = None;
        // Above the decks, the controls' block sits on the deck's colour,
        // dimmed: painted under them once their place is known.
        let wash =
            (controls && kind == ZoomKind::Strip).then(|| ui.painter().add(egui::Shape::Noop));
        let mut block: Option<egui::Rect> = None;
        let mut strip_lanes: usize = 0;
        for stem in crate::stems::display_order().into_iter().rev() {
            let (name, colour) = stem_look(&info, stem);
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
                if controls {
                    let across = ui.max_rect().left()..=rect.left();
                    let part = egui::Rect::from_x_y_ranges(across, rect.y_range());
                    block = Some(block.map_or(part, |all| all.union(part)));
                }
                if ready {
                    let drawn = self.lane_wave(ui, (rect, rect), stem, (window, state), colour);
                    if kind == ZoomKind::Deck {
                        self.lanes_drawn.push((rect, drawn));
                    } else if self.shown_stem_peaks().is_some() {
                        strip_lanes += 1;
                    }
                }
                top_lane.get_or_insert(rect);
                waves = Some(waves.map_or(rect, |shown| shown.union(rect)));
            });
        }
        if kind == ZoomKind::Strip {
            let id = self.strip_lanes_id();
            ui.ctx().data_mut(|d| d.insert_temp(id, strip_lanes));
        }
        if let (Some(wash), Some(block)) = (wash, block) {
            let fill = egui::Shape::rect_filled(block, 0.0, t.deck_wash(self.index));
            ui.painter().set(wash, fill);
            self.stem_block = Some(block);
        }
        // One mouse area over the lanes' waveforms, the same before and
        // after the stems are there: a drag that is on when the first stems
        // arrive goes on.
        let mouse = waves.map(|shown| {
            let id = ui.scope_id().with(("lanes' waveforms", self.index));
            (
                shown,
                ui.interact(shown, id, super::waveforms::zoom_sense()),
            )
        });
        if ready {
            if let Some((shown, response)) = &mouse {
                // A box's lanes carry no cues, grid or sections and do not
                // scrub, as its one waveform (the User, 2026-12-23).
                if !self.plays_a_box() {
                    // The same marks as over the one waveform, across the
                    // lanes.
                    let starts = self.section_starts();
                    let sides = crate::waveform::sections::Sides::alone(*shown);
                    let menu = self.big_marks(ui, (*shown, window), (state, &starts), sides, out);
                    if let Some(id) = menu {
                        self.open_cue_menu(ui.ctx(), id);
                    }
                    // A drag scrubs; a click does nothing here.
                    self.drag_track(response, *shown, window, state, out);
                }
                // A right-click opens the big view's layout panel, as
                // around the lanes.
                self.layout_popup(response, super::Area::BigView);
                self.wheel_zoom(ui, (*shown, window), kind);
            }
            if let Some(rect) = top_lane {
                if self.box_loop().is_some() {
                    self.loop_buttons(ui, rect);
                } else {
                    self.zoom_buttons(ui, rect, kind);
                }
            }
        } else if let Some((shown, response)) = &mouse {
            self.zoom_wave(ui, (*shown, response), (window, kind), state, out);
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
                    let (name, colour) = stem_look(&info, stem);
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

    /// How far a stem's volume control is lit, as its meter.
    pub(crate) fn stem_meter(&self, stem: usize) -> f32 {
        let peak = self.stem_peaks[stem];
        crate::widgets::meter_share(crate::mixer_view::channel_meter_level(peak))
    }

    /// A stem's controls `lane` tall, as wide as the `tallest` they get.
    pub(super) fn lane_controls(
        &mut self,
        ui: &mut Ui,
        (stem, (lane, tallest)): (usize, (f32, f32)),
        (name, colour, dim): (&str, Color32, Color32),
        out: &mut Vec<Command>,
    ) {
        let c = self.stem_controls[stem];
        let deck = self.index;
        // Each control is named for learn mode as the action it does.
        let named = |ui: &Ui, response: egui::Response, part| {
            crate::learn_mode::tag(ui, response.rect, Action::Stem { deck, stem, part });
            response
        };
        let shown = bar_colour(c.mute || !ui.is_enabled(), colour, dim);
        let hint = format!(
            "{name}: {}",
            crate::i18n::tr(if c.mute {
                "Muted: click to unmute"
            } else {
                "Click to mute"
            })
        );
        let square = colour_square(ui, colour, lane, c.mute).on_hover_text(hint);
        self.note_square(ui.ctx(), square.rect);
        if named(ui, square, StemPart::Mute).clicked() {
            self.apply_stem(stem, StemPart::Mute, Trigger::Press, out);
        }
        let mut volume = c.volume;
        // The bar is thin, its hit area as tall as the knobs.
        let bar = ui
            .add(
                toolkit::Level::new(&mut volume, 1.0, shown, BAR)
                    .horizontal()
                    .meter(Some(self.stem_meter(stem)))
                    .hit_height(knob_diameter(lane)),
            )
            .on_hover_text(crate::i18n::tr("Stem volume (double-click: full)"));
        if named(ui, bar, StemPart::Volume).changed() {
            self.apply_stem(stem, StemPart::Volume, Trigger::Set(volume), out);
        }
        let mut filter = c.filter;
        let knob = lane_knob(&mut filter, (0.5, lane), "FLTR").arc(ring_colour(c.filter_active()));
        let knob = knob_in_place(ui, knob, (lane, tallest));
        if named(ui, knob, StemPart::Filter).changed() {
            self.apply_stem(stem, StemPart::Filter, Trigger::Set(filter), out);
        }
        let mut send = c.fx_send;
        let knob = lane_knob(&mut send, (1.0, lane), "FX").arc(ring_colour(c.fx_active()));
        let knob = knob_in_place(ui, knob, (lane, tallest));
        if named(ui, knob, StemPart::FxAmount).changed() {
            self.set_stem_send(stem, send, out);
        }
    }

    /// The stem's waveform in `rect`, over the same seconds as the zoomed
    /// waveform, mirrored about the middle of `wave` (`rect` itself for a
    /// whole lane; for a half lane, `rect` and its mirror image across the
    /// line it grows from); the x ranges where it is drawn.
    pub(super) fn lane_wave(
        &self,
        ui: &Ui,
        (rect, wave): (egui::Rect, egui::Rect),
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
        let peaks = self.shown_stem_peaks().map(|p| &p[stem]);
        // An Overbridge deck's LOOP: each lane as the loop of bars that
        // stands still, as its one waveform (the User, 2026-12-23).
        if let (Some(peaks), Some(looped)) = (peaks, self.box_loop()) {
            let style = self.lane_style(ui.ctx(), stem, colour, t.text_faint);
            let tall = egui::Rect::from_center_size(
                wave.center(),
                egui::vec2(rect.width(), wave.height() * LANE_GAIN),
            );
            let x = rect.left() + rect.width() * looped.playhead as f32;
            let [this, before] = looped.whole_passes();
            let parts = [(rect.left(), x, this), (x, rect.right(), before)];
            for (slot, (left, right, seconds)) in parts.into_iter().enumerate() {
                if right - left >= 1.0 {
                    // The whole pass over the whole lane, cut at the
                    // playhead: its pixels stay put frame to frame.
                    let part = egui::Rect::from_x_y_ranges(left..=right, rect.y_range());
                    let clipped = painter.with_clip_rect(part.intersect(rect));
                    self.paint_lane(
                        ui,
                        (&clipped, tall),
                        peaks,
                        (seconds, seconds.0),
                        (stem, slot),
                        &style,
                    );
                }
            }
            self.loop_marks(ui, &painter, rect, x);
            return vec![(rect.left(), rect.right())];
        }
        if let Some(peaks) = peaks {
            let style = self.lane_style(ui.ctx(), stem, colour, t.text_faint);
            for &(x0, x1) in &drawn {
                // Drawn taller than the lane: a stem is much quieter than
                // the mix, so at its own level its wave would stay a sliver;
                // the loudest peaks are cut at the lane's edges.
                let tall = egui::Rect::from_center_size(
                    wave.center(),
                    egui::vec2(rect.width(), wave.height() * LANE_GAIN),
                );
                let part = egui::Rect::from_x_y_ranges(x0..=x1, tall.y_range());
                let at = |x| waveform::time_at(rect, window, egui::pos2(x, rect.top()));
                let seconds = (at(x0), at(x1));
                self.paint_lane(
                    ui,
                    (&painter, part),
                    peaks,
                    (seconds, position_s),
                    (stem, 2),
                    &style,
                );
            }
        }
        // The loop, the grid, the cues and the sections go over the lanes
        // together (`stem_row`).
        if let Some(growing) = growing {
            let spans = across_lane(rect, window, &growing.spans_s(false));
            missing(&painter, rect, &spans, t.text_faint);
        }
        let x = waveform::x_of(rect, window, position_s);
        waveform::marker(&painter, rect, x, t.danger, 1.5);
        drawn
    }

    /// A lane's waveform: in the stem's colour at full volume, turning to
    /// grey (`muted`) as the volume goes down, grey at zero and when muted,
    /// so a silent stem's shape stays readable.
    /// One part of a lane (`part`, the seconds `window`, the playhead at
    /// `position_s`) in `style`: the spectrum's look as a density picture,
    /// as the one waveform draws it (a box's recording has no spectrogram:
    /// those looks draw it too), any other look column by column. `slot`
    /// tells the lane's parts apart, each its own picture kept between
    /// frames (the loop's two passes, the scrolling lane).
    fn paint_lane(
        &self,
        ui: &Ui,
        (painter, part): (&egui::Painter, egui::Rect),
        peaks: &waveform::Peaks,
        (window, position_s): ((f64, f64), f64),
        (stem, slot): (usize, usize),
        style: &waveform::WaveStyle,
    ) {
        if style.mode.without_spectrogram() != waveform::WaveMode::Spectrum {
            waveform::paint(painter, part, peaks, window, position_s, style);
            return;
        }
        let id = egui::Id::unique("lane picture").with((self.index, stem, slot));
        let mut kept = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
        let image = waveform::density_image(ui, part, peaks, window, style);
        let texture = super::waveforms::upload(ui, &mut kept, "lane", image);
        waveform::paint_texture(painter, part, &texture);
        waveform::dim_played(painter, part, window, position_s);
        ui.ctx().data_mut(|d| d.insert_temp(id, texture));
    }

    /// An Overbridge deck's lanes draw in the deck's waveform look (the
    /// User, 2026-12-23), in their group's colour for the Stems look, a
    /// muted one in grey; a track's in its stem's colour.
    fn lane_style(
        &self,
        ctx: &egui::Context,
        stem: usize,
        colour: Color32,
        muted: Color32,
    ) -> waveform::WaveStyle {
        let controls = self.stem_controls[stem];
        // The Stems look: each lane in its group's colour.
        let style = waveform::WaveStyle::get(ctx);
        if self.plays_a_box() && !controls.mute && style.mode != waveform::WaveMode::Stems {
            // Greyer as the group's volume goes down, as a track's lane.
            let colors = style
                .colors
                .map(|c| lane_shade(c, muted, false, controls.volume));
            return waveform::WaveStyle { colors, ..style };
        }
        let shade = lane_shade(colour, muted, controls.mute, controls.volume);
        waveform::WaveStyle {
            mode: waveform::WaveMode::Mono,
            colors: [shade; 3],
            direct: false,
        }
    }
}

/// The lane's colour for a stem: `colour` at full volume, `muted` grey at
/// zero or when muted, mixed in between.
fn lane_shade(colour: Color32, muted: Color32, mute: bool, volume: f32) -> Color32 {
    let grey = muted.gamma_multiply(QUIET_OPACITY);
    if mute {
        grey
    } else {
        grey.lerp_to_gamma(colour, volume.clamp(0.0, 1.0))
    }
}

/// How opaque the grey of a silent or muted lane is: see-through, so what
/// the stem does still shows and the lanes behind keep their place.
const QUIET_OPACITY: f32 = 0.5;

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
pub(super) const CONTROLS_MAX: f32 = 26.0;
/// The space between two lanes.
pub(super) const LANE_GAP: f32 = 1.0;
/// A thin volume bar, centred in the lane.
const BAR: egui::Vec2 = egui::vec2(52.0, 6.0);

/// Between two stems' controls side by side.
const CONTROLS_GAP: f32 = 8.0;
/// One stem's controls side by side with the others': the colour square,
/// the volume, the filter and FX knobs.
pub(super) const CONTROLS_WIDTH: f32 = 138.0;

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

/// Whether the four stems' controls go two by two in `width`: only when
/// they do not fit side by side.
pub(super) fn controls_two_rows(width: f32) -> bool {
    width < controls_one_row()
}

/// One of four lanes that fill `height`, one under the other.
pub(super) fn lane_in(height: f32) -> f32 {
    let stems = fades_engine::STEMS as f32;
    (height - (stems - 1.0) * LANE_GAP) / stems
}

/// The ring of a stem's filter or FX knob: lit while its effect is on, grey
/// at rest (the centre of the filter, no send).
fn ring_colour(effect_on: bool) -> Color32 {
    let palette = palette();
    if effect_on {
        palette.sound
    } else {
        palette.text_faint
    }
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

/// The side of a stem's colour square: the same in every lane that is at
/// least `LANE` tall, so the squares and the controls after them keep their
/// place as the lanes grow; a shorter lane's knob is the limit.
fn square_side(lane: f32) -> f32 {
    knob_diameter(LANE).min(knob_diameter(lane))
}

/// The stem's level bar: in the stem's `colour` while the stem plays, grey
/// (`dim`) while it is `off`: muted, or no stems to play on this deck.
fn bar_colour(off: bool, colour: Color32, dim: Color32) -> Color32 {
    if off { dim } else { colour }
}

/// A stem's on / off button: a square in the stem's `colour`, full while
/// the stem plays, dimmed while it is `muted`. A shorter lane's smaller
/// square keeps the full one's place across, as the knobs do.
fn colour_square(ui: &mut Ui, colour: Color32, lane: f32, muted: bool) -> egui::Response {
    let side = square_side(lane);
    let state = if muted {
        toolkit::Lit::Half
    } else {
        toolkit::Lit::On
    };
    let room = (square_side(LANE) - side) / 2.0;
    ui.add_space(room);
    let response = ui.add(
        toolkit::Button::new("")
            .state(state)
            .color(colour)
            .size(vec2(side, side)),
    );
    ui.add_space(room);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stems_controls_go_on_one_line_when_they_fit() {
        let one = controls_one_row();
        assert!((one - (4.0 * CONTROLS_WIDTH + 3.0 * CONTROLS_GAP)).abs() < 1e-3);
        assert!(!controls_two_rows(one), "just room: one line");
        assert!(!controls_two_rows(900.0));
        assert!(controls_two_rows(one - 1.0), "too narrow: two by two");
        assert_eq!(controls_height(controls_two_rows(900.0)), LANE);
    }

    #[test]
    fn the_controls_fit_the_strips_above_the_decks() {
        use crate::deck_view::{WaveAbove, strip::wave_height};
        let big = wave_height(WaveAbove::Big).unwrap();
        let small = wave_height(WaveAbove::Small).unwrap();
        // The big strip's lanes: a little taller than the deck's row of
        // controls, a little shorter than the deck's own lanes.
        let lane = lane_in(big);
        assert!((lane - 22.0).abs() < 1e-3, "{lane}");
        assert!(lane > LANE && lane < CONTROLS_MAX);
        assert!((knob_diameter(lane) - 18.0).abs() < 1e-3);
        assert!(lane - 4.0 >= crate::widgets::DOT, "the colour square fits");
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
    fn the_level_bar_is_grey_while_its_stem_is_off() {
        let (colour, dim) = (Color32::from_rgb(10, 200, 30), Color32::GRAY);
        assert_eq!(bar_colour(false, colour, dim), colour);
        assert_eq!(bar_colour(true, colour, dim), dim, "muted or no stems");
    }

    #[test]
    fn a_knob_ring_is_grey_until_its_effect_is_on() {
        assert_eq!(ring_colour(true), palette().sound);
        assert_eq!(ring_colour(false), palette().text_faint);
        assert_ne!(ring_colour(true), ring_colour(false));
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
    fn the_controls_of_a_stem_fit_their_width() {
        let knob = toolkit::knob::width(knob_diameter(CONTROLS_MAX));
        // The square, the bar and two knobs, with the 2 px gaps between.
        let content = square_side(CONTROLS_MAX) + BAR.x + 2.0 * knob + 3.0 * 2.0;
        assert!(content <= CONTROLS_WIDTH, "{content}");
        assert!(CONTROLS_WIDTH - content < 4.0, "no room wasted: {content}");
        assert_eq!(square_side(LANE), square_side(CONTROLS_MAX), "one size");
        assert!(
            square_side(16.25) <= knob_diameter(16.25),
            "fits a short lane"
        );
    }

    #[test]
    fn the_volume_bar_reacts_over_the_height_of_the_knobs() {
        for lane in [16.25, LANE, 22.0, CONTROLS_MAX] {
            let drawn = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), BAR);
            let hit = toolkit::level::hit_rect(drawn, knob_diameter(lane));
            assert!((hit.height() - knob_diameter(lane).max(BAR.y)).abs() < 1e-4);
            assert!((hit.width() - BAR.x).abs() < 1e-4, "same width");
        }
    }

    #[test]
    fn four_lanes_fill_their_band() {
        assert_eq!(lane_in(4.0 * LANE + 3.0 * LANE_GAP), LANE);
        assert_eq!(lane_in(91.0), 22.0, "the big strip above the decks");
    }
}

#[cfg(test)]
mod lane_shade_tests {
    use super::lane_shade;
    use eframe::egui::Color32;

    #[test]
    fn a_lane_turns_grey_as_its_stem_goes_quiet_and_stays_visible() {
        let (colour, grey) = (Color32::from_rgb(220, 60, 60), Color32::from_gray(110));
        assert_eq!(lane_shade(colour, grey, false, 1.0), colour);
        let see_through = grey.gamma_multiply(super::QUIET_OPACITY);
        assert_eq!(lane_shade(colour, grey, false, 0.0), see_through);
        assert_eq!(lane_shade(colour, grey, true, 1.0), see_through);
        assert!(see_through.a() < 255, "the grey lets the lane behind show");
        let half = lane_shade(colour, grey, false, 0.5);
        assert!(half != colour && half != grey);
        assert!(half.a() > see_through.a() && half.a() < 255, "{half:?}");
        assert_eq!(lane_shade(colour, grey, false, 2.0), colour);
    }
}
