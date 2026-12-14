//! Taking over a set's playback: each move belongs to one control key
//! ([`key_of`], pure), and a shared [`Mask`] says which keys the User took.
//! The lane leaves the set's moves for a taken key aside; the User's move
//! that takes a key goes in after a `Command::Take` that sets its bit on
//! the audio thread, in the same callback, so the moment of the take is
//! the move's own. A deck's take ends at the set's next load on it.

use std::sync::atomic::{AtomicU64, Ordering};

use fades_deck::Command as DeckCommand;
use fades_fx::Command as FxCommand;
use fades_mixer::{Band, Command as MixerCommand};
use fades_sync::Command as SyncCommand;

use crate::journal::{FxEvent, SampleEvent, SetEvent, StemEvent};
use crate::outside::ReplayMove;
use crate::{Command, DECKS, SLOTS};

/// One control of the set, as the User takes it over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    /// Everything that moves deck `0`: transport, cues, loops, tempo, jog,
    /// keylock, its sync, its record's drive, its loads.
    Deck(usize),
    /// A deck's stem volumes and stem effects.
    Stems(usize),
    SampleDeck(usize),
    Fader(usize),
    Gain(usize),
    Eq(usize, Band),
    Filter(usize),
    /// A channel's mixer effect.
    ChannelFx(usize),
    Cue(usize),
    Balance(usize),
    Mute(usize),
    /// A channel's crossfader side.
    Assign(usize),
    Crossfader,
    MasterVolume,
    MasterBalance,
    CueMix,
    CueVolume,
    Dynamics,
    /// An FX unit: its effects, amounts, buttons, routing, dry/wet, its
    /// pattern player and pads.
    FxUnit(usize),
    /// The clock: its tempo, the master, the outside clocks.
    Clock,
}

const PER_CHANNEL: usize = 12;
const CHANNELS_AT: usize = 3 * DECKS;
const SINGLES_AT: usize = CHANNELS_AT + PER_CHANNEL * SLOTS;
const UNITS_AT: usize = SINGLES_AT + 7;
/// How many keys there are.
pub const KEYS: usize = UNITS_AT + fades_fx::UNITS;
const WORDS: usize = 2;
const _: () = assert!(KEYS <= 64 * WORDS);

impl Key {
    /// Its bit in the mask; `None` for a deck, channel or unit past the
    /// last.
    pub fn index(self) -> Option<usize> {
        let channel =
            |ch: usize, kind: usize| (ch < SLOTS).then_some(CHANNELS_AT + ch * PER_CHANNEL + kind);
        let deck = |d: usize, at: usize| (d < DECKS).then_some(at + d);
        match self {
            Key::Deck(d) => deck(d, 0),
            Key::Stems(d) => deck(d, DECKS),
            Key::SampleDeck(d) => deck(d, 2 * DECKS),
            Key::Fader(ch) => channel(ch, 0),
            Key::Gain(ch) => channel(ch, 1),
            Key::Filter(ch) => channel(ch, 2),
            Key::ChannelFx(ch) => channel(ch, 3),
            Key::Cue(ch) => channel(ch, 4),
            Key::Balance(ch) => channel(ch, 5),
            Key::Mute(ch) => channel(ch, 6),
            Key::Assign(ch) => channel(ch, 7),
            Key::Eq(ch, band) => channel(ch, 8 + band as usize),
            Key::Crossfader => Some(SINGLES_AT),
            Key::MasterVolume => Some(SINGLES_AT + 1),
            Key::MasterBalance => Some(SINGLES_AT + 2),
            Key::CueMix => Some(SINGLES_AT + 3),
            Key::CueVolume => Some(SINGLES_AT + 4),
            Key::Dynamics => Some(SINGLES_AT + 5),
            Key::Clock => Some(SINGLES_AT + 6),
            Key::FxUnit(u) => (u < fades_fx::UNITS).then_some(UNITS_AT + u),
        }
    }
}

impl Key {
    /// Every key, in the mask's order.
    pub fn all() -> Vec<Key> {
        let bands = [Band::Low, Band::MidLow, Band::Mid, Band::High];
        let mut keys = Vec::with_capacity(KEYS + SLOTS);
        for d in 0..DECKS {
            keys.extend([Key::Deck(d), Key::Stems(d), Key::SampleDeck(d)]);
        }
        for ch in 0..SLOTS {
            keys.extend([
                Key::Fader(ch),
                Key::Gain(ch),
                Key::Filter(ch),
                Key::ChannelFx(ch),
                Key::Cue(ch),
                Key::Balance(ch),
                Key::Mute(ch),
                Key::Assign(ch),
            ]);
            keys.extend(bands.map(|b| Key::Eq(ch, b)));
        }
        keys.extend([
            Key::Crossfader,
            Key::MasterVolume,
            Key::MasterBalance,
            Key::CueMix,
            Key::CueVolume,
            Key::Dynamics,
            Key::Clock,
        ]);
        keys.extend((0..fades_fx::UNITS).map(Key::FxUnit));
        keys.sort_by_key(|k| k.index());
        keys
    }
}

/// The keys taken over, shared by the app and the audio thread (atomics:
/// no lock).
#[derive(Debug, Default)]
pub struct Mask {
    bits: [AtomicU64; WORDS],
}

impl Mask {
    fn at(key: Key) -> Option<(usize, u64)> {
        key.index().map(|i| (i / 64, 1u64 << (i % 64)))
    }

    pub fn take(&self, key: Key) {
        if let Some((w, bit)) = Self::at(key) {
            self.bits[w].fetch_or(bit, Ordering::AcqRel);
        }
    }

    pub fn give_back(&self, key: Key) {
        if let Some((w, bit)) = Self::at(key) {
            self.bits[w].fetch_and(!bit, Ordering::AcqRel);
        }
    }

    pub fn taken(&self, key: Key) -> bool {
        Self::at(key).is_some_and(|(w, bit)| self.bits[w].load(Ordering::Acquire) & bit != 0)
    }

    pub fn any(&self) -> bool {
        self.bits.iter().any(|w| w.load(Ordering::Acquire) != 0)
    }
}

/// The key a command moves; `None` for one nobody takes over (the sound
/// settings, taps, wiring).
pub fn key_of(command: &Command) -> Option<Key> {
    match command {
        Command::Deck(d, _)
        | Command::Keylock(d, _)
        | Command::Timecode(d, _)
        | Command::Replay(ReplayMove::Timecode(d, _) | ReplayMove::Drive(d, _))
            if *d < DECKS =>
        {
            Some(Key::Deck(*d))
        }
        Command::Mixer(c) => mixer_key(c),
        Command::Sync(c) => sync_key(c),
        Command::Fx(c) => fx_command_key(c),
        Command::Stem(d, _) if *d < DECKS => Some(Key::Stems(*d)),
        Command::SampleDeck(d, _) if *d < DECKS => Some(Key::SampleDeck(*d)),
        Command::Replay(ReplayMove::Clock(_)) => Some(Key::Clock),
        _ => None,
    }
}

/// The key a recorded move moves (`key_of` for a set's moves).
pub fn key_of_event(event: &SetEvent) -> Option<Key> {
    match event {
        SetEvent::Deck(d, _)
        | SetEvent::Material(d, _)
        | SetEvent::Keylock(d, _)
        | SetEvent::Timecode(d, _)
        | SetEvent::Drive(d, _)
            if *d < DECKS =>
        {
            Some(Key::Deck(*d))
        }
        SetEvent::Mixer(c) => mixer_key(c),
        SetEvent::Sync(c) => sync_key(c),
        SetEvent::Fx(e) => fx_event_key(e),
        SetEvent::Stem(d, StemEvent::Controls(..)) if *d < DECKS => Some(Key::Stems(*d)),
        SetEvent::SampleDeck(d, SampleEvent::Deck(_)) if *d < DECKS => Some(Key::SampleDeck(*d)),
        SetEvent::Clock(_) => Some(Key::Clock),
        _ => None,
    }
}

fn mixer_key(c: &MixerCommand) -> Option<Key> {
    let ch = |ch: usize, key: Key| (ch < DECKS).then_some(key);
    match *c {
        MixerCommand::Gain(c, _) => ch(c, Key::Gain(c)),
        MixerCommand::Balance(c, _) => ch(c, Key::Balance(c)),
        MixerCommand::Mute(c, _) => ch(c, Key::Mute(c)),
        MixerCommand::Eq(c, band, _) => ch(c, Key::Eq(c, band)),
        MixerCommand::Filter(c, _) => ch(c, Key::Filter(c)),
        MixerCommand::Fader(c, _) => ch(c, Key::Fader(c)),
        MixerCommand::Cue(c, _) => ch(c, Key::Cue(c)),
        MixerCommand::Assign(c, _) => ch(c, Key::Assign(c)),
        MixerCommand::Crossfader(_) | MixerCommand::CrossfaderCurve(_) => Some(Key::Crossfader),
        MixerCommand::MasterVolume(_) => Some(Key::MasterVolume),
        MixerCommand::MasterBalance(_) => Some(Key::MasterBalance),
        MixerCommand::CueMix(_) => Some(Key::CueMix),
        MixerCommand::CueVolume(_) => Some(Key::CueVolume),
        MixerCommand::Dynamics(_)
        | MixerCommand::Limiter(_)
        | MixerCommand::CompressorAmount(_) => Some(Key::Dynamics),
        MixerCommand::MasterMono(_)
        | MixerCommand::MonitorMono(_)
        | MixerCommand::Headroom(_)
        | MixerCommand::FilterModel(_)
        | MixerCommand::EqModel(_)
        | MixerCommand::FilterResonance(_)
        | MixerCommand::LimiterModel(_) => None,
    }
}

fn sync_key(c: &SyncCommand) -> Option<Key> {
    match *c {
        SyncCommand::SetSync(d, _)
        | SyncCommand::TempoSync(d)
        | SyncCommand::PhaseSync(d)
        | SyncCommand::Bend(d, _)
        | SyncCommand::AlignBeat(d)
        | SyncCommand::ReleasePhase(d) => (d < DECKS).then_some(Key::Deck(d)),
        SyncCommand::SetMaster(_)
        | SyncCommand::SetAutoMaster(_)
        | SyncCommand::SetClockBpm(_)
        | SyncCommand::SetSessionBpm(_)
        | SyncCommand::SetExternal(_)
        | SyncCommand::SetLink(_)
        | SyncCommand::SetClock { .. } => Some(Key::Clock),
        SyncCommand::SetOnAirOnly(_)
        | SyncCommand::SetOwnTempoStart(_)
        | SyncCommand::SetSampleDecksLead(_) => None,
    }
}

fn unit(u: usize) -> Option<Key> {
    (u < fades_fx::UNITS).then_some(Key::FxUnit(u))
}

fn channel_fx(ch: usize) -> Option<Key> {
    (ch < DECKS).then_some(Key::ChannelFx(ch))
}

fn fx_command_key(c: &FxCommand) -> Option<Key> {
    match c {
        FxCommand::SetMode(u, _)
        | FxCommand::SetRouting(u, _)
        | FxCommand::SetOn(u, _)
        | FxCommand::SetDryWet(u, _)
        | FxCommand::SetEffect { unit: u, .. }
        | FxCommand::SetAmount(u, ..)
        | FxCommand::SetSlotOn(u, ..)
        | FxCommand::SetParam(u, ..)
        | FxCommand::SetButton(u, ..)
        | FxCommand::Assign { unit: u, .. }
        | FxCommand::SetKit { unit: u, .. }
        | FxCommand::PatternKnob(u, ..)
        | FxCommand::PatternDuck(u, _)
        | FxCommand::PatternSound(u, _)
        | FxCommand::PatternStep(u, ..)
        | FxCommand::PatternReset(u)
        | FxCommand::PatternClear(u)
        | FxCommand::PatternRoll(u, _)
        | FxCommand::Pad(u, _) => unit(*u),
        FxCommand::MixerFxSelect(ch, _)
        | FxCommand::MixerFxOn(ch, _)
        | FxCommand::MixerFxKnob(ch, _) => channel_fx(*ch),
        FxCommand::MixerFxParameter(_) | FxCommand::LfoReset => None,
    }
}

fn fx_event_key(e: &FxEvent) -> Option<Key> {
    match *e {
        FxEvent::SetMode(u, _)
        | FxEvent::SetRouting(u, _)
        | FxEvent::SetOn(u, _)
        | FxEvent::SetDryWet(u, _)
        | FxEvent::SetEffect { unit: u, .. }
        | FxEvent::SetAmount(u, ..)
        | FxEvent::SetSlotOn(u, ..)
        | FxEvent::SetParam(u, ..)
        | FxEvent::SetButton(u, ..)
        | FxEvent::Assign { unit: u, .. }
        | FxEvent::SetKit { unit: u }
        | FxEvent::PatternKnob(u, ..)
        | FxEvent::PatternDuck(u, _)
        | FxEvent::PatternSound(u, _)
        | FxEvent::PatternStep(u, ..)
        | FxEvent::PatternReset(u)
        | FxEvent::PatternClear(u)
        | FxEvent::PatternRoll(u, _)
        | FxEvent::Pad(u, _) => unit(u),
        FxEvent::MixerFxSelect(ch, _) | FxEvent::MixerFxOn(ch, _) | FxEvent::MixerFxKnob(ch, _) => {
            channel_fx(ch)
        }
        FxEvent::MixerFxParameter(_) | FxEvent::LfoReset => None,
    }
}

/// Whether `command`, from a set's lane, gives deck its next track: a
/// deck's take ends there.
pub(crate) fn loads_deck(command: &Command) -> Option<usize> {
    match command {
        Command::Deck(
            d,
            DeckCommand::Load(_)
            | DeckCommand::LoadStems(_)
            | DeckCommand::LoadPartial(_)
            | DeckCommand::LoadStreamed(_)
            | DeckCommand::Unload,
        ) if *d < DECKS => Some(*d),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::project;

    #[test]
    fn all_lists_each_key_once_in_its_bit_order() {
        let all = Key::all();
        let bits: Vec<usize> = all.iter().filter_map(|k| k.index()).collect();
        assert_eq!(bits, (0..KEYS).collect::<Vec<_>>());
    }

    #[test]
    fn every_key_has_a_bit_of_its_own() {
        let mut keys = Vec::new();
        for d in 0..DECKS {
            keys.extend([Key::Deck(d), Key::Stems(d), Key::SampleDeck(d)]);
        }
        for ch in 0..SLOTS {
            keys.extend([
                Key::Fader(ch),
                Key::Gain(ch),
                Key::Filter(ch),
                Key::ChannelFx(ch),
                Key::Cue(ch),
                Key::Balance(ch),
                Key::Mute(ch),
                Key::Assign(ch),
            ]);
            for band in [Band::Low, Band::Mid, Band::High, Band::MidLow] {
                keys.push(Key::Eq(ch, band));
            }
        }
        keys.extend([
            Key::Crossfader,
            Key::MasterVolume,
            Key::MasterBalance,
            Key::CueMix,
            Key::CueVolume,
            Key::Dynamics,
            Key::Clock,
        ]);
        keys.extend((0..fades_fx::UNITS).map(Key::FxUnit));
        let mut bits: Vec<usize> = keys.iter().map(|k| k.index().unwrap()).collect();
        bits.sort_unstable();
        bits.dedup();
        assert_eq!(bits.len(), keys.len());
        assert_eq!(bits.len(), KEYS);
        assert_eq!(Key::Deck(DECKS).index(), None);
    }

    #[test]
    fn a_command_and_its_recorded_move_have_the_same_key() {
        let commands = [
            Command::Deck(1, DeckCommand::Play),
            Command::Mixer(MixerCommand::Fader(2, 0.5)),
            Command::Mixer(MixerCommand::Eq(0, Band::High, 0.1)),
            Command::Mixer(MixerCommand::Crossfader(0.5)),
            Command::Mixer(MixerCommand::Headroom(-3.0)),
            Command::Sync(SyncCommand::SetSync(3, true)),
            Command::Sync(SyncCommand::SetClockBpm(120.0)),
            Command::Fx(FxCommand::SetDryWet(1, 0.5)),
            Command::Fx(FxCommand::MixerFxOn(2, true)),
        ];
        for c in &commands {
            let event = project(c).unwrap();
            assert_eq!(key_of(c), key_of_event(&event), "{c:?}");
        }
        assert_eq!(key_of(&commands[0]), Some(Key::Deck(1)));
        assert_eq!(key_of(&commands[4]), None, "a sound setting");
        assert_eq!(key_of(&commands[8]), Some(Key::ChannelFx(2)));
    }

    #[test]
    fn the_mask_takes_and_gives_back_each_key_alone() {
        let mask = Mask::default();
        assert!(!mask.any());
        mask.take(Key::FxUnit(3));
        mask.take(Key::Deck(0));
        assert!(mask.taken(Key::FxUnit(3)) && mask.taken(Key::Deck(0)));
        assert!(!mask.taken(Key::FxUnit(2)));
        mask.give_back(Key::Deck(0));
        assert!(!mask.taken(Key::Deck(0)) && mask.any());
    }
}
