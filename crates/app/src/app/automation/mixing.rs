//! The `AutoMix` transition wired: planned from the decks' structure when
//! the incoming track has loaded, planned again while it waits if either
//! track's drops and breaks arrive, then run bar by bar on the outgoing
//! deck. The rules are in `crate::automation::{plan, transition}`.

use fades_control::Action;
use fades_engine::{Command, DeckCommand, EngineState};

use super::master_bpm;
use crate::App;
use crate::automation::plan::{self, MixPlan, Timing};
use crate::automation::shape::Shape;
use crate::automation::transition::{Step, Transition};

/// A transition in flight.
#[derive(Debug)]
pub(super) struct Mixing {
    transition: Transition,
    timing: Timing,
    /// Where the incoming deck was sent, in its bars.
    cued: Option<f64>,
    /// How many drops and breaks each deck had when it was planned.
    known: (usize, usize),
}

impl Mixing {
    pub(super) fn cancel(&self) -> Vec<Step> {
        self.transition.cancel()
    }

    #[cfg(test)]
    pub(super) fn plan(&self) -> &MixPlan {
        self.transition.plan()
    }
}

impl App {
    /// The transition onto `deck`, which has just loaded: out of `from`
    /// (Auto DJ, on the planned bar) or out of the deck on air (on its next
    /// phrase). With nothing playing it comes in at once.
    pub(super) fn begin_mixing(&mut self, deck: usize, from: Option<usize>, state: &EngineState) {
        let timing = if from.is_some() {
            Timing::Planned
        } else {
            Timing::Next
        };
        let out = from
            .filter(|&d| state.decks[d].playing)
            .or_else(|| self.lead_deck(deck, state));
        let planned = out.and_then(|out| self.plan_mix(deck, out, timing, state));
        let (plan, transition) = if let (Some(out), Some(plan)) = (out, planned) {
            let now = self.bar_now(out, state).unwrap_or(0.0);
            let channels = self.channels(deck, out, state);
            (plan, Transition::new(deck, channels, plan, now))
        } else {
            let plan = plan::solo(self.settings.automation.ramp_bars);
            (plan, Transition::new(deck, Vec::new(), plan, 0.0))
        };
        log_plan(deck, &plan);
        self.cue_incoming(deck, plan.cue_bar, state);
        self.automation.mixing = Some(Mixing {
            transition,
            timing,
            cued: plan.cue_bar,
            known: self.known_sections(deck, out),
        });
    }

    /// The plan onto `deck` out of `out`, from both decks as they are now.
    fn plan_mix(
        &self,
        deck: usize,
        out: usize,
        timing: Timing,
        state: &EngineState,
    ) -> Option<MixPlan> {
        let (out_shape, grid) = self.deck_shape(out, state)?;
        let incoming = self
            .deck_shape(deck, state)
            .map_or_else(Shape::default, |s| s.0);
        let outgoing = plan::Outgoing {
            shape: &out_shape,
            now: grid.beat_at(state.decks[out].position_s) / 4.0,
            cue: self.mix_cue_bar(out, &grid, state),
        };
        let filter_ok = self.mixer.mixer_fx()[out].0 == 0;
        let setup = self.settings.automation.setup(filter_ok);
        Some(plan::plan(&outgoing, &incoming, setup, timing))
    }

    /// How many drops and breaks the two decks know now.
    fn known_sections(&self, deck: usize, out: Option<usize>) -> (usize, usize) {
        let count = |d: usize| self.decks[d].automatic.cues.len();
        (count(deck), out.map_or(0, count))
    }

    /// The incoming deck at its plan's start bar, else at its fade in
    /// point when it has one.
    fn cue_incoming(&mut self, deck: usize, cue_bar: Option<f64>, state: &EngineState) {
        let seconds = match cue_bar {
            Some(bar) => self.decks[deck]
                .grid(&state.decks[deck])
                .map(|g| g.time_of(bar * 4.0).max(0.0)),
            None => self.fade_in_s(deck),
        };
        if let Some(seconds) = seconds {
            self.outbox
                .push(Command::Deck(deck, DeckCommand::Seek { seconds }));
        }
    }

    pub(super) fn advance_mixing(&mut self, dt: f64, state: &EngineState) {
        self.replan_if_known(state);
        let Some(mixing) = &self.automation.mixing else {
            return;
        };
        let (deck, lead) = (mixing.transition.incoming(), mixing.transition.lead());
        if let (true, Some(lead)) = (mixing.transition.waiting(), lead) {
            let channels = self.channels(deck, lead, state);
            if let Some(mixing) = &mut self.automation.mixing {
                mixing.transition.retake(channels);
            }
        }
        let Some(mixing) = &self.automation.mixing else {
            return;
        };
        let seen = mixing
            .transition
            .lead()
            .filter(|&d| state.decks[d].playing)
            .and_then(|d| self.bar_now(d, state));
        let Some(mixing) = &mut self.automation.mixing else {
            return;
        };
        let steps = mixing.transition.advance(seen, dt, master_bpm(state));
        if mixing.transition.finished() {
            self.automation.mixing = None;
            self.automation.loading_until = None;
            log::info!("AutoMix transition complete");
        }
        self.apply_steps(steps);
    }

    /// Plans again while the incoming track waits, once either deck's
    /// drops and breaks have changed (found in the background).
    fn replan_if_known(&mut self, state: &EngineState) {
        let Some(mixing) = &self.automation.mixing else {
            return;
        };
        let (deck, out) = (mixing.transition.incoming(), mixing.transition.lead());
        let known = self.known_sections(deck, out);
        if !mixing.transition.waiting() || known == mixing.known {
            return;
        }
        let timing = mixing.timing;
        let plan = out.and_then(|out| self.plan_mix(deck, out, timing, state));
        let Some(mixing) = &mut self.automation.mixing else {
            return;
        };
        mixing.known = known;
        let Some(plan) = plan else {
            return;
        };
        mixing.transition.replan(plan);
        let moved = mixing.cued != plan.cue_bar;
        mixing.cued = plan.cue_bar;
        log_plan(deck, &plan);
        if moved {
            self.cue_incoming(deck, plan.cue_bar, state);
        }
    }

    pub(super) fn apply_steps(&mut self, steps: Vec<Step>) {
        for step in steps {
            match step {
                Step::Play(d) => self.play_synced(d),
                Step::Fader(d, v) => self.mix(Action::Volume { channel: d }, v),
                Step::BassEq(d, v) => self.mix(
                    Action::Eq {
                        channel: d,
                        band: 0,
                    },
                    v,
                ),
                Step::Filter(d, v) => self.mix(Action::Filter { channel: d }, v),
                Step::Stop(d) => self.outbox.push(Command::Deck(d, DeckCommand::Pause)),
            }
        }
    }

    /// The style of the transition in flight.
    #[cfg(test)]
    pub(crate) fn automix_plan(&self) -> Option<MixPlan> {
        self.automation.mixing.as_ref().map(|m| *m.plan())
    }
}

fn log_plan(deck: usize, plan: &MixPlan) {
    log::info!(
        "AutoMix onto deck {}: {} over {} bars, plays at bar {:.0}, bass swap at bar {:.0} ({})",
        fades_control::deck_letter(deck),
        plan.style.name(),
        plan.bars,
        plan.start,
        plan.swap,
        plan.why
    );
}
