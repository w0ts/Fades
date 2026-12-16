//! A recorded set's track list, from the moves in its file as it plays (the
//! takes that are on over the base): nothing more is stored, so sets
//! recorded before there were track lists have one too, and a take muted or
//! deleted changes it.
//!
//! The faders, the crossfader and the loads are on their exact frame. A
//! deck's start and stop by PLAY are too; any other (a cue held, the track's
//! end, a timecode record) is seen at the next checkpoint, a second later at
//! most. A deck a take plays has no checkpoints of its own: there only its
//! PLAY, its loads and its faders count.

use fades_engine::journal::{Checkpoint, SetEvent, Stamped};
use fades_engine::takeover::Key;
use fades_engine::{DECKS, DeckCommand, MixerCommand, MixerState};

use super::heard::{Clock, on_master};
use super::{ListedTrack, TrackList, part};
use crate::set_file::{SetFile, TrackEntry, starts_track};
use crate::set_takes::{self, Take};

/// What a load put on a deck: the set's track, or, when the set does not
/// say which, the load itself (two in a row are two tracks).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Loaded {
    Track(usize),
    Unknown(usize),
}

/// The decks and the mixer as the moves set them.
#[derive(Default)]
struct State {
    mixer: MixerState,
    loaded: [Option<Loaded>; DECKS],
    playing: [bool; DECKS],
    loads: usize,
}

impl State {
    fn carry_out(&mut self, m: &Stamped) {
        match m.event {
            SetEvent::Mixer(c) => self.mix(c),
            SetEvent::Material(d, kind) if d < DECKS && starts_track(kind) => {
                self.loads += 1;
                let index = m.note.checked_sub(1).and_then(|n| usize::try_from(n).ok());
                self.loaded[d] = Some(index.map_or(Loaded::Unknown(self.loads), Loaded::Track));
                self.playing[d] = false;
            }
            SetEvent::Deck(d, ref c) if d < DECKS => match c {
                DeckCommand::Play => self.playing[d] = true,
                DeckCommand::Pause => self.playing[d] = false,
                DeckCommand::TogglePlay => self.playing[d] = !self.playing[d],
                DeckCommand::Unload => {
                    self.playing[d] = false;
                    self.loaded[d] = None;
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn mix(&mut self, command: MixerCommand) {
        let m = &mut self.mixer;
        match command {
            MixerCommand::Fader(i, v) if i < DECKS => m.channels[i].fader = v,
            MixerCommand::Mute(i, on) if i < DECKS => m.channels[i].mute = on,
            MixerCommand::Assign(i, side) if i < DECKS => m.channels[i].assign = side,
            MixerCommand::Crossfader(v) => m.crossfader = v,
            MixerCommand::CrossfaderCurve(v) => m.crossfader_curve = v,
            MixerCommand::MasterVolume(v) => m.master_volume = v,
            _ => {}
        }
    }

    /// The decks as the recording found them, but those a take plays.
    fn check(&mut self, checkpoint: &Checkpoint, takes: &[Take]) {
        for (d, mark) in checkpoint.decks.iter().enumerate() {
            let mut on = takes.iter().filter(|t| !t.muted);
            if !on.any(|t| t.holds(Key::Deck(d), checkpoint.frame)) {
                self.playing[d] = mark.playing;
            }
        }
    }

    fn heard(&self) -> [Option<Loaded>; DECKS] {
        std::array::from_fn(|d| {
            self.loaded[d].filter(|_| self.playing[d] && on_master(&self.mixer, d))
        })
    }
}

/// The track list of `set` as it plays.
pub fn of_set(set: &SetFile) -> TrackList {
    let rate = f64::from(set.header.rate.max(1));
    let (moves, _) = set_takes::merge(&set.moves, &[], &set.takes);
    let mut state = State::default();
    let mut clock = Clock::default();
    let mut marks = set.checkpoints.iter().peekable();
    let mut at = 0;
    // Everything of one frame first, then what is heard from there on.
    for m in &moves {
        while let Some(mark) = marks.next_if(|c| c.frame < m.frame) {
            if mark.frame > at {
                clock.tick(at as f64 / rate, state.heard());
                at = mark.frame;
            }
            state.check(mark, &set.takes);
        }
        if m.frame > at {
            clock.tick(at as f64 / rate, state.heard());
            at = m.frame;
        }
        state.carry_out(m);
    }
    for mark in marks {
        clock.tick(at as f64 / rate, state.heard());
        at = at.max(mark.frame);
        state.check(mark, &set.takes);
    }
    clock.tick(at as f64 / rate, state.heard());
    let length_s = set.header.length_s();
    clock.tick(length_s, state.heard());
    let unknown = TrackEntry::default();
    let spans = clock.spans();
    let tracks = spans.iter().map(|span| {
        let entry = match span.track {
            Loaded::Track(index) => set.header.tracks.get(index),
            Loaded::Unknown(_) => None,
        };
        ListedTrack::new(span, entry.unwrap_or(&unknown))
    });
    part(&tracks.collect::<Vec<_>>(), 0.0, length_s)
}

#[cfg(test)]
mod tests {
    use fades_engine::Assign;
    use fades_engine::journal::{DeckMark, MaterialKind, Origin};

    use super::*;
    use crate::set_file::SetHeader;
    use crate::set_takes::KeyRange;

    const RATE: u32 = 100;

    fn at(seconds: f64, event: SetEvent, note: u64) -> Stamped {
        Stamped {
            frame: (seconds * f64::from(RATE)) as u64,
            seq: 0,
            origin: Origin::Gesture,
            event,
            note,
        }
    }

    fn load(seconds: f64, deck: usize, note: u64) -> Stamped {
        at(seconds, SetEvent::Material(deck, MaterialKind::Load), note)
    }

    fn play(seconds: f64, deck: usize) -> Stamped {
        at(seconds, SetEvent::Deck(deck, DeckCommand::Play), 0)
    }

    fn mix(seconds: f64, command: MixerCommand) -> Stamped {
        at(seconds, SetEvent::Mixer(command), 0)
    }

    /// A checkpoint a second, the decks playing as `playing(second)` says.
    fn marks(length_s: u32, playing: impl Fn(u32) -> [bool; DECKS]) -> Vec<Checkpoint> {
        let mark = |s: u32| Checkpoint {
            frame: u64::from(s * RATE),
            decks: playing(s).map(|playing| DeckMark {
                playing,
                ..DeckMark::default()
            }),
            ..Checkpoint::default()
        };
        (0..length_s).map(mark).collect()
    }

    fn set(length_s: u32, moves: Vec<Stamped>, checkpoints: Vec<Checkpoint>) -> SetFile {
        let track = |title: &str| TrackEntry {
            title: title.into(),
            ..TrackEntry::default()
        };
        SetFile {
            header: SetHeader {
                rate: RATE,
                length_frames: u64::from(length_s * RATE),
                tracks: vec![track("One"), track("Two"), track("Three")],
                ..SetHeader::default()
            },
            moves,
            checkpoints,
            ..SetFile::default()
        }
    }

    fn listed(set: &SetFile) -> Vec<(String, usize, f64, f64)> {
        let tracks = of_set(set).tracks.into_iter();
        tracks
            .map(|t| (t.name(), t.deck, t.in_s, t.out_s))
            .collect()
    }

    /// One plays from the start on A's side; Two comes in on B's with the
    /// crossfader at 20 s, One leaves at 40 s.
    fn mixed() -> SetFile {
        set(
            60,
            vec![
                mix(0.0, MixerCommand::Assign(0, Assign::A)),
                mix(0.0, MixerCommand::Assign(1, Assign::B)),
                mix(0.0, MixerCommand::Crossfader(0.0)),
                load(0.0, 0, 1),
                play(0.0, 0),
                load(5.0, 1, 2),
                play(10.5, 1),
                mix(20.25, MixerCommand::Crossfader(0.5)),
                mix(40.0, MixerCommand::Crossfader(1.0)),
            ],
            marks(60, |s| [true, s > 10, false, false]),
        )
    }

    #[test]
    fn the_crossfader_brings_tracks_in_and_out() {
        assert_eq!(
            listed(&mixed()),
            [
                ("One".to_owned(), 0, 0.0, 40.0),
                ("Two".to_owned(), 1, 20.25, 60.0)
            ]
        );
    }

    #[test]
    fn a_track_that_runs_out_is_seen_by_the_checkpoints() {
        let runs_out = set(
            60,
            vec![load(0.0, 0, 1), play(0.0, 0)],
            marks(60, |s| [s < 30, false, false, false]),
        );
        assert_eq!(listed(&runs_out), [("One".to_owned(), 0, 0.0, 30.0)]);
    }

    #[test]
    fn loads_the_set_does_not_name_are_listed_apart_as_unknown() {
        let guests = set(
            40,
            vec![
                load(0.0, 0, 0),
                play(0.0, 0),
                load(20.0, 0, 0),
                play(21.0, 0),
            ],
            marks(40, |s| [s != 20, false, false, false]),
        );
        let unknown = || "Unknown track".to_owned();
        assert_eq!(
            listed(&guests),
            [(unknown(), 0, 0.0, 20.0), (unknown(), 0, 21.0, 40.0)]
        );
    }

    #[test]
    fn the_takes_that_are_on_count() {
        let mut set = mixed();
        // Over the set: the crossfader stays on One's side to 30 s, and
        // Three plays on deck C from 25 s.
        let range = |key, from: u64, to: u64, given_back| KeyRange {
            key,
            from: from * u64::from(RATE),
            to: to * u64::from(RATE),
            given_back,
        };
        set.takes.push(Take {
            ranges: vec![
                range(Key::Crossfader, 15, 30, true),
                range(Key::Deck(2), 25, 60, false),
            ],
            moves: vec![
                mix(15.0, MixerCommand::Crossfader(0.0)),
                load(25.0, 2, 3),
                play(26.0, 2),
            ],
            ..Take::default()
        });
        assert_eq!(
            listed(&set),
            [
                ("One".to_owned(), 0, 0.0, 40.0),
                ("Three".to_owned(), 2, 26.0, 60.0),
                ("Two".to_owned(), 1, 30.0, 60.0),
            ]
        );
        set.takes[0].muted = true;
        assert_eq!(listed(&set), listed(&mixed()), "muted: as recorded");
    }

    #[test]
    fn an_empty_set_lists_nothing() {
        assert_eq!(of_set(&SetFile::default()), TrackList::default());
    }
}
