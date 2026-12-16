//! Fades Share and Fades Sync, once a frame: the switches and the deck's
//! state go to the managers, and what they finished comes back (what a
//! person shared, in the library's RECEIVED; a forgotten person's rows
//! leaving it).

use std::time::Instant;

use eframe::egui;

use crate::App;
use crate::controls::sync::{for_sharing, label_of};
use crate::wifi_sync::request::{self, Request};

impl App {
    pub(crate) fn tick_wifi_sync(&mut self, ctx: &egui::Context) {
        if self.rests_for_move() {
            return;
        }
        self.tick_backup(ctx);
        self.tick_fades_sync(ctx);
        // A deck that plays, a timecode record included: a full sync waits.
        let playing = self.playing.contains(&true);
        // Fades Sync has a device to sync with: every track needs its identity.
        let identify = !self.settings.fades_sync.active().is_empty();
        self.wifi
            .borrow_mut()
            .use_pace(&self.browser.background_pace());
        let outcome = self.wifi.borrow_mut().tick(
            &self.settings.wifi_sync,
            playing,
            identify,
            Instant::now(),
        );
        if let Some(sentence) = &outcome.receive_expired {
            // The time ran out: the switch goes off by itself, and the person is told.
            self.settings.wifi_sync.receive_until = 0;
            crate::toast::info(sentence.clone());
        }
        for asked in request::take() {
            self.begin_send(asked);
        }
        for device in &outcome.forgotten {
            self.browser.forget_remote(device);
        }
        if outcome.audio_added || outcome.lists_changed {
            // New tracks joined the library: its list and the matches with
            // the computers' tracks are read again.
            self.browser.refresh_soon();
        }
        if outcome.pulled || outcome.audio_added {
            self.browser.refresh_remote();
        }
        self.show_wifi_popups(ctx);
    }

    /// "Send to…" was chosen on a playlist or a mapping table.
    fn begin_send(&mut self, asked: Request) {
        match asked {
            Request::Playlist(node_id) => self.wifi.borrow_mut().begin_send_playlist(node_id),
            Request::Tracks(node_id) => self.wifi.borrow_mut().begin_send_tracks(node_id),
            Request::Mapping(key) => {
                let text = self
                    .controls
                    .as_ref()
                    .and_then(|c| c.sync_items().into_iter().find(|i| i.key == key))
                    .map(|i| i.text);
                // The personal-data check is the one the share used: the
                // receiver checks again before it puts anything in.
                let refused = match text {
                    Some(text) => for_sharing(&text).err(),
                    None => Some("this table is not there any more".to_owned()),
                };
                self.wifi
                    .borrow_mut()
                    .begin_send_mapping(&key, &label_of(&key), refused);
            }
        }
    }
}
