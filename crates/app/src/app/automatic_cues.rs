//! The app's side of automatic cues: each deck, and the Track Editor's,
//! keeps the ones of its track (read from the library when the track
//! changes or the analysis finds new ones): its section map, which the
//! decks show and the automatic mixing reads. The rules live in
//! `crate::automatic_cues`.

use fades_engine::{DECKS, EDITOR};

use crate::App;
use crate::automatic_cues::Request;

impl App {
    /// Every frame: the decks' automatic cues kept up to date with the
    /// library, and what the user asked of a section's tag done.
    pub(crate) fn update_automatic_cues(&mut self) {
        for track in self.browser.take_automatic_changed() {
            for deck in (0..DECKS).chain([EDITOR]) {
                let view = self.view_mut(deck);
                if view.track_id() == Some(track) {
                    view.automatic.forget();
                }
            }
        }
        for deck in (0..DECKS).chain([EDITOR]) {
            let track = self.view(deck).track_id();
            if self.view(deck).automatic.stale(track) {
                let cues = track.map_or_else(Vec::new, |t| self.browser.automatic_cues(t));
                if let Some(t) = track {
                    self.browser.find_section_map(t, &cues);
                    if deck != EDITOR {
                        self.browser.check_bar_one(t);
                    }
                }
                self.view_mut(deck).automatic.set(track, cues);
            }
            for request in self.view_mut(deck).automatic.take_requests() {
                let Request::EditSection(index) = request;
                self.edit_found_section(deck, index);
            }
        }
    }

    /// The decks holding a track whose key or loudness changed in the
    /// library (an analysis, a rescan, tags written) show the new values.
    /// What they show only: no reload, nothing sent to the engine, the
    /// gain and trim stay as they are.
    pub(crate) fn update_loaded_facts(&mut self) {
        for track in self.browser.take_facts_changed() {
            let holding: Vec<usize> = Self::slots()
                .filter(|&d| self.view(d).track_id() == Some(track))
                .collect();
            if holding.is_empty() {
                continue;
            }
            let Some(row) = self.browser.library_track(track) else {
                continue;
            };
            let (key, lufs) = crate::track_store::loaded_facts(&row);
            for deck in holding {
                self.view_mut(deck).set_facts(key.clone(), lufs);
            }
        }
    }

    /// Opens the menu of section `index` of `deck`'s map, a found section:
    /// it becomes a section cue for the menu, which keeps it only if the
    /// user edits it.
    pub(crate) fn edit_found_section(&mut self, deck: usize, index: usize) {
        let shown = self.view(deck).section_starts();
        let Some(section) = shown.get(index).filter(|s| s.cue.is_none()) else {
            return;
        };
        let cue = crate::track_sections::as_cue(section);
        let Some(cues) = self.view_mut(deck).cues_mut() else {
            return;
        };
        let id = cues.add(cue);
        self.view_mut(deck).ask_section_menu(id);
    }
}
