//! What a live input deck shows instead of a waveform: a level meter with
//! the input's trim knob, a spectrum and a scope of what comes in.
//!
//! The engine copies the trimmed input of each live deck to a ring
//! (`fades_engine::live_tap`); each frame the app empties it into the deck's
//! [`LiveView`], which analyses and draws it on the UI thread.

pub mod analyser;
mod view;

pub(crate) use view::folded;

use fades_engine::{Command, DECKS};
use serde::{Deserialize, Serialize};

use crate::App;
use analyser::{History, Levels, Shown, Spectrum};

/// The trim knob's range and its step.
pub const TRIM_MIN_DB: f32 = -24.0;
pub const TRIM_MAX_DB: f32 = 24.0;
pub const TRIM_STEP_DB: f32 = 1.0;

/// What the view shows beside the meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Show {
    #[default]
    Both,
    Spectrum,
    Scope,
}

impl Show {
    pub fn spectrum(self) -> bool {
        self != Self::Scope
    }

    pub fn scope(self) -> bool {
        self != Self::Spectrum
    }

    /// After a click on the spectrum's switch (`spectrum`) or the scope's:
    /// one of them always stays on.
    pub fn toggled(self, spectrum: bool) -> Self {
        let (s, c) = if spectrum {
            (!self.spectrum(), self.scope())
        } else {
            (self.spectrum(), !self.scope())
        };
        match (s, c) {
            (true, true) => Self::Both,
            (true, false) => Self::Spectrum,
            (false, true) => Self::Scope,
            // The last one switched off: the other one takes over.
            (false, false) => {
                if spectrum {
                    Self::Scope
                } else {
                    Self::Spectrum
                }
            }
        }
    }
}

/// One deck's live input settings, kept in `Settings::live_input`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckInput {
    pub trim_db: f32,
    pub show: Show,
}

impl Default for DeckInput {
    fn default() -> Self {
        Self {
            trim_db: 0.0,
            show: Show::Both,
        }
    }
}

impl DeckInput {
    /// The trim in range (a value read from an older or broken file
    /// included).
    pub fn trim_db(self) -> f32 {
        if self.trim_db.is_finite() {
            self.trim_db.clamp(TRIM_MIN_DB, TRIM_MAX_DB)
        } else {
            0.0
        }
    }

    /// The trim as the engine's gain: exactly 1 at 0 dB.
    pub fn gain(self) -> f32 {
        let db = self.trim_db();
        if db == 0.0 {
            1.0
        } else {
            analyser::gain_of_db(db)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveInputSettings {
    pub decks: [DeckInput; DECKS],
}

/// A live input deck's screen: what it analyses and the settings it edits.
#[derive(Debug)]
pub struct LiveView {
    sample_rate: u32,
    /// A copy of the deck's settings while it draws; the app takes the
    /// changes back into `Settings` the next frame.
    pub settings: DeckInput,
    changed: bool,
    /// The gain last sent to the engine.
    sent_gain: Option<f32>,
    history: History,
    levels: Levels,
    spectrum: Spectrum,
    /// Frames received since the last analysis.
    pending: usize,
    shown: Shown,
    scope: Vec<f32>,
    /// Where the last frame drew the parts (tests).
    pub(crate) drawn: Option<Drawn>,
}

/// Where a live input's view drew its parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    pub knob: eframe::egui::Rect,
    pub meter: eframe::egui::Rect,
    pub spectrum: Option<eframe::egui::Rect>,
    pub scope: Option<eframe::egui::Rect>,
}

impl LiveView {
    pub fn new(sample_rate: u32, settings: DeckInput) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            settings,
            changed: false,
            sent_gain: None,
            history: History::default(),
            levels: Levels::new(sample_rate),
            spectrum: Spectrum::new(sample_rate),
            pending: 0,
            shown: Shown::default(),
            scope: Vec::new(),
            drawn: None,
        }
    }

    /// Stereo samples from the engine's tap, oldest first.
    pub fn feed(&mut self, stereo: &[f32]) {
        for frame in stereo.as_chunks::<2>().0 {
            self.levels.feed(*frame);
            self.history.push(f32::midpoint(frame[0], frame[1]));
        }
        self.pending += stereo.len() / 2;
    }

    /// Brings the meter and the spectrum up to the samples received; the
    /// FFT runs only when something new came.
    pub fn analyse(&mut self) {
        if self.pending == 0 {
            return;
        }
        let dt = self.pending as f32 / self.sample_rate as f32;
        self.pending = 0;
        self.shown = self.levels.read(dt);
        if self.settings.show.spectrum() {
            self.spectrum.update(&self.history, dt);
        }
    }

    pub fn shown(&self) -> Shown {
        self.shown
    }

    pub fn spectrum(&self) -> &Spectrum {
        &self.spectrum
    }

    /// The scope's samples: `SCOPE_S` of the newest, from a trigger.
    pub fn scope_trace(&mut self) -> &[f32] {
        let rate = self.sample_rate as f32;
        let window = (rate * analyser::SCOPE_S) as usize;
        let search = ((rate * analyser::TRIGGER_S) as usize).min(analyser::HISTORY - window);
        self.scope.resize(window + search, 0.0);
        self.history.latest(&mut self.scope);
        let start = analyser::scope_start(&self.scope, window);
        &self.scope[start..start + window]
    }

    /// The view's settings after the user changed them.
    pub fn edit(&mut self, settings: DeckInput) {
        if settings != self.settings {
            self.settings = settings;
            self.changed = true;
        }
    }

    fn take_changes(&mut self) -> Option<DeckInput> {
        std::mem::take(&mut self.changed).then_some(self.settings)
    }
}

impl App {
    /// Each frame, before the decks draw: gives each live input deck its
    /// view, takes what the views changed into the settings, sends the trim
    /// to the engine when it moved, and empties the engine's taps into the
    /// views. A deck that is no longer live drops its view.
    pub(crate) fn feed_live_views(&mut self) {
        let rate = self
            .engine
            .as_ref()
            .map_or(44_100, |e| e.info().sample_rate);
        for d in 0..DECKS.min(self.decks.len()) {
            let deck = &mut self.decks[d];
            if !deck.live {
                deck.live_view = None;
                continue;
            }
            let saved = &mut self.settings.live_input.decks[d];
            let fresh = deck.live_view.is_none();
            let view = deck
                .live_view
                .get_or_insert_with(|| Box::new(LiveView::new(rate, *saved)));
            if let Some(changed) = view.take_changes() {
                *saved = changed;
            }
            view.settings = *saved;
            let gain = saved.gain();
            if view.sent_gain.map(f32::to_bits) != Some(gain.to_bits()) {
                self.outbox.push(Command::LiveGain(d, gain));
                view.sent_gain = Some(gain);
            }
            if let Ok(engine) = &mut self.engine {
                // What the tap kept from before the deck went live is old.
                if fresh {
                    engine.controller().read_live_input(d, |_| {});
                } else {
                    engine.controller().read_live_input(d, |s| view.feed(s));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_of_spectrum_and_scope_always_stays_on() {
        assert_eq!(Show::Both.toggled(true), Show::Scope);
        assert_eq!(Show::Both.toggled(false), Show::Spectrum);
        assert_eq!(Show::Spectrum.toggled(false), Show::Both);
        assert_eq!(Show::Scope.toggled(true), Show::Both);
        assert_eq!(Show::Spectrum.toggled(true), Show::Scope);
        assert_eq!(Show::Scope.toggled(false), Show::Spectrum);
    }

    #[test]
    fn the_trim_reads_tolerantly_and_is_exactly_unity_at_0_db() {
        assert_eq!(DeckInput::default().gain().to_bits(), 1.0f32.to_bits());
        let loud = DeckInput {
            trim_db: 99.0,
            ..DeckInput::default()
        };
        assert!((loud.trim_db() - TRIM_MAX_DB).abs() < 1e-6);
        let broken = DeckInput {
            trim_db: f32::NAN,
            ..DeckInput::default()
        };
        assert_eq!(broken.gain().to_bits(), 1.0f32.to_bits());
        let six = DeckInput {
            trim_db: 6.0,
            ..DeckInput::default()
        };
        assert!((six.gain() - 1.9953).abs() < 1e-3);
        // Missing fields take their defaults; an older file has none.
        let read: LiveInputSettings =
            serde_json::from_str(r#"{"decks":[{"trim_db":-3.0},{},{"show":"Scope"},{}]}"#).unwrap();
        assert_eq!(read.decks[0].trim_db, -3.0);
        assert_eq!(read.decks[0].show, Show::Both);
        assert_eq!(read.decks[2].show, Show::Scope);
        let none: LiveInputSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(none, LiveInputSettings::default());
    }

    #[test]
    fn the_view_tracks_time_by_the_samples_it_gets() {
        let mut view = LiveView::new(48_000, DeckInput::default());
        view.analyse();
        assert_eq!(view.shown(), Shown::default(), "nothing came yet");
        let tone: Vec<f32> = (0..4_800)
            .flat_map(|i| {
                let x = (i as f32 * 0.13).sin() * 0.5;
                [x, x]
            })
            .collect();
        view.feed(&tone);
        view.analyse();
        assert!((view.shown().peak[0] - 0.5).abs() < 0.01);
        assert!(view.spectrum().bars.iter().any(|&b| b > -12.0));
        let trace = view.scope_trace().len();
        assert_eq!(trace, 960);
    }
}
