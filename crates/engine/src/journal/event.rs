//! What a set recording keeps of each command (`project`): a small value,
//! with the material a command carries (a decoded track, a built effect, a
//! keylock engine, a timecode decoder) replaced by what names it. Pure; no
//! allocation.

use fades_deck::{Command as DeckCommand, KeylockEngine};
use fades_fx::pad_host::{PadCommand, ReleaseKind};
use fades_fx::{Command as FxCommand, EffectKind, Mode, PadParams, Routing, mixer_fx::MixerFx};
use fades_mixer::Command as MixerCommand;
use fades_mixer::stem_strip::StemControls;
use fades_sampler::{CellParams, Command as SampleCommand};
use fades_sync::Command as SyncCommand;

use crate::outside::{ClockMove, DriveMove};
use crate::takeover::Key;
use crate::timecode::DeckTimecode;
use crate::{Command, DECKS, SampleDeckCommand, StemCommand, loop_recorder};

/// One recorded move.
#[derive(Debug, Clone)]
pub enum SetEvent {
    /// A player deck's command that carries no material.
    Deck(usize, DeckCommand),
    /// A deck took material: the app's load path records which track (by
    /// its identity) and with what grid and cues; this marks when.
    Material(usize, MaterialKind),
    Keylock(usize, KeylockEngine),
    Mixer(MixerCommand),
    Sync(SyncCommand),
    Fx(FxEvent),
    Stem(usize, StemEvent),
    SampleDeck(usize, SampleEvent),
    LoopRecorder(loop_recorder::Command),
    DeckTick(usize, bool),
    MasterTick(bool),
    /// A timecode record took the deck (with its settings) or let it go.
    Timecode(usize, Option<DeckTimecode>),
    TimecodeSettings(usize, DeckTimecode),
    /// An outside clock (Link) leads the tempo, or no longer does.
    LinkTimeline(bool),
    /// Outside audio: not in the set, so its use is only marked.
    LiveInput(usize, Option<(u16, u16)>),
    LiveGain(usize, f32),
    SendInput(Option<(u16, u16)>),
    /// The noise generators started again from this seed (`Command::Reseed`).
    Reseed(u32),
    /// A timecode record's drive of its deck in one block.
    Drive(usize, DriveMove),
    /// What an outside clock gave the sync in one block.
    Clock(ClockMove),
    /// The User took a control of a set's playback over (`Command::Take`).
    Take(Key),
    /// The control went back to the set (`Command::GiveBack`).
    GiveBack(Key),
}

/// Which material a deck took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialKind {
    Load,
    LoadStems,
    Grow,
    Ungrow,
    LoadPartial,
    LoadStreamed,
    Complete,
}

/// An FX command without its built effects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FxEvent {
    SetMode(usize, Mode),
    SetRouting(usize, Routing),
    SetOn(usize, bool),
    SetDryWet(usize, f32),
    /// The effect a slot took (the same kind on every channel).
    SetEffect {
        unit: usize,
        slot: usize,
        kind: EffectKind,
    },
    SetAmount(usize, usize, f32),
    SetSlotOn(usize, usize, bool),
    SetParam(usize, usize, f32),
    SetButton(usize, usize, bool),
    Assign {
        channel: usize,
        unit: usize,
        on: bool,
    },
    MixerFxSelect(usize, Option<MixerFx>),
    MixerFxOn(usize, bool),
    MixerFxKnob(usize, f32),
    MixerFxParameter(f32),
    /// A unit took a kit; the app records which.
    SetKit {
        unit: usize,
    },
    PatternKnob(usize, usize, f32),
    PatternDuck(usize, bool),
    PatternSound(usize, usize),
    PatternStep(usize, usize, bool),
    PatternReset(usize),
    PatternClear(usize),
    PatternRoll(usize, bool),
    LfoReset,
    Pad(usize, PadEvent),
}

/// A pad effect command without its built effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PadEvent {
    Start {
        layer: usize,
        kind: Option<EffectKind>,
        params: PadParams,
        quantized: bool,
        tail: bool,
    },
    Update {
        layer: usize,
        params: PadParams,
    },
    Stop {
        layer: usize,
    },
    StartRelease {
        kind: ReleaseKind,
        params: PadParams,
    },
    StopRelease,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StemEvent {
    Controls(usize, StemControls),
    /// The stems' mastering went on (built from settings the app keeps) or off.
    Mastering(bool),
}

/// A sample deck's command without its audio.
#[derive(Debug, Clone)]
pub enum SampleEvent {
    /// A sample deck went in; the app records which set.
    Installed,
    Removed,
    /// A cell took audio; the app records which.
    LoadCell {
        slot: usize,
        cell: usize,
        params: CellParams,
    },
    Deck(SampleCommand),
}

/// What a recording keeps of `command`; `None` for what does not change
/// the main sound (the preview and editor decks, taps, device wiring).
pub fn project(command: &Command) -> Option<SetEvent> {
    Some(match command {
        Command::Deck(d, c) if *d < DECKS => deck(*d, c),
        Command::Keylock(d, k) if *d < DECKS => SetEvent::Keylock(*d, k.engine()),
        Command::Mixer(c) => SetEvent::Mixer(*c),
        Command::Sync(c) => SetEvent::Sync(*c),
        Command::Fx(c) => SetEvent::Fx(fx(c)),
        Command::Stem(d, c) => SetEvent::Stem(
            *d,
            match c {
                StemCommand::Controls(i, controls) => StemEvent::Controls(*i, *controls),
                StemCommand::Mastering(m) => StemEvent::Mastering(m.is_some()),
            },
        ),
        Command::SampleDeck(d, c) => SetEvent::SampleDeck(*d, sample(c)),
        Command::LoopRecorder(c) => SetEvent::LoopRecorder(*c),
        Command::DeckTick(d, on) => SetEvent::DeckTick(*d, *on),
        Command::MasterTick(on) => SetEvent::MasterTick(*on),
        Command::Timecode(d, t) => SetEvent::Timecode(*d, t.as_ref().map(|t| t.settings())),
        Command::TimecodeSettings(d, s) => SetEvent::TimecodeSettings(*d, *s),
        Command::LinkTimeline(t) => SetEvent::LinkTimeline(t.is_some()),
        Command::LiveInput(d, r) => SetEvent::LiveInput(*d, *r),
        Command::LiveGain(d, g) => SetEvent::LiveGain(*d, *g),
        Command::SendInput(s) => SetEvent::SendInput(*s),
        Command::Reseed(seed) => SetEvent::Reseed(*seed),
        Command::Take(key) => SetEvent::Take(*key),
        Command::GiveBack(key) => SetEvent::GiveBack(*key),
        // The editor deck (and anything past the player decks), the
        // preview, taps and device wiring.
        Command::Deck(..)
        | Command::Dn2(..)
        | Command::Dn2Play(..)
        | Command::Dn2Resync(_)
        | Command::Dn2Tune(..)
        | Command::Keylock(..)
        | Command::Preview(_)
        | Command::RecordTap(_)
        | Command::KeyTap(_)
        | Command::RecordSource(_)
        | Command::Input(_)
        | Command::LoopRecorderCopy(_)
        | Command::Outputs(_)
        | Command::MidiClock(_)
        | Command::EditorClick(_)
        | Command::Shadow(_)
        | Command::Journal(_)
        | Command::Lane(_)
        | Command::DvsLog(_)
        | Command::Replay(_) => return None,
    })
}

fn deck(d: usize, command: &DeckCommand) -> SetEvent {
    let kind = match command {
        DeckCommand::Load(_) => MaterialKind::Load,
        // Stems, however they arrive (whole, decoding or streamed): a
        // playback loads them whole, so only that they are stems counts.
        DeckCommand::LoadStems(_) => MaterialKind::LoadStems,
        DeckCommand::LoadPartial(p) if p.layers() > 1 => MaterialKind::LoadStems,
        DeckCommand::LoadStreamed(s) if s.layers() > 1 => MaterialKind::LoadStems,
        DeckCommand::Grow(_) => MaterialKind::Grow,
        DeckCommand::Ungrow => MaterialKind::Ungrow,
        DeckCommand::LoadPartial(_) => MaterialKind::LoadPartial,
        DeckCommand::LoadStreamed(_) => MaterialKind::LoadStreamed,
        DeckCommand::Complete { .. } => MaterialKind::Complete,
        // Plain values: the clone copies them (no allocation).
        plain => return SetEvent::Deck(d, plain.clone()),
    };
    SetEvent::Material(d, kind)
}

fn fx(command: &FxCommand) -> FxEvent {
    match command {
        FxCommand::SetMode(u, m) => FxEvent::SetMode(*u, *m),
        FxCommand::SetRouting(u, r) => FxEvent::SetRouting(*u, *r),
        FxCommand::SetOn(u, on) => FxEvent::SetOn(*u, *on),
        FxCommand::SetDryWet(u, v) => FxEvent::SetDryWet(*u, *v),
        FxCommand::SetEffect {
            unit,
            slot,
            effects,
        } => FxEvent::SetEffect {
            unit: *unit,
            slot: *slot,
            kind: effects[0].kind(),
        },
        FxCommand::SetAmount(u, s, v) => FxEvent::SetAmount(*u, *s, *v),
        FxCommand::SetSlotOn(u, s, on) => FxEvent::SetSlotOn(*u, *s, *on),
        FxCommand::SetParam(u, i, v) => FxEvent::SetParam(*u, *i, *v),
        FxCommand::SetButton(u, i, on) => FxEvent::SetButton(*u, *i, *on),
        FxCommand::Assign { channel, unit, on } => FxEvent::Assign {
            channel: *channel,
            unit: *unit,
            on: *on,
        },
        FxCommand::MixerFxSelect(c, f) => FxEvent::MixerFxSelect(*c, *f),
        FxCommand::MixerFxOn(c, on) => FxEvent::MixerFxOn(*c, *on),
        FxCommand::MixerFxKnob(c, v) => FxEvent::MixerFxKnob(*c, *v),
        FxCommand::MixerFxParameter(v) => FxEvent::MixerFxParameter(*v),
        FxCommand::SetKit { unit, .. } => FxEvent::SetKit { unit: *unit },
        FxCommand::PatternKnob(u, k, v) => FxEvent::PatternKnob(*u, *k, *v),
        FxCommand::PatternDuck(u, on) => FxEvent::PatternDuck(*u, *on),
        FxCommand::PatternSound(u, s) => FxEvent::PatternSound(*u, *s),
        FxCommand::PatternStep(u, s, on) => FxEvent::PatternStep(*u, *s, *on),
        FxCommand::PatternReset(u) => FxEvent::PatternReset(*u),
        FxCommand::PatternClear(u) => FxEvent::PatternClear(*u),
        FxCommand::PatternRoll(u, on) => FxEvent::PatternRoll(*u, *on),
        FxCommand::LfoReset => FxEvent::LfoReset,
        FxCommand::Pad(u, p) => FxEvent::Pad(*u, pad(p)),
    }
}

fn pad(command: &PadCommand) -> PadEvent {
    match command {
        PadCommand::Start {
            layer,
            effect,
            params,
            quantized,
            tail,
        } => PadEvent::Start {
            layer: *layer,
            kind: effect.as_ref().map(|e| e.kind()),
            params: *params,
            quantized: *quantized,
            tail: *tail,
        },
        PadCommand::Update { layer, params } => PadEvent::Update {
            layer: *layer,
            params: *params,
        },
        PadCommand::Stop { layer } => PadEvent::Stop { layer: *layer },
        PadCommand::StartRelease { kind, params } => PadEvent::StartRelease {
            kind: *kind,
            params: *params,
        },
        PadCommand::StopRelease => PadEvent::StopRelease,
    }
}

fn sample(command: &SampleDeckCommand) -> SampleEvent {
    match command {
        SampleDeckCommand::Install(_) => SampleEvent::Installed,
        SampleDeckCommand::Remove => SampleEvent::Removed,
        SampleDeckCommand::Deck(SampleCommand::LoadCell { slot, cell, audio }) => {
            SampleEvent::LoadCell {
                slot: *slot,
                cell: *cell,
                params: audio.params,
            }
        }
        // Plain values: the clone copies them.
        SampleDeckCommand::Deck(c) => SampleEvent::Deck(c.clone()),
    }
}
