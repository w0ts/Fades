//! The `AutoMix` transition wired: planned from the decks' structure when
//! the incoming track has loaded, planned again while it waits if either
//! track's section map arrives or is edited, then run bar by bar on the
//! outgoing deck. The rules are in `crate::automation::{plan, transition}`.

use fades_analysis::section_map::PartKind;
use fades_control::Action;
use fades_engine::{Command, DeckCommand, EngineState};

use super::master_bpm;
use crate::App;
use crate::automation::plan::{self, MixPlan, Setup, Timing};
use crate::automation::shape::Shape;
use crate::automation::transition::{Step, Transition};

/// A move of the outgoing track by more than this between two frames is a
/// seek: the transition is planned again from there.
const JUMP_BARS: f64 = 2.0;
/// A deck this close to its end has run out rather than been paused.
const END_S: f64 = 0.1;

/// What a plan was made from.
#[derive(Debug, Clone, PartialEq)]
struct Inputs {
    /// Each deck's section starts and kinds (`App::deck_sections`):
    /// incoming, then outgoing.
    sections: [Vec<(f64, Option<PartKind>)>; 2],
    /// The outgoing track's mix-out cue, in its bars.
    cue: Option<f64>,
    setup: Setup,
    /// Each deck's grid (its bar at the start and at the end) and whether
    /// its levels are there: incoming, then outgoing.
    tracks: [Option<(f64, f64, bool)>; 2],
}

/// A transition in flight.
#[derive(Debug)]
pub(super) struct Mixing {
    transition: Transition,
    timing: Timing,
    /// Where the incoming deck was sent, in its bars.
    cued: Option<f64>,
    inputs: Inputs,
    /// The outgoing track's bar at the last frame.
    seen: Option<f64>,
}

impl Mixing {
    pub(super) fn cancel(&self) -> Vec<Step> {
        self.transition.cancel()
    }

    pub(super) fn transition(&self) -> &Transition {
        &self.transition
    }

    /// Auto DJ's own: planned on the structure, not a load by hand in
    /// `AutoMix`.
    pub(super) fn planned(&self) -> bool {
        self.timing == Timing::Planned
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
            inputs: self.inputs(deck, out, state),
            seen: out.and_then(|out| self.bar_now(out, state)),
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
        Some(plan::plan(&outgoing, &incoming, self.setup(out), timing))
    }

    /// The plan settings with `out` mixed out.
    fn setup(&self, out: usize) -> Setup {
        let filter_ok = self.mixer.mixer_fx()[out].0 == 0;
        self.settings.automation.setup(filter_ok)
    }

    /// What a plan onto `deck` out of `out` is made from, now.
    fn inputs(&self, deck: usize, out: Option<usize>, state: &EngineState) -> Inputs {
        let track = |d: usize| {
            let s = &state.decks[d];
            let grid = self.decks[d].grid(s)?;
            let levels = self.decks[d].screen_info().is_some();
            Some((grid.beat_at(0.0), grid.beat_at(s.duration_s), levels))
        };
        Inputs {
            sections: [
                self.deck_sections(deck),
                out.map_or_else(Vec::new, |out| self.deck_sections(out)),
            ],
            cue: out.and_then(|out| {
                let grid = self.decks[out].grid(&state.decks[out])?;
                self.mix_cue_bar(out, grid, state)
            }),
            setup: self.setup(out.unwrap_or(deck)),
            tracks: [track(deck), out.and_then(track)],
        }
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
        self.replan_if_changed(state);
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
        // Auto DJ waits for a paused track: its bars are not counted on.
        let paused = mixing.planned()
            && mixing.transition.waiting()
            && mixing.transition.lead().is_some_and(|d| {
                let s = &state.decks[d];
                !s.playing && s.position_s < s.duration_s - END_S
            });
        let dt = if paused { 0.0 } else { dt };
        let steps = mixing.transition.advance(seen, dt, master_bpm(state));
        if mixing.transition.finished() {
            self.automation.mixing = None;
            self.automation.loading_until = None;
            log::info!("AutoMix transition complete");
        }
        self.apply_steps(steps);
    }

    /// Plans again while the incoming track waits, once either deck's
    /// section map has changed (found in the background, or edited by the
    /// user); for Auto
    /// DJ, whose plan waits for long, also when anything else the plan was
    /// made from has, or the outgoing track was moved.
    fn replan_if_changed(&mut self, state: &EngineState) {
        let Some(mixing) = &self.automation.mixing else {
            return;
        };
        let (deck, out) = (mixing.transition.incoming(), mixing.transition.lead());
        if !mixing.transition.waiting() {
            return;
        }
        let inputs = self.inputs(deck, out, state);
        let now = out.and_then(|out| self.bar_now(out, state));
        let moved_to = now.filter(|now| {
            mixing.planned() && mixing.seen.is_some_and(|was| (now - was).abs() > JUMP_BARS)
        });
        let changed = if mixing.planned() {
            inputs != mixing.inputs || moved_to.is_some()
        } else {
            inputs.sections != mixing.inputs.sections
        };
        let timing = mixing.timing;
        let plan = out
            .filter(|_| changed)
            .and_then(|out| self.plan_mix(deck, out, timing, state));
        let Some(mixing) = &mut self.automation.mixing else {
            return;
        };
        mixing.seen = now;
        mixing.inputs = inputs;
        if let Some(now) = moved_to {
            mixing.transition.reclock(now);
        }
        let Some(plan) = plan.filter(|plan| plan != mixing.transition.plan()) else {
            return;
        };
        mixing.transition.replan(plan);
        let recue = mixing.cued != plan.cue_bar;
        mixing.cued = plan.cue_bar;
        log_plan(deck, &plan);
        // Not while the user listens to it.
        if recue && !state.decks[deck].playing {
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
        self.automation
            .mixing
            .as_ref()
            .map(|m| *m.transition().plan())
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
