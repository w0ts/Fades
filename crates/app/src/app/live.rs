use fades_engine::{Command, DECKS, DeckCommand, EngineState};

use crate::App;
use crate::dn2::box_settings::{self, BoxSettings, LatencyParts};
use crate::sample_view::DeckKind;

const NO_INPUT: (u16, u16) = (u16::MAX, u16::MAX);
/// The block a DN2 deck is sized for when the sound card does not say.
const DN2_BLOCK: u32 = 512;

impl App {
    pub(crate) fn set_live(&mut self, deck: usize, on: bool, state: &EngineState) {
        if deck >= DECKS || self.decks[deck].live == on {
            return;
        }
        if on {
            if state.decks[deck].playing {
                let notice = crate::deck_informer::Notice::live_input_locked();
                crate::toast::warning(crate::deck_informer::toast_text(deck, &notice));
                self.decks[deck].notify(notice);
                return;
            }
            if self.deck_kind(deck) != DeckKind::Track {
                self.set_deck_kind(deck, DeckKind::Track);
            }
            // A deck plays one input: no DN2 either.
            let off = self.dn2.set(deck, false);
            self.outbox.extend(off);
            self.outbox.push(Command::Deck(deck, DeckCommand::Pause));
            self.outbox.push(Command::Deck(deck, DeckCommand::Unload));
            // A deck plays one input: its timecode goes off.
            self.settings.timecode.decks[deck].on = false;
        }
        self.decks[deck].live = on;
        self.send_inputs();
    }

    pub(crate) fn set_deck_type(
        &mut self,
        deck: usize,
        deck_type: crate::status::DeckType,
        state: &EngineState,
    ) {
        use crate::status::DeckType;
        if deck >= DECKS {
            return;
        }
        // Only a DVS deck keeps its timecode on (Live Input turns it off
        // once the input is on).
        if matches!(deck_type, DeckType::Track | DeckType::Sample) {
            self.settings.timecode.decks[deck].on = false;
        }
        if deck_type != DeckType::Overbridge {
            let off = self.dn2.set(deck, false);
            self.outbox.extend(off);
        }
        match deck_type {
            DeckType::Overbridge => self.set_dn2(deck, state),
            DeckType::Track => {
                self.set_live(deck, false, state);
                self.set_deck_kind(deck, DeckKind::Track);
            }
            DeckType::Sample => {
                self.set_live(deck, false, state);
                self.set_deck_kind(deck, DeckKind::SampleDeck);
            }
            DeckType::LiveInput => self.set_live(deck, true, state),
            DeckType::Timecode => self.set_timecode(deck, true, state),
        }
    }

    /// Makes `deck` a DN2 deck: no input, no timecode, a track deck's
    /// place, then the DN2's session.
    fn set_dn2(&mut self, deck: usize, state: &EngineState) {
        self.set_live(deck, false, state);
        self.settings.timecode.decks[deck].on = false;
        if self.deck_kind(deck) != DeckKind::Track {
            self.set_deck_kind(deck, DeckKind::Track);
        }
        let on = self.dn2.set(deck, true);
        self.outbox.extend(on);
    }

    /// The DN2 decks' news, once a frame: decks built for the engine, what
    /// each deck shows, whether a DN2 is there to offer.
    pub(crate) fn poll_dn2(&mut self) {
        let output = self.engine.as_ref().ok().map(|e| {
            let info = e.info();
            (info.sample_rate, info.buffer_frames.unwrap_or(DN2_BLOCK))
        });
        let commands = self.dn2.poll(output);
        self.outbox.extend(commands);
        self.poll_box_snapshots();
        let offered = self.dn2.available();
        let latencies = self.engine.as_mut().ok().map(|e| {
            let controller = e.controller();
            let output = controller.stats().output_latency;
            (
                std::array::from_fn::<_, DECKS, _>(|d| controller.dn2_latency(d)),
                output,
            )
        });
        for d in 0..DECKS {
            let settings = self.overbridge_settings(d);
            let mut tight = false;
            if let Some((id, wishes)) = self.dn2.chosen(d) {
                let tuning = settings.tuning(id.is_digitone_ii(), wishes);
                tight = tuning.tight_starts;
                self.outbox.extend(self.dn2.tune(d, tuning));
            }
            let latency =
                latencies.and_then(|(decks, output)| LatencyParts::of(decks[d], tight, output));
            let look = self.dn2.look(d).map(|look| crate::dn2::Look {
                settings,
                latency,
                ..look
            });
            self.decks[d].dn2 = crate::dn2::DeckDn2 { look, offered };
        }
    }

    /// Deck `d`'s box's settings (the defaults without a box).
    fn overbridge_settings(&self, d: usize) -> BoxSettings {
        self.dn2
            .chosen(d)
            .map_or_else(BoxSettings::default, |(id, _)| {
                box_settings::of(&self.settings.overbridge, id)
            })
    }

    /// An Overbridge deck's settings changed in its panels: kept for its
    /// box (the engine's deck takes them at the next poll).
    pub(crate) fn set_overbridge_settings(&mut self, deck: usize, settings: BoxSettings) {
        let Some((id, _)) = self.dn2.chosen(deck) else {
            return;
        };
        let key = box_settings::key(id);
        self.settings.overbridge.insert(key, settings.clamped());
    }

    pub(crate) fn toggle_live_input(&mut self, deck: usize, state: &EngineState) {
        if deck >= DECKS {
            return;
        }
        if self.decks[deck].live {
            self.set_live(deck, false, state);
            if deck >= 2 {
                self.set_deck_kind(deck, DeckKind::SampleDeck);
            }
        } else {
            self.set_live(deck, true, state);
        }
    }

    /// An input picked in a live input deck's panel feeds that deck from
    /// now on (the same setting as in the audio settings).
    pub(crate) fn apply_picked_input(&mut self) {
        for deck in 0..DECKS.min(self.decks.len()) {
            let picked = self.decks[deck]
                .live_view
                .as_mut()
                .and_then(|view| view.take_pick());
            if let Some(crate::mixer_view::Picked(routing)) = picked {
                self.settings.input_routing.decks[deck] = routing;
                self.send_inputs();
            }
        }
    }

    pub(crate) fn send_inputs(&mut self) {
        let routing = self.settings.input_routing;
        for d in 0..DECKS {
            let input = self.decks[d]
                .live
                .then(|| routing.decks[d].unwrap_or(NO_INPUT));
            self.outbox.push(Command::LiveInput(d, input));
        }
        self.outbox.push(Command::SendInput(routing.send));
    }
}
