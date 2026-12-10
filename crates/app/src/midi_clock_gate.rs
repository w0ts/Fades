//! When the MIDI clock goes out: it starts with the first playing deck and
//! stops once every deck has been silent for the chosen time.

use std::time::{Duration, Instant};

/// What the clock should do after looking at the decks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Keep,
    Start,
    Stop,
}

#[derive(Debug, Default)]
pub struct ClockGate {
    playing: bool,
    /// When the last deck stopped, while the clock still runs.
    idle_since: Option<Instant>,
}

impl ClockGate {
    /// Looks at the decks at `now`: a deck starts playing and the clock
    /// starts; none has played for `stop_after` and the clock stops. Between
    /// the two, nothing changes, so a hand-made start or stop stays.
    pub fn step(&mut self, any_playing: bool, now: Instant, stop_after: Duration) -> Step {
        if any_playing {
            self.idle_since = None;
            return if std::mem::replace(&mut self.playing, true) {
                Step::Keep
            } else {
                Step::Start
            };
        }
        if std::mem::replace(&mut self.playing, false) {
            self.idle_since = Some(now);
        }
        match self.idle_since {
            Some(since) if now.saturating_duration_since(since) >= stop_after => {
                self.idle_since = None;
                Step::Stop
            }
            _ => Step::Keep,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(10);

    #[test]
    fn the_clock_starts_with_the_first_deck_and_stops_after_the_wait() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut gate = ClockGate::default();
        assert_eq!(gate.step(false, at(0), WAIT), Step::Keep, "nothing plays");
        assert_eq!(gate.step(true, at(1), WAIT), Step::Start);
        assert_eq!(gate.step(true, at(2), WAIT), Step::Keep);
        assert_eq!(gate.step(false, at(3), WAIT), Step::Keep, "stopped now");
        assert_eq!(gate.step(false, at(12), WAIT), Step::Keep, "9 s of 10");
        assert_eq!(gate.step(false, at(13), WAIT), Step::Stop);
        assert_eq!(gate.step(false, at(60), WAIT), Step::Keep, "stopped once");
    }

    #[test]
    fn playing_again_inside_the_wait_keeps_the_clock_running() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut gate = ClockGate::default();
        gate.step(true, at(0), WAIT);
        gate.step(false, at(1), WAIT);
        assert_eq!(gate.step(true, at(5), WAIT), Step::Start, "starts again");
        assert_eq!(gate.step(false, at(6), WAIT), Step::Keep);
        assert_eq!(
            gate.step(false, at(15), WAIT),
            Step::Keep,
            "wait began at 6"
        );
        assert_eq!(gate.step(false, at(16), WAIT), Step::Stop);
    }
}
