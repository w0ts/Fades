//! The Track Editor in the app: its deck (the engine's `EDITOR` slot)
//! loads, closes and shares its track's grid and cue points with the
//! player decks holding the same track; its page's asks are carried out
//! here, through the same store and undo as the decks' edits.

use eframe::egui;
use fades_engine::{Command, DECKS, DeckCommand, EDITOR, EngineState, Grid, SLOTS, SyncCommand};
use fades_formats::tempo::TempoMap;

use crate::deck_view::{DeckView, LoadRequest};
use crate::features::Feature;
use crate::track_editor::{Act, Facts, Separation, StemFacts};
use crate::{App, track_store};

impl App {
    /// The view of deck `deck`: a player deck's, or the Track Editor's.
    pub(crate) fn view(&self, deck: usize) -> &DeckView {
        if deck == EDITOR {
            &self.editor.view
        } else {
            &self.decks[deck]
        }
    }

    pub(crate) fn view_mut(&mut self, deck: usize) -> &mut DeckView {
        if deck == EDITOR {
            &mut self.editor.view
        } else {
            &mut self.decks[deck]
        }
    }

    /// The other decks to give a change of `deck`'s track: the editor's
    /// for a player deck, the player decks for the editor's.
    fn sharing(&self, deck: usize, track: i64) -> Vec<usize> {
        let others: Vec<usize> = if deck == EDITOR {
            (0..DECKS).collect()
        } else {
            vec![EDITOR]
        };
        others
            .into_iter()
            .filter(|&d| self.view(d).track_id() == Some(track))
            .collect()
    }

    /// A grid stored from `deck`: the other decks holding its track (see
    /// [`Self::sharing`]) play it too.
    pub(crate) fn share_grid(&mut self, deck: usize, track: i64, map: &TempoMap) {
        for d in self.sharing(deck, track) {
            self.set_deck_grid(d, map);
        }
    }

    /// Cue points stored from `deck`: the other decks holding its track
    /// (see [`Self::sharing`]) take them.
    pub(crate) fn share_cues(&mut self, deck: usize, track: i64, cues: &[fades_library::CuePoint]) {
        for d in self.sharing(deck, track) {
            if let Some(list) = self.view_mut(d).cues_mut() {
                *list = crate::cue_list::CueList::new(cues);
                let hotcues = list.hotcues();
                self.send_hotcues(d, hotcues);
            }
        }
    }

    /// Opens the Track Editor with track `id` of a list (a guest's too).
    pub(crate) fn edit_in_track_editor(&mut self, id: i64) {
        self.browser.open_editor_page();
        if let Some(guest) = self.browser.guest_load(id) {
            let mut request = track_store::guest_request(&guest.track, self.settings.cue_to_marker);
            request.guest = Some(guest.play);
            self.load_editor(request);
        } else if let Some((_, request)) = self.library_request(id) {
            self.load_editor(request);
        }
    }

    /// Opens the Track Editor with the track deck `deck` holds.
    pub(crate) fn edit_deck_in_track_editor(&mut self, deck: usize) {
        if deck >= DECKS {
            return;
        }
        if let Some(id) = self.decks[deck].track_id() {
            self.edit_in_track_editor(id);
            return;
        }
        let view = &self.decks[deck];
        if view.guest().is_some_and(crate::guests::GuestTrack::dropped) {
            return;
        }
        if let Some(mut request) = view.guest_copy() {
            self.browser.open_editor_page();
            request.duplicate_of = None;
            self.load_editor(request);
        }
    }

    /// Loads the editor's deck: the plain track, no stems.
    fn load_editor(&mut self, mut request: LoadRequest) {
        request.analysis = self.settings.load_analysis();
        request.stems = None;
        request.output_rate = self.output_rate();
        self.editor.clear();
        self.editor.view.load(request);
    }

    /// Unloads the editor's deck once its page is closed, unless it plays
    /// (it plays on until stopped, the entry marked).
    fn close_editor_deck(&mut self, state: &EngineState) {
        let deck = state.decks[EDITOR];
        let held = deck.loaded || self.editor.view.is_busy();
        if self.browser.editor_page_open() || deck.playing || !held {
            return;
        }
        self.outbox.push(Command::Deck(EDITOR, DeckCommand::Unload));
        if state.sync.master == Some(EDITOR) {
            self.outbox
                .push(Command::Sync(SyncCommand::SetMaster(None)));
        }
        if state.sync.synced[EDITOR] {
            self.outbox
                .push(Command::Sync(SyncCommand::SetSync(EDITOR, false)));
        }
        self.editor.clear();
    }

    /// The editor's part of a frame: its background work, its page where
    /// the browser left room for it, and its deck once the page closes.
    pub(crate) fn track_editor_page(&mut self, ui: &mut egui::Ui, state: &EngineState) {
        let map = self
            .editor
            .view
            .grid(&state.decks[EDITOR])
            .and_then(Grid::to_map);
        if let Some(act) = self.editor.poll(map.as_ref()) {
            self.editor_act(act);
        }
        if self.editor.working() {
            ui.ctx().request_repaint();
        }
        self.browser.set_editor_playing(state.decks[EDITOR].playing);
        if let Some(rect) = self.browser.editor_place() {
            let stems = self.editor_stems();
            if stems.separating.is_some() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
            let versions = self
                .editor
                .view
                .track_id()
                .filter(|&id| id >= 0)
                .and_then(|id| self.browser.library()?.grid_versions(id).ok().flatten());
            let facts = Facts {
                state,
                map,
                versions,
                locked: self.editor.view.locked(),
                guest: self.editor.view.guest().is_some(),
                undo: self.undo.undo_label(),
                redo: self.undo.redo_label(),
                stems,
                look: self.settings.track_editor_wave,
                wave: self
                    .settings
                    .track_editor_style(&crate::theme::get(ui.ctx())),
            };
            let mut dropped = None;
            let acts = self.editor.show(ui, rect, &facts, &mut dropped);
            for act in acts {
                self.editor_act(act);
            }
            if let Some(deck) = dropped {
                self.edit_deck_in_track_editor(deck);
            }
        }
        self.close_editor_deck(state);
    }

    /// The stems of the editor's library track: its stem file, the
    /// separation under way, or whether it can be separated.
    fn editor_stems(&self) -> StemFacts {
        let Some(id) = self
            .editor
            .view
            .track_id()
            .filter(|&id| id >= 0 && self.settings.features.on(Feature::Stems))
        else {
            return StemFacts::default();
        };
        let file = self.browser.stems_path(id);
        let jobs = self.browser.stem_jobs();
        let separating = jobs.has_track(id).then(|| {
            jobs.progress()
                .filter(|p| p.track == Some(id))
                .map_or(Separation::Queued, |p| Separation::Running(p.done))
        });
        StemFacts {
            can_generate: file.is_none() && self.browser.can_generate_stems(id),
            file,
            separating,
        }
    }

    pub(super) fn editor_act(&mut self, act: Act) {
        match act {
            Act::Engine(command) => self.outbox.push(*command),
            Act::Edit(edit, at_s) => self.edit_grid_at(EDITOR, edit, at_s),
            Act::Preview(map) => self.set_deck_grid(EDITOR, &map),
            Act::Commit(map) => {
                if !self.editor.view.locked() {
                    self.set_deck_grid(EDITOR, &map);
                    self.store_grid(EDITOR, &map);
                }
            }
            Act::Cue(id, edit) => self.edit_cue(EDITOR, id, &edit),
            Act::Lock(locked) => self.lock_track(EDITOR, locked),
            Act::Look(look) => self.settings.track_editor_wave = look,
            Act::GenerateStems => {
                if let Some(id) = self.editor.view.track_id() {
                    self.browser.generate_stems(id);
                }
            }
            Act::Undo => self.undo(),
            Act::Redo => self.redo(),
            Act::Close => self.browser.close_editor_page(),
        }
    }

    /// Every deck the engine plays, the editor's last.
    pub(crate) fn slots() -> std::ops::Range<usize> {
        0..SLOTS
    }
}
