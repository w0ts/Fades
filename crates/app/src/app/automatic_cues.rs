//! The app's side of automatic cues: each deck shows the ones of its track
//! (read from the library when the track changes or the analysis finds new
//! ones), and a marker's "Make Hotcue" lands in the first free slot. The
//! rules live in `crate::automatic_cues`.

use fades_engine::DECKS;

use crate::App;
use crate::automatic_cues::{self, Request};
use crate::i18n::tr;

impl App {
    /// Every frame: the decks' automatic cues kept up to date with the
    /// library and the setting, and what the user asked of a marker done.
    pub(crate) fn update_automatic_cues(&mut self) {
        for track in self.browser.take_automatic_changed() {
            for view in &mut self.decks {
                if view.track_id() == Some(track) {
                    view.automatic.forget();
                }
            }
        }
        for deck in 0..DECKS {
            self.decks[deck].automatic.show = self.settings.show_automatic_cues;
            let track = self.decks[deck].track_id();
            if self.decks[deck].automatic.stale(track) {
                let cues = track.map_or_else(Vec::new, |t| self.browser.automatic_cues(t));
                self.decks[deck].automatic.set(track, cues);
            }
            for request in self.decks[deck].automatic.take_requests() {
                match request {
                    Request::MakeHotcue(index) => self.make_hotcue(deck, index),
                    Request::Show(on) => self.settings.show_automatic_cues = on,
                }
            }
        }
    }

    /// Copies automatic cue `index` of `deck` into the first free hotcue
    /// slot, named after it. The user's hotcues are never replaced.
    pub(crate) fn make_hotcue(&mut self, deck: usize, index: usize) {
        let Some(cue) = self.decks[deck].automatic.cues.get(index).cloned() else {
            return;
        };
        let Some(cues) = self.decks[deck].cues_mut() else {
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
