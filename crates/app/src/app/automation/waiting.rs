//! The next track while it waits, which with Auto DJ is most of the
//! playing one: what makes a deck free again, a load by hand taken as the
//! next track, the transition dropped when it no longer fits what the user
//! does, and its place shown on the decks' waveforms.

use fades_engine::{Command, DECKS, DeckCommand, EngineState};

use crate::App;
use crate::automation::span::{self, MixMark};
use crate::automation::{Mode, ON_AIR_FADER, SOON_S, bars_s};

impl App {
    fn on_air(&self, d: usize, state: &EngineState) -> bool {
        state.decks[d].playing && self.mixer.status().fader[d] > ON_AIR_FADER
    }

    /// Notes the tracks that have been on air.
    pub(super) fn note_used(&mut self, state: &EngineState) {
        for d in 0..DECKS {
            if self.on_air(d, state) {
                self.automation.used[d] = Some(state.decks[d].generation);
            }
        }
    }

    /// Whether the track of `generation` on deck `d` has had its turn.
    pub(super) fn deck_used(&self, d: usize, generation: u64) -> bool {
        self.automation.used[d] == Some(generation)
    }

    /// The deck a load by hand onto `deck` is mixed out of, when Auto DJ
    /// takes it as the next track: onto the stopped deck waiting its turn
    /// (any stopped one while none waits), with a track on air elsewhere.
    pub(super) fn next_by_hand(&self, deck: usize, state: &EngineState) -> Option<usize> {
        if self.mode() != Mode::AutoDj || state.decks[deck].playing {
            return None;
        }
        let a = &self.automation;
        let waits_here = match &a.mixing {
            Some(m) => m.transition().waiting() && m.transition().incoming() == deck,
            None => a.pending[deck].is_some() || a.pending.iter().all(Option::is_none),
        };
        if !waits_here {
            return None;
        }
        self.lead_deck(deck, state)
    }

    /// Drops a transition Auto DJ has waiting that no longer fits: the
    /// user brought the next track on air or moved to another deck, or its
    /// pick left the active collections or the library.
    pub(super) fn drop_outdated(&mut self, state: &EngineState) {
        let Some(mixing) = &self.automation.mixing else {
            return;
        };
        let t = mixing.transition();
        if !mixing.planned() || !t.waiting() {
            return;
        }
        let (deck, lead) = (t.incoming(), t.lead());
        if self.on_air(deck, state) {
            // The user mixes it in: their mixer stays as it is.
            log::info!("Auto DJ: the next track was brought in by hand");
            self.automation.mixing = None;
            self.automation.loading_until = None;
            return;
        }
        let moved_on =
            lead.is_some_and(|l| !state.decks[l].playing) && self.lead_deck(deck, state).is_some();
        let track = self.decks[deck].track_id();
        let withdrawn = !state.decks[deck].playing
            && track.is_some_and(|id| {
                self.automation.picked[deck] == Some(id) && !self.browser.still_offered(id)
            });
        if withdrawn {
            self.automation.used[deck] = Some(state.decks[deck].generation);
        }
        if moved_on || withdrawn {
            self.automation.loading_until = None;
            self.cancel_mixing();
        }
    }

    /// "Cancel transition": the mixer back, the silent next track stopped,
    /// and Auto DJ's own pick given up for another.
    pub(super) fn call_off_transition(&mut self) {
        let incoming = self
            .automation
            .mixing
            .as_ref()
            .map(|m| m.transition().incoming());
        self.automation.loading_until = None;
        self.cancel_mixing();
        let Some(deck) = incoming else { return };
        let state = self.engine_state();
        if state.decks[deck].playing && !self.on_air(deck, &state) {
            self.outbox.push(Command::Deck(deck, DeckCommand::Pause));
        }
        let track = self.decks[deck].track_id();
        if track.is_some() && self.automation.picked[deck] == track {
            self.automation.used[deck] = Some(state.decks[deck].generation);
        }
    }

    /// A transition running, or starting within [`SOON_S`].
    pub(super) fn mixing_soon(&self, state: &EngineState) -> bool {
        self.automation.mixing.as_ref().is_some_and(|m| {
            let t = m.transition();
            let ahead = (t.plan().start - t.clock()).max(0.0);
            !t.waiting() || ahead * bars_s(super::master_bpm(state), 1) <= SOON_S
        })
    }

    /// Gives each deck what its waveforms show of the transition in flight.
    pub(super) fn feed_mix_marks(&mut self, state: &EngineState) {
        let mut marks = [None; DECKS];
        if let Some(mixing) = &self.automation.mixing {
            let t = mixing.transition();
            if let Some(lead) = t.lead() {
                let s = &state.decks[lead];
                if s.loaded {
                    let grid = self.deck_grid(lead, state);
                    marks[lead] = Some(MixMark::Out(span::span(t.plan(), &grid, s.duration_s)));
                }
                let next = &state.decks[t.incoming()];
                if t.waiting() && next.loaded {
                    marks[t.incoming()] = Some(MixMark::In(next.position_s));
                }
            }
        }
        for (view, mark) in self.decks.iter_mut().zip(marks) {
            view.automatic.mix = mark;
        }
    }
}
