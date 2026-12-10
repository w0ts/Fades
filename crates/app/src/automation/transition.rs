//! The automatic transition as it runs: its steps follow the outgoing
//! track's bars (read from its deck while it plays, else counted at the
//! tempo), so they sit on the phrase the plan chose.
//!
//! Pure: the app reads the bar, carries out the [`Step`]s and, to cancel,
//! the steps of [`Transition::cancel`], which put the mixer back.

use super::plan::MixPlan;
use super::{EQ_CENTRE, EQ_KILL, bars_s};

/// How far up the filter of an outgoing track sweeps (0.5 is open, 1 the
/// full high-pass).
pub const FILTER_TOP: f32 = 0.85;

/// A change the transition makes to the mixer or a deck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Sync and play the incoming deck.
    Play(usize),
    Fader(usize, f32),
    BassEq(usize, f32),
    Filter(usize, f32),
    Stop(usize),
}

/// A channel mixed out, as it was before the transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Channel {
    pub deck: usize,
    pub fader: f32,
    pub bass: f32,
    pub filter: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Waiting,
    Rising,
    Tail,
    Done,
}

/// One transition onto deck `incoming`.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    incoming: usize,
    outgoing: Vec<Channel>,
    plan: MixPlan,
    /// The outgoing track's bar as last seen.
    clock: f64,
    stage: Stage,
    level: f32,
}

impl Transition {
    /// The transition of `plan`, the outgoing track now at bar `now`.
    pub fn new(incoming: usize, outgoing: Vec<Channel>, plan: MixPlan, now: f64) -> Self {
        Self {
            incoming,
            outgoing,
            plan,
            clock: now,
            stage: Stage::Waiting,
            level: 0.0,
        }
    }

    pub fn plan(&self) -> &MixPlan {
        &self.plan
    }

    /// The outgoing track's bar as last seen.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    pub fn incoming(&self) -> usize {
        self.incoming
    }

    /// The deck whose bars it follows.
    pub fn lead(&self) -> Option<usize> {
        self.outgoing.first().map(|c| c.deck)
    }

    /// The incoming track has not started yet: the plan may still change.
    pub fn waiting(&self) -> bool {
        self.stage == Stage::Waiting
    }

    pub fn finished(&self) -> bool {
        self.stage == Stage::Done
    }

    /// A newer plan, taken while the incoming track waits.
    pub fn replan(&mut self, plan: MixPlan) {
        if self.waiting() {
            self.plan = plan;
        }
    }

    /// The outgoing track was moved to bar `now` while the incoming one
    /// waits: the bars are counted from there.
    pub fn reclock(&mut self, now: f64) {
        if self.waiting() {
            self.clock = now;
        }
    }

    /// The outgoing channels as they are now, taken while the incoming
    /// track waits (the user may still move them).
    pub fn retake(&mut self, outgoing: Vec<Channel>) {
        if self.waiting() {
            self.outgoing = outgoing;
        }
    }

    /// Moves on to the outgoing bar `seen` (read off its deck), else by
    /// `dt_s` at `bpm`; the bar never goes back.
    pub fn advance(&mut self, seen: Option<f64>, dt_s: f64, bpm: f64) -> Vec<Step> {
        self.clock = match seen {
            Some(bar) => self.clock.max(bar),
            None => self.clock + dt_s / bars_s(bpm, 1),
        };
        let mut out = Vec::new();
        loop {
            let before = self.stage;
            match self.stage {
                Stage::Waiting => self.wait(&mut out),
                Stage::Rising => self.rise(&mut out),
                Stage::Tail => self.fade(&mut out),
                Stage::Done => {}
            }
            if self.stage == before {
                return out;
            }
        }
    }

    fn wait(&mut self, out: &mut Vec<Step>) {
        if self.clock >= self.plan.start {
            out.push(Step::Play(self.incoming));
            self.stage = Stage::Rising;
        }
    }

    fn rise(&mut self, out: &mut Vec<Step>) {
        let level = share(self.clock, self.plan.rise_from, self.plan.swap);
        if (level - self.level).abs() > f32::EPSILON {
            self.level = level;
            out.push(Step::Fader(self.incoming, level));
        }
        if self.clock < self.plan.swap {
            return;
        }
        out.push(Step::Fader(self.incoming, 1.0));
        out.push(Step::BassEq(self.incoming, EQ_CENTRE));
        out.extend(self.outgoing.iter().map(|c| Step::BassEq(c.deck, EQ_KILL)));
        self.stage = if self.outgoing.is_empty() {
            Stage::Done
        } else {
            Stage::Tail
        };
    }

    fn fade(&mut self, out: &mut Vec<Step>) {
        let end = self.plan.swap + self.plan.tail;
        let u = share(self.clock, self.plan.swap, end);
        for c in &self.outgoing {
            out.push(Step::Fader(c.deck, c.fader * (1.0 - u)));
            if self.plan.filter {
                out.push(Step::Filter(c.deck, c.filter + (FILTER_TOP - c.filter) * u));
            }
        }
        if self.clock < end {
            return;
        }
        for c in &self.outgoing {
            out.push(Step::Stop(c.deck));
            out.push(Step::BassEq(c.deck, c.bass));
            if self.plan.filter {
                out.push(Step::Filter(c.deck, c.filter));
            }
        }
        self.stage = Stage::Done;
    }

    /// The steps that put the mixer back when the transition is called off:
    /// before the swap the outgoing tracks stay on air as they were and the
    /// incoming one goes back down; after it the incoming one stays at full
    /// and the outgoing ones are faded out. EQ and filter go back either
    /// way.
    pub fn cancel(&self) -> Vec<Step> {
        if self.stage == Stage::Done {
            return Vec::new();
        }
        let swapped = self.stage == Stage::Tail;
        let mut out = vec![
            Step::Fader(self.incoming, if swapped { 1.0 } else { 0.0 }),
            Step::BassEq(self.incoming, EQ_CENTRE),
        ];
        for c in &self.outgoing {
            out.push(Step::Fader(c.deck, if swapped { 0.0 } else { c.fader }));
            out.push(Step::BassEq(c.deck, c.bass));
            out.push(Step::Filter(c.deck, c.filter));
        }
        out
    }
}

/// How far `clock` is from `from` to `to`, 0 to 1.
fn share(clock: f64, from: f64, to: f64) -> f32 {
    if to <= from {
        return if clock >= to { 1.0 } else { 0.0 };
    }
    ((clock - from) / (to - from)).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::super::plan::Style;
    use super::*;

    fn plan(start: f64, rise_from: f64, swap: f64, tail: f64, filter: bool) -> MixPlan {
        MixPlan {
            style: Style::FilterOut,
            bars: 8,
            cue_bar: Some(0.0),
            start,
            rise_from,
            swap,
            tail,
            filter,
            why: "",
        }
    }

    fn out_channel() -> Channel {
        Channel {
            deck: 0,
            fader: 0.8,
            bass: 0.6,
            filter: 0.5,
        }
    }

    #[test]
    fn the_incoming_track_waits_for_its_bar_then_rises_to_the_swap() {
        let mut t = Transition::new(
            1,
            vec![out_channel()],
            plan(16.0, 16.0, 24.0, 4.0, false),
            10.0,
        );
        assert_eq!(t.advance(Some(15.9), 0.0, 120.0), []);
        assert!(t.waiting());
        let steps = t.advance(Some(16.0), 0.0, 120.0);
        assert_eq!(steps, [Step::Play(1)]);
        assert_eq!(t.advance(Some(20.0), 0.0, 120.0), [Step::Fader(1, 0.5)]);
        assert_eq!(t.advance(Some(19.0), 0.0, 120.0), [], "never back");
        let swap = t.advance(Some(24.0), 0.0, 120.0);
        assert!(swap.contains(&Step::Fader(1, 1.0)));
        assert!(swap.contains(&Step::BassEq(1, EQ_CENTRE)));
        assert!(swap.contains(&Step::BassEq(0, EQ_KILL)));
        assert!(swap.contains(&Step::Fader(0, 0.8)), "the fade starts");
    }

    #[test]
    fn the_outgoing_track_fades_with_its_filter_then_stops_and_comes_back() {
        let mut t = Transition::new(
            1,
            vec![out_channel()],
            plan(16.0, 16.0, 24.0, 4.0, true),
            16.0,
        );
        t.advance(Some(24.0), 0.0, 120.0);
        let half = t.advance(Some(26.0), 0.0, 120.0);
        assert!(half.contains(&Step::Fader(0, 0.4)));
        let mid = 0.5 + (FILTER_TOP - 0.5) * 0.5;
        assert!(half.contains(&Step::Filter(0, mid)));
        let end = t.advance(Some(28.0), 0.0, 120.0);
        assert!(end.contains(&Step::Stop(0)));
        assert!(end.contains(&Step::BassEq(0, 0.6)), "its own bass back");
        assert!(end.contains(&Step::Filter(0, 0.5)), "the filter open again");
        assert!(t.finished());
    }

    #[test]
    fn without_a_bar_to_read_the_clock_counts_at_the_tempo() {
        // 120 BPM: a bar is 2 s.
        let mut t = Transition::new(0, Vec::new(), plan(0.0, 0.0, 2.0, 0.0, false), 0.0);
        assert_eq!(t.advance(None, 0.0, 120.0), [Step::Play(0)]);
        assert_eq!(t.advance(None, 2.0, 120.0), [Step::Fader(0, 0.5)]);
        let end = t.advance(None, 2.0, 120.0);
        assert!(end.contains(&Step::BassEq(0, EQ_CENTRE)));
        assert!(t.finished(), "nothing to fade out");
    }

    #[test]
    fn a_late_bar_runs_every_stage_it_passed() {
        let mut t = Transition::new(
            1,
            vec![out_channel()],
            plan(16.0, 16.0, 24.0, 4.0, false),
            0.0,
        );
        let steps = t.advance(Some(40.0), 0.0, 120.0);
        assert_eq!(steps[0], Step::Play(1));
        assert!(steps.contains(&Step::Stop(0)));
        assert!(t.finished());
    }

    #[test]
    fn cancel_puts_the_mixer_back_before_and_after_the_swap() {
        let mut t = Transition::new(
            1,
            vec![out_channel()],
            plan(16.0, 16.0, 24.0, 4.0, true),
            16.0,
        );
        t.advance(Some(20.0), 0.0, 120.0);
        let before = t.cancel();
        assert!(before.contains(&Step::Fader(1, 0.0)));
        assert!(before.contains(&Step::BassEq(1, EQ_CENTRE)));
        assert!(before.contains(&Step::Fader(0, 0.8)));
        assert!(before.contains(&Step::BassEq(0, 0.6)));
        assert!(before.contains(&Step::Filter(0, 0.5)));
        t.advance(Some(25.0), 0.0, 120.0);
        let after = t.cancel();
        assert!(after.contains(&Step::Fader(1, 1.0)));
        assert!(after.contains(&Step::Fader(0, 0.0)));
        assert!(after.contains(&Step::Filter(0, 0.5)));
        t.advance(Some(30.0), 0.0, 120.0);
        assert_eq!(t.cancel(), [], "done: nothing to put back");
    }

    #[test]
    fn a_new_plan_is_taken_only_while_waiting() {
        let mut t = Transition::new(
            1,
            vec![out_channel()],
            plan(16.0, 16.0, 24.0, 4.0, false),
            0.0,
        );
        t.replan(plan(8.0, 8.0, 12.0, 4.0, false));
        assert!((t.plan().start - 8.0).abs() < 1e-9);
        t.advance(Some(8.0), 0.0, 120.0);
        t.replan(plan(32.0, 32.0, 40.0, 4.0, false));
        assert!((t.plan().start - 8.0).abs() < 1e-9);
        assert_eq!((t.incoming(), t.lead()), (1, Some(0)));
        let moved = Channel {
            fader: 0.3,
            ..out_channel()
        };
        t.retake(vec![moved]);
        let fade = t.advance(Some(12.0), 0.0, 120.0);
        assert!(
            fade.contains(&Step::Fader(0, 0.8)),
            "taken before it started"
        );
    }
}
