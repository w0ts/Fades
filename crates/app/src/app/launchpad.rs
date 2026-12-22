//! The app's side of a Launchpad on the Wishes deck (`crate::launchpad`):
//! once a frame, what the Launchpad thread needs to know, and the deck's
//! play commands it asked for, sent as the deck's own play button sends
//! them.

use fades_engine::EngineState;
use fades_launchpad::host::Facts;

use crate::App;

impl App {
    /// The Launchpad, once a frame.
    pub(crate) fn poll_launchpad(&mut self, state: &EngineState) {
        let wishes = self.dn2.wishes_line();
        let playing = wishes.as_ref().is_some_and(|(d, _)| self.dn2.playing[*d]);
        let facts = Facts {
            playing,
            tick16: crate::launchpad::tick16(playing, state.sync.clock_beat),
            peers: self.link_peers > 0,
        };
        let taken = self.controller_ports();
        let commands = self.launchpads.tick(wishes, facts, &taken);
        self.outbox.extend(commands);
        // A page's setting changed on the Launchpad: saved with the rest.
        let prefs = self.launchpads.prefs_bytes();
        if prefs != self.settings.launchpad {
            self.settings.launchpad = prefs;
        }
    }

    /// The MIDI ports the person's DJ controllers use.
    fn controller_ports(&self) -> Vec<String> {
        self.controls.as_ref().map_or_else(Vec::new, |c| {
            c.set
                .midi_inputs
                .iter()
                .chain(&c.set.midi_outputs)
                .cloned()
                .collect()
        })
    }
}
