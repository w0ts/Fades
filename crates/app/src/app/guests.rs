//! Guests' tracks on the decks: they load without joining the collection
//! (no library row, no analysis stored, no overview, no hotcues saved: edits
//! stay in memory until the track is unloaded), and the drives' switch.

use std::path::PathBuf;

use crate::browser::GuestLoad;
use crate::deck_view::LoadRequest;
use crate::stems::{self, LoadAs};
use crate::{App, guests, track_store};

impl App {
    /// Loads a guest's track on `deck`; the deck's generation before the
    /// load.
    pub(crate) fn load_guest(
        &mut self,
        deck: usize,
        guest: GuestLoad,
        duplicate_of: Option<usize>,
        how: LoadAs,
    ) -> u64 {
        let mut request = track_store::guest_request(&guest.track, self.settings.cue_to_marker);
        request.guest = Some(guest.play);
        request.duplicate_of = duplicate_of;
        self.start_guest(deck, request, how)
    }

    /// Loads on `deck` the guest's track deck `from` plays, as it is now.
    pub(crate) fn duplicate_guest(&mut self, deck: usize, from: usize, how: LoadAs) {
        let state = self.engine_state().decks[from];
        let Some(mut request) = self.decks[from].guest_copy(&state) else {
            return;
        };
        if !self.may_load(deck) {
            return;
        }
        request.duplicate_of = Some(from);
        self.start_guest(deck, request, how);
        self.reset_on_load(deck, crate::load_resets::LoadSource::Other);
    }

    fn start_guest(&mut self, deck: usize, mut request: LoadRequest, how: LoadAs) -> u64 {
        request.analysis = self.settings.load_analysis();
        let preference = self.settings.stems_default_load;
        let separated = request
            .guest
            .as_ref()
            .and_then(|g| self.browser.guest_stem_file(g.guest, &request.path))
            .filter(|f| f.is_file());
        request.stems = stems::stems_to_play(&request.path, separated.as_deref(), preference, how);
        request.output_rate = self.output_rate();
        request.stream = self.stream_setup(deck);
        let generation = self.engine_state().decks[deck].generation;
        self.watch[deck] = Some(track_store::Watch::new(
            track_store::GUEST_TRACK,
            generation,
        ));
        self.decks[deck].load(request);
        self.decks[deck].stems_wanted = stems::wants_stems(preference, how);
        self.decks[deck].stems_coming = self.stems_coming(deck);
        generation
    }

    /// The drive `name` opens as a guest again (`guest`) or never.
    pub(crate) fn switch_guest_drive(&mut self, name: &str, guest: bool) {
        self.settings.not_guest_drives =
            guests::switched(&self.settings.not_guest_drives, name, guest);
    }

    /// The guest drive `name`'s tracks join the Collection list (`on`) or
    /// leave it.
    pub(crate) fn switch_guest_collection(&mut self, name: &str, on: bool) {
        self.settings.guest_collections =
            guests::switched(&self.settings.guest_collections, name, !on);
        self.browser
            .set_guest_collections(&self.settings.guest_collections);
    }

    /// The guests that left (their stems went with them).
    pub(crate) fn guests_left(&mut self) {
        for guest in self.browser.take_left_guests() {
            log::info!("guests: guest {guest} left");
        }
    }

    /// Where a guest's track on `deck` (loading, or else playing) separates
    /// to: the job's track number, the file, and its scratch stem file.
    pub(crate) fn guest_stem_place(&self, deck: usize) -> Option<(i64, PathBuf, PathBuf)> {
        let (guest, file) = self.decks[deck].coming_guest()?;
        let target = self.browser.guest_stem_file(guest.guest, file)?;
        Some((guests::stems::job_track(file), file.to_path_buf(), target))
    }
}
