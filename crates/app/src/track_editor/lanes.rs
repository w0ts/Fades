//! The Track Editor's lanes, top to bottom: the whole track with the part
//! shown, the bar ruler, the sections, the cue points with their numbers
//! and names, the marks (helpers, pins, cue points), the big waveform, the
//! stems (`stem_lanes`) and the tempo curve.

use crate::toolkit::Type;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use fades_engine::{Command, DeckCommand, EDITOR};
use fades_formats::tempo::{Beats, Helper, TempoMap};

use crate::cue_list::CueEdit;
use crate::grid_edit::{self, GridEdit};
use crate::i18n::tr;
use crate::{theme, waveform};

use super::look_menu::look_popup;
use super::rules::{self, GridLine, Mark};
use super::stem_lanes;
use super::{Act, Drag, Facts, TrackEditor};

/// The whole track: as tall as a deck's overview row, with the strip of
/// sections under it.
const OVERVIEW: f32 = crate::deck_view::heights::OVERVIEW_ROW + waveform::sections::STRIP;
const RULER: f32 = 16.0;
const MARKS: f32 = 22.0;
/// The section lane: as tall as the strip under a deck's overview.
const SECTIONS: f32 = waveform::sections::STRIP;
/// The cue lane: a cue's tag and its name.
const CUES: f32 = 18.0;
const CURVE: f32 = 56.0;
/// The least room between two bar numbers on the ruler, px.
const BAR_LABEL_PX: f32 = 28.0;
const HELPER: Color32 = Color32::from_rgb(0xE8, 0xB0, 0x40);

/// What the lanes need of the frame.
pub(super) struct Lane<'a> {
    pub(super) rect: Rect,
    pub(super) window: (f64, f64),
    pub(super) facts: &'a Facts<'a>,
}

impl Lane<'_> {
    pub(super) fn x(&self, t_s: f64) -> f32 {
        waveform::x_of(self.rect, self.window, t_s)
    }

    fn t(&self, pos: Pos2) -> f64 {
        waveform::time_at(self.rect, self.window, pos)
    }

    /// The same seconds in another `rect`.
    pub(super) fn within(&self, rect: Rect) -> Self {
        Lane { rect, ..*self }
    }
}

fn editable(facts: &Facts<'_>) -> bool {
    facts.map.is_some() && !facts.locked
}

impl TrackEditor {
    pub(super) fn lanes(&mut self, ui: &mut Ui, facts: &Facts<'_>, acts: &mut Vec<Act>) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let width = ui.available_width();
        let fixed = OVERVIEW + RULER + SECTIONS + CUES + MARKS + CURVE;
        let room = (ui.available_height() - fixed - 12.0).max(60.0);
        let shown = self.stems_shown(facts);
        let (wave, stems) = stem_lanes::split(room, shown);
        let duration = facts.deck().duration_s;
        self.overview(ui, facts, width);
        let window = self.shown.window();
        let ruler = ui.allocate_exact_size(vec2(width, RULER), Sense::hover()).0;
        let lane = |rect| Lane {
            rect,
            window,
            facts,
        };
        ruler_lane(ui, &lane(ruler));
        let sections = ui
            .allocate_exact_size(vec2(width, SECTIONS), Sense::hover())
            .0;
        self.section_lane(ui, &lane(sections));
        let cues = ui.allocate_exact_size(vec2(width, CUES), Sense::hover()).0;
        self.cue_lane(ui, &lane(cues), acts);
        let (marks, marks_response) =
            ui.allocate_exact_size(vec2(width, MARKS), Sense::click_and_drag());
        self.marks(ui, &lane(marks), &marks_response, acts);
        let (big, big_response) =
            ui.allocate_exact_size(vec2(width, wave), Sense::click_and_drag());
        self.wave(ui, &lane(big), &big_response, acts);
        let mut panel = look_popup(&big_response, facts.look, acts);
        if stems > 0.0 {
            let (place, response) =
                ui.allocate_exact_size(vec2(width, stems), Sense::click_and_drag());
            self.stems(ui, &lane(place), &response, shown, acts);
            if shown == stem_lanes::StemsShown::Lanes {
                panel = panel.or(look_popup(&response, facts.look, acts));
            }
        }
        self.look_drawn = (Some(big), panel);
        let (curve, curve_response) = ui.allocate_exact_size(vec2(width, CURVE), Sense::drag());
        self.curve(ui, &lane(curve), &curve_response, acts);
        self.shown = self.shown.clamped(duration);
    }

    /// The whole track with the strip of its sections under it, as under
    /// a deck's overview, the part shown framed: a click or a drag shows
    /// the part around the pointer.
    fn overview(&mut self, ui: &mut Ui, facts: &Facts<'_>, width: f32) {
        let t = theme::get(ui.ctx());
        let deck = facts.deck();
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, OVERVIEW), Sense::click_and_drag());
        ui.painter_at(rect).rect_filled(rect, 0.0, t.well);
        let whole = (0.0, deck.duration_s.max(1.0));
        let starts = self.view.section_starts();
        let (wave, under) = waveform::sections::split(rect, !starts.is_empty());
        if let Some(under) = under {
            crate::deck_view::DeckView::section_strip(
                &ui.painter_at(under),
                (under, whole),
                deck.duration_s,
                &starts,
            );
        }
        let painter = ui.painter_at(rect);
        let stems = self.stem_wave();
        // The whole track has no spectrogram view: Spectrum instead.
        self.view.paint_track(
            &ui.painter_at(wave),
            (wave, whole),
            deck.position_s,
            &facts.wave.without_spectrogram(),
            stems.as_ref(),
        );
        let (from, to) = self.shown.window();
        let frame = Rect::from_x_y_ranges(
            waveform::x_of(rect, whole, from)..=waveform::x_of(rect, whole, to),
            rect.y_range(),
        );
        painter.rect_stroke(
            frame,
            0.0,
            Stroke::new(1.5, t.accent),
            egui::StrokeKind::Inside,
        );
        waveform::marker(
            &painter,
            wave,
            waveform::x_of(rect, whole, deck.position_s),
            t.playhead,
            1.5,
        );
        if (response.clicked() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let at = waveform::time_at(rect, whole, pos);
            self.shown = self.shown.centred(at, deck.duration_s);
        }
    }

    /// The track's sections as blocks in their colours, with their names.
    fn section_lane(&self, ui: &Ui, lane: &Lane<'_>) {
        let painter = ui.painter_at(lane.rect);
        painter.rect_filled(
            lane.rect,
            0.0,
            theme::get(ui.ctx()).well.gamma_multiply(0.7),
        );
        let duration_s = lane.facts.deck().duration_s;
        self.view
            .section_lane(&painter, (lane.rect, lane.window), duration_s);
    }

    /// The track's hotcues and memory cues, numbered and named in their
    /// colours, as over a deck's waveform: a click goes there.
    fn cue_lane(&self, ui: &Ui, lane: &Lane<'_>, acts: &mut Vec<Act>) {
        let painter = ui.painter_at(lane.rect);
        painter.rect_filled(
            lane.rect,
            0.0,
            theme::get(ui.ctx()).well.gamma_multiply(0.7),
        );
        let mut out = Vec::new();
        self.view.cue_lane(ui, lane.rect, lane.window, &mut out);
        acts.extend(out.into_iter().map(Act::engine));
    }

    /// The helpers, the pins and the cue points: a click on an empty spot
    /// places a helper, a drag moves a mark, a right-click takes a helper
    /// or a pin away.
    fn marks(&mut self, ui: &Ui, lane: &Lane<'_>, response: &egui::Response, acts: &mut Vec<Act>) {
        let t = theme::get(ui.ctx());
        let painter = ui.painter_at(lane.rect);
        painter.rect_filled(lane.rect, 0.0, t.well.gamma_multiply(0.7));
        let marks = self.mark_places(lane);
        self.paint_marks(&painter, lane, &marks);
        if let Some(Drag::Cue { to_s, .. }) = &self.drag {
            waveform::marker(&painter, lane.rect, lane.x(*to_s), t.text, 1.0);
        }
        let Some(map) = lane.facts.map.as_ref().filter(|_| editable(lane.facts)) else {
            return;
        };
        let under = |pos: Pos2| rules::nearest_mark(marks.iter().copied(), pos.x);
        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.drag = under(pos).map(|what| match what {
                Mark::Cue(id) => Drag::Cue {
                    id,
                    to_s: lane.t(pos),
                },
                _ => Drag::Map {
                    what,
                    from: map.clone(),
                    shown: None,
                },
            });
        }
        if response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.drag_mark(lane.t(pos), acts);
        }
        if response.drag_stopped() {
            self.end_drag(acts);
        }
        let pos = response.interact_pointer_pos();
        if response.clicked()
            && let Some(pos) = pos
            && under(pos).is_none()
        {
            let free = ui.input(|i| i.modifiers.alt);
            let at = rules::placed(self.novelty.curve(), lane.t(pos), self.snap && !free);
            let bar = rules::bar_near(map, at);
            let helper = Helper {
                time_s: at,
                kind: self.helper.kind(bar),
            };
            acts.push(Act::Edit(GridEdit::AddHelper(helper), at));
        }
        if response.secondary_clicked()
            && let Some(pos) = pos
        {
            match under(pos) {
                Some(Mark::Helper(index)) => {
                    acts.push(Act::Edit(GridEdit::RemoveHelper(index), 0.0));
                }
                Some(Mark::Anchor(index)) if map.anchors().len() > 1 => {
                    let at = map.anchors()[index].time_s;
                    acts.push(Act::Edit(GridEdit::RemoveMarker, at));
                }
                _ => {}
            }
        }
        response
            .clone()
            .on_hover_text(tr(
                "Click: place a helper. Drag: move a helper, a pin or a cue point. Right-click: take a helper or a pin away",
            ));
    }

    /// Every mark on the strip and where it is drawn.
    fn mark_places(&self, lane: &Lane<'_>) -> Vec<(Mark, f32)> {
        let mut marks = Vec::new();
        if let Some(map) = &lane.facts.map {
            marks.extend(
                map.helpers()
                    .iter()
                    .enumerate()
                    .map(|(i, h)| (Mark::Helper(i), lane.x(h.time_s))),
            );
            marks.extend(
                map.anchors()
                    .iter()
                    .enumerate()
                    .map(|(i, a)| (Mark::Anchor(i), lane.x(a.time_s))),
            );
        }
        if let Some(cues) = self.view.cues() {
            marks.extend(
                cues.entries()
                    .map(|(id, c)| (Mark::Cue(id), lane.x(c.start_s))),
            );
        }
        marks.retain(|(_, x)| *x >= lane.rect.left() - 8.0 && *x <= lane.rect.right() + 8.0);
        marks
    }

    fn paint_marks(&self, painter: &egui::Painter, lane: &Lane<'_>, marks: &[(Mark, f32)]) {
        let t = theme::get(painter.ctx());
        let strip = lane.rect;
        let y = strip.center().y;
        let helpers = lane.facts.map.as_ref().map_or(&[][..], TempoMap::helpers);
        for &(mark, x) in marks {
            match mark {
                Mark::Helper(index) => {
                    let half = 5.0;
                    let points = vec![
                        pos2(x, y - half),
                        pos2(x + half, y),
                        pos2(x, y + half),
                        pos2(x - half, y),
                    ];
                    painter.add(egui::Shape::convex_polygon(points, HELPER, Stroke::NONE));
                    if let Some(h) = helpers.get(index) {
                        painter.text(
                            pos2(x + 7.0, y),
                            egui::Align2::LEFT_CENTER,
                            rules::helper_label(h.kind),
                            egui::FontId::proportional(Type::MICRO),
                            HELPER,
                        );
                    }
                }
                Mark::Anchor(_) => {
                    let points = vec![
                        pos2(x, strip.top() + 2.0),
                        pos2(x + 5.0, strip.bottom() - 2.0),
                        pos2(x - 5.0, strip.bottom() - 2.0),
                    ];
                    painter.add(egui::Shape::convex_polygon(points, t.accent, Stroke::NONE));
                }
                Mark::Cue(id) => {
                    let kind = self
                        .view
                        .cues()
                        .and_then(|c| c.get(id))
                        .map_or(fades_engine::CueKind::Cue, |c| {
                            fades_engine::CueKind::from(c.kind)
                        });
                    painter.circle_filled(
                        pos2(x, strip.bottom() - 5.0),
                        4.0,
                        theme::cue_type(kind),
                    );
                }
            }
        }
    }

    /// A drag of a mark moved to `to_s`: a pin or a helper shows the map
    /// it makes on the editor's deck only.
    fn drag_mark(&mut self, to_s: f64, acts: &mut Vec<Act>) {
        match &mut self.drag {
            Some(Drag::Cue { to_s: at, .. }) => *at = to_s.max(0.0),
            Some(Drag::Map { what, from, shown }) => {
                let edit = match *what {
                    Mark::Anchor(index) => GridEdit::MoveAnchor { index, to_s },
                    Mark::Helper(index) => GridEdit::MoveHelper { index, to_s },
                    Mark::Cue(_) => return,
                };
                if let Some(map) = grid_edit::apply(from, edit, to_s) {
                    *shown = Some(map.clone());
                    acts.push(Act::Preview(map));
                }
            }
            Some(Drag::Tempo { .. }) | None => {}
        }
    }

    /// The drag ends: the map shown is stored (one undo step), the cue
    /// point moves.
    fn end_drag(&mut self, acts: &mut Vec<Act>) {
        match self.drag.take() {
            Some(Drag::Cue { id, to_s }) => acts.push(Act::Cue(id, CueEdit::MoveTo(to_s))),
            Some(
                Drag::Map {
                    shown: Some(map), ..
                }
                | Drag::Tempo {
                    shown: Some(map), ..
                },
            ) => {
                acts.push(Act::Commit(map));
            }
            Some(Drag::Map { from, .. } | Drag::Tempo { from, .. }) => {
                // Nothing moved: the deck gets its map back.
                acts.push(Act::Preview(from));
            }
            None => {}
        }
    }

    /// The big waveform with the grid, the pins, the helpers and the cue
    /// points: a click seeks, a drag scrolls, the wheel zooms round the
    /// pointer.
    fn wave(&mut self, ui: &Ui, lane: &Lane<'_>, response: &egui::Response, acts: &mut Vec<Act>) {
        let t = theme::get(ui.ctx());
        let deck = lane.facts.deck();
        let painter = ui.painter_at(lane.rect);
        painter.rect_filled(lane.rect, 0.0, t.well);
        let stems = self.stem_wave();
        self.view.paint_track(
            &painter,
            (lane.rect, lane.window),
            deck.position_s,
            &lane.facts.wave,
            stems.as_ref(),
        );
        self.guides(&painter, lane);
        self.wave_input(ui, lane, response, acts);
    }

    /// Over a waveform: the grid, the pins, the helpers, the cue points, the
    /// deck's cue and the playhead.
    pub(super) fn guides(&self, painter: &egui::Painter, lane: &Lane<'_>) {
        let t = theme::get(painter.ctx());
        let deck = lane.facts.deck();
        if let Some(map) = &lane.facts.map {
            // Lines that crowd fade (`GridLine::alpha`): zoomed out, the
            // beats go, then the bars; the phrases stay longest.
            let beat_px = rules::beat_px(map, lane.window, lane.rect.width());
            for (at, bar) in map.beats_in(lane.window.0, lane.window.1) {
                let line = if bar {
                    GridLine::of(map.beat_at(at).round())
                } else {
                    GridLine::Beat
                };
                let alpha = line.alpha(beat_px);
                if alpha <= 0.0 {
                    continue;
                }
                let (colour, width) = if line == GridLine::Beat {
                    (t.beat.gamma_multiply(1.6), 1.0)
                } else {
                    (t.text.gamma_multiply(0.75), 1.5)
                };
                let colour = colour.gamma_multiply(alpha);
                waveform::marker(painter, lane.rect, lane.x(at), colour, width);
            }
            for a in map.anchors() {
                waveform::marker(painter, lane.rect, lane.x(a.time_s), t.accent, 2.0);
            }
            crate::tempo_jumps::paint(painter, (lane.rect, lane.window), map, &t);
            for h in map.helpers() {
                waveform::marker(
                    painter,
                    lane.rect,
                    lane.x(h.time_s),
                    HELPER.gamma_multiply(0.8),
                    1.0,
                );
            }
        }
        if let Some(cues) = self.view.cues() {
            for (_, c) in cues.entries() {
                let colour = theme::cue_type(fades_engine::CueKind::from(c.kind));
                waveform::marker(painter, lane.rect, lane.x(c.start_s), colour, 1.0);
            }
        }
        waveform::marker(painter, lane.rect, lane.x(deck.cue_s), t.cue, 1.0);
        waveform::marker(painter, lane.rect, lane.x(deck.position_s), t.playhead, 2.0);
    }

    /// A waveform's pointer: a click seeks, a drag scrolls, the wheel zooms
    /// round the pointer.
    pub(super) fn wave_input(
        &mut self,
        ui: &Ui,
        lane: &Lane<'_>,
        response: &egui::Response,
        acts: &mut Vec<Act>,
    ) {
        let deck = lane.facts.deck();
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let seconds = lane.t(pos).clamp(0.0, deck.duration_s);
            acts.push(Act::engine(Command::Deck(
                EDITOR,
                DeckCommand::Seek { seconds },
            )));
        }
        if response.dragged() {
            let back = waveform::drag_seconds(lane.rect, lane.window, response.drag_delta().x);
            self.shown.start_s += back;
        }
        if response.hovered() {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            if let Some(pos) = response.hover_pos() {
                let around = lane.t(pos);
                let factor = rules::ZOOM_STEP.powf(f64::from(-scroll.y) / 40.0) / f64::from(zoom);
                self.shown = self.shown.zoomed(factor, around, deck.duration_s);
            }
            self.shown.start_s += waveform::drag_seconds(lane.rect, lane.window, scroll.x);
        }
    }

    /// The tempo of each stretch, as steps: dragging one up or down sets
    /// its tempo.
    fn curve(&mut self, ui: &Ui, lane: &Lane<'_>, response: &egui::Response, acts: &mut Vec<Act>) {
        let t = theme::get(ui.ctx());
        let painter = ui.painter_at(lane.rect);
        painter.rect_filled(lane.rect, 0.0, t.well.gamma_multiply(0.7));
        let Some(map) = &lane.facts.map else {
            return;
        };
        let scale_map = match &self.drag {
            Some(Drag::Tempo { from, .. }) => from,
            _ => map,
        };
        let scale = rules::bpm_scale(&rules::tempo_steps(scale_map, lane.window));
        let (top, bottom) = (lane.rect.top() + 4.0, lane.rect.bottom() - 4.0);
        let steps = rules::tempo_steps(map, lane.window);
        let mut last: Option<f32> = None;
        for &(from_s, to_s, bpm) in &steps {
            let y = rules::y_of_bpm(top, bottom, scale, bpm);
            let (x0, x1) = (lane.x(from_s), lane.x(to_s));
            if let Some(before) = last {
                painter.line_segment(
                    [pos2(x0, before), pos2(x0, y)],
                    Stroke::new(1.0, t.text_dim),
                );
            }
            painter.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(2.0, t.accent));
            if x1 - x0 > 50.0 {
                painter.text(
                    pos2(x0 + 4.0, y - 2.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{bpm:.2}"),
                    egui::FontId::monospace(Type::MICRO),
                    t.text_dim,
                );
            }
            last = Some(y);
        }
        if !editable(lane.facts) {
            return;
        }
        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let at_s = lane.t(pos);
            self.drag = Some(Drag::Tempo {
                at_s,
                bpm: map.local_bpm(at_s),
                from: map.clone(),
                shown: None,
            });
        }
        if response.dragged()
            && let Some(Drag::Tempo {
                at_s,
                bpm,
                from,
                shown,
            }) = &mut self.drag
        {
            let dy = response
                .interact_pointer_pos()
                .zip(ui.input(|i| i.pointer.press_origin()))
                .map_or(0.0, |(now, start)| now.y - start.y);
            let wanted = rules::bpm_dragged(top, bottom, scale, *bpm, dy);
            if let Some(map) = grid_edit::apply(from, GridEdit::SetBpm(wanted), *at_s) {
                *shown = Some(map.clone());
                acts.push(Act::Preview(map));
            }
        }
        if response.drag_stopped() {
            self.end_drag(acts);
        }
        response
            .clone()
            .on_hover_text(tr("Drag a stretch up or down to set its tempo"));
    }
}

/// The bar numbers, as many as there is room for.
fn ruler_lane(ui: &Ui, lane: &Lane<'_>) {
    let t = theme::get(ui.ctx());
    let painter = ui.painter_at(lane.rect);
    let Some(map) = &lane.facts.map else {
        return;
    };
    let bar_px = 4.0 * f64::from(rules::beat_px(map, lane.window, lane.rect.width()));
    let mut every = 1i64;
    while (bar_px * every as f64) < f64::from(BAR_LABEL_PX) && every < 1024 {
        every *= 2;
    }
    for (at, bar) in map.beats_in(lane.window.0, lane.window.1) {
        if !bar {
            continue;
        }
        let number = rules::bar_of(map.beat_at(at).round());
        if (number - 1).rem_euclid(every) != 0 {
            continue;
        }
        let x = lane.x(at);
        painter.line_segment(
            [
                pos2(x, lane.rect.bottom() - 4.0),
                pos2(x, lane.rect.bottom()),
            ],
            Stroke::new(1.0, t.text_dim),
        );
        painter.text(
            pos2(x + 2.0, lane.rect.center().y),
            egui::Align2::LEFT_CENTER,
            number.to_string(),
            egui::FontId::monospace(Type::MICRO),
            t.text_dim,
        );
    }
}
