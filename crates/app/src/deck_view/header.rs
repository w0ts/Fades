use eframe::egui::{self, Align, Button, Layout, Rect, RichText, Sense, Ui, vec2};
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
use super::{Area, COVER, DeckEvent, DeckSize, DeckView, JUMP_BUTTON, TEMPO_RANGES};

const SMALL_ROW: f32 = 24.0;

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
            egui::Stroke::new(1.0, t.text_dim.gamma_multiply(0.6)),
        );
    }
}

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
            _ => ("Empty".to_owned(), String::new(), String::new()),
        };
        let notation = self.key_notation;
        let key = key_label(
            loaded.as_ref().and_then(|l| l.key_text.as_deref()),
            notation,
            state.keylock,
            state.key_adjust,
        );
        let cover = loaded.and_then(|l| {
            if l.cover_texture.is_none()
                && let Some(image) = l.cover.take()
            {
                l.cover_texture = Some(ui.ctx().load_texture(
                    "cover",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
            l.cover_texture.clone()
        });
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
            || matches!(self.size, DeckSize::Micro | DeckSize::Essential);
        let row = if small { SMALL_ROW } else { COVER };
        ui.horizontal_top(|ui| {
            if !small {
                // A loaded track's cover drags too: into the Track Editor.
                let sense = if self.loaded.is_some() {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                };
                let (rect, response) = ui.allocate_exact_size(vec2(COVER, COVER), sense);
                if self.loaded.is_some() {
                    response.dnd_set_drag_payload(crate::sample_view::DeckDrag(self.index));
                }
                covers::paint(
                    ui.painter(),
                    rect,
                    cover.as_ref().map(egui::TextureHandle::id),
                    color,
                );
                widgets::hover_outline(ui, &response);
                let response = response.on_hover_text(tr("Load a file…"));
                self.layout_popup(&response, Area::Header);
                if let Some(path) = crate::dialog::ask(response.id, response.clicked(), || {
                    rfd::FileDialog::new()
                        .add_filter("Audio", crate::AUDIO_EXTENSIONS)
                        .pick_file()
                }) {
                    self.pending_open = Some(path);
                }
            }
            let right = 250.0;
            let text_width = (ui.available_width() - right).max(60.0);
            let names = ui.allocate_ui_with_layout(
                vec2(text_width, row),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let line =
                        |ui: &mut Ui, text: &str, size: f32, color: egui::Color32, strong: bool| {
                            let mut rich = RichText::new(text).size(size).color(color);
                            if strong {
                                rich = rich.strong();
                            }
                            ui.add(egui::Label::new(rich).truncate());
                        };
                    line(ui, &title, 17.0, title_color, true);
                    if !small {
                        line(ui, &artist, 13.5, artist_color, false);
                        line(ui, &third, 12.5, third_color, false);
                    }
                },
            );
            if let Some(track) = self.track_id() {
                let names = names.response.interact(Sense::click_and_drag());
                names.dnd_set_drag_payload(crate::sample_view::DeckDrag(self.index));
                // The track's own action, then the deck's panel: no submenu.
                self.layout_popup_with(&names, Area::Header, |this, ui| {
                    if ui.button(tr("Show in browser")).clicked() {
                        this.events.push(DeckEvent::ShowInBrowser(track));
                        ui.close();
                    }
                    ui.separator();
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let letter = ui
                    .add(
                        egui::Label::new(
                            RichText::new(self.letter().to_string())
                                .size(if small { 24.0 } else { 40.0 })
                                .strong()
                                .color(t.deck_ink(self.index)),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tr("Deck size: click for the next one"));
                if letter.clicked() {
                    self.set_size(self.size().next());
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
                ui.add_space(4.0);
                // The readouts the layout shows, the first of each column
                // large; the small sizes have room for that one alone. A
                // column with more switched on than its lines hold goes on
                // in a further column beside it, so none is dropped.
                let readouts = self.parts.readouts;
                for (gap, width, column) in [
                    (0.0, 88.0, &Readout::TEMPO_COLUMN[..]),
                    (8.0, 84.0, &Readout::TIME_COLUMN[..]),
                ] {
                    let lines = if small { 1 } else { 3 };
                    let shown = readouts.column(column, if small { 1 } else { usize::MAX });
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
                let _ = sync;
            });
        });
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
                let bpm = state.effective_bpm();
                readout(
                    ui,
                    &bpm.map_or("—".into(), |b| format!("{b:.2}")),
                    size,
                    color,
                );
            }
            Readout::Pitch => {
                let pitch = format!("{:+.1}%", (state.tempo - 1.0) * 100.0);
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
                readout(ui, &format!("-{}", clock(remaining)), size, color);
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
        let key_color = if state.keylock { t.accent } else { t.text_dim };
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
        if response.clicked() && state.loaded {
            out.push(self.deck(DeckCommand::SetKeylock(!state.keylock)));
        }
        self.layout_popup(&response, Area::Header);
    }

    /// Beats and time to the next cue, or the track's length when no cue
    /// is ahead.
    fn next_cue_line(&self, ui: &mut Ui, state: &DeckState, (size, t): (f32, &theme::Theme)) {
        let cues = self.cues().into_iter().flat_map(CueList::cues);
        let ahead = cues.filter(|c| c.kind != CuePoint::GRID).map(|c| c.start_s);
        match crate::next_cue::distance(ahead, state.position_s, self.grid(state), state.tempo) {
            Some(d) => {
                ui.add(egui::Label::new(mono(&crate::next_cue::text(d), size, t.cue)).extend())
                    .on_hover_text(crate::i18n::tr("Beats and time to the next cue"));
            }
            None => readout(ui, &clock(state.duration_s), size, t.text_dim),
        }
    }

    pub(super) fn control_row(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        sync: &SyncState,
        out: &mut Vec<Command>,
    ) {
        let t = theme::get(ui.ctx());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let synced = sync.synced[self.index];
            let phase = sync.phase[self.index];
            let lit = match (synced, sync.phase_locked[self.index]) {
                (false, _) => Lit::Off,
                (true, true) if phase.abs() < SYNC_PHASE_TOLERANCE => Lit::On,
                (true, _) => Lit::Half,
            };
            let sync_button = ui.add(toolkit::Button::new("SYNC").state(lit));
            if sync_button
                .on_hover_text(tr("Synchronise the tempo and phase to the tempo master"))
                .clicked()
            {
                let on = !synced || lit == Lit::Half;
                out.push(Command::Sync(SyncCommand::SetSync(self.index, on)));
            }
            let is_master = sync.master == Some(self.index);
            if ui
                .add(toolkit::Button::new("MASTER").lit(is_master))
                .on_hover_text(tr("Make this deck the tempo master"))
                .clicked()
            {
                let master = (!is_master).then_some(self.index);
                out.push(Command::Sync(SyncCommand::SetMaster(master)));
            }
            let bends = 2.0 * (JUMP_BUTTON + 4.0);
            let width = (ui.available_width() - bends).max(40.0);
            let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::drag());
            phase_meter(ui, rect, phase, &t);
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
                .on_hover_text(tr("Phase offset to the tempo master; drag to adjust"));
            for (n, (label, direction, hint)) in [
                ("◀", -1.0, "Bend back: slows the deck down while held"),
                ("▶", 1.0, "Bend forward: speeds the deck up while held"),
            ]
            .into_iter()
            .enumerate()
            {
                let button = ui
                    .add_sized(vec2(JUMP_BUTTON, 22.0), Button::new(label))
                    .on_hover_text(hint);
                if let Some(down) = self.bend[n].button(&button) {
                    self.events.push(DeckEvent::Bend {
                        deck: self.index,
                        direction,
                        down,
                    });
                }
            }
        });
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
        if follower || (state.tempo - 1.0).abs() > f64::from(self.tempo_range) {
            self.tempo_fader = (state.tempo as f32 - 1.0) / self.tempo_range;
        }
        let range_row = 20.0;
        let length = (height - range_row - 4.0).max(40.0);
        let mut shown = (-self.tempo_fader).clamp(-1.0, 1.0);
        let range = self.tempo_range;
        let fader = ui
            .add_enabled(
                !follower,
                crate::toolkit::Fader::new(&mut shown, -1.0..=1.0, 0.0, length)
                    .readout(|s| format!("{:+.2}%", -s * range * 100.0)),
            )
            .on_hover_text(tr("Tempo (double-click resets)"));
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
                        .size(10.5)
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
