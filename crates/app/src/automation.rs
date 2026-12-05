//! Automation for every track loaded: the AUTO modes, the `AutoMix`
//! transition and Auto DJ's timing and pick.
//!
//! Everything here is a pure rule; `app/automation.rs` wires it to the
//! decks and the mixer, `browser/auto_button.rs` draws the AUTO button.
//!
//! | Mode | After a load |
//! |---|---|
//! | Off | nothing |
//! | Play + Cue | channel fader down, headphone cue on that channel only, sync, play |
//! | `AutoMix` | the same, the bass killed, then the transition on the next phrase |
//! | Auto DJ | `AutoMix` on the planned bar, and the next track loaded before it |
//!
//! The transition itself: [`shape`] reads a track's structure, [`plan`]
//! places and shapes the transition, [`transition`] runs it bar by bar.

pub mod plan;
pub mod shape;
pub mod transition;

#[cfg(test)]
mod plan_tests;

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};

pub use plan::Style;

/// The AUTO button's modes, in the order a click cycles them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    #[serde(rename = "off")]
    Off,
    #[default]
    #[serde(rename = "play_cue")]
    PlayCue,
    #[serde(rename = "automix")]
    AutoMix,
    #[serde(rename = "auto")]
    AutoDj,
}

impl Mode {
    pub const ALL: [Self; 4] = [Self::Off, Self::PlayCue, Self::AutoMix, Self::AutoDj];

    /// The mode a click on AUTO moves to.
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::PlayCue => "Play + Cue",
            Self::AutoMix => "AutoMix",
            Self::AutoDj => "Auto DJ",
        }
    }

    /// What the mode does, one step per line.
    pub fn steps(self) -> &'static [&'static str] {
        match self {
            Self::Off => &["Tracks load without touching the mixer or transport."],
            Self::PlayCue => &[
                "Silence channel fader before load",
                "Switch headphone pre-listen to target deck",
                "Start playback with beat-sync",
            ],
            Self::AutoMix => &[
                "Silence channel fader before load",
                "Switch headphone pre-listen to target deck",
                "Start playback with beat-sync",
                "Mixes in on the playing track's next phrase, the new track's first drop on a bar line",
                "Length and style from both tracks' drops and breaks, or as set in Preferences",
            ],
            Self::AutoDj => &[
                "Monitors remaining time on the active deck",
                "Loads the next track automatically before the current one ends",
                "Picks randomly from the top matches, skipping already-played tracks",
                "The new track's first drop lands where the playing one's bass ends (its last break, else the end of its music)",
                "Bass swap on that bar, then the playing track fades out",
                "Loading a track by hand stops Auto DJ",
                "Right-click to cancel an in-progress transition",
            ],
        }
    }
}

/// Transition lengths offered, in bars.
pub const RAMP_BARS: [u32; 5] = [2, 4, 8, 16, 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationSettings {
    pub mode: Mode,
    /// The transition's length, in bars, when it is not automatic (and for
    /// tracks without drops or breaks: each phase of the fade).
    pub ramp_bars: u32,
    /// The length from the tracks' structure (read as on from files saved
    /// before it existed).
    pub auto_length: bool,
    /// A style forced for every transition; `None` picks one per transition.
    /// A style this version does not know reads as `None`.
    #[serde(deserialize_with = "known_style")]
    pub style: Option<Style>,
}

impl Default for AutomationSettings {
    fn default() -> Self {
        Self {
            mode: Mode::PlayCue,
            ramp_bars: 4,
            auto_length: true,
            style: None,
        }
    }
}

impl AutomationSettings {
    /// What a plan follows; `filter_ok`: the outgoing channel's knob is the
    /// plain filter.
    pub fn setup(self, filter_ok: bool) -> plan::Setup {
        plan::Setup {
            auto_length: self.auto_length,
            fixed_bars: self.ramp_bars.max(1),
            style: self.style,
            filter_ok,
        }
    }
}

fn known_style<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Style>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

/// Load → sync and play.
pub const PLAY_DELAY_S: f64 = 0.6;
/// Auto DJ loads the next track this long before its transition may start,
/// time for its drops and breaks to be found.
pub const LOAD_LEAD_S: f64 = 10.0;
/// Auto DJ looks at the decks once a second.
pub const TICK_S: f64 = 1.0;
pub const FALLBACK_BPM: f64 = 120.0;
/// A deck counts as on air with its fader above this.
pub const ON_AIR_FADER: f32 = 0.1;
/// A last hotcue before this share of the track is no outro: ignored.
pub const MIN_OUTRO_SHARE: f64 = 0.5;
/// Auto DJ picks among this many of the best matches.
pub const TOP_N: usize = 20;
/// The EQ knob at 0 dB and fully down.
pub const EQ_CENTRE: f32 = 0.5;
pub const EQ_KILL: f32 = 0.0;

/// What a load does to the mixer and transport in `mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Reason: one flag per step of the load, as the modes table lists them.
pub struct LoadPlan {
    pub mute: bool,
    pub kill_bass: bool,
    pub cue: bool,
    pub play: bool,
    pub automix: bool,
}

pub fn load_plan(mode: Mode) -> LoadPlan {
    let on = mode != Mode::Off;
    let automix = matches!(mode, Mode::AutoMix | Mode::AutoDj);
    LoadPlan {
        mute: on,
        kill_bass: automix,
        cue: on,
        play: on,
        automix,
    }
}

/// Seconds in `bars` bars of four beats at `bpm` (120 when unknown).
pub fn bars_s(bpm: f64, bars: u32) -> f64 {
    let bpm = if bpm > 20.0 { bpm } else { FALLBACK_BPM };
    60.0 / bpm * 4.0 * f64::from(bars.max(1))
}

/// The latest hotcue in seconds from (cue type, start) per hotcue; load
/// markers and grid anchors are no mix points.
pub fn last_hotcue_s(hotcues: impl IntoIterator<Item = (i32, f64)>) -> Option<f64> {
    use fades_library::CuePoint;
    hotcues
        .into_iter()
        .filter(|&(kind, start)| kind != CuePoint::LOAD && kind != CuePoint::GRID && start > 0.0)
        .map(|(_, start)| start)
        .reduce(f64::max)
}

/// The earliest cue of type `kind` in seconds, from (cue type, start) per
/// cue: a fade in or fade out point, on a pad or not.
pub fn first_of(kind: i32, cues: impl IntoIterator<Item = (i32, f64)>) -> Option<f64> {
    cues.into_iter()
        .filter(|&(k, start)| k == kind && start >= 0.0)
        .map(|(_, start)| start)
        .reduce(f64::min)
}

/// The user's mix-out point of a track of `length_s`, and why: its fade
/// out cue when it has one, else its last hotcue when that lies in the
/// second half (its outro). The transition starts there.
pub fn mix_cue_s(
    length_s: f64,
    last_cue_s: Option<f64>,
    fade_out_s: Option<f64>,
) -> Option<(f64, &'static str)> {
    if let Some(fade) = fade_out_s.filter(|f| (0.0..length_s).contains(f)) {
        return Some((fade, "at its fade out"));
    }
    last_cue_s
        .filter(|cue| (MIN_OUTRO_SHARE * length_s..length_s).contains(cue))
        .map(|cue| (cue, "at its last hotcue"))
}

/// One deck as Auto DJ sees it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeckLook {
    /// A deck Auto DJ may load and watch (not a live input or sample deck).
    pub usable: bool,
    pub playing: bool,
    pub fader: f32,
    pub length_s: f64,
    pub position_s: f64,
    /// Where the transition out of its track may start at the earliest.
    pub mix_s: f64,
    /// Why there ([`plan::mix_in_bar`]).
    pub mix_why: &'static str,
}

impl DeckLook {
    fn on_air(&self) -> bool {
        self.usable && self.playing && self.fader > ON_AIR_FADER
    }
}

/// What Auto DJ does at a tick.
#[derive(Debug, Clone, PartialEq)]
pub enum Tick {
    /// Nothing yet, and why (logged once per change).
    Wait(String),
    /// Time to load the next track on `to`, mixing out of `from`.
    Load { from: usize, to: usize },
}

/// Auto DJ's look at the decks: exactly one on air, and the moment its
/// transition is `LOAD_LEAD_S` away.
pub fn tick(decks: &[DeckLook]) -> Tick {
    let on_air: Vec<usize> = (0..decks.len()).filter(|&d| decks[d].on_air()).collect();
    let [active] = on_air[..] else {
        return Tick::Wait(format!(
            "waits for exactly one deck playing on air ({} now)",
            on_air.len()
        ));
    };
    let deck = decks[active];
    let letter = fades_control::deck_letter(active);
    if deck.length_s <= 0.0 {
        return Tick::Wait(format!("deck {letter}: no track length known"));
    }
    if deck.position_s < deck.mix_s - LOAD_LEAD_S {
        return Tick::Wait(format!(
            "deck {letter}: mixes from {:.0} s ({})",
            deck.mix_s, deck.mix_why
        ));
    }
    match (0..decks.len()).find(|&d| decks[d].usable && !decks[d].on_air()) {
        Some(to) => Tick::Load { from: active, to },
        None => Tick::Wait("no free deck to load".into()),
    }
}

/// Auto DJ's pick: a random track among the best `TOP_N` matches that was
/// not played this session nor sits on a deck; then among twice as many;
/// then, all played, among the first ones again. `random` is any number.
pub fn pick(ranked: &[i64], excluded: &HashSet<i64>, random: u64) -> Option<i64> {
    if ranked.is_empty() {
        return None;
    }
    let fresh = |n: usize| -> Vec<i64> {
        ranked[..n.min(ranked.len())]
            .iter()
            .copied()
            .filter(|id| !excluded.contains(id))
            .collect()
    };
    let mut pool = fresh(TOP_N);
    if pool.is_empty() {
        pool = fresh(TOP_N * 2);
    }
    if pool.is_empty() {
        pool = ranked[..(TOP_N * 2).min(ranked.len())].to_vec();
    }
    let i = usize::try_from(random % pool.len() as u64).unwrap_or(0);
    Some(pool[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_cycles_the_four_modes() {
        assert_eq!(Mode::Off.next(), Mode::PlayCue);
        assert_eq!(Mode::PlayCue.next(), Mode::AutoMix);
        assert_eq!(Mode::AutoMix.next(), Mode::AutoDj);
        assert_eq!(Mode::AutoDj.next(), Mode::Off);
        assert_eq!(AutomationSettings::default().mode, Mode::PlayCue);
        assert_eq!(AutomationSettings::default().ramp_bars, 4);
    }

    #[test]
    fn modes_are_saved_by_their_names() {
        let s = serde_json::to_string(&Mode::AutoDj).unwrap();
        assert_eq!(s, "\"auto\"");
        let back: AutomationSettings =
            serde_json::from_str(r#"{"mode": "automix", "ramp_bars": 8}"#).unwrap();
        assert_eq!((back.mode, back.ramp_bars), (Mode::AutoMix, 8));
        assert!(back.auto_length, "older files: the automatic length");
        assert_eq!(back.style, None);
        let old: AutomationSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, AutomationSettings::default());
    }

    #[test]
    fn the_style_is_saved_by_its_name_and_a_later_one_reads_as_automatic() {
        let forced = AutomationSettings {
            style: Some(Style::FilterOut),
            auto_length: false,
            ..AutomationSettings::default()
        };
        let text = serde_json::to_string(&forced).unwrap();
        assert!(text.contains("\"filter_out\""), "{text}");
        let back: AutomationSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(back, forced);
        let later: AutomationSettings =
            serde_json::from_str(r#"{"mode": "auto", "style": "spin_back", "ramp_bars": 16}"#)
                .unwrap();
        assert_eq!(
            (later.mode, later.style, later.ramp_bars),
            (Mode::AutoDj, None, 16),
            "the rest of the settings kept"
        );
        let setup = forced.setup(true);
        assert_eq!((setup.auto_length, setup.fixed_bars), (false, 4));
    }

    #[test]
    fn each_mode_loads_as_the_table_says() {
        let off = load_plan(Mode::Off);
        assert!(!off.mute && !off.cue && !off.play && !off.automix && !off.kill_bass);
        let cue = load_plan(Mode::PlayCue);
        assert!(cue.mute && cue.cue && cue.play && !cue.automix && !cue.kill_bass);
        for mode in [Mode::AutoMix, Mode::AutoDj] {
            let p = load_plan(mode);
            assert!(p.mute && p.cue && p.play && p.automix && p.kill_bass);
        }
    }

    #[test]
    fn bars_follow_the_tempo() {
        assert!((bars_s(120.0, 4) - 8.0).abs() < 1e-9);
        assert!((bars_s(0.0, 4) - 8.0).abs() < 1e-9);
        assert!((bars_s(128.0, 2) - 3.75).abs() < 1e-9);
    }

    #[test]
    fn the_last_hotcue_ignores_load_and_grid_markers() {
        use fades_library::CuePoint;
        let cues = [
            (CuePoint::CUE, 30.0),
            (CuePoint::LOAD, 250.0),
            (CuePoint::GRID, 260.0),
            (CuePoint::FADE_OUT, 200.0),
            (CuePoint::CUE, 0.0),
        ];
        assert_eq!(last_hotcue_s(cues), Some(200.0));
        assert_eq!(last_hotcue_s([]), None);
    }

    #[test]
    fn fade_points_are_the_earliest_of_their_type() {
        use fades_library::CuePoint;
        let cues = [
            (CuePoint::FADE_OUT, 250.0),
            (CuePoint::FADE_IN, 16.0),
            (CuePoint::FADE_OUT, 230.0),
            (CuePoint::CUE, 1.0),
        ];
        assert_eq!(first_of(CuePoint::FADE_OUT, cues), Some(230.0));
        assert_eq!(first_of(CuePoint::FADE_IN, cues), Some(16.0));
        assert_eq!(first_of(CuePoint::LOAD, cues), None);
    }

    #[test]
    fn the_mix_out_cue_is_the_fade_out_else_the_last_hotcue_of_the_second_half() {
        assert_eq!(
            mix_cue_s(300.0, Some(240.0), None),
            Some((240.0, "at its last hotcue"))
        );
        assert_eq!(
            mix_cue_s(300.0, Some(240.0), Some(120.0)),
            Some((120.0, "at its fade out")),
            "even in the first half"
        );
        assert_eq!(
            mix_cue_s(300.0, Some(240.0), Some(400.0)),
            Some((240.0, "at its last hotcue")),
            "a fade out past the end is ignored"
        );
        assert_eq!(mix_cue_s(300.0, Some(100.0), None), None, "an intro cue");
        assert_eq!(mix_cue_s(300.0, None, None), None);
    }

    fn playing(position_s: f64) -> DeckLook {
        DeckLook {
            usable: true,
            playing: true,
            fader: 1.0,
            length_s: 300.0,
            position_s,
            mix_s: 290.0,
            mix_why: "before its landing point",
        }
    }

    fn idle() -> DeckLook {
        DeckLook {
            usable: true,
            ..DeckLook::default()
        }
    }

    #[test]
    fn auto_dj_waits_for_exactly_one_deck_on_air() {
        assert!(matches!(tick(&[idle(), idle()]), Tick::Wait(_)));
        let both = [playing(10.0), playing(10.0)];
        assert!(matches!(tick(&both), Tick::Wait(_)));
        let mut quiet = playing(290.0);
        quiet.fader = 0.05;
        assert!(matches!(tick(&[quiet, idle()]), Tick::Wait(_)));
    }

    #[test]
    fn auto_dj_loads_the_lead_time_before_the_transition_may_start() {
        // It may start at 290 s: the load at 280 s.
        assert!(matches!(tick(&[playing(279.0), idle()]), Tick::Wait(_)));
        assert_eq!(
            tick(&[playing(280.0), idle()]),
            Tick::Load { from: 0, to: 1 }
        );
        assert_eq!(
            tick(&[idle(), playing(285.0)]),
            Tick::Load { from: 1, to: 0 }
        );
        let mut live = idle();
        live.usable = false;
        assert!(matches!(tick(&[playing(290.0), live]), Tick::Wait(_)));
    }

    #[test]
    fn the_pick_skips_played_and_loaded_tracks() {
        let ranked: Vec<i64> = (1..=50).collect();
        let excluded: HashSet<i64> = (1..=19).collect();
        assert_eq!(pick(&ranked, &excluded, 7), Some(20));
        // All of the top 20 played: the top 40.
        let excluded: HashSet<i64> = (1..=20).collect();
        for r in 0..30 {
            let id = pick(&ranked, &excluded, r).unwrap();
            assert!((21..=40).contains(&id));
        }
        // Everything played: the first ones again.
        let excluded: HashSet<i64> = (1..=50).collect();
        assert!(pick(&ranked, &excluded, 3).is_some_and(|id| id <= 40));
        assert_eq!(pick(&[], &excluded, 3), None);
    }
}
