//! The Track Editor's page: its header, tool row and transport around the
//! lanes (`lanes`), and the drop of a deck's cover anywhere on it.

use crate::toolkit::Type;
use crate::toolkit::text;
use eframe::egui::{self, Color32, Rect, RichText, Sense, Ui, vec2};
use fades_analysis::refit::Mode;
use fades_engine::{ClickSound, Command, DeckCommand, EDITOR, MixerCommand, SyncCommand};
use fades_formats::tempo::TempoMap;

use crate::i18n::tr;
use crate::sample_view::DeckDrag;
use crate::toolkit::{Button, Fader, Icon};
use crate::{theme, widgets};

use super::rules::{self, HelperChoice};
use super::{Act, Facts, TrackEditor};

/// The editor's own colour: a neutral grey, no deck's.
pub(super) const EDITOR_COLOUR: Color32 = Color32::from_rgb(0x9A, 0x9A, 0x9E);
const FADER_LENGTH: f32 = 120.0;

/// A click sound's name on its menu.
fn sound_name(sound: ClickSound) -> &'static str {
    match sound {
        ClickSound::Click => "Click",
        ClickSound::Kick => "Kick",
        ClickSound::Hat => "Hat",
        ClickSound::Rim => "Rim",
    }
}

/// Seconds as m:ss.t.
fn clock(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

impl TrackEditor {
    /// Draws the page in `rect` and gathers what it asks for; a deck's
    /// cover dropped on it asks for that deck's track (`dropped`).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        facts: &Facts<'_>,
        dropped: &mut Option<usize>,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        let deck = *facts.deck();
        self.follow_track(&deck);
        let mut page = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        page.set_clip_rect(rect.intersect(ui.clip_rect()));
        page.spacing_mut().item_spacing.y = 4.0;
        self.header(&mut page, facts, &mut acts);
        self.tools(&mut page, facts, &mut acts);
        if deck.loaded {
            let lanes = vec2(
                page.available_width(),
                (page.available_height() - 34.0).max(120.0),
            );
            page.allocate_ui(lanes, |ui| self.lanes(ui, facts, &mut acts));
            self.transport(&mut page, facts, &mut acts);
        } else {
            crate::toolkit::page::empty(
                &mut page,
                crate::toolkit::Icon::Note,
                "Drop a deck's cover here, or right-click a track in a list and choose Edit in Track Editor.",
                None,
            );
        }
        *dropped = deck_dropped(ui, rect);
        acts
    }

    /// A new track starts the view from its start.
    fn follow_track(&mut self, deck: &fades_engine::DeckState) {
        let track = self
            .view
            .audio()
            .map(|(audio, _)| std::sync::Arc::as_ptr(&audio) as usize);
        if track != self.shown_for {
            self.shown_for = track;
            self.shown = rules::View::default();
            self.drag = None;
        }
        if deck.playing && self.drag.is_none() {
            self.shown = self.shown.following(deck.position_s, deck.duration_s);
        }
    }

    fn header(&mut self, ui: &mut Ui, facts: &Facts<'_>, acts: &mut Vec<Act>) {
        let t = theme::get(ui.ctx());
        let deck = facts.deck();
        ui.horizontal(|ui| {
            widgets::hud_label(ui, "EDIT", 12.0, EDITOR_COLOUR);
            let name = self
                .view
                .screen_info()
                .map_or_else(|| tr("No track").to_owned(), |(name, _)| name.to_owned());
            ui.label(RichText::new(name).strong().color(t.text));
            if let Some(map) = &facts.map {
                let end = deck.duration_s;
                let tilde = if map.is_variable(end) { " ~" } else { "" };
                ui.label(
                    RichText::new(format!("{:.2}{tilde} BPM", map.main_bpm(end)))
                        .monospace()
                        .color(t.text_dim),
                );
            }
            if facts.guest {
                text::hint(ui, tr("Guest track: the edits are not kept."));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(Button::new("✕"))
                    .on_hover_text(tr("Back to the track list"))
                    .clicked()
                {
                    acts.push(Act::Close);
                }
                if deck.loaded && !facts.guest {
                    let lock = widgets::toggle(ui, "LOCK", facts.locked, t.danger).on_hover_text(
                        tr("Lock the track's analysis: its grid and cues stay as they are"),
                    );
                    if lock.clicked() {
                        acts.push(Act::Lock(!facts.locked));
                    }
                }
                status(ui, facts, acts);
            });
        });
    }
}

/// The pins, how far the grid strays from one tempo, and the button that
/// makes it one tempo.
fn status(ui: &mut Ui, facts: &Facts<'_>, acts: &mut Vec<Act>) {
    let Some(map) = &facts.map else {
        return;
    };
    let end = facts.deck().duration_s;
    if !map.is_constant_map() && !facts.locked {
        let constant = ui
            .add(Button::new(tr("Make constant")).color(EDITOR_COLOUR))
            .on_hover_text(tr(
                "One tempo everywhere: the main tempo, from the first bar",
            ));
        if constant.clicked() {
            acts.push(Act::Edit(
                crate::grid_edit::GridEdit::MakeConstant { end_s: end },
                0.0,
            ));
        }
    }
    if let Some((label, other)) =
        rules::grid_switch(facts.versions.as_ref(), Some(map)).filter(|_| !facts.locked)
    {
        let switch = ui
            .add(Button::new(tr(label)).color(EDITOR_COLOUR))
            .on_hover_text(tr(
                "The beat grid analysis gave this track a grid: go between it and the grid the track had before",
            ));
        if switch.clicked() {
            acts.push(Act::Commit(other));
        }
    }
    let drift_ms = rules::drift_s(map, end) * 1000.0;
    let pins = map.anchors().len();
    ui.label(
        RichText::new(format!(
            "{pins} {} · {} {drift_ms:.0} ms",
            tr(if pins == 1 { "pin" } else { "pins" }),
            tr("drift")
        ))
        .monospace()
        .size(Type::CAPTION),
    )
    .on_hover_text(tr(
        "Pins of the grid, and how far its beats stray at most from one tempo",
    ));
}

impl TrackEditor {
    fn tools(&mut self, ui: &mut Ui, facts: &Facts<'_>, acts: &mut Vec<Act>) {
        let t = theme::get(ui.ctx());
        let editable = facts.map.is_some() && !facts.locked;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(editable, |ui| {
                ui.label(RichText::new(tr("Helper")).size(Type::CAPTION));
                let mut helper = self.helper;
                crate::select::select("track editor helper", tr(helper.name()))
                    .width(90.0)
                    .options(
                        ui,
                        &mut helper,
                        HelperChoice::ALL.map(|h| (h, tr(h.name()))),
                    )
                    .on_hover_text(tr(
                        "What the next helper placed says: a beat, a downbeat, or the first beat of the bar numbered",
                    ));
                self.helper = helper;
                let helpers = facts.map.as_ref().is_some_and(|m| !m.helpers().is_empty());
                let clear = ui
                    .add_enabled(helpers, Button::new("✕").color(t.danger))
                    .on_hover_text(tr("Take every helper away"));
                if clear.clicked()
                    && let Some(map) = &facts.map
                {
                    acts.push(Act::Commit(map.clone().with_helpers(Vec::new())));
                }
                widgets::divider(ui, 18.0);
                for (mode, name, hint) in [
                    (Mode::Steady, "Steady", "One tempo from helper to helper"),
                    (Mode::Follow, "Follow", "Beat by beat with the playing, smoothed"),
                ] {
                    if widgets::choice(ui, self.mode == mode, tr(name))
                        .on_hover_text(tr(hint))
                        .clicked()
                    {
                        self.mode = mode;
                    }
                }
                self.refit_button(ui, facts);
            });
            widgets::divider(ui, 18.0);
            widgets::icon_toggle(ui, Icon::Magnet, self.snap, t.accent)
                .on_hover_text(tr("Helpers snap to the sound's onsets (hold Alt to place freely)"))
                .clicked()
                .then(|| self.snap = !self.snap);
            let duration = facts.deck().duration_s;
            let middle = f64::midpoint(self.shown.window().0, self.shown.window().1);
            for (text, factor, hint) in [("−", rules::ZOOM_STEP, "Zoom out"), ("+", 1.0 / rules::ZOOM_STEP, "Zoom in")] {
                if ui.add(Button::new(text)).on_hover_text(tr(hint)).clicked() {
                    self.shown = self.shown.zoomed(factor, middle, duration);
                }
            }
            widgets::divider(ui, 18.0);
            undo_button(ui, "Undo", facts.undo, Act::Undo, acts);
            undo_button(ui, "Redo", facts.redo, Act::Redo, acts);
        });
    }

    fn refit_button(&mut self, ui: &mut Ui, facts: &Facts<'_>) {
        let working = self.refit.is_some();
        let reading = self.novelty.curve().is_none();
        let hint = if reading {
            tr("Reading the track's onsets…")
        } else {
            tr("Fit the grid again through the helpers")
        };
        let button = ui
            .add_enabled(
                !reading && !working,
                Button::new("REFIT").lit(working).color(EDITOR_COLOUR),
            )
            .on_hover_text(hint)
            .on_disabled_hover_text(hint);
        if button.clicked()
            && let Some(map) = &facts.map
        {
            self.start_refit(map);
        }
        if working || reading {
            ui.spinner();
        }
    }

    fn transport(&mut self, ui: &mut Ui, facts: &Facts<'_>, acts: &mut Vec<Act>) {
        let t = theme::get(ui.ctx());
        let deck = *facts.deck();
        let sync = facts.state.sync;
        let channel = facts.state.mixer.channels[EDITOR];
        let send =
            |acts: &mut Vec<Act>, c: DeckCommand| acts.push(Act::engine(Command::Deck(EDITOR, c)));
        ui.horizontal(|ui| {
            let play = if deck.playing {
                Icon::Pause
            } else {
                Icon::Play
            };
            if ui
                .add(Button::icon(play).lit(deck.playing).color(t.play))
                .clicked()
            {
                send(acts, DeckCommand::TogglePlay);
            }
            let cue = ui
                .add(
                    Button::new("CUE")
                        .color(t.cue)
                        .sense(Sense::click_and_drag()),
                )
                .on_hover_text(tr("Cue: hold to play from the cue point"));
            let held = cue.is_pointer_button_down_on();
            if held != self.cue_held {
                self.cue_held = held;
                send(
                    acts,
                    if held {
                        DeckCommand::CueDown
                    } else {
                        DeckCommand::CueUp
                    },
                );
            }
            let synced = sync.synced[EDITOR];
            if widgets::toggle(ui, "SYNC", synced, t.sync).clicked() {
                acts.push(Act::engine(Command::Sync(SyncCommand::SetSync(
                    EDITOR, !synced,
                ))));
            }
            let master = sync.master == Some(EDITOR);
            if widgets::toggle(ui, "MASTER", master, t.master).clicked() {
                let leads = (!master).then_some(EDITOR);
                acts.push(Act::engine(Command::Sync(SyncCommand::SetMaster(leads))));
            }
            widgets::divider(ui, 18.0);
            let mut fader = channel.fader;
            let moved = ui
                .add(
                    Fader::new(&mut fader, 0.0..=1.0, 1.0, FADER_LENGTH)
                        .horizontal()
                        .no_ticks(),
                )
                .on_hover_text(tr("The editor's channel fader"));
            if moved.changed() {
                acts.push(Act::engine(Command::Mixer(MixerCommand::Fader(
                    EDITOR, fader,
                ))));
            }
            if widgets::icon_toggle(ui, Icon::Headphones, channel.cue, t.cue)
                .on_hover_text(tr("Hear the editor in the headphones"))
                .clicked()
            {
                acts.push(Act::engine(Command::Mixer(MixerCommand::Cue(
                    EDITOR,
                    !channel.cue,
                ))));
            }
            widgets::divider(ui, 18.0);
            self.click_controls(ui, acts);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        clock(deck.position_s),
                        clock(deck.duration_s)
                    ))
                    .monospace(),
                );
            });
        });
    }

    fn click_controls(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let t = theme::get(ui.ctx());
        let mut changed = widgets::toggle(ui, "CLICK", self.click, t.accent)
            .on_hover_text(tr(
                "A click on the grid's beats, louder on the first of each bar",
            ))
            .clicked();
        if changed {
            self.click = !self.click;
        }
        let mut sound = self.sound;
        changed |= crate::select::select("track editor click", tr(sound_name(sound)))
            .width(70.0)
            .options(
                ui,
                &mut sound,
                ClickSound::ALL.map(|s| (s, tr(sound_name(s)))),
            )
            .changed();
        self.sound = sound;
        if changed {
            acts.push(Act::engine(self.click_command()));
        }
    }
}

fn undo_button(
    ui: &mut Ui,
    verb: &str,
    label: Option<&'static str>,
    act: Act,
    acts: &mut Vec<Act>,
) {
    let hint = crate::undo::menu_text(verb, label);
    if ui
        .add_enabled(label.is_some(), Button::new(tr(verb)))
        .on_hover_text(&hint)
        .clicked()
    {
        acts.push(act);
    }
}

/// The deck whose cover was dropped on `rect` this frame; outlines the
/// page while one is held over it.
fn deck_dropped(ui: &Ui, rect: Rect) -> Option<usize> {
    let ctx = ui.ctx();
    if !egui::DragAndDrop::has_payload_of_type::<DeckDrag>(ctx) {
        return None;
    }
    // (`interact_pos`: a finger is gone in the frame that lets go.)
    let over = ctx
        .input(|i| i.pointer.interact_pos())
        .is_some_and(|p| rect.contains(p));
    if !over {
        return None;
    }
    let accent = theme::get(ctx).accent;
    ui.painter().rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(2.0, accent),
        egui::StrokeKind::Inside,
    );
    if ctx.input(|i| i.pointer.any_released()) {
        return egui::DragAndDrop::take_payload::<DeckDrag>(ctx).map(|d| d.0);
    }
    None
}

trait ConstantMap {
    fn is_constant_map(&self) -> bool;
}

impl ConstantMap for TempoMap {
    fn is_constant_map(&self) -> bool {
        use fades_formats::tempo::Beats;
        self.is_constant()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_reads_minutes_seconds_and_tenths() {
        assert_eq!(clock(0.0), "0:00.0");
        assert_eq!(clock(83.27), "1:23.3");
        assert_eq!(clock(-1.0), "0:00.0");
    }
}
