//! Every recorded move's encoding (`wire`), each kind under a fixed number.
//! A number once given is never reused: a kind that goes away keeps its
//! number unused; a new kind takes a new one.

use std::sync::Arc;

use fades_deck::{
    Command as DeckCommand, CueKind, CueLanding, CueMove, Grid, HotcuePoint, KeylockEngine,
    KeylockRange, LoopEdge, LoopRange,
};
use fades_formats::tempo::{Anchor, Helper, HelperKind, TempoMap};
use fades_fx::mixer_fx::MixerFx;
use fades_fx::pad_host::ReleaseKind;
use fades_fx::{EffectKind, Mode as FxMode, PadParams, Routing};
use fades_mixer::stem_strip::StemControls;
use fades_mixer::{
    Assign, Band, Command as MixerCommand, Dynamics, EqModel, FilterModel, LimiterModel,
};
use fades_sampler::{
    Behaviour, CellParams, Command as SampleCommand, PatternMode, PlayType, TriggerType,
};
use fades_sync::Command as SyncCommand;

use super::event::{FxEvent, MaterialKind, PadEvent, SampleEvent, SetEvent, StemEvent};
use super::wire::{Reader, Wire, wire_enum, wire_struct};
use crate::loop_recorder::{Command as LoopCommand, Source as LoopSource};
use crate::outside::{ClockMove, DriveMove};
use crate::takeover::Key;
use crate::timecode::Hand;
use crate::timecode::policy::{Correction as DriveCorrection, Drive, Motion};
use crate::timecode::{
    Correction, DeckTimecode, LostSignal, Margin, Mode as TimecodeMode, NeedleMap, Tuning,
};

wire_enum!(SetEvent {
    1 => Deck(d: usize, c: DeckCommand),
    2 => Material(d: usize, k: MaterialKind),
    3 => Keylock(d: usize, e: KeylockEngine),
    4 => Mixer(c: MixerCommand),
    5 => Sync(c: SyncCommand),
    6 => Fx(e: FxEvent),
    7 => Stem(d: usize, e: StemEvent),
    8 => SampleDeck(d: usize, e: SampleEvent),
    9 => LoopRecorder(c: LoopCommand),
    10 => DeckTick(d: usize, on: bool),
    11 => MasterTick(on: bool),
    12 => Timecode(d: usize, t: Option<DeckTimecode>),
    13 => TimecodeSettings(d: usize, t: DeckTimecode),
    14 => LinkTimeline(on: bool),
    15 => LiveInput(d: usize, pair: Option<(u16, u16)>),
    16 => LiveGain(d: usize, g: f32),
    // 17: the microphone, gone (sets that have it skip it).
    18 => SendInput(pair: Option<(u16, u16)>),
    19 => Reseed(seed: u32),
    20 => Drive(d: usize, m: DriveMove),
    21 => Clock(m: ClockMove),
    22 => Take(k: Key),
    23 => GiveBack(k: Key),
});

wire_enum!(MaterialKind {
    1 => Load,
    2 => LoadStems,
    3 => Grow,
    4 => Ungrow,
    5 => LoadPartial,
    6 => LoadStreamed,
    7 => Complete,
});

wire_enum!(DeckCommand {
    1 => Ungrow,
    2 => Unload,
    3 => SetGrid(g: Option<Grid>),
    4 => Play,
    5 => Pause,
    6 => TogglePlay,
    7 => Seek { seconds: f64 },
    8 => CueDown,
    9 => CueUp,
    10 => CupDown,
    11 => CupUp,
    12 => SetTempo(t: f64),
    13 => SetKeylock(on: bool),
    14 => SetKeylockRange(r: KeylockRange),
    15 => SetKeyAdjust(k: f32),
    16 => SetSnap(on: bool),
    17 => SetQuantize(on: bool),
    18 => Hotcue(i: usize),
    19 => DeleteHotcue(i: usize),
    20 => LoopIn,
    21 => LoopOut,
    22 => AutoLoop { beats: f64 },
    23 => LoopToggle,
    24 => FastLoop { beats: f64 },
    25 => LoopScale(s: f64),
    26 => SetLoop(l: Option<LoopRange>),
    27 => BeatJump { beats: f64, stay_in_loop: bool },
    28 => MoveLoop { edge: LoopEdge, beats: Option<f64>, steps: i32 },
    29 => ScratchStart,
    30 => ScratchMove(s: f64),
    31 => ScratchEnd,
    32 => Nudge(s: f64),
    33 => SetHotcues(h: [Option<HotcuePoint>; fades_deck::HOTCUES], id: u64),
    34 => JumpToCue(h: HotcuePoint),
    35 => RestoreCues { cue_s: Option<f64>, hotcues: [Option<HotcuePoint>; fades_deck::HOTCUES] },
    36 => SetSlip(on: bool),
    37 => Reverse(on: bool),
    38 => SetFreeze { on: bool, loop_beats: f64 },
    39 => FreezeSlice { slice: usize, pressed: bool },
    40 => SetSliceSize(s: usize),
    41 => Landed(l: CueLanding),
    42 => JogStart,
} skip [
    Self::Load(_),
    Self::LoadStems(_),
    Self::Grow(_),
    Self::LoadPartial(_),
    Self::LoadStreamed(_),
    Self::Complete { .. }
]);

impl Wire for Grid {
    fn put(&self, w: &mut Vec<u8>) {
        match self {
            Self::Fixed { bpm, anchor_s } => {
                1u8.put(w);
                bpm.put(w);
                anchor_s.put(w);
            }
            Self::Map(map) => {
                2u8.put(w);
                map.bpm().put(w);
                map.anchors().to_vec().put(w);
                map.helpers().to_vec().put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        match r.varint() {
            1 => Some(Self::Fixed {
                bpm: f64::get(r)?,
                anchor_s: f64::get(r)?,
            }),
            2 => {
                let bpm = f64::get(r)?;
                let anchors = Vec::<Anchor>::get(r)?;
                let helpers = Vec::<Helper>::get(r)?;
                let map = TempoMap::new(anchors, bpm)?.with_helpers(helpers);
                Some(Self::Map(Arc::new(map)))
            }
            _ => None,
        }
    }
}

wire_struct!(Anchor {
    time_s: f64,
    beat: i64
});
wire_struct!(Helper {
    time_s: f64,
    kind: HelperKind
});
wire_enum!(HelperKind {
    1 => Beat,
    2 => Downbeat,
    3 => Bar(n: i64),
});
wire_struct!(HotcuePoint { start_s: f64, kind: CueKind, loop_s: Option<f64> });
wire_enum!(CueKind {
    1 => Cue,
    2 => FadeIn,
    3 => FadeOut,
    4 => Load,
    5 => Grid,
    6 => Loop,
    7 => Drop,
    8 => Break,
    9 => Section,
    10 => Other(n: i32),
});
wire_struct!(CueLanding {
    what: CueMove,
    frame: f64,
    rate: u32,
    kind: CueKind,
    loop_frames: Option<f64>
});
wire_enum!(CueMove {
    1 => HotcueJump(slot: usize),
    2 => HotcueSet(slot: usize),
    3 => CueDown,
    4 => CueUp,
    5 => CupDown,
    6 => CupUp,
});
wire_struct!(LoopRange {
    start_s: f64,
    end_s: f64,
    active: bool
});
wire_enum!(LoopEdge {
    1 => Both,
    2 => In,
    3 => Out,
});
wire_enum!(KeylockRange {
    1 => Normal,
    2 => Scratch,
});
wire_enum!(KeylockEngine {
    1 => Light,
    2 => Fine,
});

wire_enum!(MixerCommand {
    1 => Gain(c: usize, v: f32),
    2 => Balance(c: usize, v: f32),
    3 => Mute(c: usize, on: bool),
    4 => MasterBalance(v: f32),
    5 => MasterMono(on: bool),
    6 => MonitorMono(on: bool),
    7 => Headroom(v: f32),
    8 => Eq(c: usize, b: Band, v: f32),
    9 => Filter(c: usize, v: f32),
    10 => Fader(c: usize, v: f32),
    11 => Cue(c: usize, on: bool),
    12 => Assign(c: usize, a: Assign),
    13 => Crossfader(v: f32),
    14 => CrossfaderCurve(v: f32),
    15 => MasterVolume(v: f32),
    16 => CueMix(v: f32),
    17 => CueVolume(v: f32),
    18 => FilterModel(m: FilterModel),
    19 => EqModel(m: EqModel),
    20 => FilterResonance(v: f32),
    21 => Limiter(on: bool),
    22 => Dynamics(d: Dynamics),
    23 => LimiterModel(m: LimiterModel),
    24 => CompressorAmount(v: f32),
});
wire_enum!(Band {
    1 => Low,
    2 => Mid,
    3 => High,
    4 => MidLow,
});
wire_enum!(Assign {
    1 => Thru,
    2 => A,
    3 => B,
});
wire_enum!(Dynamics {
    1 => Off,
    2 => Limiter,
    3 => CompressorLimiter,
});

wire_enum!(FilterModel {
    1 => Standard,
    2 => Club,
    3 => Ladder,
});
wire_enum!(EqModel {
    1 => Isolator,
    2 => FourBand,
    3 => WideIsolator,
    4 => Classic,
    5 => ThreeCentre,
    6 => SweepingShelves,
    7 => WideBands,
});
wire_enum!(LimiterModel {
    1 => Standard,
    2 => Transparent,
    3 => Classic,
});
wire_enum!(FxMode {
    1 => Group,
    2 => Single,
    3 => DrumMachine,
});
wire_enum!(Routing {
    1 => Insert,
    2 => PostFader,
    3 => Send,
});
wire_enum!(MixerFx {
    1 => Reverb,
    2 => DualDelay,
    3 => Noise,
    4 => TimeGater,
    5 => Flanger,
    6 => BarberPole,
    7 => DottedDelay,
    8 => Crush,
    9 => Jet,
    10 => BitCrush,
    11 => ColorNoise,
    12 => Pitch,
    13 => Space,
    14 => DubEcho,
    15 => ColorEcho,
    16 => Sweep,
    17 => GateComp,
    18 => KeyTune,
    19 => ColorReverb,
});
wire_enum!(EffectKind {
    1 => None,
    2 => Delay,
    3 => Reverb,
    4 => Flanger,
    5 => Phaser,
    6 => Gater,
    7 => LoFi,
    8 => ReverseDelay,
    9 => Chorus,
    10 => SmoothGater,
    11 => PartTrans,
    12 => PartEcho,
    13 => PartCoilEcho,
    14 => PartBeatFilter,
    15 => PartBeatFlanger,
    16 => PartBeatPhaser,
    17 => PartPan,
    18 => PartBeatDelay,
    19 => PartMultiTap,
    20 => PartRoll,
    21 => PartSlipRoll,
    22 => PartReverseRoll,
    23 => PartReleaseBrake,
    24 => PartReleaseEcho,
    25 => PartBackSpin,
});

wire_enum!(SyncCommand {
    1 => SetSync(d: usize, on: bool),
    2 => SetAutoMaster(on: bool),
    3 => SetMaster(d: Option<usize>),
    4 => SetOnAirOnly(on: bool),
    5 => SetOwnTempoStart(on: bool),
    6 => SetSampleDecksLead(on: bool),
    7 => TempoSync(d: usize),
    8 => PhaseSync(d: usize),
    9 => SetClockBpm(v: f64),
    10 => SetSessionBpm(v: f64),
    11 => Bend(d: usize, v: f64),
    12 => AlignBeat(d: usize),
    13 => ReleasePhase(d: usize),
    14 => SetExternal(on: bool),
    15 => SetLink(on: bool),
    16 => SetClock { bpm: f64, beat: f64 },
});

wire_enum!(FxEvent {
    1 => SetMode(u: usize, m: FxMode),
    2 => SetRouting(u: usize, r: Routing),
    3 => SetOn(u: usize, on: bool),
    4 => SetDryWet(u: usize, v: f32),
    5 => SetEffect { unit: usize, slot: usize, kind: EffectKind },
    6 => SetAmount(u: usize, s: usize, v: f32),
    7 => SetSlotOn(u: usize, s: usize, on: bool),
    8 => SetParam(u: usize, i: usize, v: f32),
    9 => SetButton(u: usize, i: usize, on: bool),
    10 => Assign { channel: usize, unit: usize, on: bool },
    11 => MixerFxSelect(c: usize, f: Option<MixerFx>),
    12 => MixerFxOn(c: usize, on: bool),
    13 => MixerFxKnob(c: usize, v: f32),
    14 => MixerFxParameter(v: f32),
    15 => SetKit { unit: usize },
    16 => PatternKnob(u: usize, k: usize, v: f32),
    17 => PatternDuck(u: usize, on: bool),
    18 => PatternSound(u: usize, s: usize),
    19 => PatternStep(u: usize, s: usize, on: bool),
    20 => PatternReset(u: usize),
    21 => PatternClear(u: usize),
    22 => PatternRoll(u: usize, on: bool),
    23 => LfoReset,
    24 => Pad(u: usize, p: PadEvent),
});
wire_enum!(PadEvent {
    1 => Start { layer: usize, kind: Option<EffectKind>, params: PadParams, quantized: bool, tail: bool },
    2 => Update { layer: usize, params: PadParams },
    3 => Stop { layer: usize },
    4 => StartRelease { kind: ReleaseKind, params: PadParams },
    5 => StopRelease,
});
wire_struct!(PadParams {
    beats: f64,
    level: f32,
    room: f32,
    color: f32
});
wire_enum!(ReleaseKind {
    1 => Brake,
    2 => Echo,
    3 => BackSpin,
});

wire_enum!(StemEvent {
    1 => Controls(i: usize, c: StemControls),
    2 => Mastering(on: bool),
});
wire_struct!(StemControls {
    volume: f32,
    mute: bool,
    filter: f32,
    fx_send: f32
});

wire_enum!(SampleEvent {
    1 => Installed,
    2 => Removed,
    3 => LoadCell { slot: usize, cell: usize, params: CellParams },
    4 => Deck(c: SampleCommand),
});
wire_enum!(SampleCommand {
    1 => UnloadCell { slot: usize, cell: usize },
    2 => SetCellParams { slot: usize, cell: usize, params: CellParams },
    3 => SetActiveCell { slot: usize, cell: usize },
    4 => Trigger { slot: usize, cell: usize, pressed: bool },
    5 => Stop { slot: usize, cell: usize },
    6 => TriggerNext { slot: usize, next: bool },
    7 => Restart { slot: usize },
    8 => SetKeylock { slot: usize, on: bool },
    9 => SetPunch { slot: usize, on: bool },
    10 => Play(on: bool),
    11 => SetBaseBpm(v: f64),
    12 => SetTempo(v: f64),
    13 => SetQuantize { on: bool, beats: f64 },
    14 => PhaseSync,
    15 => SetBehaviour(b: Behaviour),
    16 => SetSelectedCell { slot: usize, cell: usize },
    17 => SequencerOn(on: bool),
    18 => SequencerRecord(on: bool),
    19 => SequencerTrigger { slot: usize },
    20 => DeletePattern { slot: usize },
    21 => SetPattern { slot: usize, length: usize, speed: f64, mode: PatternMode },
    22 => SetSwing(v: f64),
} skip [Self::LoadCell { .. }]);
wire_struct!(CellParams {
    play_type: PlayType,
    trigger_type: TriggerType,
    synced: bool,
    reverse: bool,
    speed: f64,
    pitch: f32,
    gain: f32,
    offset_beats: f64,
    start_beats: f64,
    end_beats: f64,
    bpm: f64,
});
wire_enum!(PlayType {
    1 => Loop,
    2 => OneShot,
});
wire_enum!(TriggerType {
    1 => Gate,
    2 => Latch,
});
wire_struct!(Behaviour {
    auto_play: bool,
    one_shot_ignores_quantize: bool,
    one_shot_ignores_punch: bool,
});
wire_enum!(PatternMode {
    1 => Forward,
    2 => Backward,
    3 => PingPong,
    4 => Random,
});

wire_enum!(LoopCommand {
    1 => Record(on: bool),
    2 => Play(on: bool),
    3 => Delete,
    4 => Undo,
    5 => Size(s: usize),
    6 => Source(s: LoopSource),
    7 => DryWet(v: f32),
    8 => Decay(v: f32),
    9 => Latency(v: f32),
});
wire_enum!(LoopSource {
    1 => Main,
    2 => Cue,
    3 => Ext,
    // 4: the microphone, gone (sets that have it skip that move).
});

wire_struct!(DeckTimecode {
    mode: TimecodeMode,
    lost: LostSignal,
    margin: Margin,
    needle: NeedleMap,
    correction: Correction,
    tuning: Tuning,
});
wire_enum!(TimecodeMode {
    1 => Absolute,
    2 => Relative,
    3 => Internal,
});
wire_enum!(LostSignal {
    1 => Continue,
    2 => Stop,
});
wire_enum!(NeedleMap {
    1 => Exact,
    2 => Adaptive,
});
wire_struct!(Margin {
    out: f64,
    inside: f64,
    start: f64,
    settle_s: f64
});
wire_struct!(Correction {
    balance_db: f32,
    phase_deg: f32
});
wire_struct!(Tuning {
    knock_hold_s: f64,
    needle_lift_s: f64,
    needle_move_s: f64,
    slow_s: f64,
    fast_s: f64,
});

wire_enum!(Motion {
    1 => Roll { speed: f64 },
    2 => Synced { bend: f64 },
    3 => Handle { delta_s: f64 },
    4 => Free,
});
wire_enum!(DriveCorrection {
    1 => None,
    2 => Nudge(s: f64),
    3 => Seek(s: f64),
});
wire_struct!(Drive {
    motion: Motion,
    correction: DriveCorrection,
});
wire_struct!(Hand {
    scratching: bool,
    nudging: bool,
    bent: bool,
});
wire_struct!(DriveMove {
    drive: Option<Drive>,
    hand: Hand,
    speed: f64,
});
wire_struct!(ClockMove {
    tempo: Option<f64>,
    beat: Option<f64>,
    link: Option<f64>,
});

wire_enum!(Key {
    1 => Deck(d: usize),
    2 => Stems(d: usize),
    3 => SampleDeck(d: usize),
    4 => Fader(c: usize),
    5 => Gain(c: usize),
    6 => Eq(c: usize, b: Band),
    7 => Filter(c: usize),
    8 => ChannelFx(c: usize),
    9 => Cue(c: usize),
    10 => Balance(c: usize),
    11 => Mute(c: usize),
    12 => Assign(c: usize),
    13 => Crossfader,
    14 => MasterVolume,
    15 => MasterBalance,
    16 => CueMix,
    17 => CueVolume,
    18 => Dynamics,
    19 => FxUnit(u: usize),
    20 => Clock,
});
