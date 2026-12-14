//! The app's side of automatic cues: each deck, and the Track Editor's, shows the ones of its track
//! (read from the library when the track changes or the analysis finds new
//! ones), and a marker's "Make Hotcue" lands in the first free slot. The
//! rules live in `crate::automatic_cues`.

use fades_engine::{DECKS, EDITOR};

use crate::App;
use crate::automatic_cues::{self, Request};
use crate::i18n::tr;

impl App {
    /// Every frame: the decks' automatic cues kept up to date with the
    /// library, and what the user asked of a marker done.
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
                }
                self.view_mut(deck).automatic.set(track, cues);
            }
            for request in self.view_mut(deck).automatic.take_requests() {
                match request {
                    Request::MakeHotcue(index) => self.make_hotcue(deck, index),
                    Request::EditSection(index) => self.edit_found_section(deck, index),
                }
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

    /// Copies automatic cue `index` of `deck` into the first free hotcue
    /// slot, named after it. The user's hotcues are never replaced.
    pub(crate) fn make_hotcue(&mut self, deck: usize, index: usize) {
        let Some(cue) = self.view(deck).automatic.cues.get(index).cloned() else {
            return;
        };
        let Some(cues) = self.view_mut(deck).cues_mut() else {
            return;
        };
        let Some(slot) = automatic_cues::free_slot(&cues.hotcues()) else {
            crate::toast::warning(tr("Every hotcue slot is taken: delete one first."));
            return;
        };
        cues.map_hotcue(automatic_cues::hotcue_point(&cue), slot);
        cues.rename_selected(&automatic_cues::label(&cue));
        let hotcues = cues.hotcues();
        self.send_hotcues(deck, hotcues);
        self.save_cues(deck);
    }
}
