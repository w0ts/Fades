//! The rules of a set's playback, apart from the threads that carry it
//! out: what each recorded move becomes, which commands of the app wait
//! while a set plays, and how far the playback strays from the recording.

use fades_engine::journal::{Checkpoint, MaterialKind, Origin, SetEvent, Stamped, project};
use fades_engine::takeover::{Mask, key_of};
use fades_engine::{Command, DECKS};

use crate::set_file::starts_track;

/// What the playback does at a frame.
#[derive(Debug, Clone)]
pub enum Step {
    /// A recorded move, made into its command when it is due.
    Event(Box<SetEvent>),
    /// The set's track `index` goes on `deck` (prepared ahead): its stems
    /// when it was loaded as stems.
    Load {
        deck: usize,
        index: usize,
        stems: bool,
    },
    /// Stems separated while the set was recorded came under the set's
    /// track `index` playing whole on `deck`: the deck plays its stems from
    /// here, as it did once they were ready.
    Grow { deck: usize, index: usize },
    /// The deck goes back to the whole track under its stems.
    Ungrow(usize),
    /// The deck plays nothing (a deck empty at the set's start, or a load
    /// whose track is not known).
    Unload(usize),
}

#[derive(Debug, Clone)]
pub struct Timed {
    pub frame: u64,
    pub step: Step,
}

/// The playback of `moves` (the state at the start first, as
/// `set_file::compose` gives them): a deck no load reaches at the start is
/// emptied first, so that the set starts as it was recorded. A load is the
/// whole track or its whole stems, however it arrived when recorded (whole,
/// while decoding, streamed): the same sound. The decoding's end only
/// follows a load and is left out; stems separated while the set played
/// come in whole where the separation started, and go back into the track
/// where they did. The records' drives and the outside clock (`outside`) go in by
/// their frames, after the moves of the same frame: a block's drive comes
/// after the commands its callback started with.
pub fn plan(moves: &[Stamped], outside: &[Stamped]) -> Vec<Timed> {
    let loaded_at_start: Vec<usize> = moves
        .iter()
        .take_while(|m| m.frame == 0)
        .filter_map(|m| match m.event {
            SetEvent::Material(d, k) if starts_track(k) => Some(d),
            _ => None,
        })
        .collect();
    let mut steps: Vec<Timed> = (0..DECKS)
        .filter(|d| !loaded_at_start.contains(d))
        .map(|d| Timed {
            frame: 0,
            step: Step::Unload(d),
        })
        .collect();
    let mut on_decks: [Option<usize>; DECKS] = [None; DECKS];
    steps.extend(merged(moves, outside).filter_map(|m| {
        step(m, &mut on_decks).map(|step| Timed {
            frame: m.frame,
            step,
        })
    }));
    steps
}

/// `moves` and `outside`, each in frame order, as one stream in frame
/// order; at the same frame the moves first.
pub fn merged<'a>(
    moves: &'a [Stamped],
    outside: &'a [Stamped],
) -> impl Iterator<Item = &'a Stamped> + 'a {
    let (mut a, mut b) = (moves.iter().peekable(), outside.iter().peekable());
    std::iter::from_fn(move || match (a.peek(), b.peek()) {
        (Some(m), Some(o)) if o.frame < m.frame => b.next(),
        (Some(_), _) => a.next(),
        (None, _) => b.next(),
    })
}

/// The step of move `m`; `on_decks` follows the set's track on each deck.
fn step(m: &Stamped, on_decks: &mut [Option<usize>; DECKS]) -> Option<Step> {
    Some(match m.event {
        SetEvent::Material(deck, kind) if starts_track(kind) => {
            let index = m.note.checked_sub(1).and_then(|n| usize::try_from(n).ok());
            if let Some(on) = on_decks.get_mut(deck) {
                *on = index;
            }
            match index {
                None => Step::Unload(deck),
                Some(index) => Step::Load {
                    deck,
                    index,
                    stems: kind == MaterialKind::LoadStems,
                },
            }
        }
        SetEvent::Material(deck, MaterialKind::Grow) => Step::Grow {
            deck,
            index: (*on_decks.get(deck)?)?,
        },
        SetEvent::Material(deck, MaterialKind::Ungrow) => Step::Ungrow(deck),
        SetEvent::Material(..) => return None,
        ref e => Step::Event(Box::new(e.clone())),
    })
}

/// Whether a command goes to the engine while a set plays: one the set
/// does not hold (a recording tap, the preview, the outside clock's taps)
/// passes; a control the set holds is the set's, unless the User takes it
/// (a gesture: the engine marks it taken) or took it already (the app's
/// own logic for it is back). A setting no control holds waits.
pub fn passes_during_playback(origin: Origin, command: &Command, mask: &Mask) -> bool {
    if project(command).is_none() {
        return true;
    }
    key_of(command).is_some_and(|k| origin == Origin::Gesture || mask.taken(k))
}

/// What a step needs prepared: the set's track `index`, whole or its
/// stems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Need {
    pub index: usize,
    pub stems: bool,
}

impl Step {
    /// What the step needs prepared, if anything.
    pub fn needs(&self) -> Option<Need> {
        match *self {
            Self::Load { index, stems, .. } => Some(Need { index, stems }),
            Self::Grow { index, .. } => Some(Need { index, stems: true }),
            _ => None,
        }
    }
}

/// What the playback needs prepared by `frame`, in the order it needs it.
pub fn tracks_needed(steps: &[Timed], through: u64) -> impl Iterator<Item = Need> + '_ {
    steps
        .iter()
        .take_while(move |t| t.frame <= through)
        .filter_map(|t| t.step.needs())
}

/// How many of the set's tracks it plays as stems (loaded or grown) have
/// no stems here (`without(index)`): they play whole.
pub fn stems_missing(steps: &[Timed], without: impl Fn(usize) -> bool) -> usize {
    let mut tracks: Vec<usize> = steps
        .iter()
        .filter_map(|t| t.step.needs())
        .filter(|n| n.stems && without(n.index))
        .map(|n| n.index)
        .collect();
    tracks.sort_unstable();
    tracks.dedup();
    tracks.len()
}

/// How far a deck may stand from where it stood when recorded, in seconds,
/// before the playback says it strays: a block and a half at the slowest
/// tempo.
pub const DRIFT_TOLERANCE_S: f64 = 0.02;

/// The largest distance, in seconds, between where the decks stand in the
/// playback (`played`) and where they stood at the recorded checkpoint of
/// the same frame; `None` when the recording has none there.
pub fn drift(recorded: &[Checkpoint], played: &Checkpoint) -> Option<f64> {
    let at = recorded
        .binary_search_by_key(&played.frame, |c| c.frame)
        .ok()?;
    let mark = &recorded[at];
    Some(
        mark.decks
            .iter()
            .zip(&played.decks)
            .map(|(r, p)| match (r.loaded, p.loaded) {
                (true, true) => (r.position_s - p.position_s).abs(),
                (false, false) => 0.0,
                _ => f64::INFINITY,
            })
            .fold(0.0, f64::max),
    )
}

#[cfg(test)]
mod tests {
    use fades_engine::journal::DeckMark;
    use fades_engine::{DeckCommand, MixerCommand, RecordTap};

    use super::*;

    fn moved(frame: u64, event: SetEvent, note: u64) -> Stamped {
        Stamped {
            frame,
            seq: 0,
            origin: Origin::Gesture,
            event,
            note,
        }
    }

    #[test]
    fn decks_empty_at_the_start_are_emptied_and_loads_name_their_track() {
        let moves = [
            moved(0, SetEvent::Material(1, MaterialKind::Load), 2),
            moved(0, SetEvent::Mixer(MixerCommand::Crossfader(0.5)), 0),
            moved(10, SetEvent::Material(0, MaterialKind::LoadPartial), 1),
            moved(20, SetEvent::Material(0, MaterialKind::Complete), 0),
            moved(22, SetEvent::Material(0, MaterialKind::Grow), 0),
            moved(25, SetEvent::Material(0, MaterialKind::Ungrow), 0),
            moved(28, SetEvent::Material(2, MaterialKind::LoadStems), 3),
            moved(29, SetEvent::Material(3, MaterialKind::Grow), 0),
            moved(30, SetEvent::Material(3, MaterialKind::LoadStreamed), 0),
        ];
        let steps = plan(&moves, &[]);
        let unloads: Vec<_> = steps
            .iter()
            .filter(|t| t.frame == 0)
            .filter_map(|t| match t.step {
                Step::Unload(d) => Some(d),
                _ => None,
            })
            .collect();
        assert_eq!(unloads, [0, 2, 3]);
        let rest = format!("{:?}", &steps[unloads.len()..]);
        assert_eq!(
            rest,
            format!(
                "{:?}",
                [
                    Timed {
                        frame: 0,
                        step: Step::Load {
                            deck: 1,
                            index: 1,
                            stems: false
                        }
                    },
                    Timed {
                        frame: 0,
                        step: Step::Event(Box::new(SetEvent::Mixer(MixerCommand::Crossfader(0.5))))
                    },
                    Timed {
                        frame: 10,
                        step: Step::Load {
                            deck: 0,
                            index: 0,
                            stems: false
                        }
                    },
                    Timed {
                        frame: 22,
                        step: Step::Grow { deck: 0, index: 0 }
                    },
                    Timed {
                        frame: 25,
                        step: Step::Ungrow(0)
                    },
                    Timed {
                        frame: 28,
                        step: Step::Load {
                            deck: 2,
                            index: 2,
                            stems: true
                        }
                    },
                    // Deck D plays nothing to grow stems under.
                    Timed {
                        frame: 30,
                        step: Step::Unload(3)
                    },
                ]
            )
        );
        let need = |index, stems| Need { index, stems };
        assert_eq!(
            tracks_needed(&steps, 9).collect::<Vec<_>>(),
            [need(1, false)]
        );
        assert_eq!(
            tracks_needed(&steps, 99).collect::<Vec<_>>(),
            [need(1, false), need(0, false), need(0, true), need(2, true)]
        );
        assert_eq!(stems_missing(&steps, |_| true), 2, "tracks 0 and 2");
        assert_eq!(stems_missing(&steps, |i| i == 1), 0, "1 plays whole");
    }

    #[test]
    fn outside_moves_go_in_by_frame_after_the_moves_of_their_frame() {
        let clock = |frame| moved(frame, SetEvent::Reseed(9), 0);
        let fader = |frame| moved(frame, SetEvent::Mixer(MixerCommand::Fader(0, 0.5)), 0);
        let moves = [fader(0), fader(256), fader(1024)];
        let outside = [clock(0), clock(256), clock(512), clock(2048)];
        let got: Vec<_> = merged(&moves, &outside)
            .map(|m| (m.frame, matches!(m.event, SetEvent::Reseed(_))))
            .collect();
        assert_eq!(
            got,
            [
                (0, false),
                (0, true),
                (256, false),
                (256, true),
                (512, true),
                (1024, false),
                (2048, true)
            ]
        );
    }

    #[test]
    fn the_sets_commands_wait_unless_taken_and_the_others_pass() {
        let mask = Mask::default();
        let app = |c: &Command| passes_during_playback(Origin::App, c, &mask);
        let play = Command::Deck(0, DeckCommand::Play);
        let fader = Command::Mixer(MixerCommand::Fader(0, 1.0));
        assert!(!app(&play) && !app(&fader), "the app's logic waits");
        assert!(app(&Command::Preview(DeckCommand::Play)));
        let (tap, _feed) = fades_engine::record_tap(48_000, 2.0);
        let tap: RecordTap = tap;
        assert!(app(&Command::RecordTap(Some(tap))));
        // The User's gesture takes the control; then the app's logic for it
        // is back.
        assert!(passes_during_playback(Origin::Gesture, &fader, &mask));
        mask.take(fades_engine::takeover::Key::Fader(0));
        assert!(app(&fader) && !app(&play));
        let setting = Command::Mixer(MixerCommand::Headroom(-3.0));
        assert!(!passes_during_playback(Origin::Gesture, &setting, &mask));
    }

    fn mark(frame: u64, position_s: f64, loaded: bool) -> Checkpoint {
        let deck = DeckMark {
            loaded,
            position_s,
            ..DeckMark::default()
        };
        Checkpoint {
            frame,
            decks: [deck; DECKS],
            clock_bpm: 0.0,
            clock_beat: 0.0,
            stagger_clock: 0,
        }
    }

    #[test]
    fn drift_compares_the_checkpoint_of_the_same_frame() {
        let recorded = [mark(0, 0.0, true), mark(100, 1.0, true)];
        assert_eq!(drift(&recorded, &mark(100, 1.0, true)), Some(0.0));
        let d = drift(&recorded, &mark(100, 1.5, true)).unwrap();
        assert!((d - 0.5).abs() < 1e-9);
        assert_eq!(drift(&recorded, &mark(50, 1.0, true)), None);
        assert_eq!(drift(&recorded, &mark(0, 0.0, false)), Some(f64::INFINITY));
    }
}
