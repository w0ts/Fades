//! A deck driven by the generator's timecode pushed into the input ring,
//! as a turntable on the deck's input pair would.

use std::sync::{Arc, OnceLock};

use fades_timecode::Generator;

use super::*;
use crate::input::InputFeed;
use crate::{
    Command, Controller, DeckCommand, Garbage, MAX_BLOCK_FRAMES, Renderer, Track, channel,
};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const FORMAT: Format = Format::TraktorA;
/// The input pair the record is on (of four inputs).
const PAIR: (u16, u16) = (2, 3);

fn table() -> Arc<Table> {
    table_of(FORMAT)
}

/// `format`'s table, built once per test run.
fn table_of(format: Format) -> Arc<Table> {
    static TABLES: [OnceLock<Arc<Table>>; Format::ALL.len()] =
        [const { OnceLock::new() }; Format::ALL.len()];
    let i = Format::ALL.iter().position(|f| *f == format).unwrap();
    TABLES[i]
        .get_or_init(|| Arc::new(Table::build(format)))
        .clone()
}

/// An engine with a track on deck 0 under a record's control, and the
/// record's signal arriving on the input.
pub(crate) struct Rig {
    pub renderer: Renderer,
    pub controller: Controller,
    producer: rtrb::Producer<f32>,
    generator: Generator,
    /// The needle's position, in cycles.
    pub cycles: f64,
    /// The input is cut (the needle lifted).
    pub silent: bool,
    /// The record's reference speed (1 at 33 rpm, 1.35 at 45 rpm).
    speed: f64,
    /// The record's carrier at its reference speed, in Hz.
    resolution: f64,
}

impl Rig {
    pub fn new(settings: DeckTimecode) -> Self {
        Self::at_rpm(settings, false)
    }

    /// A record at 45 rpm (`rpm_45`) or 33 rpm, its decoder set to match.
    pub fn at_rpm(settings: DeckTimecode, rpm_45: bool) -> Self {
        Self::of(FORMAT, settings, rpm_45)
    }

    /// The record `format` at 45 rpm (`rpm_45`) or 33 rpm.
    pub fn of(format: Format, settings: DeckTimecode, rpm_45: bool) -> Self {
        let (mut renderer, mut controller) = channel(RATE);
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(BLOCK * 4 * 16);
        renderer.set_input(Some(InputFeed::new(consumer, 4, MAX_BLOCK_FRAMES)));
        let samples: Vec<f32> = (0..RATE * 120)
            .flat_map(|i| {
                let v = (i as f32 * 0.01).sin() * 0.2;
                [v, v]
            })
            .collect();
        let track = Arc::new(Track::from_stereo(RATE, samples));
        controller
            .send(Command::Deck(0, DeckCommand::Load(track)))
            .unwrap();
        let config = decoder_config(format, RATE, rpm_45, false);
        let deck = TimecodeDeck::for_engine(table_of(format), config, PAIR, settings);
        controller.send(Command::Timecode(0, Some(deck))).unwrap();
        Rig {
            speed: config.speed,
            resolution: f64::from(format.definition().resolution),
            renderer,
            controller,
            producer,
            generator: Generator::new(format, 0, 400_000),
            cycles: 100_000.0,
            silent: false,
        }
    }

    /// One block with the record at `pitch`; `deliver` false leaves the
    /// block out of the input (a gap).
    pub fn block(&mut self, pitch: f64, deliver: bool) {
        let silent = self.silent;
        self.block_of(pitch, deliver, |generator, cycles| {
            if silent {
                (0.0, 0.0)
            } else {
                generator.frame(cycles)
            }
        });
    }

    /// One block with the record at `pitch`, each frame made by `frame`
    /// from the generator and the needle's place (in cycles).
    pub fn block_of(
        &mut self,
        pitch: f64,
        deliver: bool,
        mut frame: impl FnMut(&Generator, f64) -> (f32, f32),
    ) {
        let step = pitch * self.speed * self.resolution / f64::from(RATE);
        for _ in 0..BLOCK {
            let (l, r) = frame(&self.generator, self.cycles);
            self.cycles += step;
            if deliver {
                for v in [0.0, 0.0, l, r] {
                    self.producer.push(v).unwrap();
                }
            }
        }
        self.render();
    }

    /// What the engine puts out in one block.
    fn render(&mut self) -> Vec<f32> {
        let mut out = vec![0.0; BLOCK * 2];
        self.renderer.render(&mut out, 2, None);
        out
    }

    /// One block with the needle on a record standing still: what is heard.
    pub fn standing_block(&mut self) -> Vec<f32> {
        let (l, r) = self.generator.frame(self.cycles);
        for _ in 0..BLOCK {
            for v in [0.0, 0.0, l, r] {
                self.producer.push(v).unwrap();
            }
        }
        self.render()
    }

    /// `seconds` of the record at `pitch(t)` (t from 0).
    pub fn play(&mut self, seconds: f64, pitch: impl Fn(f64) -> f64) {
        let blocks = (seconds * f64::from(RATE) / BLOCK as f64).round() as usize;
        for i in 0..blocks {
            let t = i as f64 * BLOCK as f64 / f64::from(RATE);
            self.block(pitch(t), true);
        }
    }

    /// The needle in the air for `seconds` while the platter turns at
    /// normal speed (put it down elsewhere by setting `cycles` after).
    pub fn lift(&mut self, seconds: f64) {
        self.silent = true;
        self.play(seconds, |_| 1.0);
        self.silent = false;
    }

    pub fn position(&mut self) -> f64 {
        self.controller.state().decks[0].position_s
    }

    pub fn timecode(&mut self) -> TimecodeState {
        self.controller.state().timecode[0].expect("a timecode deck")
    }
}

mod adaptive;
mod handover;
mod knock;
mod needle;
mod not_timecode;
mod put_back;
mod stopped;

#[test]
fn the_deck_moves_with_the_record_at_its_speed() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(1.0, |_| 1.08);
    let state = rig.timecode();
    assert_eq!(state.signal, Signal::Ok, "{state:?}");
    assert!(state.rolling, "{state:?}");
    assert!((state.pitch - 1.08).abs() < 0.005, "{state:?}");
    let from = rig.position();
    rig.play(2.0, |_| 1.08);
    let moved = rig.position() - from;
    assert!((moved - 2.16).abs() < 0.02, "moved {moved} s in 2 s");
    let deck = rig.controller.state().decks[0];
    assert!(deck.playing && !deck.scratching);
    assert!((deck.tempo - 1.08).abs() < 0.005, "{}", deck.tempo);
}

#[test]
fn the_deck_goes_back_when_the_record_does() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(1.0, |_| 1.0);
    let from = rig.position();
    rig.play(1.0, |_| -1.0);
    let moved = rig.position() - from;
    assert!((moved + 1.0).abs() < 0.05, "moved {moved} s");
    assert!(rig.controller.state().decks[0].scratching, "handled");
    assert!(!rig.timecode().forwards);
}

#[test]
fn a_stopped_platter_holds_the_deck() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(1.0, |_| 1.0);
    // Slows to a stop within half a second, then stays.
    rig.play(0.5, |t| (1.0 - 2.0 * t).max(0.0));
    rig.play(0.5, |_| 0.0);
    let from = rig.position();
    rig.play(1.0, |_| 0.0);
    let moved = rig.position() - from;
    assert!(moved.abs() < 0.005, "moved {moved} s while stopped");
    assert_eq!(rig.timecode().signal, Signal::None);
}

#[test]
fn a_lifted_needle_plays_on_at_the_last_speed() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(1.0, |_| 1.08);
    rig.silent = true;
    let from = rig.position();
    rig.play(1.0, |_| 1.08);
    let moved = rig.position() - from;
    assert!(
        (moved - 1.08).abs() < 0.02,
        "moved {moved} s with the needle up"
    );
    assert!(rig.timecode().coasting);
    rig.silent = false;
    rig.play(0.5, |_| 1.08);
    assert!(!rig.timecode().coasting);
}

#[test]
fn a_lifted_needle_stops_the_deck_when_set_to() {
    let mut rig = Rig::new(DeckTimecode {
        lost: LostSignal::Stop,
        ..DeckTimecode::default()
    });
    rig.play(1.0, |_| 1.0);
    rig.silent = true;
    rig.play(0.5, |_| 1.0);
    let from = rig.position();
    rig.play(1.0, |_| 1.0);
    assert!((rig.position() - from).abs() < 0.005);
}

#[test]
fn a_gap_in_the_input_does_not_move_the_deck_off_the_record() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(1.0, |_| 1.0);
    let from = rig.position();
    rig.play(0.5, |_| 1.0);
    rig.block(1.0, false); // one block missing: the feed pads silence
    rig.play(1.5, |_| 1.0);
    let moved = rig.position() - from;
    let seconds = 2.0 + BLOCK as f64 / f64::from(RATE);
    assert!(
        (moved - seconds).abs() < 0.02,
        "moved {moved} s in {seconds} s"
    );
    assert!(rig.timecode().rolling);
}

#[test]
fn a_replaced_timecode_deck_is_freed_off_the_audio_thread() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(0.1, |_| 1.0);
    rig.controller.send(Command::Timecode(0, None)).unwrap();
    rig.play(0.01, |_| 1.0);
    let mut freed = false;
    while let Ok(g) = rig.controller.garbage.pop() {
        freed |= matches!(g, Garbage::Timecode(_));
    }
    assert!(freed);
    assert!(rig.controller.state().timecode[0].is_none());
    assert!(!rig.controller.state().decks[0].scratching, "let go");
}

#[test]
fn a_deck_is_live_input_or_timecode_not_both() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(0.1, |_| 1.0);
    rig.controller
        .send(Command::LiveInput(0, Some(PAIR)))
        .unwrap();
    rig.play(0.01, |_| 1.0);
    assert!(rig.controller.state().timecode[0].is_none());
    let config = decoder_config(FORMAT, RATE, false, false);
    let deck = TimecodeDeck::for_engine(table(), config, PAIR, DeckTimecode::default());
    rig.controller
        .send(Command::Timecode(0, Some(deck)))
        .unwrap();
    rig.play(0.01, |_| 1.0);
    assert!(rig.renderer.live[0].is_none());
    assert!(rig.controller.state().timecode[0].is_some());
}

#[test]
fn absolute_mode_puts_the_deck_where_the_needle_is() {
    let mut rig = Rig::new(DeckTimecode {
        mode: Mode::Absolute,
        ..DeckTimecode::default()
    });
    rig.play(1.0, |_| 1.0);
    let record = rig.timecode().record_s.expect("locked");
    let position = rig.position();
    // 100 000 cycles in: 50 s at 2 kHz, plus a second of play.
    assert!((record - 51.0).abs() < 0.05, "record {record}");
    assert!(
        (position - record).abs() < 0.05,
        "deck {position} vs record {record}"
    );
    // A needle lifted and dropped further in.
    rig.lift(0.5);
    rig.cycles += 40_000.0;
    rig.play(0.5, |_| 1.0);
    let (position, record) = (rig.position(), rig.timecode().record_s.unwrap());
    assert!(
        (position - record).abs() < 0.05,
        "deck {position} vs record {record}"
    );
    assert_eq!(rig.timecode().mode, Mode::Absolute);
    // A hotcue-like jump in the app: absolute stays, and the needle puts
    // the deck back.
    rig.controller
        .send(Command::Deck(0, DeckCommand::Seek { seconds: 5.0 }))
        .unwrap();
    rig.play(0.2, |_| 1.0);
    assert_eq!(rig.timecode().mode, Mode::Absolute);
    let (position, record) = (rig.position(), rig.timecode().record_s.unwrap());
    assert!(
        (position - record).abs() < 0.05,
        "deck {position} vs record {record}"
    );
}

/// Deck 1 plays a 120 BPM track as the master; deck 0 (the record's,
/// 120 BPM too) is synced to it.
fn synced_to_a_master(rig: &mut Rig) {
    use crate::{Grid, SyncCommand};
    let samples: Vec<f32> = vec![0.1; RATE as usize * 240];
    let other = Arc::new(Track::from_stereo(RATE, samples));
    for command in [
        Command::Deck(1, DeckCommand::Load(other)),
        Command::Deck(1, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
        Command::Deck(1, DeckCommand::Play),
        Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
        Command::Sync(SyncCommand::SetMaster(Some(1))),
        Command::Sync(SyncCommand::SetSync(0, true)),
    ] {
        rig.controller.send(command).unwrap();
    }
}

/// The record's speed when it is started from standstill: up to full
/// speed in 0.3 s.
fn spin_up(t: f64) -> f64 {
    (t / 0.3).min(1.0)
}

#[test]
fn a_synced_record_started_from_standstill_plays_on_the_clock() {
    let mut rig = Rig::new(DeckTimecode::default());
    synced_to_a_master(&mut rig);
    rig.play(0.7, |_| 0.0);
    rig.play(3.0, spin_up);
    let state = rig.controller.state();
    assert!(state.decks[0].playing, "the record started the deck");
    assert!(
        state.sync.synced[0] && state.sync.phase_locked[0],
        "{:?}",
        state.sync
    );
    assert!(
        state.sync.phase[0].abs() < 0.01,
        "in phase: {}",
        state.sync.phase[0]
    );
}

#[test]
fn a_synced_record_stopped_by_hand_and_started_again_plays_on_the_clock() {
    let mut rig = Rig::new(DeckTimecode::default());
    synced_to_a_master(&mut rig);
    rig.play(3.0, |_| 1.0);
    // The hand slows the platter to a stop and holds it still (1.1 s: the
    // clock moves on 2.2 beats, the deck stays), then lets it spin up.
    rig.play(0.3, |t| (1.0 - t / 0.3).max(0.0));
    rig.play(1.1, |_| 0.0);
    rig.play(3.0, spin_up);
    let state = rig.controller.state();
    assert!(state.sync.synced[0], "{:?}", state.sync);
    assert!(
        state.sync.phase_locked[0],
        "a start from standstill is not a nudge: {:?}",
        state.sync
    );
    assert!(
        state.sync.phase[0].abs() < 0.01,
        "in phase: {}",
        state.sync.phase[0]
    );
}

#[test]
fn a_hand_nudge_on_a_synced_playing_record_keeps_its_phase() {
    let mut rig = Rig::new(DeckTimecode::default());
    synced_to_a_master(&mut rig);
    rig.play(3.0, |_| 1.0);
    // A grab that slows the record for a tenth of a second, never stopping.
    rig.play(0.1, |_| 0.7);
    rig.play(2.0, |_| 1.0);
    let sync = rig.controller.state().sync;
    assert!(sync.synced[0], "{sync:?}");
    assert!(!sync.phase_locked[0], "the nudge is kept: {sync:?}");
}

#[test]
fn a_needle_drop_on_a_synced_deck_lands_in_phase() {
    use crate::{Grid, SyncCommand};
    // Decision 6: in Absolute mode with sync on, a needle drop still
    // seeks, and the deck lands on the clock's phase.
    let mut rig = Rig::new(DeckTimecode {
        mode: Mode::Absolute,
        ..DeckTimecode::default()
    });
    let samples: Vec<f32> = vec![0.1; RATE as usize * 240];
    let other = Arc::new(Track::from_stereo(RATE, samples));
    for command in [
        Command::Deck(1, DeckCommand::Load(other)),
        Command::Deck(1, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
        Command::Deck(1, DeckCommand::Play),
        Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
        Command::Sync(SyncCommand::SetMaster(Some(1))),
        Command::Sync(SyncCommand::SetSync(0, true)),
    ] {
        rig.controller.send(command).unwrap();
    }
    rig.play(2.0, |_| 1.0);
    let before = rig.controller.state().sync;
    // A start from standstill is not a hand's move: the deck starts on
    // the clock's phase, like a press of play.
    assert!(before.phase_locked[0] && before.phase[0].abs() < 0.01);
    // Lifted and dropped off the beat: 0.13 s (a quarter of a beat at
    // 120 BPM is 0.125 s).
    rig.lift(0.5);
    rig.cycles += 40_000.0 + 0.13 * 2000.0;
    rig.play(1.0, |_| 1.0);
    let state = rig.controller.state();
    let (position, record) = (state.decks[0].position_s, rig.timecode().record_s.unwrap());
    assert!(state.sync.synced[0]);
    assert_eq!(
        rig.timecode().mode,
        Mode::Absolute,
        "sync's moves are not the app's"
    );
    assert!(
        (position - record).abs() < 0.3,
        "the drop was taken: deck {position} vs record {record}"
    );
    assert!(
        state.sync.phase[0].abs() < 0.01,
        "in phase: {}",
        state.sync.phase[0]
    );
}

/// Deck 0 synced with no other deck playing: it leads the clock (the
/// master), as a DVS deck alone does once the decks start synced.
fn synced_alone(rig: &mut Rig) {
    use crate::{Grid, SyncCommand};
    for command in [
        Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
        Command::Sync(SyncCommand::SetSync(0, true)),
        Command::Sync(SyncCommand::SetSync(1, true)),
    ] {
        rig.controller.send(command).unwrap();
    }
}

#[test]
fn an_absolute_deck_stays_absolute_past_the_end_of_its_track() {
    // The User's report: the needle runs past the track's end (the record
    // is longer than the track); the deck stops there and must neither
    // start the track again nor fall back to relative.
    for synced in [true, false] {
        let mut rig = Rig::new(DeckTimecode {
            mode: Mode::Absolute,
            ..DeckTimecode::default()
        });
        if synced {
            synced_alone(&mut rig);
        }
        // 117 s into the code; the track is 120 s long.
        rig.cycles = 117.0 * 2000.0;
        rig.play(1.0, |_| 1.0);
        assert!((rig.position() - 118.0).abs() < 0.1, "{}", rig.position());
        rig.play(4.0, |_| 1.0);
        let deck = rig.controller.state().decks[0];
        assert_eq!(rig.timecode().mode, Mode::Absolute, "synced {synced}");
        assert!(
            !deck.playing && (deck.position_s - 120.0).abs() < 0.01,
            "held at the end, synced {synced}: {deck:?}"
        );
        // The needle put back inside the track: the deck follows it.
        rig.lift(0.5);
        rig.cycles = 30.0 * 2000.0;
        rig.play(1.0, |_| 1.0);
        let (position, record) = (rig.position(), rig.timecode().record_s.unwrap());
        assert!((position - record).abs() < 0.05, "{position} vs {record}");
        assert!(rig.controller.state().decks[0].playing);
        assert_eq!(rig.timecode().mode, Mode::Absolute);
    }
}

#[test]
fn a_seek_in_the_app_leaves_a_synced_absolute_deck_absolute_at_the_needle() {
    // Leading alone or following another deck: the needle is the truth.
    for follows in [false, true] {
        let mut rig = Rig::new(DeckTimecode {
            mode: Mode::Absolute,
            ..DeckTimecode::default()
        });
        if follows {
            synced_to_a_master(&mut rig);
        } else {
            synced_alone(&mut rig);
        }
        rig.play(2.0, |_| 1.0);
        assert_eq!(rig.timecode().mode, Mode::Absolute);
        rig.controller
            .send(Command::Deck(0, DeckCommand::Seek { seconds: 5.0 }))
            .unwrap();
        rig.play(0.5, |_| 1.0);
        assert_eq!(rig.timecode().mode, Mode::Absolute, "follows {follows}");
        // Back at the needle (52 s); sync may line the deck up by up to a
        // bar after it lands.
        let (position, record) = (rig.position(), rig.timecode().record_s.unwrap());
        assert!(
            (position - record).abs() < 1.5,
            "follows {follows}: deck {position} vs record {record}"
        );
    }
}

#[test]
fn sync_lining_an_absolute_deck_up_leaves_it_absolute() {
    // The deck leads alone, then another deck takes the lead: sync moves
    // it onto the new clock's phase. Neither is the User's jump.
    use crate::{Grid, SyncCommand};
    let mut rig = Rig::new(DeckTimecode {
        mode: Mode::Absolute,
        ..DeckTimecode::default()
    });
    synced_alone(&mut rig);
    rig.play(2.0, |_| 1.0);
    let other = Arc::new(Track::from_stereo(RATE, vec![0.1; RATE as usize * 240]));
    for command in [
        Command::Deck(1, DeckCommand::Load(other)),
        Command::Deck(1, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.1)))),
        Command::Deck(1, DeckCommand::Play),
        Command::Sync(SyncCommand::SetMaster(Some(1))),
        Command::Sync(SyncCommand::SetSync(0, true)),
    ] {
        rig.controller.send(command).unwrap();
    }
    let jumps = rig.controller.state().decks[0].jumps;
    rig.play(2.0, |_| 1.0);
    let state = rig.controller.state();
    assert!(state.decks[0].jumps > jumps, "sync moved the deck");
    assert_eq!(rig.timecode().mode, Mode::Absolute);
}

#[test]
fn a_load_keeps_an_absolute_deck_absolute_and_puts_it_at_the_needle() {
    // A track loaded while the record plays: the load stops the deck and
    // its cue places it; neither is a jump of the User's.
    let mut rig = Rig::new(DeckTimecode {
        mode: Mode::Absolute,
        ..DeckTimecode::default()
    });
    synced_alone(&mut rig);
    rig.play(2.0, |_| 1.0);
    let track = Arc::new(Track::from_stereo(RATE, vec![0.1; RATE as usize * 240]));
    for command in [
        Command::Deck(0, DeckCommand::Load(track)),
        Command::Deck(
            0,
            DeckCommand::RestoreCues {
                cue_s: Some(1.5),
                hotcues: [None; crate::HOTCUES],
            },
        ),
    ] {
        rig.controller.send(command).unwrap();
    }
    rig.play(1.0, |_| 1.0);
    assert_eq!(rig.timecode().mode, Mode::Absolute);
    let (position, record) = (rig.position(), rig.timecode().record_s.unwrap());
    assert!((position - record).abs() < 0.05, "{position} vs {record}");
}

#[test]
fn a_synced_absolute_deck_drifting_from_its_record_is_not_a_needle_drop() {
    // The deck follows a 124 BPM clock (its track is 120 BPM, so 3.3 %
    // faster than the record): it drifts from the needle without the
    // needle moving. That drift, and sync lining the deck up, must not
    // seek it back to the needle again and again.
    use crate::{Grid, SyncCommand};
    let mut rig = Rig::new(DeckTimecode {
        mode: Mode::Absolute,
        ..DeckTimecode::default()
    });
    let other = Arc::new(Track::from_stereo(RATE, vec![0.1; RATE as usize * 240]));
    for command in [
        Command::Deck(1, DeckCommand::Load(other)),
        Command::Deck(1, DeckCommand::SetGrid(Some(Grid::new(124.0, 0.0)))),
        Command::Deck(1, DeckCommand::Play),
        Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
        Command::Sync(SyncCommand::SetMaster(Some(1))),
        Command::Sync(SyncCommand::SetSync(0, true)),
    ] {
        rig.controller.send(command).unwrap();
    }
    rig.play(2.0, |_| 1.0);
    let jumps = rig.controller.state().decks[0].jumps;
    rig.play(30.0, |_| 1.0);
    let state = rig.controller.state();
    assert!(
        state.decks[0].jumps - jumps <= 1,
        "jumped {} times while the needle stayed in its groove",
        state.decks[0].jumps - jumps
    );
    assert_eq!(rig.timecode().mode, Mode::Absolute);
    // A real needle drop is still taken, and lands in phase.
    rig.lift(0.5);
    rig.cycles += 20.0 * 2000.0;
    rig.play(1.0, |_| 1.0);
    let state = rig.controller.state();
    let (position, record) = (state.decks[0].position_s, rig.timecode().record_s.unwrap());
    assert!(
        (position - record).abs() < 1.5,
        "deck {position} vs record {record}"
    );
    assert!(state.sync.phase[0].abs() < 0.01, "{}", state.sync.phase[0]);
    assert_eq!(rig.timecode().mode, Mode::Absolute);
}

#[test]
fn a_deck_placed_by_share_lands_at_the_needle_s_share_and_stays_absolute() {
    // The needle 50 s into a Traktor A side (safe to about 740 s) on a
    // 120 s track: about 7 % of it, 8 s (by time it would be 50 s). The
    // deck then plays on at the platter's speed for the rest of the
    // second, so it is within a second of the share.
    let mut rig = Rig::new(DeckTimecode {
        mode: Mode::Absolute,
        needle: NeedleMap::Adaptive,
        ..DeckTimecode::default()
    });
    rig.play(1.0, |_| 1.0);
    let def = FORMAT.definition();
    let side = f64::from(def.safe) / f64::from(def.resolution);
    let record = rig.timecode().record_s.unwrap();
    let share = record / side * 120.0;
    assert!(
        (rig.position() - share).abs() < 1.0,
        "deck {} vs {share}",
        rig.position()
    );
    assert_eq!(rig.timecode().mode, Mode::Absolute);
    // The deck plays at the platter's speed between needle drops.
    let from = rig.position();
    rig.play(2.0, |_| 1.0);
    assert!((rig.position() - from - 2.0).abs() < 0.05);
    assert_eq!(rig.timecode().mode, Mode::Absolute);
}

#[test]
fn an_absolute_deck_stays_absolute_through_drop_outs_a_lift_and_a_drop() {
    for synced in [false, true] {
        let mut rig = Rig::new(DeckTimecode {
            mode: Mode::Absolute,
            ..DeckTimecode::default()
        });
        if synced {
            synced_alone(&mut rig);
        }
        rig.play(1.0, |_| 1.0);
        // Drop-outs: blocks missing from the input, and dust (a few
        // silent blocks).
        for _ in 0..5 {
            rig.block(1.0, false);
            rig.play(0.2, |_| 1.0);
            rig.silent = true;
            rig.play(0.02, |_| 1.0);
            rig.silent = false;
            rig.play(0.2, |_| 1.0);
        }
        assert_eq!(rig.timecode().mode, Mode::Absolute, "synced {synced}");
        // The needle lifted for two seconds, then dropped 20 s further in.
        rig.silent = true;
        rig.play(2.0, |_| 1.0);
        assert_eq!(
            rig.timecode().mode,
            Mode::Absolute,
            "lifted, synced {synced}"
        );
        rig.silent = false;
        rig.cycles += 20.0 * 2000.0;
        rig.play(1.0, |_| 1.0);
        let (position, record) = (rig.position(), rig.timecode().record_s.unwrap());
        assert!(
            (position - record).abs() < 0.05,
            "synced {synced}: deck {position} vs record {record}"
        );
        assert_eq!(
            rig.timecode().mode,
            Mode::Absolute,
            "dropped, synced {synced}"
        );
    }
}

#[test]
fn a_new_decoder_for_another_record_keeps_the_absolute_mode() {
    // The record changes (detection names another one, or the User picks
    // it): the new decoder takes the deck's mode from its settings.
    let settings = DeckTimecode {
        mode: Mode::Absolute,
        ..DeckTimecode::default()
    };
    let mut rig = Rig::new(settings);
    rig.play(1.0, |_| 1.0);
    let config = decoder_config(FORMAT, RATE, false, false);
    let deck = TimecodeDeck::for_engine(table(), config, PAIR, settings);
    rig.controller
        .send(Command::Timecode(0, Some(deck)))
        .unwrap();
    rig.play(1.0, |_| 1.0);
    assert_eq!(rig.timecode().mode, Mode::Absolute);
    let (position, record) = (rig.position(), rig.timecode().record_s.unwrap());
    assert!(
        (position - record).abs() < 0.05,
        "deck {position} vs record {record}"
    );
}

#[test]
fn a_needle_lifted_and_dropped_elsewhere_puts_an_absolute_deck_there() {
    // The User's report: Absolute, the needle lifted (the deck stops, or
    // plays on) and put down elsewhere, further in or back; exact
    // or adaptive; the deck synced or not; the record at
    // 33 or 45 rpm. The deck lands where the needle is within 50 ms and
    // stays there. The needle's place is the record's time at its own
    // speed (at 45 rpm a second of play is 1.35 seconds of code).
    let def = FORMAT.definition();
    let mut failures = Vec::new();
    for rpm_45 in [false, true] {
        let speed = if rpm_45 { SPEED_45 } else { SPEED_33 };
        let side = f64::from(def.safe) / f64::from(def.resolution) / speed;
        for needle in [NeedleMap::Exact, NeedleMap::Adaptive] {
            for sync in ["off", "alone", "follows"] {
                // Moves of whole bars, and of parts of a beat.
                for (lost, lift_s, moved_s) in [
                    (LostSignal::Stop, 2.0, 20.0),
                    (LostSignal::Stop, 0.5, -30.0),
                    (LostSignal::Stop, 1.3, 7.37),
                    (LostSignal::Continue, 3.0, -10.0),
                    (LostSignal::Continue, 0.7, 13.11),
                ] {
                    let mut rig = Rig::at_rpm(
                        DeckTimecode {
                            mode: Mode::Absolute,
                            lost,
                            needle,
                            ..DeckTimecode::default()
                        },
                        rpm_45,
                    );
                    match sync {
                        "alone" => synced_alone(&mut rig),
                        "follows" => synced_to_a_master(&mut rig),
                        _ => {}
                    }
                    rig.play(2.0, |_| 1.0);
                    // Where the deck takes the needle to be: it moves on at
                    // the platter's speed until the deck stops.
                    let on_s = if lost == LostSignal::Stop {
                        super::policy::GRACE_S
                    } else {
                        lift_s
                    };
                    let groove = rig.cycles / f64::from(def.resolution) / speed + on_s;
                    rig.silent = true;
                    rig.play(lift_s, |_| 1.0);
                    rig.silent = false;
                    let playhead = rig.position();
                    rig.cycles += moved_s * speed * f64::from(def.resolution);
                    rig.play(0.15, |_| 1.0);
                    let jumps = rig.controller.state().decks[0].jumps;
                    // The needle's place now, in the record's time.
                    let record = rig.cycles / f64::from(def.resolution) / speed;
                    let wanted = match needle {
                        NeedleMap::Exact => record,
                        NeedleMap::Adaptive => {
                            super::policy::adapted(record, (groove, playhead), (0.0, side), 120.0)
                        }
                    };
                    // By share the deck plays at the platter's speed from
                    // where it landed, 0.15 s away from the share. A deck
                    // following another lands in phase with the master on
                    // the beat nearest the needle: up to half a beat (0.25 s
                    // at 120 BPM) away (the User, 2026-12-06).
                    let slack = match (needle, sync) {
                        (NeedleMap::Adaptive, "follows") => 0.4,
                        (NeedleMap::Adaptive, _) => 0.15,
                        (_, "follows") => 0.25,
                        _ => 0.0,
                    };
                    let landed = rig.position() - wanted;
                    let phase = rig.controller.state().sync.phase[0];
                    rig.play(2.0, |_| 1.0);
                    let later_jumps = rig.controller.state().decks[0].jumps - jumps;
                    let after = rig.position() - wanted - 2.0;
                    let case = format!(
                        "{} rpm {needle:?} {lost:?} sync {sync} lift {lift_s} moved {moved_s}",
                        if rpm_45 { 45 } else { 33 }
                    );
                    let drift = if needle == NeedleMap::Exact {
                        0.05
                    } else {
                        0.5
                    };
                    // In phase: under 10 ms (0.02 beat at 120 BPM), on
                    // landing and two seconds on.
                    let phase_after = rig.controller.state().sync.phase[0];
                    let out_of_phase =
                        sync == "follows" && phase.abs().max(phase_after.abs()) > 0.02;
                    if landed.abs() > 0.05 + slack
                        || later_jumps > 1
                        || after.abs() > drift + slack
                        || out_of_phase
                    {
                        failures.push(format!(
                            "{case}: off by {landed:.3} s (phase {phase:.3}, then {phase_after:.3}), {later_jumps} jumps after, then off by {after:.3} s"
                        ));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn an_absolute_deck_scrubs_with_the_record_moved_by_hand() {
    // The User's report: in Absolute, the record moved slowly back and
    // forth by hand does not move the deck through the track. Each block
    // the deck must have moved as the needle's place did (by time: the
    // record's time; by share: the share of the side), within a few ms,
    // without jumps, synced or not, and stay Absolute.
    let def = FORMAT.definition();
    let mut failures = Vec::new();
    for (needle, synced, rpm_45) in [NeedleMap::Exact, NeedleMap::Adaptive]
        .into_iter()
        .flat_map(|n| {
            [
                (n, false, false),
                (n, true, false),
                (n, false, true),
                (n, true, true),
            ]
        })
    {
        let speed = if rpm_45 { SPEED_45 } else { SPEED_33 };
        let side = f64::from(def.safe) / f64::from(def.resolution) / speed;
        {
            let mut rig = Rig::at_rpm(
                DeckTimecode {
                    mode: Mode::Absolute,
                    needle,
                    ..DeckTimecode::default()
                },
                rpm_45,
            );
            if synced {
                synced_alone(&mut rig);
            }
            rig.play(2.0, |_| 1.0);
            // The hand slows the record to a stop, then moves it back and
            // forth, under half the normal speed, slower and slower.
            rig.play(0.3, |t| (1.0 - t / 0.3).max(0.0));
            // By hand, a second of record is a second of track in either
            // mode: Adaptive spreads the side over the track only to place
            // a needle drop.
            let wanted = |rig: &Rig| {
                let record = rig.cycles / f64::from(def.resolution) / speed;
                needle_to_track(record, 0.0, side, Some(120.0), NeedleMap::Exact)
            };
            let jumps = rig.controller.state().decks[0].jumps;
            let (mut from_deck, mut from_needle) = (None, 0.0);
            let mut worst: f64 = 0.0;
            let blocks = (4.0 * f64::from(RATE) / BLOCK as f64) as usize;
            for i in 0..blocks {
                let t = i as f64 * BLOCK as f64 / f64::from(RATE);
                let pitch = 0.45 * (std::f64::consts::TAU * t / 2.0).sin() * (1.0 - t / 8.0);
                rig.block(pitch, true);
                // Measured from 0.2 s in (the decoder has the code again).
                if t < 0.2 {
                    continue;
                }
                let (deck, needle_at) = (rig.position(), wanted(&rig));
                let (d0, n0) = *from_deck.get_or_insert((deck, needle_at));
                from_needle = n0;
                worst = worst.max(((deck - d0) - (needle_at - n0)).abs());
            }
            let _ = from_needle;
            let scrubbed = rig.controller.state().decks[0].jumps - jumps;
            let case = format!("{needle:?} synced {synced} 45 rpm {rpm_45}");
            // The decoder reads the code again some 10 ms after each turn
            // of the hand; the deck follows the hand's motion meanwhile.
            if worst > 0.015 || scrubbed > 1 || rig.timecode().mode != Mode::Absolute {
                failures.push(format!(
                    "{case}: the deck strayed {worst:.3} s from the needle's moves, {scrubbed} jumps, mode {:?}",
                    rig.timecode().mode
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_needle_skipping_grooves_leaves_an_absolute_deck_playing() {
    // The User: a needle that skips a few grooves is ignored; only a lift
    // (the code missing for 0.3 s or more) put down elsewhere moves the
    // deck. Skips of one and three revolutions forward and back (1.8 s of
    // record each at 33 rpm), and a big jump after a 0.1 s dropout (dust).
    let revolution = 1.8 * 2000.0;
    let mut failures = Vec::new();
    for needle in [NeedleMap::Exact, NeedleMap::Adaptive] {
        for synced in [false, true] {
            for (dust_s, by) in [
                (0.0, revolution),
                (0.0, -revolution),
                (0.0, 3.0 * revolution),
                (0.0, -3.0 * revolution),
                (0.1, 20.0 * 2000.0),
            ] {
                let mut rig = Rig::new(DeckTimecode {
                    mode: Mode::Absolute,
                    needle,
                    ..DeckTimecode::default()
                });
                if synced {
                    synced_alone(&mut rig);
                }
                rig.play(2.0, |_| 1.0);
                let (from, jumps) = (rig.position(), rig.controller.state().decks[0].jumps);
                if dust_s > 0.0 {
                    rig.lift(dust_s);
                }
                rig.cycles += by;
                rig.play(2.0, |_| 1.0);
                let moved = rig.position() - from;
                let jumped = rig.controller.state().decks[0].jumps - jumps;
                // After a dropout the decoder's first speeds wobble: the
                // deck is handled for a few blocks, and by share a hand's
                // move is a share of the track (about a sixth of a second
                // a second here), so it falls a few tens of ms behind.
                let slack = if dust_s > 0.0 && needle == NeedleMap::Adaptive {
                    0.1
                } else {
                    0.05
                };
                if (moved - 2.0 - dust_s).abs() > slack
                    || jumped > 0
                    || rig.timecode().mode != Mode::Absolute
                {
                    failures.push(format!(
                        "{needle:?} synced {synced} dust {dust_s} by {by}: moved {moved:.3} s, {jumped} jumps"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_record_takes_sync_off_its_deck_and_a_plain_deck_stays_synced() {
    let mut rig = Rig::new(DeckTimecode::default());
    rig.play(0.1, |_| 1.0);
    let synced = rig.controller.state().sync.synced;
    assert!(!synced[0], "the record's deck: {synced:?}");
    assert!(synced[1], "a plain deck: {synced:?}");
    rig.controller.send(Command::Timecode(0, None)).unwrap();
    rig.play(0.1, |_| 1.0);
    assert!(rig.controller.state().sync.synced[0], "back to the default");
}
