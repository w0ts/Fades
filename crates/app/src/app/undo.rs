//! Undo and redo of the user's track edits (`crate::undo`): what is
//! recorded, the keys, and writing a step back through the same functions
//! as the edit itself.

use eframe::egui;
use fades_library::CuePoint;

use crate::App;
use crate::i18n::tr;
use crate::undo::{self, Change, Direction, Gesture, GridValue, History, Note, Step};

/// The history, and what the edits being made now belong to.
#[derive(Debug)]
pub(crate) struct Undo {
    history: History,
    gesture: Gesture,
    presses: u64,
    frames: u64,
}

impl Default for Undo {
    fn default() -> Self {
        Self {
            history: History::default(),
            gesture: Gesture::Frame(0),
            presses: 0,
            frames: 0,
        }
    }
}

impl Undo {
    /// Edits made while the pointer is held (a drag, from press to
    /// release) make one step; otherwise those of one frame do.
    pub(crate) fn begin_frame(&mut self, ctx: &egui::Context) {
        let (pressed, down, released) = ctx.input(|i| {
            (
                i.pointer.any_pressed(),
                i.pointer.any_down(),
                i.pointer.any_released(),
            )
        });
        self.frames += 1;
        if pressed {
            self.presses += 1;
        }
        self.gesture = if down || released {
            Gesture::Press(self.presses)
        } else {
            Gesture::Frame(self.frames)
        };
    }

    pub(crate) fn undo_label(&self) -> Option<&'static str> {
        self.history.undo_label()
    }

    pub(crate) fn redo_label(&self) -> Option<&'static str> {
        self.history.redo_label()
    }
}

impl App {
    pub(crate) fn record(&mut self, step: Option<Step>) {
        if let Some(step) = step {
            self.undo.history.record(step, self.undo.gesture);
        }
    }

    /// Runs `edit` as part of a controller turn: turns close together make
    /// one step.
    pub(crate) fn turning<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> T {
        let turn = Gesture::Turn(self.epoch.elapsed().as_secs_f64());
        let frame = std::mem::replace(&mut self.undo.gesture, turn);
        let out = edit(self);
        self.undo.gesture = frame;
        out
    }

    /// The track's grid (`fades_library::grid::track_map`), when it has
    /// one the user may change.
    pub(crate) fn editable_grid(&mut self, track: i64) -> Option<GridValue> {
        let row = self.browser.library_track(track)?;
        if row.locked {
            return None;
        }
        let cues = self.browser.library()?.cues(track).ok()?;
        fades_library::grid::track_map(&row, &cues)
    }

    pub(crate) fn record_grid(&mut self, track: i64, before: Option<GridValue>, after: &GridValue) {
        let Some(before) = before else {
            return;
        };
        self.record(Step::grid(vec![Change {
            track,
            before,
            after: after.clone(),
        }]));
    }

    /// The user's stored cue points of the track (the beatgrid's own marker
    /// apart), as the cue editing keeps them.
    pub(crate) fn stored_cues(&mut self, track: i64) -> Option<Vec<CuePoint>> {
        let cues = self.browser.library()?.cues(track).ok()?;
        Some(cues.into_iter().filter(|c| !c.is_beatgrid()).collect())
    }

    pub(crate) fn record_cues(
        &mut self,
        track: i64,
        before: Option<Vec<CuePoint>>,
        after: Vec<CuePoint>,
    ) {
        if let Some(before) = before {
            self.record(Step::cues(vec![Change {
                track,
                before,
                after,
            }]));
        }
    }

    fn take_undo_notes(&mut self) {
        for note in std::mem::take(&mut self.browser.undo_notes) {
            match note {
                Note::Edit(step) => self.record(Some(step)),
                Note::Removed(tracks) => self.undo.history.forget(&tracks),
                Note::Cleared => self.undo.history.clear(),
            }
        }
    }

    pub(crate) fn undo(&mut self) {
        self.step_history(Direction::Undo);
    }

    pub(crate) fn redo(&mut self) {
        self.step_history(Direction::Redo);
    }

    fn step_history(&mut self, direction: Direction) {
        self.take_undo_notes();
        let (step, verb) = match direction {
            Direction::Undo => (self.undo.history.undo(), "Undo"),
            Direction::Redo => (self.undo.history.redo(), "Redo"),
        };
        let Some(step) = step else {
            return;
        };
        self.write_step(&step, direction);
        crate::toast::info(undo::menu_text(verb, Some(step.label())));
    }

    fn write_step(&mut self, step: &Step, direction: Direction) {
        match step {
            Step::Fields { changes, .. } => {
                let edits: Vec<_> = changes
                    .iter()
                    .map(|c| (c.track, c.value(direction).clone()))
                    .collect();
                self.browser.apply_edits(&edits);
            }
            Step::Cues(changes) => {
                for c in changes {
                    self.put_cues(c.track, c.value(direction));
                }
            }
            Step::Grid(changes) => {
                for c in changes {
                    self.put_grid(c.track, c.value(direction));
                }
            }
        }
    }

    /// Stores the cue points and gives them to the decks holding the track,
    /// with the grid markers among them.
    fn put_cues(&mut self, track: i64, cues: &[CuePoint]) {
        if !self.write_cues(track, cues) {
            return;
        }
        let state = self.engine_state();
        for deck in self.give_cues(track, cues) {
            let view = &self.decks[deck];
            if let Some(grid) = view.grid(&state.decks[deck]).map(|g| view.flex(g)) {
                let command = self.decks[deck].set_grid(Some(grid));
                self.outbox.push(command);
            }
        }
    }

    /// Stores the grid and gives it to the decks holding the track.
    fn put_grid(&mut self, track: i64, map: &GridValue) {
        if self.browser.library_track(track).is_some_and(|t| t.locked) {
            crate::toast::warning(tr(
                "The track's beatgrid is locked: unlock it to change its grid.",
            ));
            return;
        }
        if !self.write_grid(track, map) {
            return;
        }
        for deck in Self::slots() {
            if self.view(deck).track_id() == Some(track) {
                self.set_deck_grid(deck, map);
            }
        }
    }

    /// Takes in the browser's edits, then the undo and redo keys. They run
    /// after the keyboard mappings, so a key the user mapped acts through
    /// the mapping; and never while a text field has the keyboard (it keeps
    /// its own undo).
    pub(crate) fn update_undo(&mut self, ctx: &egui::Context) {
        self.take_undo_notes();
        // The Digitone II's editor under the pointer undoes its own edits.
        if ctx.text_edit_focused() || crate::dn2::editor_rules::has_keys(ctx) {
            return;
        }
        match ctx.input_mut(undo_key) {
            Some(Direction::Undo) => self.undo(),
            Some(Direction::Redo) => self.redo(),
            None => {}
        }
    }
}

/// Cmd+Z and Shift+Cmd+Z on macOS; Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y elsewhere.
fn undo_key(i: &mut egui::InputState) -> Option<Direction> {
    let command = egui::Modifiers::COMMAND;
    if i.consume_key(command | egui::Modifiers::SHIFT, egui::Key::Z)
        || (!cfg!(target_os = "macos") && i.consume_key(command, egui::Key::Y))
    {
        return Some(Direction::Redo);
    }
    i.consume_key(command, egui::Key::Z)
        .then_some(Direction::Undo)
}
