use fades_control::{Action, Trigger};
use fades_engine::{Command, CueKind, DECKS, DeckCommand, DeckState, EngineState, SLOTS};
use fades_library::CuePoint;

use crate::App;
use crate::cue_list::{self, CueEdit, CueList};

const MOVE_STEP_S: f64 = 0.010;

impl App {
    pub(crate) fn cue_action(
        &mut self,
        action: Action,
        trigger: Trigger,
        state: &EngineState,
    ) -> bool {
        let pressed = trigger == Trigger::Press;
        let Some(&mut d) = action.clone().deck_mut().filter(|&&mut d| d < DECKS) else {
            return false;
        };
        let s = &state.decks[d];
        let loop_beats = self.decks[d].loop_beats();
        let grid = self.decks[d].grid(s).cloned();
        let grid = grid.as_ref();
        let Some(cues) = self.decks[d].cues_mut() else {
            return is_cue_action(action);
        };
        let mut jump = None;
        let changed = match action {
            Action::Hotcue { slot, .. } if pressed => {
                cues.select_hotcue(slot);
                return false;
            }
            Action::CueStore { .. } if pressed => store(cues, cue_list::active_cue(s)),
            Action::CueSetStore { .. } if pressed => store(cues, cue_list::cue_here(s, grid)),
            Action::CueDelete { .. } if pressed => cues.delete_selected(),
            Action::CueJump { direction, .. } => {
                let forward = match trigger {
                    Trigger::Press => direction >= 0.0,
                    Trigger::Delta(steps) if steps != 0.0 => (steps > 0.0) == (direction >= 0.0),
                    _ => return true,
                };
                jump = cues.navigate(forward, s.position_s);
                false
            }
            Action::CueMove { .. } => match trigger {
                Trigger::Delta(steps) => cues.move_selected(f64::from(steps) * MOVE_STEP_S),
                _ => return true,
            },
            Action::CueType { kind, .. } if pressed => {
                let kind = CueKind::from(kind);
                let start = cues
                    .selected()
                    .and_then(|i| cues.cues().nth(i))
                    .map(|c| c.start_s);
                let len = start.and_then(|start| cue_list::loop_length(s, grid, start, loop_beats));
                cues.set_selected_type(kind, len)
            }
            Action::MapHotcue { slot, .. } if pressed => match cue_list::active_cue(s) {
                Some(active) => {
                    cues.map_hotcue(active, slot);
                    true
                }
                None => false,
            },
            _ => return is_cue_action(action),
        };
        if changed {
            self.cues_changed(d, s, matches!(trigger, Trigger::Delta(_)));
        }
        if let Some(point) = jump {
            self.outbox
                .push(Command::Deck(d, DeckCommand::JumpToCue(point)));
        }
        true
    }
}

impl App {
    /// Gives the deck its edited cues (hotcues, and the grid markers among
    /// them) and stores them; edits of a controller turn (`turned`) close
    /// together make one undo step.
    fn cues_changed(&mut self, d: usize, s: &DeckState, turned: bool) {
        let Some(hotcues) = self.view(d).cues().map(CueList::hotcues) else {
            return;
        };
        self.send_hotcues(d, hotcues);
        if let Some(grid) = self.view(d).grid(s).map(|g| self.view(d).flex(g)) {
            let command = self.view_mut(d).set_grid(Some(grid));
            self.outbox.push(command);
        }
        if turned {
            self.turning(|app| app.save_cues(d));
        } else {
            self.save_cues(d);
        }
    }

    /// Gives deck `d` the hotcues `hotcues`, numbered so that the engine's
    /// echo of an older set is not taken for a change made on the deck.
    pub(crate) fn send_hotcues(&mut self, d: usize, hotcues: crate::track_store::HotcueSet) {
        let sent = self.view_mut(d).next_hotcue_set();
        self.outbox
            .push(Command::Deck(d, DeckCommand::SetHotcues(hotcues, sent)));
    }

    /// An edit of cue `id` from its menu: one undo step.
    pub(crate) fn edit_cue(&mut self, d: usize, id: u32, edit: &CueEdit) {
        if d >= SLOTS {
            return;
        }
        let mark = self.section_left_behind(d, id, edit);
        if matches!(edit, CueEdit::MovePad(_)) {
            self.remember_before_pad_move(d);
        }
        let state = self.engine_state();
        let s = &state.decks[d];
        let loop_beats = self.view(d).loop_beats();
        let grid = self.view(d).grid(s).cloned();
        let Some(cues) = self.view_mut(d).cues_mut() else {
            return;
        };
        let len = cues
            .get(id)
            .and_then(|c| cue_list::loop_length(s, grid.as_ref(), c.start_s, loop_beats));
        // A section taken off a found one leaves the mark that keeps the
        // found one hidden, in the same undo step.
        let marked = mark.map(|m| cues.add(m)).is_some();
        if cues.apply(id, edit, len) || marked {
            self.cues_changed(d, s, false);
        }
    }

    /// Before a pad of deck `d` moves to another: the section cues of a
    /// track never filled are remembered where they are.
    fn remember_before_pad_move(&mut self, d: usize) {
        let view = self.view(d);
        let (Some(track), Some(list)) = (view.track_id(), view.cues()) else {
            return;
        };
        let cues: Vec<CuePoint> = list.cues().cloned().collect();
        self.browser.remember_before_pad_move(track, &cues);
    }

    /// The mark `edit` of cue `id` leaves behind on deck `d`
    /// (`track_sections::left_behind`).
    fn section_left_behind(&self, d: usize, id: u32, edit: &CueEdit) -> Option<CuePoint> {
        let view = self.view(d);
        let list = view.cues()?;
        let cue = list.get(id)?;
        let all: Vec<CuePoint> = list.cues().cloned().collect();
        crate::track_sections::left_behind(
            cue,
            edit,
            &view.automatic.cues,
            (&all, view.section_near_s()),
        )
    }

    pub(crate) fn pick_cue(&mut self, deck: usize, index: usize) {
        if let Some(point) = self.decks[deck].cues_mut().and_then(|c| c.select(index)) {
            self.outbox
                .push(Command::Deck(deck, DeckCommand::JumpToCue(point)));
        }
    }

    pub(crate) fn rename_cue(&mut self, deck: usize, name: &str) {
        if self.decks[deck]
            .cues_mut()
            .is_some_and(|c| c.rename_selected(name))
        {
            self.save_cues(deck);
        }
    }
}

fn store(cues: &mut CueList, active: Option<fades_engine::HotcuePoint>) -> bool {
    active.map(|a| cues.store(a)).is_some()
}

fn is_cue_action(action: Action) -> bool {
    matches!(
        action,
        Action::CueStore { .. }
            | Action::CueSetStore { .. }
            | Action::CueDelete { .. }
            | Action::CueJump { .. }
            | Action::CueMove { .. }
            | Action::CueType { .. }
            | Action::MapHotcue { .. }
    )
}
