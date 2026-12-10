//! Idle sleep: on battery, when nothing has played, nothing has been heard
//! and nobody has touched the app for five minutes, the app sleeps. The audio
//! stream is closed, the screen only beats about once a second, the
//! background work and the network wait. Any input, or a deck starting,
//! wakes it at once.
//!
//! This is the rule, pure: [`Machine`] is told the facts each frame
//! ([`Inputs`]) and answers with a [`Step`]. What sleeping and waking do is
//! the wiring's (`app::sleep`). [`Hold`] is how the background workers wait
//! while the app sleeps.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long nothing may happen before the app sleeps.
pub(crate) const IDLE_AFTER: Duration = Duration::from_mins(5);

/// The master output counts as silent below this peak: -40 dBFS.
pub(crate) const QUIET_LEVEL: f32 = 0.01;

/// While the app sleeps, the screen repaints this often (the clock, the
/// status) and the wiring looks for a reason to wake.
pub(crate) const HEARTBEAT: Duration = Duration::from_secs(1);

/// How often the power source is read (a read is a call to the system).
pub(crate) const POWER_CHECK: Duration = Duration::from_secs(15);

/// The level of `peak` (the larger of the two channels) in dBFS; silence is
/// negative infinity.
#[cfg(test)]
pub(crate) fn level_db(peak: [f32; 2]) -> f32 {
    20.0 * peak[0].max(peak[1]).log10()
}

/// Whether the master output is quiet enough to count as silence.
pub(crate) fn quiet(peak: [f32; 2]) -> bool {
    // A peak that is not a number is not quiet.
    peak[0].max(peak[1]) < QUIET_LEVEL
}

/// What the rule needs to know now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Inputs {
    pub now: Instant,
    /// A deck, sample deck, drum machine, loop or live input is playing.
    pub playing: bool,
    /// The master output's peak, left and right.
    pub peak: [f32; 2],
    /// When the person last touched the app, by any control.
    pub last_input: Instant,
    pub on_battery: bool,
    /// A recording is running (it does not keep the app awake).
    pub recording: bool,
}

/// Why the app wakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wake {
    Input,
    Playing,
    /// The charger was plugged in.
    Mains,
}

/// What to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Stay,
    /// Go to sleep; a recording is finished first, as if it was stopped.
    Sleep {
        stop_recording: bool,
    },
    Wake(Wake),
}

/// Awake or asleep, and since when everything has been quiet.
#[derive(Debug, Default)]
pub(crate) struct Machine {
    /// While awake: since when nothing played, nothing was heard and the
    /// charger was out.
    quiet_since: Option<Instant>,
    /// While asleep: since when.
    slept: Option<Instant>,
}

impl Machine {
    pub(crate) fn asleep(&self) -> bool {
        self.slept.is_some()
    }

    /// The wiring went to sleep.
    pub(crate) fn enter(&mut self, now: Instant) {
        self.slept = Some(now);
        self.quiet_since = None;
    }

    /// The wiring woke up.
    pub(crate) fn leave(&mut self) {
        self.slept = None;
        self.quiet_since = None;
    }

    /// The answer for this frame. It changes nothing but the quiet time: the
    /// wiring calls [`Machine::enter`] or [`Machine::leave`] once it has
    /// done what the step says.
    pub(crate) fn decide(&mut self, i: &Inputs) -> Step {
        if let Some(slept) = self.slept {
            return if i.last_input > slept {
                Step::Wake(Wake::Input)
            } else if i.playing {
                Step::Wake(Wake::Playing)
            } else if !i.on_battery {
                Step::Wake(Wake::Mains)
            } else {
                Step::Stay
            };
        }
        if i.playing || !quiet(i.peak) || !i.on_battery {
            self.quiet_since = None;
            return Step::Stay;
        }
        let since = *self.quiet_since.get_or_insert(i.now);
        // A touch starts the five minutes again.
        let idle_from = since.max(i.last_input);
        if i.now.saturating_duration_since(idle_from) >= IDLE_AFTER {
            Step::Sleep {
                stop_recording: i.recording,
            }
        } else {
            Step::Stay
        }
    }
}

/// Where background workers wait while the app sleeps. Cloned into each
/// queue's threads; a worker calls [`Hold::wait`] before it takes its next
/// piece of work, so what runs finishes and nothing new starts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hold(Arc<(Mutex<bool>, Condvar)>);

impl Hold {
    pub(crate) fn set(&self, held: bool) {
        let (flag, wake) = &*self.0;
        *flag.lock().unwrap_or_else(PoisonError::into_inner) = held;
        if !held {
            wake.notify_all();
        }
    }

    #[cfg(test)]
    pub(crate) fn held(&self) -> bool {
        let (flag, _) = &*self.0;
        *flag.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns at once while nothing is held; else when it is released.
    pub(crate) fn wait(&self) {
        let (flag, wake) = &*self.0;
        let held = flag.lock().unwrap_or_else(PoisonError::into_inner);
        drop(
            wake.wait_while(held, |held| *held)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, s: u64) -> Instant {
        start + Duration::from_secs(s)
    }

    /// Quiet, unplugged, untouched since `start`, at `s` seconds.
    fn idle(start: Instant, s: u64) -> Inputs {
        Inputs {
            now: at(start, s),
            playing: false,
            peak: [0.0; 2],
            last_input: start,
            on_battery: true,
            recording: false,
        }
    }

    #[test]
    fn five_minutes_of_quiet_on_battery_send_it_to_sleep() {
        let start = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.decide(&idle(start, 0)), Step::Stay);
        assert_eq!(m.decide(&idle(start, 299)), Step::Stay);
        assert_eq!(
            m.decide(&idle(start, 300)),
            Step::Sleep {
                stop_recording: false
            },
            "the boundary itself sleeps"
        );
    }

    #[test]
    fn the_five_minutes_count_from_the_first_quiet_frame() {
        let start = Instant::now();
        let mut m = Machine::default();
        // The app ran loud for a while; quiet begins at 100 s.
        let mut loud = idle(start, 50);
        loud.playing = true;
        assert_eq!(m.decide(&loud), Step::Stay);
        assert_eq!(m.decide(&idle(start, 100)), Step::Stay);
        assert_eq!(m.decide(&idle(start, 399)), Step::Stay);
        assert!(matches!(m.decide(&idle(start, 400)), Step::Sleep { .. }));
    }

    #[test]
    fn playing_resets_the_time() {
        let start = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.decide(&idle(start, 0)), Step::Stay);
        let mut playing = idle(start, 200);
        playing.playing = true;
        assert_eq!(m.decide(&playing), Step::Stay);
        assert_eq!(m.decide(&idle(start, 201)), Step::Stay);
        assert_eq!(m.decide(&idle(start, 500)), Step::Stay, "300 s not yet");
        assert!(matches!(m.decide(&idle(start, 501)), Step::Sleep { .. }));
    }

    #[test]
    fn a_touch_starts_the_five_minutes_again() {
        let start = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.decide(&idle(start, 0)), Step::Stay);
        let mut touched = idle(start, 290);
        touched.last_input = at(start, 290);
        assert_eq!(m.decide(&touched), Step::Stay);
        let mut later = idle(start, 589);
        later.last_input = at(start, 290);
        assert_eq!(m.decide(&later), Step::Stay);
        later.now = at(start, 590);
        assert!(matches!(m.decide(&later), Step::Sleep { .. }));
    }

    #[test]
    fn plugged_in_never_sleeps() {
        let start = Instant::now();
        let mut m = Machine::default();
        for s in [0, 300, 3_000, 100_000] {
            let mut i = idle(start, s);
            i.on_battery = false;
            assert_eq!(m.decide(&i), Step::Stay);
        }
    }

    #[test]
    fn plugging_in_for_a_moment_starts_the_time_again() {
        let start = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.decide(&idle(start, 0)), Step::Stay);
        let mut plugged = idle(start, 250);
        plugged.on_battery = false;
        assert_eq!(m.decide(&plugged), Step::Stay);
        assert_eq!(m.decide(&idle(start, 251)), Step::Stay);
        assert_eq!(m.decide(&idle(start, 550)), Step::Stay);
        assert!(matches!(m.decide(&idle(start, 551)), Step::Sleep { .. }));
    }

    #[test]
    fn the_level_decides_at_minus_forty_decibels() {
        assert!((level_db([0.01, 0.0]) + 40.0).abs() < 1e-3);
        assert!(quiet([0.0099, 0.0099]));
        assert!(!quiet([0.0101, 0.0]));
        assert!(!quiet([0.0, 0.0101]), "either side");
        assert!(!quiet([0.01, 0.0]), "exactly -40 dB is not under it");
        assert!(!quiet([f32::NAN, 0.5]));
        let start = Instant::now();
        let mut m = Machine::default();
        let mut over = idle(start, 0);
        over.peak = [0.0101, 0.0];
        assert_eq!(m.decide(&over), Step::Stay);
        let mut under = idle(start, 1);
        under.peak = [0.0099, 0.0];
        assert_eq!(m.decide(&under), Step::Stay);
        under.now = at(start, 301);
        assert!(matches!(m.decide(&under), Step::Sleep { .. }));
        let mut tail = idle(start, 600);
        tail.peak = [0.0, 0.02];
        assert_eq!(
            m.decide(&tail),
            Step::Stay,
            "a tail over the level wakes the clock"
        );
    }

    #[test]
    fn a_recording_does_not_keep_it_awake_and_is_stopped() {
        let start = Instant::now();
        let mut m = Machine::default();
        let mut i = idle(start, 0);
        i.recording = true;
        assert_eq!(m.decide(&i), Step::Stay);
        i.now = at(start, 300);
        assert_eq!(
            m.decide(&i),
            Step::Sleep {
                stop_recording: true
            }
        );
    }

    #[test]
    fn asleep_it_wakes_on_input_playing_or_the_charger() {
        let start = Instant::now();
        let mut m = Machine::default();
        m.enter(at(start, 300));
        assert!(m.asleep());
        assert_eq!(m.decide(&idle(start, 4_000)), Step::Stay, "nothing woke it");
        let mut touched = idle(start, 4_001);
        touched.last_input = at(start, 4_001);
        assert_eq!(m.decide(&touched), Step::Wake(Wake::Input));
        let mut play = idle(start, 4_002);
        play.playing = true;
        assert_eq!(m.decide(&play), Step::Wake(Wake::Playing));
        let mut plugged = idle(start, 4_003);
        plugged.on_battery = false;
        assert_eq!(m.decide(&plugged), Step::Wake(Wake::Mains));
        m.leave();
        assert!(!m.asleep());
        // Awake again, the five minutes start over.
        assert_eq!(m.decide(&idle(start, 4_010)), Step::Stay);
        assert_eq!(m.decide(&idle(start, 4_309)), Step::Stay);
        assert!(matches!(m.decide(&idle(start, 4_310)), Step::Sleep { .. }));
    }

    #[test]
    fn an_input_before_sleeping_does_not_wake_it() {
        let start = Instant::now();
        let mut m = Machine::default();
        m.enter(at(start, 300));
        let mut i = idle(start, 301);
        i.last_input = at(start, 300);
        assert_eq!(
            m.decide(&i),
            Step::Stay,
            "the touch was the moment of sleep"
        );
    }

    #[test]
    fn a_hold_stops_a_worker_until_it_is_released() {
        let hold = Hold::default();
        hold.wait();
        hold.set(true);
        assert!(hold.held());
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = hold.clone();
        std::thread::spawn(move || {
            worker.wait();
            tx.send(()).unwrap();
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "held: the worker waits"
        );
        hold.set(false);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "released");
    }
}
