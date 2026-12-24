use crate::widgets::StyledMenu;
use eframe::egui::{self, Button, Rect, Sense, Ui, vec2};
use fades_engine::{Command, DeckCommand, DeckState};

use crate::live_input::{LiveView, loop_view};
use crate::toolkit::{self, palette};
use crate::track_sections::Section;
use crate::waveform;
use crate::{cue_look, theme};

use super::header::{key_label, resulting_key};
use super::{Area, DeckEvent, DeckView, OVERVIEW, PLAYHEAD_AT, Perform, ZOOM_STEP, ZoomKind};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct OverviewKey {
    generation: u64,
    width: u32,
    colors: [egui::Color32; 3],
}

pub(super) fn upload(
    ui: &Ui,
    slot: &mut Option<egui::TextureHandle>,
    name: &str,
    image: egui::ColorImage,
) -> egui::TextureHandle {
    match slot {
        Some(texture) => waveform::refill(texture, image),
        None => {
            *slot = Some(
                ui.ctx()
                    .load_texture(name, image, egui::TextureOptions::LINEAR),
            );
        }
    }
    slot.clone().expect("just set")
}

/// How soon a view in a spectrogram mode looks again for the spectrogram
/// still being worked out.
const SPECTROGRAM_CHECK: std::time::Duration = std::time::Duration::from_millis(100);

impl DeckView {
    /// What the loaded track's spectrogram views draw from, when `mode` is
    /// a spectrogram mode and the spectrogram is there; until it is, a
    /// repaint is asked for to show it as soon as it is.
    fn spectro_sources(
        &self,
        ctx: &egui::Context,
        mode: waveform::WaveMode,
    ) -> Option<waveform::spectro::Sources<'_>> {
        let loaded = self.loaded.as_ref().filter(|_| mode.is_spectrogram())?;
        let Some(spectrogram) = loaded.spectrogram.as_ref().and_then(|j| j.get()) else {
            ctx.request_repaint_after(SPECTROGRAM_CHECK);
            return None;
        };
        Some(waveform::spectro::Sources {
            peaks: &loaded.peaks,
            fine: loaded.audio.as_deref().map(|a| a as &dyn waveform::Fine),
            spectrogram,
        })
    }

    /// The loaded track's spectrogram is worked out.
    #[cfg(test)]
    pub fn has_spectrogram(&self) -> bool {
        self.loaded
            .as_ref()
            .and_then(|l| l.spectrogram.as_ref())
            .is_some_and(|j| j.get().is_some())
    }

    /// The id that keeps the spectrogram texture of the deck's `view`
    /// ("deck", "strip" or "track").
    pub(crate) fn spectro_id(&self, view: &str) -> egui::Id {
        egui::Id::unique(("spectrogram", self.index, view))
    }

    /// Paints the waveform of `window`: in the stems' colours when the
    /// style asks for them and the track has stems, else as the style says.
    fn paint_wave(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        (peaks, window): (&waveform::Peaks, (f64, f64)),
        position_s: f64,
        style: &waveform::WaveStyle,
    ) {
        let stems = (style.mode == waveform::WaveMode::Stems)
            .then(|| self.stem_wave(theme::get(painter.ctx()).text_faint))
            .flatten();
        match stems {
            Some(stems) => {
                waveform::paint_stems(painter, rect, (peaks, &stems), window, position_s, style);
            }
            None => waveform::paint(painter, rect, peaks, window, position_s, style),
        }
    }

    /// The loaded track's waveform of `window` in `rect` in `style`, with
    /// the decks' painters, and finer once the decoded track is there:
    /// zoomed in past the bins, its own samples shape it. In the stems'
    /// colours when the style asks for them and `stems` are given (the
    /// Track Editor's); `false` without a track.
    pub(crate) fn paint_track(
        &self,
        painter: &egui::Painter,
        (rect, window): (Rect, (f64, f64)),
        position_s: f64,
        style: &waveform::WaveStyle,
        stems: Option<&waveform::StemWave<'_>>,
    ) -> bool {
        let Some(loaded) = &self.loaded else {
            return false;
        };
        if let Some(sources) = self.spectro_sources(painter.ctx(), style.mode) {
            let id = self.spectro_id("track");
            let shown = (window, position_s);
            if waveform::spectro::paint(painter, rect, sources, shown, style, id) {
                return true;
            }
        }
        // Before its spectrogram is there, a spectrogram mode draws as
        // Spectrum does.
        let style = &style.without_spectrogram();
        let peaks = &loaded.peaks;
        match (
            stems.filter(|_| style.mode == waveform::WaveMode::Stems),
            loaded.audio.as_deref(),
        ) {
            (Some(stems), _) => {
                waveform::paint_stems(painter, rect, (peaks, stems), window, position_s, style);
            }
            (None, Some(audio)) => {
                waveform::paint_fine(painter, rect, (peaks, audio), window, position_s, style);
            }
            (None, None) => waveform::paint(painter, rect, peaks, window, position_s, style),
        }
        true
    }

    /// A live input's or an Overbridge deck's panel waveform in `rect`:
    /// what came in (the input, or the box's sound) as long ago as the
    /// deck's zoom shows, the newest at the right edge, in the big view's
    /// look and colours; its − / + zoom it. An Overbridge deck set to loop
    /// shows a loop of bars standing still instead (`paint_loop`), its − / +
    /// picking 1, 2, 4 or 8 bars.
    pub(crate) fn paint_recording(&mut self, ui: &mut Ui, rect: Rect) {
        let span = 2.0 * self.zoom_of(ZoomKind::Deck);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::get(ui.ctx()).well);
        let (mut texture, mut second) = self.live_view.as_deref_mut().map_or((None, None), |v| {
            (v.texture.0.take(), v.loop_texture.0.take())
        });
        let live = self.live_view.as_deref();
        let looping = live.is_some_and(|v| v.from_box && v.settings.looped);
        let looped = live.filter(|_| looping).and_then(LiveView::looped);
        if let Some((recording, end)) =
            live.and_then(|v| Some((v.recording()?, v.recorded_head()?)))
        {
            if let Some(looped) = looped {
                let textures = (&mut texture, &mut second);
                self.paint_loop(ui, (&painter, rect), recording.peaks(), looped, textures);
            } else {
                let window = (end - span, end);
                // Nothing in it is dimmed as played: all of it is.
                let shown = (recording.peaks(), window.0);
                self.paint_zoomed(ui, (&painter, rect, window), shown, ("panel", &mut texture));
            }
        }
        if let Some(view) = self.live_view.as_deref_mut() {
            view.texture.0 = texture;
            view.loop_texture.0 = second;
        }
        let hint = if self.live {
            "What the input plays, the newest at the right"
        } else if looping {
            "What the box plays, over and over the same bars: the playhead writes the new over the old"
        } else {
            "What the box plays, the newest at the right"
        };
        ui.allocate_rect(rect, egui::Sense::hover())
            .on_hover_text(crate::i18n::tr(hint));
        if looping {
            self.loop_buttons(ui, rect);
        } else {
            self.zoom_buttons(ui, rect, ZoomKind::Deck);
        }
    }

    /// The loop view in `rect`: left of the playhead this pass from the
    /// loop's first bar line, right of it the pass before, the beats and
    /// bars as lines that stand still, the playhead in red while the box plays.
    fn paint_loop(
        &self,
        ui: &Ui,
        (painter, rect): (&egui::Painter, Rect),
        peaks: &waveform::Peaks,
        looped: loop_view::Loop,
        (texture, second): (
            &mut Option<egui::TextureHandle>,
            &mut Option<egui::TextureHandle>,
        ),
    ) {
        let x = rect.left() + rect.width() * looped.playhead as f32;
        let [this, before] = looped.whole_passes();
        let parts = [
            (rect.left(), x, this, "panel", texture),
            (x, rect.right(), before, "panel loop", second),
        ];
        for (left, right, window, view, texture) in parts {
            if right - left < 1.0 {
                continue;
            }
            // The whole pass over the whole width, cut at the playhead.
            let part = Rect::from_x_y_ranges(left..=right, rect.y_range());
            let painter = painter.with_clip_rect(part);
            self.paint_zoomed(
                ui,
                (&painter, rect, window),
                (peaks, window.0),
                (view, texture),
            );
        }
        self.loop_marks(ui, painter, rect, x);
    }

    /// The loop view's beat and bar lines over `rect`, and the playhead at
    /// `x` while the box plays.
    pub(super) fn loop_marks(&self, ui: &Ui, painter: &egui::Painter, rect: Rect, x: f32) {
        let t = theme::get(ui.ctx());
        let beats = loop_view::BAR_BEATS * f64::from(loop_view::bars(self.loop_bars()));
        for beat in 1..beats as u32 {
            let bar = f64::from(beat) % loop_view::BAR_BEATS == 0.0;
            let (color, width) = grid_line(bar, &t);
            let at = rect.left() + rect.width() * (f64::from(beat) / beats) as f32;
            waveform::marker(painter, rect, at, color, width);
        }
        // The playhead only while the box plays (the User, 2026-12-22).
        if self.live_view.as_deref().is_some_and(|v| v.box_playing) {
            waveform::marker(painter, rect, x, t.danger, 2.0);
        }
    }

    /// The loop's length on this deck, in bars.
    fn loop_bars(&self) -> u8 {
        self.live_view
            .as_deref()
            .map_or(loop_view::DEFAULT_BARS, |v| v.settings.loop_bars)
    }

    /// The loop view an Overbridge deck shows, when its LOOP is on and the
    /// master clock places it.
    pub(super) fn box_loop(&self) -> Option<loop_view::Loop> {
        self.live_view
            .as_deref()
            .filter(|v| v.from_box && v.settings.looped)
            .and_then(LiveView::looped)
    }

    /// The loop's − / +: a longer loop, a shorter one (1, 2, 4 or 8 bars).
    pub(super) fn loop_buttons(&mut self, ui: &mut Ui, rect: Rect) {
        let hints = [
            "A longer loop: 1, 2, 4 or 8 bars",
            "A shorter loop: 8, 4, 2 or 1 bar",
        ];
        let Some(clicked) = Self::step_buttons(ui, rect, ("loop", self.index), hints) else {
            return;
        };
        if let Some(view) = self.live_view.as_deref_mut() {
            let loop_bars = loop_view::step(view.settings.loop_bars, clicked == 0);
            view.edit(crate::live_input::DeckInput {
                loop_bars,
                ..view.settings
            });
        }
    }

    /// Whether the deck's Overbridge box is not plugged in.
    pub(crate) fn box_absent(&self) -> bool {
        self.dn2.look.as_ref().is_some_and(|l| l.absent().is_some())
    }

    /// Whether the deck plays an Overbridge box.
    pub fn plays_a_box(&self) -> bool {
        self.dn2.look.is_some()
    }

    /// The recording of what comes in, on a live input or an Overbridge
    /// deck.
    pub(super) fn recording(&self) -> Option<&waveform::live::LivePeaks> {
        self.live_view.as_deref().and_then(|v| v.recording())
    }

    /// The seconds of track a zoomed waveform of that kind shows, around
    /// the playhead. The deck's own tempo does not zoom it (the wave moves
    /// faster or slower); only the master's speed is the reference: a deck
    /// shows what plays in the time the master's window shows, so decks at
    /// the same speed line up across the whole width.
    pub(crate) fn zoom_window(&self, state: &DeckState, kind: ZoomKind) -> (f64, f64) {
        let span = 2.0 * self.zoom_of(kind) * self.wave_scale.get();
        (
            state.position_s - span * PLAYHEAD_AT,
            state.position_s + span * (1.0 - PLAYHEAD_AT),
        )
    }

    pub fn zoom_view(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        height: f32,
        out: &mut Vec<Command>,
    ) {
        // With a strip above the decks (its size's or the layout's) this
        // is that strip; otherwise, the deck's own close-up.
        let kind = if self.strip_wave() == super::WaveAbove::Off {
            ZoomKind::Deck
        } else {
            ZoomKind::Strip
        };
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), zoom_sense());
        let state = &self.scrolled(state);
        let window = self.zoom_window(state, kind);
        self.zoom_wave(ui, (rect, &response), (window, kind), state, out);
    }

    /// The zoomed waveform of `window` in `rect`, with its markers, its
    /// mouse (`response`, sensed as `zoom_sense` says) and its − / +.
    pub(super) fn zoom_wave(
        &mut self,
        ui: &mut Ui,
        (rect, response): (Rect, &egui::Response),
        (window, kind): ((f64, f64), ZoomKind),
        state: &DeckState,
        out: &mut Vec<Command>,
    ) {
        let mut zoom_texture = self.zoom_texture.take();
        if kind == ZoomKind::Deck {
            self.wave_drawn = Some(rect);
        }
        let t = theme::get(ui.ctx());
        let mut seek = None;
        let mut save = false;
        let parallel = kind == ZoomKind::Strip;
        let painter = ui.painter_at(rect);
        let radius = if parallel { 0.0 } else { 6.0 };
        painter.rect_filled(rect, radius, t.well);
        let starts = self.section_starts();
        let mut menu = None;
        let peaks = self
            .loaded
            .as_ref()
            .filter(|_| state.loaded)
            .map(|l| &l.peaks);
        if let Some(peaks) = peaks {
            if let Some(freeze) = state.freeze {
                for at in freeze.bounds_s {
                    let x = waveform::x_of(rect, window, at);
                    waveform::marker(&painter, rect, x, t.accent.gamma_multiply(0.8), 1.5);
                }
            }
            let view = if parallel { "strip" } else { "deck" };
            let place = (&painter, rect, window);
            self.paint_zoomed(
                ui,
                place,
                (peaks, state.position_s),
                (view, &mut zoom_texture),
            );
            let sides = waveform::sections::Sides::alone(rect);
            menu = self.big_marks(ui, (rect, window), (state, &starts), sides, out);
            if response.clicked()
                && let Some(pos) = response.interact_pointer_pos()
            {
                seek = Some(waveform::time_at(rect, window, pos));
            }
            if let Some(handle) = self.loop_handle(
                ui,
                (rect, window),
                state,
                ("zoom loop", self.index),
                &mut save,
            ) && handle.clicked()
                && let Some(pos) = handle.interact_pointer_pos()
            {
                seek = Some(waveform::time_at(rect, window, pos));
            }
        } else if let Some(recording) = self.recording() {
            let view = if parallel { "strip" } else { "deck" };
            let place = (&painter, rect, window);
            let played = (recording.peaks(), state.position_s);
            self.paint_zoomed(ui, place, played, (view, &mut zoom_texture));
        }
        let x = waveform::x_of(rect, window, state.position_s);
        waveform::marker(&painter, rect, x, t.danger, 2.0);
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(x - 5.0, rect.top()),
                egui::pos2(x + 5.0, rect.top()),
                egui::pos2(x, rect.top() + 7.0),
            ],
            t.danger,
            egui::Stroke::NONE,
        ));
        self.zoom_buttons(ui, rect, kind);
        self.wheel_zoom(ui, (rect, window), kind);
        self.layout_popup(response, Area::BigView);

        self.zoom_texture = zoom_texture;
        self.pending.save_loop |= save;
        if let Some(id) = menu {
            self.open_cue_menu(ui.ctx(), id);
        }
        if let Some(seconds) = seek {
            out.push(self.deck(DeckCommand::Seek { seconds }));
        }
        self.drag_track(response, rect, window, state, out);
    }

    /// The zoomed waveform of `window` (`peaks`, played up to
    /// `position_s`) in the big view's look, mirrored about the middle of
    /// `rect` and cut to `painter`'s clip (the whole of `rect`, or its half
    /// with the decks interleaved). `view` names the spectrogram's texture
    /// ("deck" or "strip"); `texture` keeps the density image's.
    pub(super) fn paint_zoomed(
        &self,
        ui: &Ui,
        (painter, rect, window): (&egui::Painter, Rect, (f64, f64)),
        (peaks, position_s): (&waveform::Peaks, f64),
        (view, texture): (&str, &mut Option<egui::TextureHandle>),
    ) {
        let style = waveform::WaveStyle::get(ui.ctx());
        let drawn = self
            .spectro_sources(ui.ctx(), style.mode)
            .is_some_and(|sources| {
                let id = self.spectro_id(view);
                waveform::spectro::paint(painter, rect, sources, (window, position_s), &style, id)
            });
        if drawn {
            return;
        }
        // A spectrogram mode draws as Spectrum until its spectrogram is
        // there.
        if style.mode.without_spectrogram() == waveform::WaveMode::Spectrum {
            let image = waveform::density_image(ui, rect, peaks, window, &style);
            let texture = upload(ui, texture, "zoom", image);
            waveform::paint_texture(painter, rect, &texture);
            waveform::dim_played(painter, rect, window, position_s);
        } else {
            self.paint_wave(painter, rect, (peaks, window), position_s, &style);
        }
    }

    /// Over a big waveform of `window` in `rect`, whichever way it is drawn
    /// (the one waveform or the stem lanes together): the loop, the mix
    /// marks, the grid, the bar numbers within their sections (`starts`),
    /// the cue point, the cue tags, the sections and the slip marker, the
    /// tags, numbers and sections where `sides` says. The cue whose menu a
    /// right-click asks for.
    pub(super) fn big_marks(
        &self,
        ui: &Ui,
        (rect, window): (Rect, (f64, f64)),
        (state, starts): (&DeckState, &[Section]),
        sides: waveform::sections::Sides,
        out: &mut Vec<Command>,
    ) -> Option<u32> {
        let t = theme::get(ui.ctx());
        let painter = ui.painter_at(rect);
        self.under_marks(&painter, (rect, window), state);
        let numbers = ui.painter_at(sides.numbers.0);
        self.bar_numbers(&numbers, (sides.numbers, window), state, starts);
        Self::cue_marker(&painter, rect, window, state, &t);
        let marks = cue_look::without_sections(cue_look::marks(self.cues(), &state.hotcues));
        let cue = self.cue_marks(ui, ((rect, sides.cues), window), (&marks, true), out);
        let shown = (starts, state.duration_s);
        let section = self.section_marks(ui, (sides.sections, window), shown, out);
        slip_marker(&painter, rect, window, state, 3.0, &t);
        section.or(cue)
    }

    /// The marks of [`Self::big_marks`] that are only lines, without the
    /// bar numbers, tags or clicks: for a second place showing the same
    /// seconds (the other halves of the decks' stems interleaved).
    pub(super) fn plain_marks(
        &self,
        painter: &egui::Painter,
        (rect, window): (Rect, (f64, f64)),
        state: &DeckState,
    ) {
        let t = theme::get(painter.ctx());
        self.under_marks(painter, (rect, window), state);
        Self::cue_marker(painter, rect, window, state, &t);
        slip_marker(painter, rect, window, state, 3.0, &t);
    }

    /// The loop, the mix marks and the beat grid: over the waveform, which
    /// fills its row and would hide them.
    fn under_marks(
        &self,
        painter: &egui::Painter,
        (rect, window): (Rect, (f64, f64)),
        state: &DeckState,
    ) {
        if let (Some(start), Some(end)) = (state.loop_start_s, state.loop_end_s) {
            waveform::loop_region(painter, rect, window, (start, end), state.loop_active);
        }
        self.mix_marks(painter, rect, window);
        if let Some(start) = waveform::pending_loop_in(state.loop_start_s, state.loop_end_s) {
            waveform::loop_in(painter, rect, window, start);
        }
        self.paint_grid(painter, (rect, window), state);
    }

    /// The track's cue points on a lane of their own showing `window` (the
    /// Track Editor's cue lane): each its line and its tag in its type's
    /// colour with its pad's number and its name; a click goes there.
    /// Section starts show on the section lane instead. The hotcues are the
    /// cue list's own, so the lane does not wait for the engine.
    pub(crate) fn cue_lane(&self, ui: &Ui, rect: Rect, window: (f64, f64), out: &mut Vec<Command>) {
        let hotcues = self.cues().map_or(
            [None; fades_engine::HOTCUES],
            crate::cue_list::CueList::hotcues,
        );
        let marks = cue_look::without_sections(cue_look::marks(self.cues(), &hotcues));
        // A right-click's cue menu belongs to the decks; here the lane
        // only shows the cues and goes to them.
        let place = ((rect, waveform::Edge::Top), window);
        self.cue_marks(ui, place, (&marks, true), out);
    }

    /// The beat grid of `window` in `rect`, each bar's first beat stronger.
    pub(super) fn paint_grid(
        &self,
        painter: &egui::Painter,
        (rect, window): (Rect, (f64, f64)),
        state: &DeckState,
    ) {
        let Some(grid) = self.grid(state) else { return };
        let t = theme::get(painter.ctx());
        for (at, bar) in grid.beats_in(window.0, window.1) {
            let (color, width) = grid_line(bar, &t);
            waveform::marker(
                painter,
                rect,
                waveform::x_of(rect, window, at),
                color,
                width,
            );
        }
        self.paint_tempo_jumps(painter, (rect, window), state);
    }

    /// Where the grid's tempo jumps within `window`, with the new tempo.
    pub(super) fn paint_tempo_jumps(
        &self,
        painter: &egui::Painter,
        shown: (Rect, (f64, f64)),
        state: &DeckState,
    ) {
        if let Some(map) = self.grid(state).and_then(|g| g.map()) {
            crate::tempo_jumps::paint(painter, shown, map, &theme::get(painter.ctx()));
        }
    }

    /// Grabbing a big waveform holds the track and moves it with the
    /// pointer (`scrub`); let go, the deck goes on as it was. A finger on a
    /// playing deck bends its speed instead.
    pub(super) fn drag_track(
        &mut self,
        response: &egui::Response,
        rect: Rect,
        window: (f64, f64),
        state: &DeckState,
        out: &mut Vec<Command>,
    ) {
        use egui::PointerButton::Primary;
        let dragged = response.dragged_by(Primary);
        let dx = if dragged {
            response.drag_delta().x
        } else {
            0.0
        };
        let started = response.drag_started_by(Primary);
        let (down, finger) = response
            .ctx
            .input(|i| (i.pointer.primary_down(), i.any_touches()));
        // Settled as the drag starts: a deck stopped or started under the
        // finger does not change what the finger does.
        self.grab.bending = down && (self.grab.bending || (started && finger && state.playing));
        if self.grab.bending {
            self.grab.bent += dx;
            return;
        }
        let drag = super::scrub::Drag {
            started,
            seconds: if dx == 0.0 {
                0.0
            } else {
                waveform::drag_seconds(rect, window, dx)
            },
            stopped: response.drag_stopped_by(Primary),
            down: down || self.grab.by_fingers,
        };
        self.scrub(drag, state, out);
        if state.loaded && dragged {
            response.ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if state.loaded && response.hovered() {
            response.ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }
    }

    /// How far a finger slid on the waveform of the playing deck since the
    /// last call, in points, to bend its speed by.
    pub(crate) fn take_bend(&mut self) -> f32 {
        std::mem::take(&mut self.grab.bent)
    }

    /// Two fingers hold the track and move it by `seconds`; `None` lets it
    /// go (`two_fingers`).
    pub(crate) fn hold_by_fingers(
        &mut self,
        seconds: Option<f64>,
        state: &DeckState,
        out: &mut Vec<Command>,
    ) {
        let drag = super::scrub::Drag {
            started: seconds.is_some() && !self.grab.by_fingers,
            seconds: seconds.unwrap_or(0.0),
            stopped: seconds.is_none(),
            down: seconds.is_some(),
        };
        self.grab.by_fingers = drag.down;
        self.scrub(drag, state, out);
    }

    /// A frame of a scrub: its commands, and the log's gesture lines.
    fn scrub(&mut self, drag: super::scrub::Drag, state: &DeckState, out: &mut Vec<Command>) {
        let was = self.grab.scrubbing;
        let (held, commands) = super::scrub::step(was, state.loaded, drag);
        self.grab.scrubbing = held;
        if held != was {
            let what = if held { "starts" } else { "ends" };
            crate::deck_watch::gesture(self.index, "big waveform", what, state.position_s);
        }
        out.extend(commands.into_iter().map(|c| self.deck(c)));
    }

    /// Ends a scrub whose waveform was not drawn while the pointer's button
    /// went up (it then never hears the drag end): the deck is let go.
    pub(super) fn end_lost_scrub(
        &mut self,
        ctx: &egui::Context,
        state: &DeckState,
        out: &mut Vec<Command>,
    ) {
        if !self.grab.scrubbing {
            return;
        }
        let drag = super::scrub::Drag {
            down: self.grab.by_fingers || ctx.input(|i| i.pointer.primary_down()),
            ..super::scrub::Drag::default()
        };
        self.scrub(drag, state, out);
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn overview_row(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        micro: bool,
        out: &mut Vec<Command>,
    ) {
        let mut overview_texture = self.overview_texture.take();
        let t = theme::get(ui.ctx());
        // The overviews' own mode; until the track's spectrogram is
        // there, a spectrogram mode draws as Spectrum does.
        let wanted = waveform::WaveStyle::overview(ui.ctx());
        let style = wanted.without_spectrogram();
        let mut seek = None;
        let mut save = false;
        let marks = cue_look::without_sections(cue_look::marks(self.cues(), &state.hotcues));
        let starts = self.section_starts();
        let mut menu = None;
        let peaks = self
            .loaded
            .as_ref()
            .filter(|_| state.loaded)
            .map(|l| &l.peaks);
        // A Micro deck's strip and play button take the height its row
        // leaves under the header.
        let tall = if micro {
            ui.available_height().max(OVERVIEW)
        } else if self.perform != Perform::Off {
            self.perform_overview(self.perform == Perform::Full)
        } else if self.small_header() {
            OVERVIEW
        } else {
            OVERVIEW + super::heights::OVERVIEW_MORE
        };
        let mut drawn = (None, None);
        let mut dvs_events: Vec<DeckEvent> = Vec::new();
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().button_padding.x = 3.0;
            if micro {
                let icon = if state.playing {
                    toolkit::Icon::Pause
                } else {
                    toolkit::Icon::Play
                };
                let play = toolkit::Button::icon(icon)
                    .lit(state.playing)
                    .color(palette().play)
                    .size(vec2(44.0, tall));
                let play = ui.add(play);
                drawn.0 = Some(play.rect);
                let deck = self.index;
                crate::learn_mode::tag(ui, play.rect, fades_control::Action::PlayPause { deck });
                if play.clicked() {
                    out.push(self.deck(DeckCommand::TogglePlay));
                }
            } else {
                if self.phone_main && self.perform != Perform::Off {
                    // A phone's main screen has no transport row: PLAY
                    // leads the strip, as tall as the strip.
                    if self.dvs.is_some() {
                        // A DVS deck is played by its record: DVS and the
                        // mode (ABS/REL/INT) stand in PLAY's place, one over
                        // the other.
                        let half = vec2(PHONE_PLAY_WIDTH, (tall - 4.0) / 2.0);
                        let mode = self
                            .dvs
                            .as_deref()
                            .map_or_else(Default::default, |d| d.deck.mode);
                        let both = ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            dvs_events.extend(self.dvs_button_event(ui, half));
                            dvs_events.extend(self.timecode_mode_event(
                                ui,
                                (self.timecode, mode),
                                Some((half, 13.0)),
                            ));
                        });
                        drawn.0 = Some(both.response.rect);
                    } else {
                        let play = self.play_button(ui, state, vec2(PHONE_PLAY_WIDTH, tall), out);
                        drawn.0 = Some(play.rect);
                    }
                }
                if ui
                    .add(toolkit::Button::icon(toolkit::Icon::ToStart).size(vec2(26.0, tall)))
                    .on_hover_text(crate::i18n::tr("Back to the start"))
                    .clicked()
                {
                    out.push(self.deck(DeckCommand::Seek { seconds: 0.0 }));
                }
            }
            let key_width = if micro { 0.0 } else { KEY_CONTROL };
            let strip = (ui.available_width() - key_width - 4.0).max(40.0);
            let (whole_rect, response) =
                ui.allocate_exact_size(vec2(strip, tall), Sense::click_and_drag());
            if micro {
                drawn.1 = Some(whole_rect);
            }
            ui.painter_at(whole_rect)
                .rect_filled(whole_rect, 0.0, t.well);
            // The sections' strip takes the foot of the row; the waveform
            // the rest.
            let with_strip = !starts.is_empty() && state.duration_s > 0.0;
            let (rect, under) = waveform::sections::split(whole_rect, with_strip);
            if let Some(under) = under {
                let whole = (0.0, state.duration_s);
                Self::section_strip(
                    &ui.painter_at(under),
                    (under, whole),
                    state.duration_s,
                    &starts,
                );
            }
            let painter = ui.painter_at(rect);
            if let Some(peaks) = peaks.filter(|_| state.duration_s > 0.0) {
                let whole = (0.0, state.duration_s);
                let spectrogram =
                    self.spectro_sources(ui.ctx(), wanted.mode)
                        .is_some_and(|sources| {
                            let shown = (whole, state.position_s);
                            let id = self.spectro_id("overview");
                            waveform::spectro::paint(&painter, rect, sources, shown, &wanted, id)
                        });
                if !spectrogram && style.mode == waveform::WaveMode::Spectrum {
                    let key = OverviewKey {
                        generation: state.generation,
                        width: rect.width().round() as u32,
                        colors: style.colors,
                    };
                    let texture = match &overview_texture {
                        Some((texture, k)) if *k == key => texture.clone(),
                        _ => {
                            let image = waveform::density_image(ui, rect, peaks, whole, &style);
                            let texture = ui.ctx().load_texture(
                                "overview",
                                image,
                                egui::TextureOptions::LINEAR,
                            );
                            overview_texture = Some((texture.clone(), key));
                            texture
                        }
                    };
                    waveform::paint_texture(&painter, rect, &texture);
                    waveform::dim_played(&painter, rect, whole, state.position_s);
                } else if !spectrogram {
                    self.paint_wave(&painter, rect, (peaks, whole), state.position_s, &style);
                }
                if let Some(since) = self.end_warning_since
                    && crate::track_end::overlay_on(since.elapsed().as_secs_f64())
                {
                    let x = waveform::x_of(rect, whole, state.position_s)
                        .clamp(rect.left(), rect.right());
                    painter.rect_filled(
                        Rect::from_min_max(rect.min, egui::pos2(x, rect.bottom())),
                        0.0,
                        t.danger.gamma_multiply(0.35),
                    );
                }
                // Over the waveform, which would hide it.
                if let (Some(start), Some(end)) = (state.loop_start_s, state.loop_end_s) {
                    waveform::loop_region(&painter, rect, whole, (start, end), state.loop_active);
                }
                self.mix_marks(&painter, rect, whole);
                if let Some(start) = waveform::pending_loop_in(state.loop_start_s, state.loop_end_s)
                {
                    waveform::loop_in(&painter, rect, whole, start);
                }
                self.paint_tempo_jumps(&painter, (rect, whole), state);
                Self::cue_marker(&painter, rect, whole, state, &t);
                let place = ((rect, waveform::Edge::Top), whole);
                menu = self.cue_marks(ui, place, (&marks, false), out);
                slip_marker(&painter, rect, whole, state, 1.0, &t);
                waveform::marker(
                    &painter,
                    rect,
                    waveform::x_of(rect, whole, state.position_s),
                    t.danger,
                    1.5,
                );
                // A drag seeks where the pointer goes, and only when it
                // moves: held still, the deck plays on from there instead
                // of going back to the same place every frame.
                let moved = response.drag_started()
                    || (response.dragged() && response.drag_delta().x != 0.0);
                for (now, what) in [
                    (response.drag_started(), "starts"),
                    (response.drag_stopped(), "ends"),
                ] {
                    if now {
                        crate::deck_watch::gesture(self.index, "overview", what, state.position_s);
                    }
                }
                if let Some(pos) = response
                    .interact_pointer_pos()
                    .filter(|_| response.clicked() || moved)
                {
                    seek = Some(waveform::time_at(rect, whole, pos));
                }
                if let Some(handle) = self.loop_handle(
                    ui,
                    (rect, whole),
                    state,
                    ("overview loop", self.index),
                    &mut save,
                ) && handle.clicked()
                    && let Some(pos) = handle.interact_pointer_pos()
                {
                    seek = Some(waveform::time_at(rect, whole, pos));
                }
            }
            if !micro {
                self.key_control(ui, state, (key_width, tall), out);
            }
            Some(response)
        });
        self.events.append(&mut dvs_events);
        if micro || drawn.0.is_some() {
            self.micro_drawn = drawn;
        }
        if let Some(strip) = row.inner {
            self.layout_popup(&strip, Area::Overview);
        }
        self.overview_texture = overview_texture;
        self.pending.save_loop |= save;
        if let Some(id) = menu {
            self.open_cue_menu(ui.ctx(), id);
        }
        if let Some(seconds) = seek {
            out.push(self.deck(DeckCommand::Seek { seconds }));
        }
    }

    /// The active loop's handle on the waveform, while the loop has
    /// somewhere to go.
    fn loop_handle(
        &self,
        ui: &Ui,
        (rect, window): (Rect, (f64, f64)),
        state: &DeckState,
        (name, deck): (&str, usize),
        save: &mut bool,
    ) -> Option<egui::Response> {
        let goes = self.features.deck_loop();
        let hint = goes.hint()?;
        let (Some(start), Some(end)) = (state.loop_start_s, state.loop_end_s) else {
            return None;
        };
        let span = waveform::loop_span(rect, window, (start, end)).filter(|_| state.loop_active)?;
        let handle = ui
            .interact(
                span,
                ui.scope_id().with((name, deck)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text(crate::i18n::tr(hint));
        Self::loop_drag_source(&handle, deck, goes, save);
        Some(handle)
    }

    pub(super) fn loop_drag_source(
        response: &egui::Response,
        deck: usize,
        goes: crate::features::DeckLoop,
        save: &mut bool,
    ) {
        if goes.hint().is_some() {
            response.dnd_set_drag_payload(crate::sample_view::LoopDrag::Deck(deck));
        }
        if !goes.to_loops {
            return;
        }
        response.styled_menu(|ui| {
            if ui.button(crate::i18n::tr("Save as Loop")).clicked() {
                *save = true;
                ui.close();
            }
        });
    }

    /// The key with its arrows, `width` wide and as `tall` as the strip.
    fn key_control(
        &self,
        ui: &mut Ui,
        state: &DeckState,
        (width, tall): (f32, f32),
        out: &mut Vec<Command>,
    ) {
        let t = theme::get(ui.ctx());
        let text = self
            .loaded
            .as_ref()
            .filter(|_| state.loaded)
            .and_then(|l| l.key_text.as_deref());
        let label = key_label(text, self.key_notation, state.keylock, state.key_adjust);
        let colour =
            resulting_key(text, state.keylock, state.key_adjust).map(crate::key_view::key_colour);
        ui.spacing_mut().item_spacing.x = 0.0;
        let arrow = |ui: &mut Ui, label: &str, hint: &str| {
            ui.add_sized(vec2(KEY_ARROW, tall), Button::new(label).corner_radius(0.0))
                .on_hover_text(crate::i18n::tr(hint))
                .clicked()
        };
        if arrow(ui, "‹", "Key a semitone down (heard with keylock)") {
            let to = crate::key_shift::semitone_step(state.key_adjust, false);
            out.push(self.deck(DeckCommand::SetKeyAdjust(to)));
        }
        let (rect, response) =
            ui.allocate_exact_size(vec2(width - 2.0 * KEY_ARROW, tall), Sense::click());
        let painter = ui.painter_at(rect);
        let (fill, ink) = match (state.keylock, colour) {
            (true, Some(c)) => (c.gamma_multiply(0.3), c),
            (true, None) => (t.accent.gamma_multiply(0.3), t.accent),
            (false, _) => (t.well, t.well_dim),
        };
        // The key's colour on its own wash: whichever reads.
        let ink = crate::toolkit::ink::readable_on(ink, crate::toolkit::ink::over(fill, t.base));
        painter.rect_filled(rect, 0.0, fill);
        if response.hovered() {
            painter.rect_stroke(
                rect.shrink(0.5),
                0.0,
                egui::Stroke::new(1.0, ink),
                egui::StrokeKind::Inside,
            );
        }
        match label.as_deref().map(super::header::key_lines) {
            // The key, and the transpose on a second line under it.
            Some((key, Some(steps))) => {
                let middle = rect.center();
                painter.text(
                    middle - vec2(0.0, 1.0),
                    egui::Align2::CENTER_BOTTOM,
                    key,
                    egui::FontId::monospace(13.0),
                    ink,
                );
                painter.text(
                    middle + vec2(0.0, 1.0),
                    egui::Align2::CENTER_TOP,
                    steps,
                    egui::FontId::monospace(10.5),
                    ink,
                );
            }
            Some((key, None)) => {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    key,
                    egui::FontId::monospace(13.0),
                    ink,
                );
            }
            None => padlock(&painter, rect.center(), state.keylock, ink),
        }
        let deck = self.index;
        crate::learn_mode::tag(ui, response.rect, fades_control::Action::Keylock { deck });
        if response
            .on_hover_text(crate::i18n::tr(if state.keylock {
                "Keylock on: the key stays as the tempo changes. Click to turn it off"
            } else {
                "Keylock off: the key follows the tempo. Click to turn it on"
            }))
            .clicked()
        {
            out.push(self.deck(DeckCommand::SetKeylock(!state.keylock)));
        }
        if arrow(ui, "›", "Key a semitone up (heard with keylock)") {
            let to = crate::key_shift::semitone_step(state.key_adjust, true);
            out.push(self.deck(DeckCommand::SetKeyAdjust(to)));
        }
    }

    /// Ctrl + wheel (or a trackpad's pinch) over a zoomed view in `rect`
    /// zooms that kind on every deck, as its − / + do. Two fingers on it
    /// zoom it or move the track (`two_fingers`), by the `window` it shows.
    pub(super) fn wheel_zoom(
        &mut self,
        ui: &Ui,
        (rect, window): (Rect, (f64, f64)),
        kind: ZoomKind,
    ) {
        crate::two_fingers::offer(ui, self.index, kind, (rect, window));
        if !ui.rect_contains_pointer(rect) {
            return;
        }
        let zoom = ui.input_mut(|i| {
            let zoom = crate::wheel::zoom(&i.events)?;
            i.smooth_scroll_delta = egui::Vec2::ZERO; // scrolls nothing behind
            Some(zoom)
        });
        if let Some(zoom) = zoom {
            self.zoom(kind, f64::from(zoom).recip());
        }
    }

    /// − and + in the top right corner of a zoomed view. A click zooms
    /// that kind on every deck (the app applies it).
    ///
    /// Above the decks the strips share one zoom: only the first deck's
    /// strip carries the pair.
    pub(crate) fn zoom_buttons(&mut self, ui: &mut Ui, rect: Rect, kind: ZoomKind) {
        if kind == ZoomKind::Strip && self.index != 0 {
            return;
        }
        let hints = match kind {
            ZoomKind::Deck => [
                "Zoom out, on every deck (Ctrl + wheel)",
                "Zoom in, on every deck (Ctrl + wheel)",
            ],
            ZoomKind::Strip => [
                "Zoom out, on every waveform strip (Ctrl + wheel)",
                "Zoom in, on every waveform strip (Ctrl + wheel)",
            ],
        };
        let id = ("zoom", self.index, kind == ZoomKind::Strip);
        if let Some(clicked) = Self::step_buttons(ui, rect, id, hints) {
            let factor = if clicked == 0 {
                ZOOM_STEP
            } else {
                1.0 / ZOOM_STEP
            };
            self.zoom(kind, factor);
        }
    }

    /// A − and a + in `rect`'s top right corner, with their `hints`: which
    /// one was clicked (0 the −, 1 the +).
    fn step_buttons(
        ui: &mut Ui,
        rect: Rect,
        id: impl std::hash::Hash + std::fmt::Debug + Copy,
        hints: [&'static str; 2],
    ) -> Option<usize> {
        let t = theme::get(ui.ctx());
        let size = vec2(20.0, (rect.height() - 4.0).min(18.0));
        let top = ((rect.height() - size.y) / 2.0).min(4.0);
        let mut clicked = None;
        for (i, (label, hint)) in ["−", "+"].into_iter().zip(hints).enumerate() {
            let min = rect.right_top() + vec2(-(2.0 - i as f32) * (size.x + 2.0) - 2.0, top);
            let area = Rect::from_min_size(min, size);
            let id = ui.scope_id().with((id, i));
            let response = ui
                .interact(area, id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::i18n::tr(hint));
            let (fill, ink) = if response.is_pointer_button_down_on() {
                (t.invert.gamma_multiply(0.8), t.invert_fg)
            } else if response.hovered() {
                (t.invert, t.invert_fg)
            } else {
                (t.well.gamma_multiply(0.9), t.well_dim)
            };
            ui.painter().rect_filled(area, 0.0, fill);
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(13.0),
                ink,
            );
            if response.clicked() {
                clicked = Some(i);
            }
        }
        clicked
    }

    /// The deck's cue point (CUE).
    fn cue_marker(
        painter: &egui::Painter,
        rect: Rect,
        window: (f64, f64),
        state: &DeckState,
        t: &theme::Theme,
    ) {
        // Only a track has a cue point.
        if !state.loaded {
            return;
        }
        let cue_x = waveform::x_of(rect, window, state.cue_s);
        waveform::marker(painter, rect, cue_x, t.cue, 2.0);
    }

    /// The hotcues and memory cues on a waveform, each in its type's colour
    /// and shape, with their names after them when `names` and there is
    /// room, the tags along `edge`. A click on a tag goes there; a
    /// right-click asks for the cue's menu: the cue it returns.
    fn cue_marks(
        &self,
        ui: &Ui,
        ((rect, edge), window): ((Rect, waveform::Edge), (f64, f64)),
        (marks, names): (&[cue_look::Mark], bool),
        out: &mut Vec<Command>,
    ) -> Option<u32> {
        let painter = ui.painter_at(rect);
        let xs: Vec<f32> = marks
            .iter()
            .map(|m| waveform::x_of(rect, window, m.start_s))
            .collect();
        let rooms = cue_look::name_rooms(
            &xs,
            rect.right(),
            (waveform::TAG + waveform::NAME_GAP, waveform::NAME_GAP),
        );
        let mut seek = None;
        let mut menu = None;
        for (n, mark) in marks.iter().enumerate() {
            let colour = cue_look::colour(mark.kind, &mark.name);
            let at = waveform::CueAt {
                start_s: mark.start_s,
                len_s: mark.len_s,
                kind: mark.kind,
                pad: mark.pad,
                edge,
            };
            let Some(tag) = waveform::cue_point(&painter, rect, window, at, colour) else {
                continue;
            };
            // A section start's name is on its section's tag already.
            if names && !mark.name.trim().is_empty() && mark.kind != fades_engine::CueKind::Section
            {
                let name = cue_look::shown_name(&mark.name);
                waveform::cue_name(&painter, (tag, edge), &name, rooms[n], colour);
            }
            let Some(id) = mark.id else {
                continue;
            };
            let hint = format!(
                "{} · {}",
                cue_look::label(&mark.name, mark.kind),
                cue_look::type_name(mark.kind)
            );
            let sense_id = ui.scope_id().with(("cue mark", self.index, names, id));
            let response = ui
                .interact(tag.expand(2.0), sense_id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(hint);
            if response.clicked() {
                seek = Some(mark.start_s);
            }
            if response.secondary_clicked() {
                menu = Some(id);
            }
        }
        if let Some(seconds) = seek {
            out.push(self.deck(DeckCommand::Seek { seconds }));
        }
        menu
    }
}

/// What a zoomed waveform of that kind senses: the strips above the decks
/// are dragged to move the track, the close-up in the deck is clicked.
/// Every big waveform is clicked (a seek) and dragged (a scrub).
pub(super) fn zoom_sense() -> Sense {
    Sense::click_and_drag()
}

fn slip_marker(
    painter: &egui::Painter,
    rect: Rect,
    window: (f64, f64),
    state: &DeckState,
    width: f32,
    t: &theme::Theme,
) {
    let Some(at) = state.slip_position_s else {
        return;
    };
    let x = waveform::x_of(rect, window, at);
    waveform::marker(
        painter,
        rect,
        x,
        egui::Color32::from_black_alpha(160),
        width + 2.0,
    );
    waveform::marker(painter, rect, x, t.accent, width);
}

const KEY_CONTROL: f32 = 72.0;
/// The PLAY button on a phone's main screen (its height is the strip's).
const PHONE_PLAY_WIDTH: f32 = 56.0;
const KEY_ARROW: f32 = 18.0;

fn padlock(painter: &egui::Painter, center: egui::Pos2, locked: bool, colour: egui::Color32) {
    let body = Rect::from_center_size(center + vec2(0.0, 3.0), vec2(12.0, 9.0));
    painter.rect_filled(body, 1.5, colour);
    let stroke = egui::Stroke::new(1.6, colour);
    let (left, right) = (body.left() + 3.0, body.right() - 3.0);
    let top = body.top() - 6.0;
    let right_end = if locked { body.top() } else { body.top() - 3.0 };
    let arc: Vec<egui::Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
            let r = (right - left) / 2.0;
            egui::pos2(center.x + r * a.cos(), top + r + r * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(arc, stroke));
    let r = (right - left) / 2.0;
    painter.line_segment(
        [egui::pos2(left, top + r), egui::pos2(left, body.top())],
        stroke,
    );
    painter.line_segment(
        [egui::pos2(right, top + r), egui::pos2(right, right_end)],
        stroke,
    );
}

/// A beat line over a waveform, faint so that the waveform reads through
/// the grid: a bar's first beat (`bar`) stands out from the others.
fn grid_line(bar: bool, t: &theme::Theme) -> (egui::Color32, f32) {
    if bar {
        (t.text.gamma_multiply(0.5), 1.5)
    } else {
        (t.text.gamma_multiply(0.2), 1.0)
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;

    #[test]
    fn over_a_waveform_a_bar_line_stands_out_from_its_beats() {
        let t = theme::DARK;
        let (bar, bar_width) = grid_line(true, &t);
        let (beat, beat_width) = grid_line(false, &t);
        assert!(bar.a() > beat.a() * 2, "{bar:?} vs {beat:?}");
        assert!(bar_width > beat_width);
    }
}
