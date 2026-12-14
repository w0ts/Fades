use crate::toolkit::{Space, Type};
use eframe::egui::{self, Align, Button, Layout, Rect, RichText, Sense, Ui, vec2};
use fades_control::Action;
use fades_engine::{Command, DeckCommand, DeckState, SyncCommand, SyncState};
use fades_formats::nml::{KeyNotation, MusicalKey};

use fades_library::CuePoint;

use crate::covers;
use crate::cue_list::CueList;
use crate::deck_informer::{self, Level, Show};
use crate::i18n::tr;
use crate::theme;
use crate::toolkit::{self, Lit};
use crate::widgets;

use super::readouts::Readout;
use super::{Area, COVER, DeckEvent, DeckSize, DeckView, JUMP_BUTTON, Perform, TEMPO_RANGES};

const SMALL_ROW: f32 = 24.0;
/// A compact performance header's sync row: the phase meter, then S and M
/// (no bend arrows); the width of the whole with its gaps.
const COMPACT_BUTTON: f32 = 28.0;
const COMPACT_PHASE: f32 = 90.0;
const COMPACT_CLUSTER: f32 = COMPACT_PHASE + 2.0 * COMPACT_BUTTON + 12.0;

/// Whether the header's cover and names start a drag of the deck's track:
/// a loaded track on a desktop deck (the touch hub's cover only taps).
pub(super) fn drags_track(loaded: bool, touch_hub: bool) -> bool {
    loaded && !touch_hub
}

/// The cover's hover note: what a drag does on a desktop deck, the library
/// on the touch hub. A click on a desktop cover does nothing.
pub(super) fn cover_hint(loaded: bool, touch_hub: bool) -> Option<&'static str> {
    if touch_hub {
        Some("Load a file…")
    } else if loaded {
        Some("Drag the track to a playlist, the editor or another deck")
    } else {
        None
    }
}

fn mono(text: &str, size: f32, color: egui::Color32) -> RichText {
    RichText::new(text).monospace().size(size).color(color)
}

const SYNC_PHASE_TOLERANCE: f32 = 0.008;
/// The phase offset: a solid, muted orange block with a bright edge.
const PHASE_FILL: egui::Color32 = egui::Color32::from_rgb(0x96, 0x55, 0x28);
const PHASE_EDGE: egui::Color32 = egui::Color32::from_rgb(0xE0, 0x7A, 0x2E);

fn phase_meter(ui: &Ui, rect: Rect, phase: f32, t: &theme::Theme) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.well);
    let phase = phase.clamp(-0.5, 0.5);
    let centre = rect.center().x;
    let head = centre + rect.width() * phase;
    let inner = rect.shrink2(vec2(0.0, 3.0));
    if (head - centre).abs() >= 1.0 {
        let bar = Rect::from_x_y_ranges(head.min(centre)..=head.max(centre), inner.y_range());
        painter.rect_filled(bar, 0.0, PHASE_FILL);
        painter.line_segment(
            [
                egui::pos2(head, inner.top()),
                egui::pos2(head, inner.bottom()),
            ],
            egui::Stroke::new(2.0, PHASE_EDGE),
        );
    }
    for (mark, reach) in [(0.25, 6.0), (0.5, 3.0), (0.75, 6.0)] {
        let x = rect.left() + rect.width() * mark;
        painter.line_segment(
            [
                egui::pos2(x, rect.top() + reach),
                egui::pos2(x, rect.bottom() - reach),
            ],
            egui::Stroke::new(1.0, t.well_dim.gamma_multiply(0.6)),
        );
    }
}

/// The phase as a thin line: a hairline track with the centre tick and a bar
/// from the centre to the phase, in the room of the full meter.
fn phase_line(ui: &Ui, rect: Rect, phase: f32, t: &theme::Theme) {
    let painter = ui.painter_at(rect);
    let phase = phase.clamp(-0.5, 0.5);
    let y = rect.center().y;
    let centre = rect.center().x;
    let head = centre + rect.width() * phase;
    painter.line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        egui::Stroke::new(1.0, t.well_dim.gamma_multiply(0.6)),
    );
    painter.line_segment(
        [egui::pos2(centre, y - 4.0), egui::pos2(centre, y + 4.0)],
        egui::Stroke::new(1.0, t.well_dim),
    );
    if (head - centre).abs() >= 1.0 {
        painter.line_segment(
            [egui::pos2(centre, y), egui::pos2(head, y)],
            egui::Stroke::new(3.0, PHASE_EDGE),
        );
    }
}

/// The size of the bars to the next section beside the time left.
const SECTION_AHEAD: f32 = crate::toolkit::Type::BODY;

fn readout(ui: &mut Ui, text: &str, size: f32, color: egui::Color32) {
    ui.add(egui::Label::new(mono(text, size, color)).extend());
}

pub(crate) fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

pub(super) fn show_key(text: &str, notation: KeyNotation) -> String {
    MusicalKey::parse(text).map_or_else(|| text.to_owned(), |k| k.name(notation))
}

pub(crate) fn key_label(
    text: Option<&str>,
    notation: KeyNotation,
    keylock: bool,
    semitones: f32,
) -> Option<String> {
    if !keylock {
        return text.map(|t| show_key(t, notation));
    }
    let steps = semitones.round();
    match text
        .and_then(MusicalKey::parse)
        .and_then(|k| k.shifted(semitones))
    {
        Some(k) if steps != 0.0 => Some(format!("{} {steps:+}", k.name(notation))),
        Some(k) => Some(k.name(notation)),
        None => (semitones.abs() > 0.01).then(|| format!("{semitones:+.2}")),
    }
}

/// A key label as the key box shows it: the key, and the transpose
/// (`+1`) on a line of its own under it.
pub(super) fn key_lines(label: &str) -> (&str, Option<&str>) {
    match label.rsplit_once(' ') {
        Some((key, steps)) if steps.starts_with(['+', '-']) => (key, Some(steps)),
        _ => (label, None),
    }
}

pub(crate) fn resulting_key(
    text: Option<&str>,
    keylock: bool,
    semitones: f32,
) -> Option<MusicalKey> {
    let key = text.and_then(MusicalKey::parse)?;
    if keylock {
        key.shifted(semitones)
    } else {
        Some(key)
    }
}

impl DeckView {
    #[allow(clippy::too_many_lines)]
    pub(super) fn header(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        sync: &SyncState,
        out: &mut Vec<Command>,
    ) {
        let t = theme::get(ui.ctx());
        let color = t.deck(self.index);
        let loaded = self.loaded.as_mut().filter(|_| state.loaded);
        // An empty deck shows nothing: no name, no times, no tempo.
        let empty =
            loaded.is_none() && self.loading.is_none() && !self.live && self.sample_deck.is_none();
        let (title, artist, comment) = match (&self.loading, &loaded) {
            _ if self.live => ("Live Input".to_owned(), String::new(), String::new()),
            _ if self.sample_deck.is_some() => (
                self.sample_deck
                    .as_ref()
                    .map_or_else(String::new, |r| r.set.title.clone()),
                "Sample Set".to_owned(),
                String::new(),
            ),
            (Some(loading), _) if !loading.decoded => (
                format!("Loading {}…", loading.request.title),
                String::new(),
                String::new(),
            ),
            (_, Some(l)) => (l.title.clone(), l.artist.clone(), l.comment.clone()),
            _ => (String::new(), String::new(), String::new()),
        };
        let notation = self.key_notation;
        let key = key_label(
            loaded.as_ref().and_then(|l| l.key_text.as_deref()),
            notation,
            state.keylock,
            state.key_adjust,
        );
        let cover = loaded.and_then(|l| l.cover_handle(ui.ctx()));
        let (third, third_color) = match &self.loading {
            Some(l) if l.decoded => ("Analysing…".to_owned(), t.text_dim),
            _ => (comment, t.text_dim),
        };
        let now = deck_informer::now();
        self.informer.update(now);
        if let Some(wait) = self.informer.next_change(now) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        let (title, title_color, artist, artist_color) = match self.informer.show(now) {
            Show::Notice { notice, bright } => {
                let color = notice_color(&t, notice.level, bright);
                (
                    tr(&notice.short).to_owned(),
                    color,
                    tr(&notice.long).to_owned(),
                    color,
                )
            }
            Show::Track => (title, t.text, artist, t.text_dim),
        };
        let small = self.sample_deck.is_some()
            || match self.perform {
                Perform::Compact => true,
                Perform::Full => false,
                Perform::Off => {
                    !self.touch_hub && matches!(self.size, DeckSize::Micro | DeckSize::Essential)
                }
            };
        let row = if small { SMALL_ROW } else { COVER };
        // The compact performance header (four decks) shows a small cover,
        // the artist on the title's line, and a second readout per column
        // while the width allows.
        let compact = self.perform == Perform::Compact && self.sample_deck.is_none();
        let wide = compact && ui.available_width() > 900.0;
        let most = if !small {
            usize::MAX
        } else if wide {
            2
        } else {
            1
        };
        let extra: usize = if wide {
            [&Readout::TEMPO_COLUMN[..], &Readout::TIME_COLUMN[..]]
                .iter()
                .map(|c| self.parts.readouts.column(c, most).len().saturating_sub(1))
                .sum()
        } else {
            0
        };
        let side = if small { SMALL_ROW } else { COVER };
        ui.horizontal_top(|ui| {
            if !small || compact {
                // A loaded track's cover drags: into a playlist, the Track
                // Editor or another deck. On the touch hub a finger's small
                // slide must not turn the tap into a drag: the cover only
                // opens the library there.
                let sense = if drags_track(self.loaded.is_some(), self.touch_hub) {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                };
                let (rect, response) = ui.allocate_exact_size(vec2(side, side), sense);
                if drags_track(self.loaded.is_some(), self.touch_hub) {
                    response.dnd_set_drag_payload(self.deck_drag());
                }
                covers::paint(
                    ui.painter(),
                    rect,
                    cover.as_ref().map(egui::TextureHandle::id),
                    color,
                );
                widgets::hover_outline(ui, &response);
                let response = match cover_hint(self.loaded.is_some(), self.touch_hub) {
                    Some(hint) => response.on_hover_text(tr(hint)),
                    None => response,
                };
                self.layout_popup(&response, Area::Header);
                if self.touch_hub && response.clicked() {
                    self.events.push(DeckEvent::OpenLibrary(self.index));
                }
            }
            // The compact deck carries its sync row on the header's line.
            let cluster = if compact { COMPACT_CLUSTER } else { 0.0 };
            let right = 250.0 + 92.0 * extra as f32 + cluster;
            let text_width = (ui.available_width() - right).max(60.0);
            let names = ui.allocate_ui_with_layout(
                vec2(text_width, row),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    // The names are a handle for the track: selectable
                    // text would take the drag (and the right-click) itself.
                    ui.style_mut().interaction.selectable_labels = false;
                    let line =
                        |ui: &mut Ui, text: &str, size: f32, color: egui::Color32, strong: bool| {
                            let mut rich = RichText::new(text).size(size).color(color);
                            if strong {
                                rich = rich.strong();
                            }
                            ui.add(egui::Label::new(rich).truncate());
                        };
                    if compact && !artist.is_empty() {
                        let mut job = egui::text::LayoutJob::default();
                        let font = egui::FontId::proportional(Type::TITLE);
                        job.append(
                            &title,
                            0.0,
                            egui::TextFormat::simple(font.clone(), title_color),
                        );
                        let dim = egui::TextFormat::simple(font, artist_color);
                        job.append(&format!("  {artist}"), 0.0, dim);
                        ui.add(egui::Label::new(job).truncate());
                    } else {
                        line(ui, &title, 17.0, title_color, true);
                    }
                    if !small {
                        line(ui, &artist, 13.5, artist_color, false);
                        line(ui, &third, 12.5, third_color, false);
                    }
                },
            );
            let drags = drags_track(self.loaded.is_some(), self.touch_hub);
            if drags || self.track_id().is_some() {
                let names = names.response.interact(Sense::click_and_drag());
                if drags {
                    names.dnd_set_drag_payload(self.deck_drag());
                }
                if let Some(track) = self.track_id() {
                    // The track's own action, then the deck's panel: no submenu.
                    self.layout_popup_with(&names, Area::Header, |this, ui| {
                        if ui.button(tr("Show in browser")).clicked() {
                            this.events.push(DeckEvent::ShowInBrowser(track));
                            ui.close();
                        }
                        ui.separator();
                    });
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let letter = ui
                    .add(
                        egui::Label::new(
                            RichText::new(self.letter().to_string())
                                .size(match (small, compact) {
                                    (_, true) => 19.0,
                                    (true, _) => 24.0,
                                    (false, _) => 40.0,
                                })
                                .strong()
                                .color(t.deck_ink(self.index)),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if self.touch_hub {
                        tr("Open this deck's full screen")
                    } else {
                        tr("Deck size: click for the next one")
                    });
                if letter.clicked() {
                    if self.touch_hub {
                        self.events.push(DeckEvent::OpenDeck(self.index));
                    } else {
                        self.set_size(self.size().next());
                    }
                }
                self.layout_popup(&letter, Area::Header);
                let (rect, mark) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::click());
                let fill = if self.focused { t.accent } else { t.border };
                ui.painter().rect_filled(rect, 2.0, fill);
                if mark
                    .on_hover_text(tr("Deck focus: click to focus this deck"))
                    .clicked()
                {
                    self.events
                        .push(DeckEvent::Action(fades_control::Action::DeckFocus {
                            deck: self.index,
                        }));
                }
                ui.add_space(Space::S);
                // The readouts the layout shows, the first of each column
                // large; the small sizes have room for that one alone. A
                // column with more switched on than its lines hold goes on
                // in a further column beside it, so none is dropped.
                let readouts = self.parts.readouts;
                for (gap, width, column) in [
                    (0.0, 88.0, &Readout::TEMPO_COLUMN[..]),
                    (8.0, 84.0, &Readout::TIME_COLUMN[..]),
                ]
                .into_iter()
                .filter(|_| !empty)
                {
                    let lines = if small { 1 } else { 3 };
                    let shown = readouts.column(column, most);
                    for (n, part) in shown.chunks(lines).enumerate() {
                        ui.add_space(gap);
                        ui.allocate_ui_with_layout(
                            vec2(width, row),
                            Layout::top_down(Align::Max),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                // A right-click on a readout opens the header's menu.
                                ui.style_mut().interaction.selectable_labels = false;
                                for (i, &readout) in part.iter().enumerate() {
                                    self.readout_line(
                                        ui,
                                        (readout, i == 0 && n == 0),
                                        state,
                                        key.as_deref(),
                                        out,
                                    );
                                }
                            },
                        );
                    }
                }
                if compact {
                    ui.allocate_ui_with_layout(
                        vec2(COMPACT_CLUSTER, row),
                        Layout::left_to_right(Align::Center),
                        |ui| self.control_row(ui, state, sync, (out, true)),
                    );
                }
            });
        });
    }

    /// What a drag from the header carries.
    fn deck_drag(&self) -> crate::sample_view::DeckDrag {
        crate::sample_view::DeckDrag(self.index, self.track_label().to_owned())
    }

    /// The tempo the header shows: the deck's own, except on a DVS deck,
    /// where the record's wobble is smoothed so the number can be read.
    fn shown_tempo(&mut self, ui: &Ui, state: &DeckState) -> f64 {
        let smooth = self.dvs.is_some();
        smoothed(ui, &mut self.shown_tempo, state.tempo, smooth)
    }

    /// Whether the deck's record sets its tempo: a DVS deck whose decoder
    /// runs, not in internal mode.
    fn record_drives(&self) -> bool {
        self.timecode
            .is_some_and(|t| t.state.is_some() && t.mode != crate::timecode::Mode::Internal)
    }

    /// One readout of the header: `big` for the first of its column.
    fn readout_line(
        &mut self,
        ui: &mut Ui,
        (which, big): (Readout, bool),
        state: &DeckState,
        key: Option<&str>,
        out: &mut Vec<Command>,
    ) {
        let t = theme::get(ui.ctx());
        let (size, color) = if big {
            (19.0, t.text)
        } else {
            (13.5, t.text_dim)
        };
        match which {
            Readout::Tempo => {
                let shown = self.shown_tempo(ui, state);
                let bpm = state.effective_bpm().map(|b| {
                    if state.tempo > 0.0 {
                        b * shown / state.tempo
                    } else {
                        b
                    }
                });
                readout(
                    ui,
                    &bpm.map_or("—".into(), |b| format!("{b:.2}")),
                    size,
                    color,
                );
            }
            Readout::Pitch => {
                let shown = self.shown_tempo(ui, state);
                let pitch = format!("{:+.1}%", (shown - 1.0) * 100.0);
                readout(ui, &pitch, size, color);
            }
            Readout::TrackBpm => {
                // The track's own tempo where the playhead is.
                let original = self.grid(state).map(|g| g.local_bpm(state.position_s));
                readout(
                    ui,
                    &original.map_or("—".into(), |b| format!("{b:.2}")),
                    size,
                    color,
                );
            }
            Readout::TimeLeft => {
                let remaining = (state.duration_s - state.position_s).max(0.0);
                let warn = crate::track_end::warning(state, self.end_warning_s);
                let color = if warn { t.danger } else { color };
                let time = format!("-{}", clock(remaining));
                match self.section_ahead(ui, state) {
                    // The bars to the next section stand left of the time,
                    // on its line.
                    Some((ahead, ink)) => {
                        let line = ui.fonts_mut(|f| f.row_height(&egui::FontId::monospace(size)));
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), line),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                readout(ui, &time, size, color);
                                ui.add(egui::Label::new(mono(&ahead, SECTION_AHEAD, ink)).extend())
                                    .on_hover_text(tr("Bars to the next section"));
                            },
                        );
                    }
                    None => readout(ui, &time, size, color),
                }
            }
            Readout::TimeElapsed => readout(ui, &clock(state.position_s.max(0.0)), size, color),
            Readout::BeatsToEnd => {
                let end = crate::next_cue::distance(
                    [state.duration_s],
                    state.position_s,
                    self.grid(state),
                    state.tempo,
                );
                ui.add(
                    egui::Label::new(mono(&crate::next_cue::end_text(end), size, color)).extend(),
                )
                .on_hover_text(tr("Beats to the end of the track"));
            }
            Readout::NextCue => self.next_cue_line(ui, state, (size, &t)),
            Readout::Key => self.key_readout(ui, (key, size), state, out),
        }
    }

    /// The key; a click switches keylock.
    fn key_readout(
        &mut self,
        ui: &mut Ui,
        (key, size): (Option<&str>, f32),
        state: &DeckState,
        out: &mut Vec<Command>,
    ) {
        let t = theme::get(ui.ctx());
        let key_color = if state.keylock {
            crate::toolkit::ink::Ink::Accent.color()
        } else {
            t.text_dim
        };
        let response = ui
            .add(
                egui::Label::new(mono(key.unwrap_or("—"), size, key_color))
                    .extend()
                    .sense(Sense::click()),
            )
            .on_hover_text(if state.keylock {
                "Keylock on (click to turn off)"
            } else {
                "Click: keylock"
            });
        crate::learn_mode::tag(ui, response.rect, Action::Keylock { deck: self.index });
        if response.clicked() && state.loaded {
            out.push(self.deck(DeckCommand::SetKeylock(!state.keylock)));
        }
        self.layout_popup(&response, Area::Header);
    }

    /// Bars and time to the next cue, or the track's length when no cue
    /// is ahead.
    fn next_cue_line(&self, ui: &mut Ui, state: &DeckState, (size, t): (f32, &theme::Theme)) {
        let cues = self.cues().into_iter().flat_map(CueList::cues);
        let ahead = cues
            .filter(|c| c.kind != CuePoint::GRID && c.kind != CuePoint::NO_SECTION)
            .map(|c| c.start_s);
        match crate::next_cue::distance(ahead, state.position_s, self.grid(state), state.tempo) {
            Some(d) => {
                ui.add(egui::Label::new(mono(&crate::next_cue::text(d), size, t.cue)).extend())
                    .on_hover_text(crate::i18n::tr("Bars and time to the next cue"));
            }
            None => readout(ui, &clock(state.duration_s), size, t.text_dim),
        }
    }

    /// On a deck a record drives: the mode button (lit in the deck's
    /// colour while the record controls the deck), the lock dot and the
    /// END mark near the label.
    /// The deck's ABS/REL/INT button, `size` in the transport row (a DVS
    /// deck) or the sync row's own size; `mode` when the decoder has not
    /// reported yet.
    pub(super) fn timecode_mode_button(
        &mut self,
        ui: &mut Ui,
        shown: (
            Option<crate::timecode::HeaderTimecode>,
            crate::timecode::Mode,
        ),
        size: Option<(egui::Vec2, f32)>,
    ) {
        let event = self.timecode_mode_event(ui, shown, size);
        self.events.extend(event);
    }

    /// `timecode_mode_button`, handing the click back instead of queueing it.
    pub(super) fn timecode_mode_event(
        &self,
        ui: &mut Ui,
        (timecode, mode): (
            Option<crate::timecode::HeaderTimecode>,
            crate::timecode::Mode,
        ),
        size: Option<(egui::Vec2, f32)>,
    ) -> Option<DeckEvent> {
        let t = theme::get(ui.ctx());
        let state = timecode.and_then(|c| c.state);
        let chosen = timecode.map_or(mode, |c| c.mode);
        // The mode in effect (only the User changes it).
        let shown = state.map_or(chosen, |s| crate::timecode::Mode::of_engine(s.mode));
        let controls = shown != crate::timecode::Mode::Internal;
        let mut button = toolkit::Button::new(shown.short())
            .lit(controls)
            .color(t.deck(self.index));
        if let Some((size, text)) = size {
            button = button.size(size).text_size(text);
        }
        let button = ui.add(button).on_hover_text(tr(
            "DVS mode (timecode): ABS follows the needle's place, REL its speed only, \
             INT lets the deck play on its own (click: next mode)",
        ));
        let deck = self.index;
        crate::learn_mode::tag(ui, button.rect, Action::TimecodeMode { deck });
        button
            .clicked()
            .then_some(DeckEvent::Action(Action::TimecodeMode { deck }))
    }

    /// What the decoder reads: the lock dot, and END near the label.
    fn timecode_status(
        &self,
        ui: &mut Ui,
        timecode: crate::timecode::HeaderTimecode,
        t: &theme::Theme,
    ) {
        use fades_engine::timecode::Signal;
        let state = timecode.state;
        let signal = state.map_or(Signal::None, |s| s.signal);
        let (color, text) = match signal {
            Signal::Ok => (t.deck(self.index), "Record read"),
            Signal::Weak => (t.deck(self.index).gamma_multiply(0.4), "Speed only"),
            Signal::None => (t.text_dim.gamma_multiply(0.3), "No signal"),
        };
        let (rect, response) = ui.allocate_exact_size(vec2(10.0, 22.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, color);
        response.on_hover_text(tr(text));
        if state.is_some_and(|s| s.past_safe) {
            ui.label(mono("END", 11.0, t.danger))
                .on_hover_text(tr("The needle is near the label"));
        }
    }

    /// The sync row: SYNC, MASTER, the phase meter and the bend arrows; in
    /// the `compact` form (a four-deck performance header) S and M buttons
    /// and a short meter.
    pub(super) fn control_row(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        sync: &SyncState,
        (out, compact): (&mut Vec<Command>, bool),
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.timecode_controls(ui);
            if compact {
                // The meter first, S and M where the bend arrows would be.
                self.phase_strip(ui, (state, sync), (COMPACT_PHASE, true), out);
                self.sync_buttons(ui, sync, true, out);
            } else {
                self.sync_buttons(ui, sync, false, out);
                let width = (ui.available_width() - 2.0 * (JUMP_BUTTON + 4.0)).max(40.0);
                self.phase_strip(ui, (state, sync), (width, false), out);
                self.bend_buttons(ui, JUMP_BUTTON);
            }
        });
    }

    /// A DVS deck has its DVS and mode buttons in the transport row, where
    /// PLAY and CUE are; what to do while it cannot read shows in the phase
    /// meter's room.
    fn timecode_controls(&mut self, ui: &mut Ui) {
        let t = theme::get(ui.ctx());
        if self.dvs.is_none()
            && let Some(timecode) = self.timecode
        {
            self.timecode_mode_button(ui, (Some(timecode), timecode.mode), None);
        }
        if let Some(timecode) = self.timecode {
            self.timecode_status(ui, timecode, &t);
        }
    }

    /// SYNC and MASTER (S and M when `compact`).
    fn sync_buttons(
        &mut self,
        ui: &mut Ui,
        sync: &SyncState,
        compact: bool,
        out: &mut Vec<Command>,
    ) {
        let synced = sync.synced[self.index];
        let phase = sync.phase[self.index];
        let lit = match (synced, sync.phase_locked[self.index]) {
            (false, _) => Lit::Off,
            (true, true) if phase.abs() < SYNC_PHASE_TOLERANCE => Lit::On,
            (true, _) => Lit::Half,
        };
        let small = vec2(COMPACT_BUTTON, 22.0);
        let sync_button = if compact {
            ui.add(toolkit::Button::new("S").state(lit).size(small))
        } else {
            ui.add(toolkit::Button::new("SYNC").state(lit))
        };
        let deck = self.index;
        crate::learn_mode::tag(ui, sync_button.rect, Action::Sync { deck });
        if sync_button
            .on_hover_text(tr("Synchronise the tempo and phase to the tempo master"))
            .clicked()
        {
            let on = !synced || lit == Lit::Half;
            out.push(Command::Sync(SyncCommand::SetSync(self.index, on)));
        }
        let is_master = sync.master == Some(self.index);
        let master = if compact {
            ui.add(toolkit::Button::new("M").lit(is_master).size(small))
        } else {
            ui.add(toolkit::Button::new("MASTER").lit(is_master))
        }
        .on_hover_text(tr("Make this deck the tempo master"));
        crate::learn_mode::tag(ui, master.rect, Action::Master { deck });
        if master.clicked() {
            let master = (!is_master).then_some(self.index);
            out.push(Command::Sync(SyncCommand::SetMaster(master)));
        }
    }

    /// The phase meter, `width` wide: dragging it moves the deck's phase.
    fn phase_strip(
        &mut self,
        ui: &mut Ui,
        (state, sync): (&DeckState, &SyncState),
        (width, thin): (f32, bool),
        out: &mut Vec<Command>,
    ) {
        let t = theme::get(ui.ctx());
        let synced = sync.synced[self.index];
        let phase = sync.phase[self.index];
        let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::drag());
        let hint = self.dvs_hint_in(ui, rect);
        if hint.is_none() {
            if thin {
                phase_line(ui, rect, phase, &t);
            } else {
                phase_meter(ui, rect, phase, &t);
            }
        }
        for (now, what) in [
            (response.drag_started(), "starts"),
            (response.drag_stopped(), "ends"),
        ] {
            if now {
                crate::deck_watch::gesture(self.index, "phase meter", what, state.position_s);
            }
        }
        let dragged = response.drag_delta().x;
        if dragged != 0.0
            && let Some(grid) = self.grid(state).filter(|_| state.loaded)
        {
            let beats = f64::from(dragged / rect.width());
            out.push(self.deck(DeckCommand::Seek {
                seconds: state.position_s + grid.span_s(state.position_s, beats),
            }));
            if synced {
                out.push(Command::Sync(SyncCommand::ReleasePhase(self.index)));
            }
        }
        response
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
            .on_hover_text(hint.unwrap_or_else(|| {
                tr("Phase offset to the tempo master; drag to adjust").to_owned()
            }));
    }

    /// The two bend arrows, `width` wide each.
    fn bend_buttons(&mut self, ui: &mut Ui, width: f32) {
        for (n, (label, direction, hint)) in [
            ("◀", -1.0, "Bend back: slows the deck down while held"),
            ("▶", 1.0, "Bend forward: speeds the deck up while held"),
        ]
        .into_iter()
        .enumerate()
        {
            // A performance deck keeps them as low as the sync row.
            let size = vec2(width, 22.0);
            let button = if self.perform == Perform::Off {
                ui.add_sized(size, Button::new(label))
            } else {
                ui.add(toolkit::Button::new(label).size(size))
            }
            .on_hover_text(hint);
            if let Some(down) = self.bend[n].button(&button) {
                self.events.push(DeckEvent::Bend {
                    deck: self.index,
                    direction,
                    down,
                });
            }
        }
    }

    pub(super) fn tempo_fader(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        sync: &SyncState,
        height: f32,
        out: &mut Vec<Command>,
    ) {
        let follower = sync.synced[self.index] && sync.master != Some(self.index);
        let fader_rule =
            super::tempo_smooth::fader_rule(follower, self.record_drives(), self.master_dvs);
        if fader_rule.follows || (state.tempo - 1.0).abs() > f64::from(self.tempo_range) {
            self.tempo_fader = (state.tempo as f32 - 1.0) / self.tempo_range;
        }
        // Display only: the fader's real value (and the deck's tempo) stay
        // the deck's; a wobbling record shows through the readouts' lag.
        let shown_tempo = smoothed(
            ui,
            &mut self.shown_fader_tempo,
            state.tempo,
            fader_rule.smooth,
        );
        let at = if fader_rule.smooth {
            (shown_tempo as f32 - 1.0) / self.tempo_range
        } else {
            self.tempo_fader
        };
        let range_row = 20.0;
        let length = (height - range_row - 4.0).max(40.0);
        let mut shown = (-at).clamp(-1.0, 1.0);
        let range = self.tempo_range;
        let fader = ui
            .add_enabled(
                !fader_rule.follows,
                crate::toolkit::Fader::new(&mut shown, -1.0..=1.0, 0.0, length)
                    .readout(|s| format!("{:+.2}%", -s * range * 100.0)),
            )
            .on_hover_text(tr("Tempo (double-click resets)"));
        crate::learn_mode::tag(ui, fader.rect, Action::Tempo { deck: self.index });
        if fader.changed() {
            self.tempo_fader = -shown;
            out.push(self.deck(DeckCommand::SetTempo(
                1.0 + f64::from(self.tempo_fader * self.tempo_range),
            )));
        }
        if ui
            .add(
                egui::Label::new(
                    RichText::new(format!("±{:.0}", self.tempo_range * 100.0))
                        .size(Type::SMALL)
                        .color(theme::get(ui.ctx()).text_dim),
                )
                .sense(Sense::click()),
            )
            .on_hover_text(tr("Tempo range (click to change)"))
            .clicked()
        {
            let at = usize::from(self.tempo_range_index());
            self.tempo_range = TEMPO_RANGES[(at + 1) % TEMPO_RANGES.len()];
        }
    }
}

/// `target` as shown through the lag kept in `slot` when `smooth` (a new
/// frame is asked for while it settles); `target` itself otherwise.
fn smoothed(ui: &Ui, slot: &mut Option<f64>, target: f64, smooth: bool) -> f64 {
    use super::tempo_smooth::{follow, settling};
    if !smooth {
        *slot = None;
        return target;
    }
    let dt = f64::from(ui.input(|i| i.stable_dt));
    let shown = follow(*slot, target, dt);
    *slot = Some(shown);
    if settling(shown, target) {
        ui.ctx().request_repaint();
    }
    shown
}

fn notice_color(t: &theme::Theme, level: Level, bright: bool) -> egui::Color32 {
    let color = match level {
        Level::Error => t.danger,
        Level::Warning => t.cue,
        Level::Status => t.text,
    };
    if bright {
        color
    } else {
        color.gamma_multiply(0.6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_desktop_deck_drags_its_track() {
        assert!(drags_track(true, false));
        assert!(!drags_track(false, false));
        assert!(!drags_track(true, true));
    }

    #[test]
    fn a_click_on_the_desktop_cover_opens_nothing() {
        assert_eq!(cover_hint(false, false), None);
        assert!(cover_hint(true, false).is_some_and(|h| h.starts_with("Drag")));
        assert_eq!(cover_hint(true, true), Some("Load a file…"));
    }
}
