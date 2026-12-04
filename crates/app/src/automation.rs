//! Automation for every track loaded: the AUTO modes, the two-phase
//! `AutoMix` transition and Auto DJ's timing and pick.
//!
//! Everything here is a pure rule; `app/automation.rs` wires it to the
//! decks and the mixer, `browser/auto_button.rs` draws the AUTO button.
//!
//! | Mode | After a load |
//! |---|---|
//! | Off | nothing |
//! | Play + Cue | channel fader down, headphone cue on that channel only, sync, play |
//! | `AutoMix` | the same, the bass killed, then the two-phase ramp |
//! | Auto DJ | `AutoMix`, and the next track loaded before the playing one ends |

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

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
                "Ramp volume to full over the transition length set in Preferences",
            ],
            Self::AutoDj => &[
                "Monitors remaining time on the active deck",
                "Loads the next track automatically before the current one ends",
                "Picks randomly from the top matches, skipping already-played tracks",
                "Full AutoMix transition (volume ramp in, bass swap, fade out)",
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
    /// Length of each `AutoMix` phase, in bars at the master tempo.
    pub ramp_bars: u32,
}

impl Default for AutomationSettings {
    fn default() -> Self {
        Self {
            mode: Mode::PlayCue,
            ramp_bars: 4,
        }
    }
}

/// Load → sync and play.
pub const PLAY_DELAY_S: f64 = 0.6;
/// Auto DJ loads the next track this long before its transition starts.
pub const LOAD_LEAD_S: f64 = 3.0;
/// Auto DJ looks at the decks once a second.
pub const TICK_S: f64 = 1.0;
/// After an Auto DJ load, the next one waits for the transition and this.
pub const UNLOCK_EXTRA_S: f64 = 8.0;
/// One step of the `AutoMix` ramp (10 Hz).
pub const RAMP_STEP_S: f64 = 0.1;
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

/// The whole `AutoMix` transition: the ramp in, then the fade out.
pub fn transition_s(bpm: f64, bars: u32) -> f64 {
    bars_s(bpm, bars) * 2.0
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

/// Where the transition out of `deck` starts, and why: at its fade out
/// point when it has one (early enough that the transition ends with the
/// track), else as [`mix_start_s`] says.
pub fn mix_start(deck: &DeckLook, transition_s: f64) -> (f64, &'static str) {
    let at_end = (deck.length_s - transition_s).max(0.0);
    if let Some(fade) = deck.fade_out_s.filter(|f| (0.0..deck.length_s).contains(f)) {
        return (fade.min(at_end), "at its fade out");
    }
    let at = mix_start_s(deck.length_s, deck.last_cue_s, transition_s);
    if deck.last_cue_s == Some(at) {
        (at, "at its last hotcue")
    } else {
        (at, "to end with the track")
    }
}

/// Where the transition into the next track starts: at the track's last
/// hotcue (its outro) when that lies in the second half, else early enough
/// that the transition ends with the track.
pub fn mix_start_s(length_s: f64, last_cue_s: Option<f64>, transition_s: f64) -> f64 {
    let at_end = (length_s - transition_s).max(0.0);
    match last_cue_s {
        Some(cue) if (MIN_OUTRO_SHARE * length_s..length_s).contains(&cue) => cue.min(at_end),
        _ => at_end,
    }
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
    pub last_cue_s: Option<f64>,
    /// The track's fade out point: where the mix out of it starts.
    pub fade_out_s: Option<f64>,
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
pub fn tick(decks: &[DeckLook], bpm: f64, bars: u32) -> Tick {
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
    let (start_at, where_) = mix_start(&deck, transition_s(bpm, bars));
    if deck.position_s < start_at - LOAD_LEAD_S {
        return Tick::Wait(format!(
            "deck {letter}: mixes at {start_at:.0} s ({where_})"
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

/// A change the `AutoMix` ramp makes to the mixer or a deck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RampStep {
    Fader(usize, f32),
    BassEq(usize, f32),
    Stop(usize),
}

/// The two-phase `AutoMix` transition onto deck `new`: its fader rises from
/// 0 to full over the ramp; then the bass is swapped (killed on the decks
/// still playing, back to 0 dB on the new one) and those decks fade out
/// over the same time and stop.
#[derive(Debug, Clone, PartialEq)]
pub struct Ramp {
    new: usize,
    steps: u32,
    done: u32,
    since_step_s: f64,
    outgoing: Vec<(usize, f32)>,
    phase: u8,
}

impl Ramp {
    pub fn start(new: usize, bpm: f64, bars: u32) -> Self {
        let steps = (bars_s(bpm, bars) / RAMP_STEP_S).round().max(1.0) as u32;
        Self {
            new,
            steps,
            done: 0,
            since_step_s: 0.0,
            outgoing: Vec::new(),
            phase: 1,
        }
    }

    pub fn finished(&self) -> bool {
        self.phase == 0
    }

    /// Advances by `dt_s`; `playing` and `faders` are the decks now.
    pub fn advance(&mut self, dt_s: f64, playing: &[bool], faders: &[f32]) -> Vec<RampStep> {
        let mut out = Vec::new();
        self.since_step_s += dt_s;
        while self.since_step_s >= RAMP_STEP_S && !self.finished() {
            self.since_step_s -= RAMP_STEP_S;
            self.step(playing, faders, &mut out);
        }
        out
    }

    fn step(&mut self, playing: &[bool], faders: &[f32], out: &mut Vec<RampStep>) {
        self.done += 1;
        let t = (f64::from(self.done) / f64::from(self.steps)).min(1.0) as f32;
        let finished = self.done >= self.steps;
        if self.phase == 1 {
            out.push(RampStep::Fader(self.new, t));
            if finished {
                self.swap_bass(playing, faders, out);
            }
            return;
        }
        for &(deck, level) in &self.outgoing {
            out.push(RampStep::Fader(deck, level * (1.0 - t)));
            if finished {
                out.push(RampStep::Stop(deck));
                out.push(RampStep::BassEq(deck, EQ_CENTRE));
            }
        }
        if finished {
            self.phase = 0;
        }
    }

    fn swap_bass(&mut self, playing: &[bool], faders: &[f32], out: &mut Vec<RampStep>) {
        out.push(RampStep::Fader(self.new, 1.0));
        out.push(RampStep::BassEq(self.new, EQ_CENTRE));
        self.outgoing = (0..playing.len())
            .filter(|&d| d != self.new && playing[d])
            .map(|d| (d, faders.get(d).copied().unwrap_or(0.0)))
            .collect();
        if self.outgoing.is_empty() {
            self.phase = 0;
            return;
        }
        out.extend(
            self.outgoing
                .iter()
                .map(|&(d, _)| RampStep::BassEq(d, EQ_KILL)),
        );
        self.done = 0;
        self.phase = 2;
    }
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
        let old: AutomationSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, AutomationSettings::default());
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
        assert!((transition_s(128.0, 2) - 7.5).abs() < 1e-9);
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
    fn the_mix_starts_at_the_outro_cue_or_ends_with_the_track() {
        assert!((mix_start_s(300.0, None, 16.0) - 284.0).abs() < 1e-9);
        assert!((mix_start_s(300.0, Some(240.0), 16.0) - 240.0).abs() < 1e-9);
        // A cue in the first half is an intro or a drop.
        assert!((mix_start_s(300.0, Some(100.0), 16.0) - 284.0).abs() < 1e-9);
        // A cue too close to the end: still ends with the track.
        assert!((mix_start_s(300.0, Some(295.0), 16.0) - 284.0).abs() < 1e-9);
        assert!((mix_start_s(10.0, None, 16.0)).abs() < 1e-9);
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
    fn the_mix_starts_at_the_fade_out_point_before_any_other_rule() {
        let mut deck = playing(0.0);
        deck.last_cue_s = Some(240.0);
        assert_eq!(mix_start(&deck, 16.0), (240.0, "at its last hotcue"));
        deck.fade_out_s = Some(120.0);
        assert_eq!(
            mix_start(&deck, 16.0),
            (120.0, "at its fade out"),
            "even in the first half"
        );
        deck.fade_out_s = Some(295.0);
        assert_eq!(mix_start(&deck, 16.0).0, 284.0, "still ends with the track");
        deck.fade_out_s = Some(400.0);
        assert_eq!(mix_start(&deck, 16.0).0, 240.0, "past the end: ignored");
        deck.last_cue_s = None;
        assert_eq!(mix_start(&deck, 16.0), (284.0, "to end with the track"));
    }

    fn playing(position_s: f64) -> DeckLook {
        DeckLook {
            usable: true,
            playing: true,
            fader: 1.0,
            length_s: 300.0,
            position_s,
            last_cue_s: None,
            fade_out_s: None,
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
        assert!(matches!(tick(&[idle(), idle()], 120.0, 4), Tick::Wait(_)));
        let both = [playing(10.0), playing(10.0)];
        assert!(matches!(tick(&both, 120.0, 4), Tick::Wait(_)));
        let mut quiet = playing(290.0);
        quiet.fader = 0.05;
        assert!(matches!(tick(&[quiet, idle()], 120.0, 4), Tick::Wait(_)));
    }

    #[test]
    fn auto_dj_loads_the_lead_time_before_the_transition() {
        // 4 bars at 120 BPM: 8 s a phase, 16 s in all; mix at 284 s.
        assert!(matches!(
            tick(&[playing(280.0), idle()], 120.0, 4),
            Tick::Wait(_)
        ));
        assert_eq!(
            tick(&[playing(281.0), idle()], 120.0, 4),
            Tick::Load { from: 0, to: 1 }
        );
        let mut outro = playing(237.5);
        outro.last_cue_s = Some(240.0);
        assert_eq!(
            tick(&[idle(), outro], 120.0, 4),
            Tick::Load { from: 1, to: 0 }
        );
        let mut live = idle();
        live.usable = false;
        assert!(matches!(
            tick(&[playing(290.0), live], 120.0, 4),
            Tick::Wait(_)
        ));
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

    #[test]
    fn the_ramp_raises_swaps_the_bass_then_fades_out() {
        // 2 bars at 120 BPM: 4 s a phase, 40 steps.
        let mut ramp = Ramp::start(1, 120.0, 2);
        let playing = [true, true];
        let faders = [0.8, 0.0];
        let first = ramp.advance(0.1, &playing, &faders);
        assert_eq!(first, [RampStep::Fader(1, 0.025)]);
        let rest = ramp.advance(3.95, &playing, &faders);
        assert!(rest.contains(&RampStep::Fader(1, 1.0)));
        assert!(rest.contains(&RampStep::BassEq(1, EQ_CENTRE)));
        assert!(rest.contains(&RampStep::BassEq(0, EQ_KILL)));
        assert!(!ramp.finished());
        let out = ramp.advance(4.05, &playing, &faders);
        assert!(out.contains(&RampStep::Stop(0)));
        assert!(out.contains(&RampStep::BassEq(0, EQ_CENTRE)));
        assert!(ramp.finished());
        let RampStep::Fader(0, last) = out[out.len() - 3] else {
            panic!("{out:?}")
        };
        assert!(last.abs() < 1e-6);
    }

    #[test]
    fn the_ramp_ends_after_the_rise_with_nothing_to_fade_out() {
        let mut ramp = Ramp::start(0, 120.0, 2);
        let out = ramp.advance(4.2, &[false, false], &[0.0, 0.0]);
        assert!(out.contains(&RampStep::BassEq(0, EQ_CENTRE)));
        assert!(ramp.finished());
    }
}
