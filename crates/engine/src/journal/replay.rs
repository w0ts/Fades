//! A recorded move made into a command again, for a set's playback
//! (`project` the other way): the effects and keylock engines a move names
//! are built here, off the audio thread. What a move cannot bring back on
//! its own (a deck's track, the stems' mastering, a sample deck or a kit)
//! the playback brings from what it prepared. Timecode records and outside
//! clocks play as they moved when recorded (`outside`); live inputs are
//! not in the set.

use fades_fx::Command as FxCommand;
use fades_fx::pad_host::PadCommand;
use fades_mixer::Command as MixerCommand;
use fades_sync::Command as SyncCommand;

use super::{FxEvent, PadEvent, SetEvent, StemEvent};
use crate::{
    Command, DECKS, ReplayMove, SampleDeckCommand, StemCommand, create_effect, keylock_of,
};

/// The command `event` stands for; `None` for one the playback brings
/// from elsewhere or leaves out, and for the editor's channel (recorded,
/// never played).
pub fn command(event: &SetEvent, rate: u32) -> Option<Command> {
    Some(match event {
        SetEvent::Deck(d, c) => Command::Deck(*d, c.clone()),
        SetEvent::Keylock(d, engine) => Command::Keylock(*d, keylock_of(*engine, rate)),
        SetEvent::Mixer(c) if mixer_channel(c).is_none_or(|ch| ch < DECKS) => Command::Mixer(*c),
        SetEvent::Sync(c) if sync_deck(c).is_none_or(|d| d < DECKS) => Command::Sync(*c),
        SetEvent::Fx(e) => Command::Fx(fx(e, rate)?),
        SetEvent::Stem(d, StemEvent::Controls(i, c)) => {
            Command::Stem(*d, StemCommand::Controls(*i, *c))
        }
        SetEvent::SampleDeck(d, super::SampleEvent::Deck(c)) => {
            Command::SampleDeck(*d, SampleDeckCommand::Deck(c.clone()))
        }
        SetEvent::SampleDeck(d, super::SampleEvent::Removed) => {
            Command::SampleDeck(*d, SampleDeckCommand::Remove)
        }
        SetEvent::LoopRecorder(c) => Command::LoopRecorder(*c),
        SetEvent::DeckTick(d, on) => Command::DeckTick(*d, *on),
        SetEvent::MasterTick(on) => Command::MasterTick(*on),
        SetEvent::Reseed(seed) => Command::Reseed(*seed),
        // The records and the outside clock, as they moved when recorded.
        SetEvent::Timecode(d, t) if *d < DECKS => {
            Command::Replay(ReplayMove::Timecode(*d, t.is_some()))
        }
        // A live input takes its deck from its record.
        SetEvent::LiveInput(d, Some(_)) if *d < DECKS => {
            Command::Replay(ReplayMove::Timecode(*d, false))
        }
        SetEvent::Drive(d, m) if *d < DECKS => Command::Replay(ReplayMove::Drive(*d, *m)),
        SetEvent::Clock(m) => Command::Replay(ReplayMove::Clock(*m)),
        SetEvent::Material(..)
        | SetEvent::Mixer(_)
        | SetEvent::Sync(_)
        | SetEvent::Stem(_, StemEvent::Mastering(_))
        | SetEvent::SampleDeck(..)
        | SetEvent::Timecode(..)
        | SetEvent::Drive(..)
        | SetEvent::Take(_)
        | SetEvent::GiveBack(_)
        | SetEvent::TimecodeSettings(..)
        | SetEvent::LinkTimeline(_)
        | SetEvent::LiveInput(..)
        | SetEvent::LiveGain(..)
        | SetEvent::Microphone(_)
        | SetEvent::SendInput(_) => return None,
    })
}

/// The mixer channel a command is for, if one.
pub fn mixer_channel(command: &MixerCommand) -> Option<usize> {
    match command {
        MixerCommand::Gain(c, _)
        | MixerCommand::Balance(c, _)
        | MixerCommand::Mute(c, _)
        | MixerCommand::Eq(c, ..)
        | MixerCommand::Filter(c, _)
        | MixerCommand::Fader(c, _)
        | MixerCommand::Cue(c, _)
        | MixerCommand::Assign(c, _) => Some(*c),
        _ => None,
    }
}

/// The deck a sync command is for, if one.
pub fn sync_deck(command: &SyncCommand) -> Option<usize> {
    match command {
        SyncCommand::SetSync(d, _)
        | SyncCommand::TempoSync(d)
        | SyncCommand::PhaseSync(d)
        | SyncCommand::Bend(d, _)
        | SyncCommand::AlignBeat(d)
        | SyncCommand::ReleasePhase(d) => Some(*d),
        SyncCommand::SetMaster(d) => *d,
        _ => None,
    }
}

fn fx(event: &FxEvent, rate: u32) -> Option<FxCommand> {
    Some(match *event {
        FxEvent::SetMode(u, m) => FxCommand::SetMode(u, m),
        FxEvent::SetRouting(u, r) => FxCommand::SetRouting(u, r),
        FxEvent::SetOn(u, on) => FxCommand::SetOn(u, on),
        FxEvent::SetDryWet(u, v) => FxCommand::SetDryWet(u, v),
        FxEvent::SetEffect { unit, slot, kind } => FxCommand::SetEffect {
            unit,
            slot,
            effects: std::array::from_fn(|_| create_effect(kind, rate)),
        },
        FxEvent::SetAmount(u, s, v) => FxCommand::SetAmount(u, s, v),
        FxEvent::SetSlotOn(u, s, on) => FxCommand::SetSlotOn(u, s, on),
        FxEvent::SetParam(u, i, v) => FxCommand::SetParam(u, i, v),
        FxEvent::SetButton(u, i, on) => FxCommand::SetButton(u, i, on),
        FxEvent::Assign { channel, unit, on } => FxCommand::Assign { channel, unit, on },
        FxEvent::MixerFxSelect(c, f) => FxCommand::MixerFxSelect(c, f),
        FxEvent::MixerFxOn(c, on) => FxCommand::MixerFxOn(c, on),
        FxEvent::MixerFxKnob(c, v) => FxCommand::MixerFxKnob(c, v),
        FxEvent::MixerFxParameter(v) => FxCommand::MixerFxParameter(v),
        // The kit's sounds are not in the set.
        FxEvent::SetKit { .. } => return None,
        FxEvent::PatternKnob(u, k, v) => FxCommand::PatternKnob(u, k, v),
        FxEvent::PatternDuck(u, on) => FxCommand::PatternDuck(u, on),
        FxEvent::PatternSound(u, s) => FxCommand::PatternSound(u, s),
        FxEvent::PatternStep(u, s, on) => FxCommand::PatternStep(u, s, on),
        FxEvent::PatternReset(u) => FxCommand::PatternReset(u),
        FxEvent::PatternClear(u) => FxCommand::PatternClear(u),
        FxEvent::PatternRoll(u, on) => FxCommand::PatternRoll(u, on),
        FxEvent::LfoReset => FxCommand::LfoReset,
        FxEvent::Pad(u, p) => FxCommand::Pad(u, pad(p, rate)),
    })
}

fn pad(event: PadEvent, rate: u32) -> PadCommand {
    match event {
        PadEvent::Start {
            layer,
            kind,
            params,
            quantized,
            tail,
        } => PadCommand::Start {
            layer,
            effect: kind.map(|k| {
                let mut effect = create_effect(k, rate);
                effect.set_pad(&params);
                effect
            }),
            params,
            quantized,
            tail,
        },
        PadEvent::Update { layer, params } => PadCommand::Update { layer, params },
        PadEvent::Stop { layer } => PadCommand::Stop { layer },
        PadEvent::StartRelease { kind, params } => PadCommand::StartRelease { kind, params },
        PadEvent::StopRelease => PadCommand::StopRelease,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::project;
    use crate::{DeckCommand, EDITOR, EffectKind};

    /// What a command projects to, made back into a command, projects the
    /// same: nothing is lost on the way through a set.
    #[test]
    fn a_projected_command_comes_back_as_it_went() {
        let commands = [
            Command::Deck(1, DeckCommand::Seek { seconds: 3.5 }),
            Command::Mixer(MixerCommand::Fader(2, 0.4)),
            Command::Mixer(MixerCommand::Crossfader(0.1)),
            Command::Sync(SyncCommand::SetSync(3, true)),
            Command::Fx(FxCommand::SetEffect {
                unit: 1,
                slot: 2,
                effects: std::array::from_fn(|_| create_effect(EffectKind::Delay, 48_000)),
            }),
            Command::Stem(0, StemCommand::Controls(1, crate::StemControls::default())),
            Command::Reseed(9),
            Command::Keylock(1, keylock_of(crate::KeylockEngine::Fine, 48_000)),
        ];
        for c in commands {
            let event = project(&c).unwrap();
            let back = command(&event, 48_000).unwrap();
            assert_eq!(
                format!("{:?}", project(&back)),
                format!("{:?}", Some(event))
            );
        }
    }

    #[test]
    fn the_editor_channel_and_outside_sources_are_not_played() {
        let editor = project(&Command::Mixer(MixerCommand::Cue(EDITOR, true))).unwrap();
        assert!(command(&editor, 48_000).is_none());
        let sync = project(&Command::Sync(SyncCommand::SetSync(EDITOR, true))).unwrap();
        assert!(command(&sync, 48_000).is_none());
        assert!(command(&SetEvent::LiveGain(0, 1.0), 48_000).is_none());
        assert!(command(&SetEvent::LinkTimeline(true), 48_000).is_none());
    }
}
