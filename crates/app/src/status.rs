use std::time::{Duration, Instant};

use fades_control::{MoveMode, MoveSize};
use fades_engine::{
    Command, DECKS, DEFAULT_CLOCK_BPM, DeckCommand, EngineState, FX_UNITS, STEMS, StemControls,
    SyncCommand,
};
use serde::{Deserialize, Serialize};

use crate::App;
use crate::dn2::remembered::{self, OverbridgeDeck};
use crate::fx_view::UnitStatus;
use crate::mixer_view::MixerStatus;
use crate::sample_view::DeckKind;

const SYNC_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckStatus {
    pub loop_beats: f64,
    pub move_mode: MoveMode,
    pub move_size: MoveSize,
    pub keylock: bool,
    pub key_adjust: f32,
    pub tempo: f64,
    #[serde(alias = "flavor")]
    pub deck_kind: DeckKind,
    pub live: bool,
    /// SYNC on: it comes back on at the next start.
    pub synced: bool,
    /// Each stem's FX send as last set on screen.
    pub stem_sends: [f32; STEMS],
}

impl Default for DeckStatus {
    fn default() -> Self {
        Self {
            loop_beats: 4.0,
            move_mode: MoveMode::BeatJump,
            move_size: MoveSize::of_loop(4.0),
            keylock: true,
            key_adjust: 0.0,
            tempo: 1.0,
            deck_kind: DeckKind::default(),
            live: false,
            synced: true,
            stem_sends: StemControls::default_sends(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeckType {
    Track,
    Sample,
    LiveInput,
    /// A track deck played from a timecode record on a turntable.
    Timecode,
    /// An Overbridge box (with Wishes' extras when it runs Wishes),
    /// played through its helper. Saved by earlier versions as `Dn2`.
    #[serde(alias = "Dn2")]
    Overbridge,
}

impl DeckType {
    pub const ALL: [Self; 5] = [
        Self::Track,
        Self::Timecode,
        Self::Sample,
        Self::LiveInput,
        Self::Overbridge,
    ];

    /// The type of a deck whose timecode is `on`: a track deck turns DVS.
    #[must_use]
    pub fn with_timecode(self, on: bool) -> Self {
        if on && self == Self::Track {
            Self::Timecode
        } else {
            self
        }
    }

    pub fn of(deck_kind: DeckKind, live: bool) -> Self {
        if live {
            Self::LiveInput
        } else if deck_kind == DeckKind::SampleDeck {
            Self::Sample
        } else {
            Self::Track
        }
    }

    /// Why a music file or a library track does not load onto a deck of
    /// this type, from any load path (a drop, a button, a controller,
    /// Next, a file handed over); `None` for the types that play tracks
    /// (a track deck and a DVS deck). A sample deck takes tracks into its
    /// cells only, never onto the deck.
    pub fn refuses_tracks(self) -> Option<&'static str> {
        match self {
            Self::Track | Self::Timecode => None,
            Self::Sample => Some("A sample deck plays its samples"),
            Self::LiveInput => Some("A live input deck plays its input"),
            Self::Overbridge => Some("An Overbridge deck plays its box"),
        }
    }

    /// Whether a track loads onto a deck of this type (`refuses_tracks`).
    pub fn takes_tracks(self) -> bool {
        self.refuses_tracks().is_none()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Track => "Track",
            Self::Sample => "Sample",
            Self::LiveInput => "Live Input",
            Self::Timecode => "DVS",
            Self::Overbridge => "Overbridge",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub decks: [DeckStatus; DECKS],
    pub mixer: MixerStatus,
    pub clock_bpm: f64,
    pub clock_external: bool,
    pub fx: Option<[UnitStatus; FX_UNITS]>,
    /// Link on: it comes back on at the next start.
    pub link: bool,
    /// Each deck's Overbridge deck and box, whatever the layout.
    #[serde(deserialize_with = "crate::dn2::remembered::tolerant")]
    pub overbridge: [OverbridgeDeck; DECKS],
}

impl Default for Status {
    fn default() -> Self {
        Self {
            decks: [DeckStatus::default(); DECKS],
            mixer: MixerStatus::default(),
            clock_bpm: DEFAULT_CLOCK_BPM,
            clock_external: false,
            fx: None,
            link: false,
            overbridge: std::array::from_fn(|_| OverbridgeDeck::default()),
        }
    }
}

impl App {
    pub(crate) fn restore_status(&mut self) {
        let status = self.settings.status.clone();
        self.mixer.restore(&status.mixer);
        self.outbox.extend(self.mixer.all_commands());
        for (d, deck) in status.decks.iter().enumerate() {
            let view = &mut self.decks[d];
            view.set_loop_beats(deck.loop_beats);
            view.set_move_mode(deck.move_mode);
            view.set_move_size(deck.move_size);
            view.stem_sends = deck.stem_sends.map(|send| send.clamp(0.0, 1.0));
            view.rest_stem_controls();
            view.resend_stem_controls(&mut self.outbox);
            self.outbox.extend([
                // Every deck starts with keylock on and synced, whatever it
                // was when the app closed (the User, 2026-12-22).
                Command::Deck(d, DeckCommand::SetKeylock(true)),
                Command::Deck(d, DeckCommand::SetKeyAdjust(deck.key_adjust)),
                Command::Deck(d, DeckCommand::SetTempo(deck.tempo)),
                Command::Sync(SyncCommand::SetSync(d, true)),
            ]);
            self.set_deck_kind(d, deck.deck_kind);
            if deck.live {
                let state = self.engine_state();
                self.set_live(d, true, &state);
            }
            if remembered::comes_back(&status.overbridge[d], remembered::PLAYS_BOXES) {
                let state = self.engine_state();
                self.restore_overbridge(d, &state);
            }
        }
        self.clock_bpm = status.clock_bpm;
        self.outbox.extend([
            Command::Sync(SyncCommand::SetClockBpm(status.clock_bpm)),
            Command::Sync(SyncCommand::SetExternal(status.clock_external)),
        ]);
        if status.link {
            self.set_link(true);
        }
        if let Some(fx) = &status.fx {
            let mut out = Vec::new();
            self.fx.restore(fx, &mut out);
            // The modes are the settings', not the session's.
            for (u, &mode) in self.settings.fx_panel_mode.iter().enumerate() {
                self.fx.set_mode(u, mode, &mut out);
            }
            self.outbox.extend(out);
            self.outbox.extend(self.fx.all_commands());
        }
    }

    pub(crate) fn current_status(&self, state: &EngineState) -> Status {
        Status {
            decks: std::array::from_fn(|d| DeckStatus {
                loop_beats: self.decks[d].loop_beats(),
                move_mode: self.decks[d].move_mode(),
                move_size: self.decks[d].move_size(),
                keylock: state.decks[d].keylock,
                key_adjust: state.decks[d].key_adjust,
                tempo: state.decks[d].tempo,
                deck_kind: self.deck_kind(d),
                live: self.decks[d].live,
                synced: state.sync.synced[d],
                stem_sends: self.decks[d].stem_sends,
            }),
            mixer: self.mixer.status(),
            clock_bpm: state.sync.clock_bpm,
            clock_external: state.sync.external,
            fx: Some(self.fx.status()),
            link: self.link.enabled(),
            overbridge: std::array::from_fn(|d| OverbridgeDeck {
                on: self.dn2.decks[d],
                // A deck that is no longer an Overbridge deck keeps the
                // box it played, for when it turns one again.
                saved: self.remembered_box(d),
                without: self.dn2.without[d],
            }),
        }
    }

    pub(crate) fn sync_status(&mut self, state: &EngineState) {
        if self.status_synced.elapsed() >= SYNC_EVERY {
            self.status_synced = Instant::now();
            self.settings.status = self.current_status(state);
        }
    }

    pub(crate) fn save_status(&mut self) {
        let state = self.engine_state();
        self.settings.status = self.current_status(&state);
        if let Err(e) = self.with_real_deck_sizes(self.settings.clone()).save() {
            crate::toast::error(format!("Cannot save the settings: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_track_and_dvs_decks_take_tracks_and_the_others_say_why() {
        for deck_type in DeckType::ALL {
            let takes = matches!(deck_type, DeckType::Track | DeckType::Timecode);
            assert_eq!(deck_type.takes_tracks(), takes, "{deck_type:?}");
            assert_eq!(
                deck_type.refuses_tracks().is_some(),
                !takes,
                "{deck_type:?}"
            );
        }
        assert_eq!(
            DeckType::Overbridge.refuses_tracks(),
            Some("An Overbridge deck plays its box")
        );
        assert_eq!(
            DeckType::Sample.refuses_tracks(),
            Some("A sample deck plays its samples")
        );
        assert_eq!(
            DeckType::LiveInput.refuses_tracks(),
            Some("A live input deck plays its input")
        );
    }

    #[test]
    fn a_deck_saved_as_a_dn2_deck_reads_as_an_overbridge_deck() {
        let earlier: DeckType = serde_json::from_str(r#""Dn2""#).unwrap();
        assert_eq!(earlier, DeckType::Overbridge);
        assert_eq!(serde_json::to_string(&earlier).unwrap(), r#""Overbridge""#);
    }

    #[test]
    fn link_is_read_with_the_status_and_off_when_an_earlier_version_saved_it() {
        let earlier: Status = serde_json::from_str(r#"{"clock_bpm": 128.0}"#).unwrap();
        assert!(!earlier.link);
        assert!((earlier.clock_bpm - 128.0).abs() < 1e-9);
        let on: Status = serde_json::from_str(r#"{"link": true}"#).unwrap();
        assert!(on.link);
        let saved = serde_json::to_string(&on).unwrap();
        assert!(serde_json::from_str::<Status>(&saved).unwrap().link);
    }

    #[test]
    fn live_input_wins_over_the_kind_and_the_kind_over_track() {
        assert_eq!(DeckType::of(DeckKind::Track, false), DeckType::Track);
        assert_eq!(DeckType::of(DeckKind::SampleDeck, false), DeckType::Sample);
        assert_eq!(DeckType::of(DeckKind::Track, true), DeckType::LiveInput);
        assert_eq!(
            DeckType::of(DeckKind::SampleDeck, true),
            DeckType::LiveInput
        );
    }

    #[test]
    fn a_track_deck_with_its_timecode_on_is_a_dvs_deck() {
        assert_eq!(DeckType::Track.with_timecode(true), DeckType::Timecode);
        assert_eq!(DeckType::Track.with_timecode(false), DeckType::Track);
        assert_eq!(DeckType::LiveInput.with_timecode(true), DeckType::LiveInput);
        assert_eq!(DeckType::Sample.with_timecode(true), DeckType::Sample);
        let old: Vec<DeckType> =
            serde_json::from_str(r#"["Track","Sample","LiveInput"]"#).expect("old names read");
        assert_eq!(
            old,
            [DeckType::Track, DeckType::Sample, DeckType::LiveInput]
        );
        let text = serde_json::to_string(&DeckType::Timecode).unwrap();
        assert_eq!(
            serde_json::from_str::<DeckType>(&text).unwrap(),
            DeckType::Timecode
        );
    }
}
