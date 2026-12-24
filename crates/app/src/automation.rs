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
//! | Auto DJ | `AutoMix` on the planned bar; the next track is loaded as soon as deck A or B is free |
//!
//! The transition itself: [`shape`] reads a track's structure, [`plan`]
//! places and shapes the transition, [`transition`] runs it bar by bar.

pub mod plan;
pub mod shape;
pub mod span;
pub mod transition;

#[cfg(test)]
mod plan_tests;

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};

pub use plan::Style;

/// The AUTO button's modes, in the order a click cycles them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    #[serde(rename = "off")]
    Off,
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
            Self::Off => &["Mixer and transport untouched"],
            Self::PlayCue => &[
                "Fader down before load",
                "Headphone cue on target deck",
                "Beat-synced start",
            ],
            Self::AutoMix => &[
                "As Play + Cue",
                "Mixes in at the next phrase, drop on a bar line",
                "Length and style from the section maps, or Preferences",
            ],
            Self::AutoDj => &[
                "Loads the next track at once, on deck A or B",
                "Random top match, never played",
                "Drop lands where the bass ends",
                "Bass swap, then fade out",
                "A track you load there is mixed in",
                "A load onto a playing deck stops it",
                "Right-click cancels a transition",
            ],
        }
    }
}

/// Transition lengths offered, in bars.
pub const RAMP_BARS: [u32; 5] = [2, 4, 8, 16, 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationSettings {
    /// Not kept: every start is Off, whatever the mode was when the app
    /// closed (a mode saved by an earlier version is ignored).
    #[serde(skip)]
    pub mode: Mode,
    /// The transition's length, in bars, when it is not automatic (and for
    /// tracks without a section map: each phase of the fade).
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
            mode: Mode::Off,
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
/// The AUTO button shows a transition (and offers to cancel it) from this
/// long before it starts.
pub const SOON_S: f64 = 10.0;
/// Auto DJ loads only the first two decks, A and B.
pub const AUTO_DECKS: usize = 2;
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
    /// What it has for the next transition.
    pub next: Next,
}

/// What a deck has for the next transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Next {
    /// Nothing: empty, or its track has had its turn.
    #[default]
    Nothing,
    /// A track on its way.
    Loading,
    /// A track not yet on air: the next one.
    Ready,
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
    /// Load the next track on `to`, to mix out of `from`.
    Load { from: usize, to: usize },
    /// `to` already holds a track not yet on air: plan onto it.
    Plan { from: usize, to: usize },
}

/// Auto DJ's look at the decks: with exactly one on air, the first stopped
/// deck of A and B gets the next track at once. A playing deck is never
/// loaded: one just mixed out of is waited for until it stops.
pub fn tick(decks: &[DeckLook]) -> Tick {
    let on_air: Vec<usize> = (0..decks.len()).filter(|&d| decks[d].on_air()).collect();
    let [active] = on_air[..] else {
        return Tick::Wait(format!(
            "waits for exactly one deck playing on air ({} now)",
            on_air.len()
        ));
    };
    if decks[active].length_s <= 0.0 {
        let letter = fades_control::deck_letter(active);
        return Tick::Wait(format!("deck {letter}: no track length known"));
    }
    let free = |d: &usize| decks[*d].usable && !decks[*d].playing;
    match (0..decks.len().min(AUTO_DECKS)).find(free) {
        Some(to) => match decks[to].next {
            Next::Nothing => Tick::Load { from: active, to },
            Next::Loading => Tick::Wait("a deck is loading".into()),
            Next::Ready => Tick::Plan { from: active, to },
        },
        None => Tick::Wait("deck A or B is not free yet".into()),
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
        assert_eq!(
            AutomationSettings::default().mode,
            Mode::Off,
            "tracks from Next touch nothing out of the box"
        );
        assert_eq!(AutomationSettings::default().ramp_bars, 4);
    }

    #[test]
    fn the_mode_always_starts_off() {
        let s = serde_json::to_string(&Mode::AutoDj).unwrap();
        assert_eq!(s, "\"auto\"");
        let on = AutomationSettings {
            mode: Mode::PlayCue,
            ..AutomationSettings::default()
        };
        let saved = serde_json::to_string(&on).unwrap();
        assert!(!saved.contains("mode"), "{saved}");
        let back: AutomationSettings =
            serde_json::from_str(r#"{"mode": "automix", "ramp_bars": 8}"#).unwrap();
        assert_eq!((back.mode, back.ramp_bars), (Mode::Off, 8));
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
            (Mode::Off, None, 16),
            "the rest of the settings kept; the mode starts off"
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

    fn playing() -> DeckLook {
        DeckLook {
            usable: true,
            playing: true,
            fader: 1.0,
            length_s: 300.0,
            ..DeckLook::default()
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
        let both = [playing(), playing()];
        assert!(matches!(tick(&both), Tick::Wait(_)));
        let mut quiet = playing();
        quiet.fader = 0.05;
        assert!(matches!(tick(&[quiet, idle()]), Tick::Wait(_)));
    }

    #[test]
    fn auto_dj_loads_a_free_deck_at_once() {
        assert_eq!(tick(&[playing(), idle()]), Tick::Load { from: 0, to: 1 });
        assert_eq!(tick(&[idle(), playing()]), Tick::Load { from: 1, to: 0 });
        let mut live = idle();
        live.usable = false;
        assert!(matches!(tick(&[playing(), live]), Tick::Wait(_)));
    }

    #[test]
    fn auto_dj_never_loads_over_a_playing_a_loading_or_a_prepared_deck() {
        let mut quiet = playing();
        quiet.fader = 0.0;
        assert!(matches!(tick(&[playing(), quiet]), Tick::Wait(_)));
        let mut busy = idle();
        busy.next = Next::Loading;
        assert!(matches!(tick(&[playing(), busy]), Tick::Wait(_)));
        let mut prepared = idle();
        prepared.next = Next::Ready;
        assert_eq!(tick(&[playing(), prepared]), Tick::Plan { from: 0, to: 1 });
    }

    #[test]
    fn auto_dj_goes_back_and_forth_between_a_and_b() {
        // B has just taken over; A, faded out, has not stopped yet.
        let mut fading = playing();
        fading.fader = 0.0;
        let ended = [fading, playing(), idle(), idle()];
        assert!(matches!(tick(&ended), Tick::Wait(_)), "C is not taken");
        let stopped = [idle(), playing(), idle(), idle()];
        assert_eq!(tick(&stopped), Tick::Load { from: 1, to: 0 });
        // Out of C or D, back to the pair.
        let on_c = [idle(), idle(), playing(), idle()];
        assert_eq!(tick(&on_c), Tick::Load { from: 2, to: 0 });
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
