//! Letting go of the audio device: when nothing has sounded and nothing has
//! needed the device for half a minute, the streams are closed, on every
//! platform, on battery or not, while the app is used as before. What will
//! sound opens them again at once.
//!
//! This is the rule, pure: [`Machine`] is told the facts each frame
//! ([`Inputs`]) and answers with a [`Step`]; [`need_of`] says what of the
//! engine's state needs the device. Closing and opening are the wiring's
//! (`app::audio_rest`). Idle sleep (`idle_sleep`) is the whole app's, after
//! five minutes; it finds the streams closed already.

use std::time::{Duration, Instant};

use fades_engine::EngineState;

/// How long nothing may sound or need the device before it is let go of.
pub(crate) const REST_AFTER: Duration = Duration::from_secs(30);

/// Below this peak a channel and the master are silent: -80 dBFS. An
/// effect's tail is over well under what can be heard.
const SILENT_LEVEL: f32 = 1e-4;

/// What needs the device now (the log says it when it is taken again).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    /// A deck, the preview, a sample deck, a loop or the drum machine runs.
    Playing,
    /// A hand is on a deck's platter.
    Scratching,
    /// Something is still heard: an effect's tail or its noise.
    Tail,
    Metronome,
    /// The clock follows an outside MIDI clock, read in the callback.
    OutsideClock,
    /// The device test's or the audio bench's decks run in the callback.
    Test,
    /// The MIDI clock goes out, timed by the callback.
    MidiClock,
    /// The mix or a set is recorded.
    Recording,
    /// A recorded set plays.
    SetPlayback,
    /// Something reads the inputs (`inputs_wanted`): a live input, a
    /// timecode record, the input pages.
    Inputs,
    /// An Overbridge deck plays its box.
    Overbridge,
    /// Audio files are copied on a phone or tablet: with the device held,
    /// the copy goes on while another app is on the screen.
    Copying,
    /// A track was loaded, or an effect moved while the device was let go
    /// of: sound is likely to follow.
    Soon,
}

/// What the engine's state needs the device for.
pub(crate) fn need_of(state: &EngineState) -> Option<Need> {
    let heard = state
        .mixer
        .channel_peaks
        .iter()
        .chain(&state.mixer.master_peak)
        .any(|&peak| peak > SILENT_LEVEL);
    [
        (crate::app::sleep::sound_playing(state), Need::Playing),
        (state.decks.iter().any(|d| d.scratching), Need::Scratching),
        (heard, Need::Tail),
        (state.master_tick, Need::Metronome),
        (state.sync.external, Need::OutsideClock),
        (state.shadow, Need::Test),
    ]
    .into_iter()
    .find_map(|(needed, need)| needed.then_some(need))
}

/// What the rule needs to know now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Inputs {
    pub now: Instant,
    pub need: Option<Need>,
    /// How often a track was loaded or unloaded so far, over every deck.
    pub loads: u64,
    /// The streams are closed on purpose.
    pub resting: bool,
    /// The device is gone: the audio watch looks for it, and nothing is let
    /// go of meanwhile.
    pub lost: bool,
}

/// What to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Stay,
    Release,
    Open(Need),
}

/// Since when nothing needed the device.
#[derive(Debug, Default)]
pub(crate) struct Machine {
    quiet_since: Option<Instant>,
    loads: u64,
}

impl Machine {
    /// The answer for this frame; given again each frame until the wiring
    /// could do it (the device's worker may be busy).
    pub(crate) fn decide(&mut self, i: &Inputs) -> Step {
        let loaded = std::mem::replace(&mut self.loads, i.loads) != i.loads;
        let need = i.need.or(loaded.then_some(Need::Soon));
        if need.is_some() || i.lost {
            self.quiet_since = None;
        }
        match need {
            Some(need) if i.resting => return Step::Open(need),
            Some(_) => return Step::Stay,
            None if i.resting || i.lost => return Step::Stay,
            None => {}
        }
        let since = *self.quiet_since.get_or_insert(i.now);
        if i.now.saturating_duration_since(since) >= REST_AFTER {
            Step::Release
        } else {
            Step::Stay
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing needed at `s` seconds after `start`, the streams open.
    fn quiet(start: Instant, s: u64) -> Inputs {
        Inputs {
            now: start + Duration::from_secs(s),
            need: None,
            loads: 0,
            resting: false,
            lost: false,
        }
    }

    #[test]
    fn half_a_minute_of_nothing_lets_go_and_it_stays_so() {
        let start = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.decide(&quiet(start, 0)), Step::Stay);
        assert_eq!(m.decide(&quiet(start, 29)), Step::Stay);
        assert_eq!(m.decide(&quiet(start, 30)), Step::Release);
        assert_eq!(m.decide(&quiet(start, 31)), Step::Release, "until done");
        let resting = Inputs {
            resting: true,
            ..quiet(start, 3_600)
        };
        assert_eq!(m.decide(&resting), Step::Stay);
    }

    #[test]
    fn a_need_starts_the_time_again_and_opens_at_once() {
        let start = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.decide(&quiet(start, 0)), Step::Stay);
        let playing = Inputs {
            need: Some(Need::Playing),
            ..quiet(start, 29)
        };
        assert_eq!(m.decide(&playing), Step::Stay);
        assert_eq!(m.decide(&quiet(start, 30)), Step::Stay);
        assert_eq!(m.decide(&quiet(start, 59)), Step::Stay);
        assert_eq!(m.decide(&quiet(start, 60)), Step::Release);
        let press = Inputs {
            resting: true,
            ..playing
        };
        assert_eq!(m.decide(&press), Step::Open(Need::Playing));
    }

    #[test]
    fn a_load_opens_early_and_lets_go_again_after_another_half_minute() {
        let start = Instant::now();
        let mut m = Machine::default();
        let loaded = |s, resting| Inputs {
            loads: 1,
            resting,
            ..quiet(start, s)
        };
        assert_eq!(m.decide(&quiet(start, 0)), Step::Stay);
        assert_eq!(m.decide(&loaded(100, true)), Step::Open(Need::Soon));
        assert_eq!(m.decide(&loaded(101, false)), Step::Stay);
        assert_eq!(m.decide(&loaded(130, false)), Step::Stay);
        assert_eq!(m.decide(&loaded(131, false)), Step::Release);
    }

    #[test]
    fn a_lost_device_is_the_audio_watchs() {
        let start = Instant::now();
        let mut m = Machine::default();
        let lost = |s| Inputs {
            lost: true,
            ..quiet(start, s)
        };
        assert_eq!(m.decide(&lost(0)), Step::Stay);
        assert_eq!(m.decide(&lost(600)), Step::Stay);
        assert_eq!(m.decide(&quiet(start, 601)), Step::Stay, "back: from here");
        assert_eq!(m.decide(&quiet(start, 631)), Step::Release);
    }

    #[test]
    fn each_thing_that_sounds_or_runs_on_the_callback_needs_the_device() {
        let needs = |change: fn(&mut EngineState)| {
            let mut state = EngineState::default();
            change(&mut state);
            need_of(&state)
        };
        assert_eq!(needs(|_| {}), None);
        assert_eq!(needs(|s| s.decks[1].playing = true), Some(Need::Playing));
        assert_eq!(needs(|s| s.preview.playing = true), Some(Need::Playing));
        assert_eq!(
            needs(|s| s.fx.units[0].pattern.step = Some(0)),
            Some(Need::Playing)
        );
        assert_eq!(
            needs(|s| s.decks[0].scratching = true),
            Some(Need::Scratching)
        );
        assert_eq!(
            needs(|s| s.mixer.master_peak = [0.0, 0.001]),
            Some(Need::Tail),
            "a tail at -60 dB"
        );
        assert_eq!(
            needs(|s| s.mixer.channel_peaks[2] = 0.001),
            Some(Need::Tail),
            "heard in the headphones alone"
        );
        assert_eq!(needs(|s| s.mixer.master_peak = [0.000_09; 2]), None);
        assert_eq!(needs(|s| s.master_tick = true), Some(Need::Metronome));
        assert_eq!(needs(|s| s.sync.external = true), Some(Need::OutsideClock));
        assert_eq!(needs(|s| s.shadow = true), Some(Need::Test));
        // Link's session runs on the network's own clock, not the callback.
        assert_eq!(needs(|s| s.sync.link = true), None);
    }
}
