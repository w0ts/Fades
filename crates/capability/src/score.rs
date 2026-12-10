//! From a test result to limits: the rules, as pure functions with the
//! lines they are drawn at named. The values are the first ones; they are
//! calibrated against the devices (the table of each rule is a test).

use serde::{Deserialize, Serialize};

use crate::model::{AudioResult, Capability, ModelWindow, Skipped};

/// Less than this share of a callback left at the 99th slowest, in percent,
/// and the decks measured are too many for the device.
pub const MIN_HEADROOM_PCT: f32 = 30.0;
/// The share of the hop that all the decks' windows together may take: one
/// worker makes the windows of every playing deck in turn, and the rest is
/// kept for the screen, the audio and a tempo above 1.
pub const STEMS_SHARE: f32 = 0.8;
/// The least the stems of any playing deck may be ahead of its playhead,
/// in seconds, once they have started: below it the stems would run out
/// under the playhead. A first value, to calibrate on devices.
pub const MIN_STEM_BUFFER_S: f32 = 1.0;
/// Memory left for the system, in MiB, before a deck gets stems
/// (`realtime_stems::MIN_AVAILABLE`). Was 700 while the end of a track
/// spiked by about 720 MiB (four whole `f32` stems built at once); the
/// encoder now takes one stem at a time, about 150 MiB at the peak (not yet
/// measured on a device: check the memory log on the iPad).
pub const RESERVE_MIB: u32 = 500;
/// What a deck with its stems holds on top of its loaded mix, in MiB. The
/// stems are stored as `i16` (two bytes a sample): 4 x 2 x 2 x 44,100 x 360 s
/// = 243 MiB for a six minute track at 44.1 kHz (test
/// `a_block_takes_half_the_memory_of_f32` in `fades-deck`, half of the 485
/// MiB of `f32`), plus a margin for a longer track: 300.
pub const DECK_STEMS_MIB: u32 = 300;

/// MiB the `i16` stems of one deck hold for a track of `frames` frames at
/// `rate` Hz: four stems, stereo, two bytes a sample (about 40 MiB a minute
/// at 44.1 kHz, 44 at 48 kHz). The scoring uses the typical
/// `DECK_STEMS_MIB`; this is for a measurement or a check of one track.
pub fn stems_mib(frames: u64) -> u32 {
    u32::try_from((frames * 4 * 2 * 2).div_ceil(1 << 20)).unwrap_or(u32::MAX)
}
/// Above this the device slowed down while the windows ran.
pub const THERMAL_LIMIT: f32 = 1.3;
/// The most decks.
pub const MAX_DECKS: u8 = 4;
/// Dropouts the 4-deck run with the stem windows may have before the live
/// stems are lowered a tier: a stray one or two in that synthetic run (the
/// iPad's 2) is not a verdict, and the run plays more decks than the stems
/// are given.
pub const SEPARATION_DROPOUTS_ALLOWED: u32 = 2;

/// One stem model's time for a window of one deck, on this device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// Seconds one window took, steady state.
    pub window_s: f32,
    /// The seconds one window of this model has (its hop).
    pub hop_s: f32,
}

impl Window {
    /// Whether one deck's windows come inside the share of the hop.
    pub fn keeps_up(self) -> bool {
        self.window_s <= STEMS_SHARE * self.hop_s
    }
}

/// Which model the live stems use, from what each took on this device: the
/// better one (Best) when it keeps up with one deck, else Fast. `None` when
/// neither was measured.
pub fn pick_stem_model(fast: Option<Window>, best: Option<Window>) -> Option<StemModel> {
    match (fast, best) {
        (_, Some(b)) if b.keeps_up() => Some(StemModel::Long),
        (Some(_), _) => Some(StemModel::Short),
        // Only Best was measured and it is too slow: the limits turn the
        // stems off from its own result.
        (None, Some(_)) => Some(StemModel::Long),
        (None, None) => None,
    }
}

/// A stem model's window measured while the four stem decks played in the
/// audio stream, with the audio that dropped meanwhile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Concurrent {
    pub window: Window,
    /// Callbacks over their budget, stream errors and stalls during it.
    pub drops: u32,
}

impl Concurrent {
    /// Above real time for one deck and no audio dropped.
    pub fn clean(self) -> bool {
        self.window.keeps_up() && self.drops == 0
    }
}

/// Which model the live stems use when the windows were measured with the
/// audio running at the same time: the better one (Best) that keeps up with
/// one deck and drops no audio, else Fast under the same rule. When neither
/// is clean the single-model rule decides ([`pick_stem_model`]) and the
/// limits turn the stems down from the result itself.
pub fn pick_stem_model_concurrent(
    fast: Option<Concurrent>,
    best: Option<Concurrent>,
) -> Option<StemModel> {
    match (fast, best) {
        (_, Some(b)) if b.clean() => Some(StemModel::Long),
        (Some(f), _) if f.clean() => Some(StemModel::Short),
        _ => pick_stem_model(fast.map(|c| c.window), best.map(|c| c.window)),
    }
}

/// What the live stems use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StemModel {
    #[default]
    Long,
    Short,
    /// No live stems.
    Off,
}

impl StemModel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Long => "Best",
            Self::Short => "Fast",
            Self::Off => "Off",
        }
    }
}

/// The keylock engine: Fine (the better sound, much more processor time) or
/// Light.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub enum KeylockQuality {
    #[default]
    Light,
    Fine,
}

impl KeylockQuality {
    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Fine => "Fine",
        }
    }
}

/// What one keylock engine lets the person do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allowed {
    pub max_decks: u8,
    pub live_stems_decks: u8,
    pub stem_model: StemModel,
}

/// What the device allows.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    /// The decks the screen shows at most (1 to 4).
    pub max_decks: u8,
    /// Live stems on the first this many decks; 0 is off.
    pub live_stems_decks: u8,
    pub stem_model: StemModel,
    /// The keylock engine the test picked; `None`: not measured. The three
    /// limits above are what that engine allows.
    pub keylock: Option<KeylockQuality>,
    /// What the light engine allows, and the fine one (`None`: not measured).
    pub light: Allowed,
    pub fine: Option<Allowed>,
    /// Why the limits are what they are.
    pub reasons: Vec<Reason>,
}

impl Limits {
    /// Nothing limited: what a device that was not tested gets.
    pub fn none() -> Self {
        Self {
            max_decks: MAX_DECKS,
            live_stems_decks: MAX_DECKS,
            stem_model: StemModel::Long,
            keylock: None,
            light: Allowed {
                max_decks: MAX_DECKS,
                live_stems_decks: MAX_DECKS,
                stem_model: StemModel::Long,
            },
            fine: None,
            reasons: Vec::new(),
        }
    }

    /// What `engine` allows: the fine engine's own numbers when they were
    /// measured, else the light engine's.
    pub fn allowed(&self, engine: KeylockQuality) -> Allowed {
        match engine {
            KeylockQuality::Fine => self.fine.unwrap_or(self.light),
            KeylockQuality::Light => self.light,
        }
    }

    /// Whether anything is lower than the most the app does.
    pub fn limits_anything(&self) -> bool {
        self.max_decks < MAX_DECKS || self.live_stems_decks < MAX_DECKS
    }
}

/// Why a limit is set.
#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    /// The audio part did not run to the end: no limit on the decks.
    AudioNotMeasured,
    FourDecksTight {
        headroom_pct: f32,
        dropouts: u32,
    },
    TwoDecksTight {
        headroom_pct: f32,
        dropouts: u32,
    },
    /// Windows take longer than the time the decks give them.
    StemsTooSlow {
        window_s: f32,
        hop_s: f32,
    },
    /// Fewer decks than asked can be kept up with.
    StemsSharedWorker {
        decks: u8,
    },
    /// The decks with their stems mixed in leave too little of a callback.
    StemsAudioTight {
        headroom_pct: f32,
        dropouts: u32,
    },
    /// The fine keylock allows fewer decks or fewer stem decks than the light
    /// one: Light is used.
    FineKeylockLess,
    Throttled,
    DropoutsWhileSeparating,
    NoStemTest(Skipped),
    /// A scenario of the grid that decides a limit failed (the one just
    /// above the limit that was given).
    ScenarioFailed {
        scenario: crate::grid::Scenario,
        headroom_pct: f32,
        dropouts: u32,
    },
    Memory {
        free_mib: u32,
    },
}

/// What the rules need to know beyond the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Env {
    /// The device stops an app by its memory (`memory::limited`).
    pub limited_memory: bool,
}

/// The limits a result gives, for the keylock engine it picks (the light
/// one's four audio cases are the result's own, the fine one's are
/// `audio.fine`).
pub fn limits(c: &Capability, env: Env) -> Limits {
    if c.scenarios.is_empty() {
        legacy_limits(c, env)
    } else {
        crate::derive::grid_limits(c, env)
    }
}

/// The limits of a file from before the scenario grid: the audio cases, the
/// stem windows and the dropouts while separating, unchanged.
fn legacy_limits(c: &Capability, env: Env) -> Limits {
    let (light, fine) = per_engine(c, env);
    let keylock = choose_keylock(c, &light, fine.as_ref());
    let mut chosen = match (keylock, &fine) {
        (Some(KeylockQuality::Fine), Some(f)) => f.clone(),
        _ => light.clone(),
    };
    if keylock == Some(KeylockQuality::Light) && fine.is_some() {
        chosen.reasons.push(Reason::FineKeylockLess);
    }
    chosen.keylock = keylock;
    chosen.light = allowed_of(&light);
    chosen.fine = fine.as_ref().map(allowed_of);
    chosen
}

/// The engine the test picks: Fine when it allows the same decks and the
/// same live stems decks as Light (the person loses nothing by the better
/// sound) and the 2 decks case, the least a mix needs, did not drop audio on
/// it; else Light. `None` when the fine engine was not measured.
pub fn pick_keylock(c: &Capability, env: Env) -> Option<KeylockQuality> {
    if !c.scenarios.is_empty() {
        return crate::derive::grid_limits(c, env).keylock;
    }
    let (light, fine) = per_engine(c, env);
    choose_keylock(c, &light, fine.as_ref())
}

fn per_engine(c: &Capability, env: Env) -> (Limits, Option<Limits>) {
    let light = limits_of(c, env);
    let fine = c.audio.fine.measured().then(|| {
        let view = Capability {
            audio: c.audio.with_set(&c.audio.fine),
            ..c.clone()
        };
        limits_of(&view, env)
    });
    (light, fine)
}

fn allowed_of(l: &Limits) -> Allowed {
    Allowed {
        max_decks: l.max_decks,
        live_stems_decks: l.live_stems_decks,
        stem_model: l.stem_model,
    }
}

fn choose_keylock(c: &Capability, light: &Limits, fine: Option<&Limits>) -> Option<KeylockQuality> {
    let fine = fine?;
    let same = fine.max_decks >= light.max_decks && fine.live_stems_decks >= light.live_stems_decks;
    let two_held = holds(c.audio.fine.headroom_pct_2, c.audio.fine.dropouts_2) != Some(false);
    Some(if same && two_held {
        KeylockQuality::Fine
    } else {
        KeylockQuality::Light
    })
}

/// The limits the result's own four audio cases give.
fn limits_of(c: &Capability, env: Env) -> Limits {
    let mut reasons = Vec::new();
    let max_decks = decks_for_audio(c, &mut reasons);
    let live = stems_for_speed(c, &mut reasons).min(stems_for_audio(c, &mut reasons));
    let live = stems_for_memory(c, env, live, &mut reasons);
    let stem_model = match (live, c.quality) {
        (0, _) => StemModel::Off,
        (_, ModelWindow::Long) => StemModel::Long,
        (_, ModelWindow::Short) => StemModel::Short,
    };
    Limits {
        max_decks,
        live_stems_decks: live,
        stem_model,
        keylock: None,
        light: Limits::none().light,
        fine: None,
        reasons,
    }
}

/// Whether a run held: enough of every callback left, and not one dropout.
pub(crate) fn holds(headroom: Option<f32>, dropouts: u32) -> Option<bool> {
    headroom.map(|h| h >= MIN_HEADROOM_PCT && dropouts == 0)
}

pub(crate) fn decks_for_audio(c: &Capability, reasons: &mut Vec<Reason>) -> u8 {
    let a = &c.audio;
    match (
        holds(a.headroom_pct_4, a.dropouts_4),
        holds(a.headroom_pct_2, a.dropouts_2),
    ) {
        // Four held; or the 4 decks run did not happen (stopped) and what the
        // 2 decks run showed is all there is.
        (Some(true), _) | (None, Some(true)) => MAX_DECKS,
        (Some(false), two) => {
            reasons.push(Reason::FourDecksTight {
                headroom_pct: a.headroom_pct_4.unwrap_or(0.0),
                dropouts: a.dropouts_4,
            });
            tighten_to_two(c, two, reasons)
        }
        (None, Some(false)) => tighten_to_two(c, Some(false), reasons),
        (None, None) => {
            reasons.push(Reason::AudioNotMeasured);
            MAX_DECKS
        }
    }
}

fn tighten_to_two(c: &Capability, two: Option<bool>, reasons: &mut Vec<Reason>) -> u8 {
    match two {
        Some(false) => {
            reasons.push(Reason::TwoDecksTight {
                headroom_pct: c.audio.headroom_pct_2.unwrap_or(0.0),
                dropouts: c.audio.dropouts_2,
            });
            1
        }
        // Held, or not measured: two is the least a mix needs, the person
        // may set more by hand.
        Some(true) | None => 2,
    }
}

/// One tier down: 4, 2, 1, 0.
fn lower(decks: u8) -> u8 {
    match decks {
        4.. => 2,
        2..=3 => 1,
        _ => 0,
    }
}

/// How many times faster than the music a stem model runs: the audio one
/// window makes (the hop) over the time it took.
pub fn realtime_factor(hop_s: f32, window_s: f32) -> f32 {
    if window_s > 0.0 {
        hop_s / window_s
    } else {
        0.0
    }
}

/// The same for each of `decks` decks playing at once: the one worker makes
/// their windows in turn, so each deck gets its share.
pub fn deck_factor(hop_s: f32, window_s: f32, decks: u8) -> f32 {
    realtime_factor(hop_s, window_s) / f32::from(decks.max(1))
}

/// The decks that can have stems mixed in without the audio running short:
/// from the 2 and 4 decks runs that played stems. Not measured: no limit.
pub(crate) fn stems_for_audio(c: &Capability, reasons: &mut Vec<Reason>) -> u8 {
    let a = &c.audio;
    let tight = |h: Option<f32>, d| Reason::StemsAudioTight {
        headroom_pct: h.unwrap_or(0.0),
        dropouts: d,
    };
    match (
        holds(a.headroom_pct_4s, a.dropouts_4s),
        holds(a.headroom_pct_2s, a.dropouts_2s),
    ) {
        (Some(true), _) | (None, None) => MAX_DECKS,
        (Some(false) | None, Some(true)) => {
            reasons.push(tight(a.headroom_pct_4s, a.dropouts_4s));
            2
        }
        (Some(false), _) => {
            reasons.push(tight(a.headroom_pct_4s, a.dropouts_4s));
            1
        }
        (None, Some(false)) => {
            reasons.push(tight(a.headroom_pct_2s, a.dropouts_2s));
            1
        }
    }
}

/// Whether the separation itself made the audio drop: the run with the stem
/// windows dropped while the same 4 decks without them (the plain and the
/// stems runs) did not. Where the audio load alone already drops, the
/// dropouts of the run with the separation are that load's, not the
/// separation's: the audio table limits the decks for them.
fn separation_dropped_audio(a: &AudioResult) -> bool {
    a.dropouts_4 == 0
        && a.dropouts_4s == 0
        && a.dropouts_while_separating
            .is_some_and(|d| d > SEPARATION_DROPOUTS_ALLOWED)
}

/// The decks whose windows the one worker keeps up with.
pub(crate) fn stems_for_speed(c: &Capability, reasons: &mut Vec<Reason>) -> u8 {
    let s = &c.stems;
    let Some(w1) = s.window_s[0] else {
        return match &s.skipped {
            // Not measured, so not limited. Without the model nothing runs.
            Some(Skipped::NotEnoughMemory) => {
                reasons.push(Reason::NoStemTest(Skipped::NotEnoughMemory));
                0
            }
            Some(why) => {
                reasons.push(Reason::NoStemTest(why.clone()));
                MAX_DECKS
            }
            None => MAX_DECKS,
        };
    };
    let fits = |n: u8, window: Option<f32>| {
        window.is_some_and(|w| w * f32::from(n) <= STEMS_SHARE * c.hop_s)
    };
    // Three decks have no run of their own: the four-deck window is
    // their (slower, so safe) measure.
    let mut decks = [
        (4u8, s.window_s[2]),
        (3, s.window_s[2]),
        (2, s.window_s[1]),
        (1, Some(w1)),
    ]
    .into_iter()
    .find(|&(n, w)| fits(n, w))
    .map_or(0, |(n, _)| n);
    if decks == 0 {
        reasons.push(Reason::StemsTooSlow {
            window_s: w1,
            hop_s: c.hop_s,
        });
        return 0;
    }
    if decks < MAX_DECKS {
        reasons.push(Reason::StemsSharedWorker { decks });
    }
    if s.thermal_ratio.is_some_and(|t| t > THERMAL_LIMIT) {
        reasons.push(Reason::Throttled);
        decks = lower(decks);
    }
    if separation_dropped_audio(&c.audio) {
        reasons.push(Reason::DropoutsWhileSeparating);
        decks = lower(decks);
    }
    decks
}

/// Stems on fewer decks when the memory left would not hold them.
pub(crate) fn stems_for_memory(
    c: &Capability,
    env: Env,
    decks: u8,
    reasons: &mut Vec<Reason>,
) -> u8 {
    let Some(free) = c.memory.free_mib.filter(|_| env.limited_memory) else {
        return decks;
    };
    let room = free.saturating_sub(RESERVE_MIB);
    let by_memory = u8::try_from(room / DECK_STEMS_MIB).unwrap_or(u8::MAX);
    if by_memory < decks {
        reasons.push(Reason::Memory { free_mib: free });
    }
    decks.min(by_memory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AudioResult, Backend, CaseSet, MemoryResult, StemsResult};

    fn audio(h2: f32, h4: f32, dropouts_4: u32) -> AudioResult {
        AudioResult {
            headroom_pct_2: Some(h2),
            headroom_pct_4: Some(h4),
            dropouts_4,
            ..AudioResult::default()
        }
    }

    fn device(audio: AudioResult, w: [Option<f32>; 3], hop_s: f32) -> Capability {
        Capability {
            hop_s,
            quality: if hop_s > 4.0 {
                ModelWindow::Long
            } else {
                ModelWindow::Short
            },
            backend: Backend::Cpu { threads: 2 },
            audio,
            stems: StemsResult {
                window_s: w,
                ..StemsResult::default()
            },
            ..Capability::default()
        }
    }

    /// The four cases of one engine: every case held except where `h` says
    /// (`(decks, stems)`: headroom, dropouts).
    fn cases(h2: f32, h4: f32, h2s: f32, h4s: f32, drops: u32) -> CaseSet {
        CaseSet {
            headroom_pct_2: Some(h2),
            headroom_pct_4: Some(h4),
            headroom_pct_2s: Some(h2s),
            headroom_pct_4s: Some(h4s),
            dropouts_4s: drops,
            ..CaseSet::default()
        }
    }

    fn both(light: CaseSet, fine: CaseSet) -> Capability {
        let a = AudioResult {
            fine,
            ..AudioResult::default().with_set(&light)
        };
        device(a, [None; 3], 5.85)
    }

    #[test]
    fn fine_is_picked_when_it_allows_what_light_does() {
        // The Mac: both hold everything.
        let c = both(
            cases(80.0, 71.0, 70.0, 60.0, 0),
            cases(70.0, 40.0, 50.0, 34.0, 0),
        );
        assert_eq!(pick_keylock(&c, Env::default()), Some(KeylockQuality::Fine));
        let l = limits(&c, Env::default());
        assert_eq!((l.max_decks, l.live_stems_decks), (4, 4));
        assert_eq!(l.keylock, Some(KeylockQuality::Fine));
        assert_eq!(l.fine, Some(l.light));
        // Same limits though Fine is tighter: 2 decks with stems on both.
        let tight = both(
            cases(80.0, 71.0, 70.0, 20.0, 0),
            cases(70.0, 40.0, 50.0, 10.0, 0),
        );
        assert_eq!(
            pick_keylock(&tight, Env::default()),
            Some(KeylockQuality::Fine)
        );
    }

    #[test]
    fn fine_that_allows_fewer_decks_or_fewer_stem_decks_loses_to_light() {
        // Fine cannot hold 4 plain decks: 2 against 4.
        let decks = both(
            cases(80.0, 71.0, 70.0, 60.0, 0),
            cases(70.0, 12.0, 50.0, 34.0, 0),
        );
        let l = limits(&decks, Env::default());
        assert_eq!(l.keylock, Some(KeylockQuality::Light));
        assert_eq!(
            (l.max_decks, l.live_stems_decks),
            (4, 4),
            "what Light allows"
        );
        assert_eq!(l.fine.map(|f| f.max_decks), Some(2));
        assert!(l.reasons.contains(&Reason::FineKeylockLess));
        // Fine holds the decks but not 4 with stems: 2 stem decks, not 4.
        let stems = both(
            cases(80.0, 71.0, 70.0, 60.0, 0),
            cases(70.0, 40.0, 50.0, 12.0, 0),
        );
        let s = limits(&stems, Env::default());
        assert_eq!(s.keylock, Some(KeylockQuality::Light));
        assert_eq!(s.fine.map(|f| f.live_stems_decks), Some(2));
        // A dropout is what makes a case not hold.
        let dropped = both(
            cases(80.0, 71.0, 70.0, 60.0, 0),
            cases(70.0, 40.0, 50.0, 60.0, 1),
        );
        assert_eq!(
            pick_keylock(&dropped, Env::default()),
            Some(KeylockQuality::Light)
        );
    }

    #[test]
    fn when_both_drop_the_cheaper_engine_is_used_and_nothing_is_picked_untested() {
        // Both fail even the 2 decks case: Fine allows no more, but dropped
        // audio at the least a mix needs, so Light.
        let bad = |d| CaseSet {
            dropouts_2: d,
            ..cases(5.0, 5.0, 5.0, 5.0, 0)
        };
        let c = both(bad(4), bad(9));
        let l = limits(&c, Env::default());
        assert_eq!(l.keylock, Some(KeylockQuality::Light));
        assert_eq!(l.max_decks, 1);
        // Fine not measured (an old result, or the cases stopped): no pick.
        let old = device(audio(80.0, 71.0, 0), [None; 3], 5.85);
        assert_eq!(pick_keylock(&old, Env::default()), None);
        assert_eq!(limits(&old, Env::default()).fine, None);
        assert_eq!(limits(&Capability::default(), Env::default()).keylock, None);
    }

    #[test]
    fn the_limits_are_those_of_the_picked_engine_and_each_engines_are_kept() {
        let c = both(
            cases(80.0, 71.0, 70.0, 60.0, 0),
            cases(70.0, 12.0, 50.0, 34.0, 0),
        );
        let l = limits(&c, Env::default());
        assert_eq!(l.allowed(KeylockQuality::Light).max_decks, 4);
        assert_eq!(
            l.allowed(KeylockQuality::Fine).max_decks,
            2,
            "if chosen by hand"
        );
        let untested_fine = limits(
            &device(audio(80.0, 71.0, 0), [None; 3], 5.85),
            Env::default(),
        );
        assert_eq!(
            untested_fine.allowed(KeylockQuality::Fine),
            untested_fine.light
        );
    }

    #[test]
    fn a_result_from_before_the_keylock_cases_still_reads_with_fine_not_measured() {
        let a: AudioResult = serde_json::from_str(r#"{"headroom_pct_4": 50.0}"#).unwrap();
        assert!(!a.fine.measured());
        assert_eq!(a.light_set().headroom_pct_4, Some(50.0));
        let back = AudioResult::default().with_set(&a.light_set());
        assert_eq!(back.headroom_pct_4, Some(50.0));
    }

    const LIMITED: Env = Env {
        limited_memory: true,
    };

    #[test]
    fn the_mac_with_the_long_model_is_not_limited() {
        // Core ML: 0.08 s a window against a hop of 5.85 s.
        let mac = device(
            audio(80.0, 71.0, 0),
            [Some(0.08), Some(0.09), Some(0.10)],
            5.85,
        );
        let l = limits(&mac, Env::default());
        assert_eq!((l.max_decks, l.live_stems_decks), (4, 4));
        assert_eq!(l.stem_model, StemModel::Long);
        assert_eq!(l.reasons, Vec::new());
        assert!(!l.limits_anything());
        // On the processor: 0.75 s, and 4 x 0.75 = 3.0 is inside 0.8 x 5.85.
        let cpu = device(
            audio(80.0, 71.0, 0),
            [Some(0.75), Some(0.75), Some(0.76)],
            5.85,
        );
        assert_eq!(limits(&cpu, Env::default()).live_stems_decks, 4);
    }

    #[test]
    fn the_ipad_on_the_processor_gets_no_live_stems() {
        // 5.5 s a window against a hop of 2.925 s: 1.9 times too slow.
        let ipad = device(audio(60.0, 38.0, 0), [Some(5.5), None, None], 2.925);
        let l = limits(&ipad, LIMITED);
        assert_eq!(l.live_stems_decks, 0);
        assert_eq!(l.stem_model, StemModel::Off);
        assert_eq!(l.max_decks, 4, "the audio alone is fine");
        assert!(matches!(l.reasons[0], Reason::StemsTooSlow { .. }));
    }

    #[test]
    fn an_ipad_on_the_graphics_processor_could_keep_four_decks() {
        let ipad = device(
            audio(60.0, 38.0, 0),
            [Some(0.3), Some(0.3), Some(0.3)],
            2.925,
        );
        // 4 x 0.3 = 1.2 <= 0.8 x 2.925 = 2.34.
        let l = limits(&ipad, LIMITED);
        assert_eq!(l.live_stems_decks, 4);
        assert_eq!(l.stem_model, StemModel::Short);
    }

    #[test]
    fn the_worker_serves_as_many_decks_as_its_time_allows() {
        let hop = 2.925;
        let w = |a, b, c| device(audio(60.0, 60.0, 0), [Some(a), Some(b), Some(c)], hop);
        // 4 x 0.7 = 2.8 > 2.34, 3 x 0.7 = 2.1 fits: three decks.
        assert_eq!(
            limits(&w(0.5, 0.5, 0.7), Env::default()).live_stems_decks,
            3
        );
        assert_eq!(
            limits(&w(0.7, 0.7, 0.7), Env::default()).live_stems_decks,
            3
        );
        // 3 x 0.9 = 2.7 > 2.34, 2 x 0.9 = 1.8 fits: two decks.
        assert_eq!(
            limits(&w(0.9, 0.9, 0.9), Env::default()).live_stems_decks,
            2
        );
        assert_eq!(
            limits(&w(1.5, 1.5, 1.5), Env::default()).live_stems_decks,
            1
        );
        assert_eq!(
            limits(&w(2.4, 2.4, 2.4), Env::default()).live_stems_decks,
            0
        );
    }

    #[test]
    fn a_missing_bigger_run_is_not_allowed() {
        let hop = 2.925;
        // x4 skipped for memory: four decks are not allowed, two are.
        let mut c = device(audio(60.0, 60.0, 0), [Some(0.3), Some(0.3), None], hop);
        c.stems.skipped = Some(Skipped::NotEnoughMemory);
        assert_eq!(limits(&c, Env::default()).live_stems_decks, 2);
        c.stems.window_s = [Some(0.3), None, None];
        assert_eq!(limits(&c, Env::default()).live_stems_decks, 1);
    }

    #[test]
    fn a_slow_down_or_dropouts_with_the_windows_running_lower_a_tier() {
        let hop = 5.85;
        let mut c = device(audio(80.0, 80.0, 0), [Some(0.1), Some(0.1), Some(0.1)], hop);
        c.stems.thermal_ratio = Some(1.5);
        assert_eq!(limits(&c, Env::default()).live_stems_decks, 2);
        c.audio.dropouts_while_separating = Some(3);
        assert_eq!(limits(&c, Env::default()).live_stems_decks, 1);
        c.stems.thermal_ratio = Some(1.1);
        c.audio.dropouts_while_separating = Some(0);
        assert_eq!(limits(&c, Env::default()).live_stems_decks, 4);
    }

    #[test]
    fn dropouts_the_audio_load_alone_makes_do_not_lower_the_stems() {
        // The iPhone's log: windows 0.53/0.70/0.64 s, hop 2.925 s, 1934 MiB.
        let mut a = audio(60.0, 60.0, 600);
        a.dropouts_while_separating = Some(603);
        let mut c = device(a, [Some(0.53), Some(0.70), Some(0.64)], 2.925);
        c.memory = MemoryResult {
            free_mib: Some(1934),
            ..MemoryResult::default()
        };
        let l = limits(&c, LIMITED);
        assert_eq!(l.live_stems_decks, 3, "{:?}", l.reasons);
        assert!(!l.reasons.contains(&Reason::DropoutsWhileSeparating));
        // Dropouts only while separating still lower it.
        c.audio.dropouts_4 = 0;
        c.audio.dropouts_while_separating = Some(603);
        assert_eq!(limits(&c, LIMITED).live_stems_decks, 1);
    }

    #[test]
    fn a_stray_dropout_or_two_while_separating_does_not_lower_the_stems() {
        // The iPad's result: windows 0.71/0.71/0.69 s, hop 2.925 s, 1808 MiB,
        // 2 dropouts while separating, none without.
        let mut a = audio(60.0, 60.0, 0);
        a.dropouts_while_separating = Some(2);
        let mut c = device(a, [Some(0.71), Some(0.71), Some(0.69)], 2.925);
        c.memory = MemoryResult {
            free_mib: Some(1808),
            ..MemoryResult::default()
        };
        let l = limits(&c, LIMITED);
        // Memory allows (1808 - 500) / 300 = 4 decks, the speed three.
        assert_eq!(l.live_stems_decks, 3, "{:?}", l.reasons);
        c.audio.dropouts_while_separating = Some(3);
        assert_eq!(limits(&c, LIMITED).live_stems_decks, 1);
    }

    #[test]
    fn three_decks_of_stems_when_the_windows_and_the_memory_allow_them() {
        // The iPad's windows (0.71/0.71/0.69 s, hop 2.925 s): three decks fit
        // the speed (3 x 0.69 <= 0.8 x 2.925), four do not. Memory is what
        // holds it at two when little is free (800 spare is two decks).
        let mut c = device(
            audio(60.0, 60.0, 0),
            [Some(0.71), Some(0.71), Some(0.69)],
            2.925,
        );
        c.memory = MemoryResult {
            free_mib: Some(1_300),
            ..MemoryResult::default()
        };
        assert_eq!(limits(&c, LIMITED).live_stems_decks, 2);
        c.memory.free_mib = Some(1808);
        assert_eq!(
            limits(&c, LIMITED).live_stems_decks,
            3,
            "the iPad: 4 by memory"
        );
    }

    #[test]
    fn the_audio_table_caps_the_decks() {
        let d = |h2, h4, drops| limits(&device(audio(h2, h4, drops), [None; 3], 5.85), LIMITED);
        assert_eq!(d(60.0, 30.0, 0).max_decks, 4, "30 % is enough");
        assert_eq!(d(60.0, 29.9, 0).max_decks, 2, "the User's example");
        assert_eq!(d(60.0, 80.0, 1).max_decks, 2, "one dropout is too many");
        assert_eq!(d(25.0, 10.0, 0).max_decks, 1);
        let two_tight = d(25.0, 10.0, 0);
        assert!(
            two_tight
                .reasons
                .iter()
                .any(|r| matches!(r, Reason::TwoDecksTight { .. }))
        );
    }

    #[test]
    fn an_audio_test_that_did_not_run_limits_nothing() {
        let c = device(AudioResult::default(), [None; 3], 5.85);
        let l = limits(&c, Env::default());
        assert_eq!(l.max_decks, 4);
        assert!(l.reasons.contains(&Reason::AudioNotMeasured));
        // Only the 2 decks run happened, and it held.
        let mut half = c;
        half.audio.headroom_pct_2 = Some(50.0);
        assert_eq!(limits(&half, Env::default()).max_decks, 4);
    }

    #[test]
    fn memory_left_decides_how_many_decks_get_stems() {
        let hop = 2.925;
        let mut c = device(audio(60.0, 60.0, 0), [Some(0.3), Some(0.3), Some(0.3)], hop);
        let with = |c: &mut Capability, free: Option<u32>| {
            c.memory = MemoryResult {
                free_mib: free,
                footprint_peak_mib: None,
            };
            limits(c, LIMITED).live_stems_decks
        };
        assert_eq!(with(&mut c, Some(1_300)), 2, "800 spare: two decks");
        assert_eq!(with(&mut c, Some(1_400)), 3);
        assert_eq!(with(&mut c, Some(1_700)), 4);
        assert_eq!(with(&mut c, Some(799)), 0, "under one deck and the reserve");
        assert_eq!(with(&mut c, Some(800)), 1, "one deck and the reserve");
        assert_eq!(with(&mut c, Some(6_000)), 4);
        assert_eq!(with(&mut c, None), 4, "the system does not tell: no limit");
        let mut free = c.clone();
        free.memory.free_mib = Some(100);
        assert_eq!(
            limits(&free, Env::default()).live_stems_decks,
            4,
            "a computer is not held by it"
        );
    }

    #[test]
    fn the_stems_of_a_track_cost_about_forty_mib_a_minute() {
        assert_eq!(stems_mib(44_100 * 360), 243, "six minutes at 44.1 kHz");
        assert_eq!(stems_mib(48_000 * 60), 44);
        assert_eq!(stems_mib(0), 0);
        assert!(stems_mib(44_100 * 360) <= DECK_STEMS_MIB);
    }

    #[test]
    fn a_light_load_allows_four_decks() {
        // Four decks using 8 % of the audio time leave 92 %: four decks.
        let load_8 = device(audio(95.0, 92.0, 0), [None; 3], 5.85);
        assert_eq!(limits(&load_8, LIMITED).max_decks, 4);
        // The other way round: 8 % left is one deck.
        let load_92 = device(audio(25.0, 8.0, 0), [None; 3], 5.85);
        assert_eq!(limits(&load_92, LIMITED).max_decks, 1);
        assert!((crate::model::load_pct(92.0) - 8.0).abs() < 1e-4);
    }

    #[test]
    fn core_ml_windows_of_a_second_fraction_allow_live_stems_on_every_deck() {
        // 0.45 s a window against a hop of 2.925 s: 4 x 0.45 = 1.8 <= 2.34.
        let ipad = device(
            audio(80.0, 70.0, 0),
            [Some(0.45), Some(0.45), Some(0.45)],
            2.925,
        );
        let l = limits(&ipad, LIMITED);
        assert_eq!(l.live_stems_decks, 4);
        assert_eq!(l.stem_model, StemModel::Short);
        assert_eq!(l.stem_model.name(), "Fast");
        // 0.7 s: 4 x 0.7 = 2.8 is over the 0.8 share, 3 x 0.7 = 2.1 is not.
        let slower = device(
            audio(80.0, 70.0, 0),
            [Some(0.7), Some(0.7), Some(0.7)],
            2.925,
        );
        assert_eq!(limits(&slower, LIMITED).live_stems_decks, 3);
        // 0.9 s: 3 x 0.9 = 2.7 is over, 2 x 0.9 is not.
        let slowest = device(
            audio(80.0, 70.0, 0),
            [Some(0.9), Some(0.9), Some(0.9)],
            2.925,
        );
        assert_eq!(limits(&slowest, LIMITED).live_stems_decks, 2);
    }

    #[test]
    fn without_the_model_nothing_about_stems_is_limited() {
        let mut c = device(audio(60.0, 60.0, 0), [None; 3], 5.85);
        c.stems.skipped = Some(Skipped::NoModel);
        let l = limits(&c, Env::default());
        assert_eq!(l.live_stems_decks, 4);
        assert!(l.reasons.contains(&Reason::NoStemTest(Skipped::NoModel)));
    }

    #[test]
    fn a_model_that_drops_audio_while_stemming_is_not_picked_even_when_fast() {
        let run = |window_s, hop_s, drops| {
            Some(Concurrent {
                window: Window { window_s, hop_s },
                drops,
            })
        };
        let fast = run(0.4, 2.925, 0);
        assert_eq!(
            pick_stem_model_concurrent(fast, run(0.8, 5.85, 0)),
            Some(StemModel::Long)
        );
        assert_eq!(
            pick_stem_model_concurrent(fast, run(0.8, 5.85, 3)),
            Some(StemModel::Short),
            "above 1x but the audio dropped: not Best"
        );
        assert_eq!(
            pick_stem_model_concurrent(run(0.4, 2.925, 2), run(0.8, 5.85, 3)),
            Some(StemModel::Long),
            "none is clean: the single rule decides"
        );
        assert_eq!(pick_stem_model_concurrent(None, None), None);
    }

    #[test]
    fn the_better_model_is_picked_when_it_keeps_up() {
        let fast = Some(Window {
            window_s: 0.4,
            hop_s: 2.925,
        });
        let best = |w| {
            Some(Window {
                window_s: w,
                hop_s: 5.85,
            })
        };
        assert_eq!(pick_stem_model(fast, best(0.8)), Some(StemModel::Long));
        assert_eq!(pick_stem_model(fast, best(4.8)), Some(StemModel::Short));
        assert_eq!(pick_stem_model(fast, None), Some(StemModel::Short));
        assert_eq!(pick_stem_model(None, best(9.0)), Some(StemModel::Long));
        assert_eq!(pick_stem_model(None, None), None);
    }

    #[test]
    fn stems_in_the_audio_cap_the_live_decks_and_the_factor_is_per_deck() {
        let mut c = device(
            audio(80.0, 80.0, 0),
            [Some(0.1), Some(0.1), Some(0.1)],
            5.85,
        );
        c.audio.headroom_pct_2s = Some(70.0);
        c.audio.headroom_pct_4s = Some(10.0);
        let l = limits(&c, Env::default());
        assert_eq!((l.max_decks, l.live_stems_decks), (4, 2));
        c.audio.headroom_pct_2s = Some(5.0);
        assert_eq!(limits(&c, Env::default()).live_stems_decks, 1);
        assert!((realtime_factor(2.925, 0.9) - 3.25).abs() < 1e-3);
        assert!((deck_factor(2.925, 0.9, 2) - 1.625).abs() < 1e-3);
        assert_eq!(realtime_factor(2.925, 0.0), 0.0);
    }
}
