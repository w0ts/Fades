//! The mixer controls whose engine commands follow from the knob alone,
//! the rest of the mixer's state being held in the target: the one rule
//! the mixer view and the controllers' direct path (`controls::direct`)
//! both send with.

use fades_engine::{Band, Command, FxCommand, MixerCommand, MixerFx};

use super::{BANDS, gain_db, on_after_turn};

/// A mixer control the direct path can set, with what else its commands
/// depend on at the moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DirectTarget {
    Fader(usize),
    Gain(usize),
    /// A band, while it is not cut.
    Eq(usize, usize),
    /// The filter / mixer FX knob, with the effect the channel has picked.
    Filter(usize, Option<MixerFx>),
    Crossfader,
    Master,
    CueVolume,
    CueMix,
    Balance(usize),
    MasterBalance,
}

/// One command a direct target sends, comparable (the engine's commands
/// are not).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DirectCommand {
    Mixer(MixerCommand),
    FxSelect(usize, Option<MixerFx>),
    FxOn(usize, bool),
    FxKnob(usize, f32),
}

impl DirectCommand {
    pub fn command(self) -> Command {
        match self {
            Self::Mixer(c) => Command::Mixer(c),
            Self::FxSelect(i, fx) => Command::Fx(FxCommand::MixerFxSelect(i, fx)),
            Self::FxOn(i, on) => Command::Fx(FxCommand::MixerFxOn(i, on)),
            Self::FxKnob(i, v) => Command::Fx(FxCommand::MixerFxKnob(i, v)),
        }
    }

    /// `command` as a direct command, when it is one of theirs.
    pub fn of(command: &Command) -> Option<Self> {
        match command {
            Command::Mixer(c) => Some(Self::Mixer(*c)),
            Command::Fx(FxCommand::MixerFxSelect(i, fx)) => Some(Self::FxSelect(*i, *fx)),
            Command::Fx(FxCommand::MixerFxOn(i, on)) => Some(Self::FxOn(*i, *on)),
            Command::Fx(FxCommand::MixerFxKnob(i, v)) => Some(Self::FxKnob(*i, *v)),
            _ => None,
        }
    }
}

/// What channel `i`'s filter / mixer FX knob sends: the knob at `filter`
/// (-1..1), on or off, with `effect` picked (the plain filter stays open
/// while an effect takes the knob).
pub(super) fn filter_commands(
    i: usize,
    filter: f32,
    on: bool,
    effect: Option<MixerFx>,
) -> [DirectCommand; 4] {
    let sent = if effect.is_none() && on { filter } else { 0.0 };
    [
        DirectCommand::Mixer(MixerCommand::Filter(i, sent)),
        DirectCommand::FxSelect(i, effect),
        DirectCommand::FxOn(i, on),
        DirectCommand::FxKnob(i, filter),
    ]
}

impl DirectTarget {
    /// The commands for the control at `knob` (0 to 1; clamped).
    pub fn commands(self, knob: f32) -> Vec<DirectCommand> {
        let v = knob.clamp(0.0, 1.0);
        let mixer = |c: MixerCommand| vec![DirectCommand::Mixer(c)];
        match self {
            Self::Fader(ch) => mixer(MixerCommand::Fader(ch, v)),
            Self::Gain(ch) => mixer(MixerCommand::Gain(ch, gain_db(v))),
            Self::Eq(ch, band) => mixer(MixerCommand::Eq(ch, band_of(band), v)),
            Self::Filter(ch, effect) => {
                let filter = v * 2.0 - 1.0;
                filter_commands(ch, filter, on_after_turn(filter), effect).to_vec()
            }
            Self::Crossfader => mixer(MixerCommand::Crossfader(v)),
            Self::Master => mixer(MixerCommand::MasterVolume(v)),
            Self::CueVolume => mixer(MixerCommand::CueVolume(v)),
            Self::CueMix => mixer(MixerCommand::CueMix(v)),
            Self::Balance(ch) => mixer(MixerCommand::Balance(ch, v * 2.0 - 1.0)),
            Self::MasterBalance => mixer(MixerCommand::MasterBalance(v * 2.0 - 1.0)),
        }
    }
}

fn band_of(band: usize) -> Band {
    BANDS[band.min(BANDS.len() - 1)]
}

#[cfg(test)]
mod tests {
    use fades_control::{Action, Trigger};

    use super::*;
    use crate::mixer_view::MixerView;

    fn direct(c: &[Command]) -> Vec<DirectCommand> {
        c.iter()
            .map(|c| DirectCommand::of(c).expect("direct"))
            .collect()
    }

    /// The mixer view and a direct target send the same for every knob
    /// position: one rule.
    #[test]
    fn a_target_sends_what_the_mixer_sends() {
        let actions = [
            Action::Volume { channel: 1 },
            Action::Gain { channel: 2 },
            Action::Eq {
                channel: 0,
                band: 1,
            },
            Action::Filter { channel: 3 },
            Action::Crossfader,
            Action::MasterVolume,
            Action::CueVolume,
            Action::CueMix,
            Action::Balance { channel: 0 },
            Action::MasterBalance,
        ];
        for action in actions {
            for v in [0.0, 0.03, 0.25, 0.5, 0.51, 0.9, 1.0, 1.2] {
                let mut m = MixerView::new();
                let target = m.direct_target(action).expect("a direct control");
                let mut out = Vec::new();
                assert!(m.apply(action, Trigger::Set(v), &mut out));
                assert_eq!(direct(&out), target.commands(v), "{action:?} at {v}");
            }
        }
    }

    #[test]
    fn a_locked_or_cut_control_has_no_target() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        let eq = Action::Eq {
            channel: 0,
            band: 0,
        };
        m.apply(
            Action::EqKill {
                channel: 0,
                band: 0,
            },
            Trigger::Press,
            &mut out,
        );
        assert_eq!(m.direct_target(eq), None, "a cut band stays on the UI");
        m.set_lock(
            crate::mixer_view::MixerLock {
                channel: true,
                ..Default::default()
            },
            &mut out,
        );
        assert_eq!(m.direct_target(Action::Volume { channel: 0 }), None);
        assert_eq!(m.direct_target(Action::Crossfader), None);
        assert_eq!(m.direct_target(Action::HardwareMasterVolume), None);
        assert_eq!(m.direct_target(Action::PlayPause { deck: 0 }), None);
    }
}
