//! A set with a timecode record driving a deck and an outside clock (MIDI
//! clock in) leading the tempo plays back bit for bit: the record's drives
//! and the clock's readings are the set's own, and the live record and the
//! live clock, still arriving during the playback, are left aside.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use fades_control::Action;
use fades_engine::input::InputFeed;
use fades_engine::journal::SetEvent;
use fades_engine::timecode::{
    DeckTimecode, Format, Generator, Table, TimecodeDeck, decoder_config,
};
use fades_engine::{
    ClockInput, Command, DeckCommand, EffectKind, FxCommand, Grid, MidiClockCommand, MidiClockSink,
    SyncCommand, create_effect, midi_clock_input,
};

use super::Harness;
use super::set_playback::{BLOCK, difference_but_the_limiter_offset, mixer, play_with, tick, tone};
use crate::features::Feature;
use crate::set_file;

const FORMAT: Format = Format::TraktorA;
/// The record's input pair (the input has two channels).
const PAIR: (u16, u16) = (0, 1);
const MIDI_START: u8 = 0xFA;
const MIDI_TICK: u8 = 0xF8;

fn table() -> Arc<Table> {
    static TABLE: OnceLock<Arc<Table>> = OnceLock::new();
    TABLE.get_or_init(|| Arc::new(Table::build(FORMAT))).clone()
}

/// What arrives from outside: a turntable's timecode on the input, and a
/// MIDI clock, both made up block by block.
struct Outside {
    input: rtrb::Producer<f32>,
    generator: Generator,
    /// The needle's place, in cycles.
    cycles: f64,
    /// Cycles a frame at pitch 1.
    step: f64,
    clock: MidiClockSink,
    /// When the clock's ticks are timed from, and the frames since.
    epoch: Instant,
    frames: u64,
    rate: u32,
    next_tick: f64,
}

impl Outside {
    fn new(h: &mut Harness) -> Self {
        let rate = h.app.output_rate();
        let (input, consumer) = rtrb::RingBuffer::new(BLOCK * 2 * 64);
        h.renderer
            .set_input(Some(InputFeed::new(consumer, 2, 4096)));
        let config = decoder_config(FORMAT, rate, false, false);
        let (clock, feed) = midi_clock_input();
        h.app.outbox.extend([
            Command::MidiClock(MidiClockCommand::Input(Some(feed))),
            Command::Timecode(
                0,
                Some(TimecodeDeck::for_engine(
                    table(),
                    config,
                    PAIR,
                    DeckTimecode::default(),
                )),
            ),
        ]);
        h.app.flush();
        Self {
            input,
            generator: Generator::new(FORMAT, 0, 400_000),
            cycles: 100_000.0,
            step: config.speed * f64::from(FORMAT.definition().resolution) / f64::from(rate),
            clock,
            epoch: Instant::now(),
            frames: 0,
            rate,
            next_tick: 0.0,
        }
    }

    /// One callback's worth: the record at `pitch`, the clock at `bpm`.
    fn block(&mut self, pitch: f64, bpm: f64) {
        for _ in 0..BLOCK {
            let (l, r) = self.generator.frame(self.cycles);
            self.cycles += pitch * self.step;
            self.input.push(l).expect("the input has room");
            self.input.push(r).expect("the input has room");
        }
        self.frames += BLOCK as u64;
        let now = self.frames as f64 / f64::from(self.rate);
        while self.next_tick <= now {
            let status = if self.next_tick == 0.0 {
                MIDI_START
            } else {
                MIDI_TICK
            };
            self.clock.push(ClockInput {
                at: self.epoch + Duration::from_secs_f64(self.next_tick),
                status,
                spp: 0,
            });
            self.next_tick += 60.0 / (bpm * 24.0);
        }
    }
}

/// The record's speed at callback `i` of the script: plays, speeds up,
/// spins back under the hand, stops, and plays again (the rest).
fn pitch_at(i: usize) -> f64 {
    match i {
        60..80 => 1.04,
        80..95 => -0.6,
        95..110 => 0.0,
        _ => 1.0,
    }
}

fn record(h: &mut Harness, outside: &mut Outside) -> (std::path::PathBuf, Vec<f32>) {
    let files = [tone(h, "A", 0.031), tone(h, "B", 0.017)];
    let ids = h.app.browser.add_files(&files);
    let mut heard = Vec::new();
    let mut i = 0;
    let mut step = |h: &mut Harness, o: &mut Outside, heard: &mut Vec<f32>| {
        o.block(pitch_at(i), 126.0);
        tick(h, heard);
        i += 1;
    };
    h.app.toggle_set_recording();
    // The set starts at the callback that takes the press.
    while h.app.set.recording.is_none() {
        step(h, outside, &mut heard);
    }
    // The clock leads; a delay on deck 1's channel follows its tempo.
    let rate = h.app.output_rate();
    h.app.outbox.extend([
        Command::Sync(SyncCommand::SetExternal(true)),
        Command::Fx(FxCommand::SetEffect {
            unit: 0,
            slot: 0,
            effects: std::array::from_fn(|_| create_effect(EffectKind::Delay, rate)),
        }),
        Command::Fx(FxCommand::SetAmount(0, 0, 0.8)),
        Command::Fx(FxCommand::SetDryWet(0, 0.6)),
        Command::Fx(FxCommand::Assign {
            channel: 1,
            unit: 0,
            on: true,
        }),
        Command::Fx(FxCommand::SetOn(0, true)),
    ]);
    h.app.flush();
    h.app.load_from_library(0, ids[0]);
    while !h.app.engine_state().decks[0].loaded {
        step(h, outside, &mut heard);
    }
    h.app.load_from_library(1, ids[1]);
    while !h.app.engine_state().decks[1].loaded {
        step(h, outside, &mut heard);
    }
    // Deck 1 follows the clock.
    h.app.outbox.extend([
        Command::Deck(
            1,
            DeckCommand::SetGrid(Some(Grid::Fixed {
                bpm: 120.0,
                anchor_s: 0.0,
            })),
        ),
        Command::Sync(SyncCommand::SetSync(1, true)),
    ]);
    h.app.flush();
    h.press(Action::PlayPause { deck: 1 });
    for _ in 0..140 {
        step(h, outside, &mut heard);
    }
    mixer(h, Action::Crossfader, 0.3);
    for _ in 0..20 {
        step(h, outside, &mut heard);
    }
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    assert_eq!(sets.len(), 1);
    (sets[0].clone(), heard)
}

#[test]
fn a_set_driven_by_a_record_and_an_outside_clock_plays_back_bit_for_bit() {
    let mut h = Harness::new("set-play-outside");
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let mut outside = Outside::new(&mut h);
    let (set, heard) = record(&mut h, &mut outside);
    assert!(heard.iter().any(|x| x.abs() > 0.05), "the set sounded");
    // The turntable and the clock go on, at another pace: left aside.
    let played = play_with(&mut h, &set, heard.len(), |_| {
        outside.block(0.8, 100.0);
    });
    assert_eq!(
        difference_but_the_limiter_offset(&heard, &played),
        None,
        "the first frame that differs (frame, recorded, played)"
    );
    let file = set_file::read(&set).unwrap();
    let drives: Vec<_> = file
        .outside
        .iter()
        .filter_map(|m| match m.event {
            SetEvent::Drive(0, d) => d.drive.map(|d| format!("{:?}", d.motion)),
            _ => None,
        })
        .collect();
    assert!(
        drives.iter().any(|m| m.starts_with("Roll"))
            && drives.iter().any(|m| m.starts_with("Handle")),
        "the record rolled and was handled: {drives:?}"
    );
    assert!(
        file.outside
            .iter()
            .any(|m| matches!(m.event, SetEvent::Clock(c) if c.beat.is_some())),
        "the clock's readings are in the set"
    );
    assert!(
        h.app.engine_state().sync.clock_bpm > 0.0,
        "the clock led the tempo"
    );
}
