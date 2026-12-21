//! A DVS deck's tempo fader shows the record's speed: the platter's pitch
//! moves the deck's tempo, and the fader on screen follows it, the deck
//! synced (as every deck starts) or not, alone or beside a playing deck.

use std::time::{Duration, Instant};

use fades_engine::input::InputFeed;
use fades_engine::timecode::{Format, Generator, Signal};
use fades_engine::{Command, DeckCommand, SyncCommand};

use super::{Harness, RATE, write_wav};
use crate::status::DeckType;

/// Frames the harness renders per frame (`Harness::frame`).
const FRAMES: usize = 512;

/// A track of steady sound analysed at `bpm` (grid from 0 s), loaded on
/// `deck`.
pub(super) fn load_track(h: &mut Harness, deck: usize, name: &str, bpm: f64) {
    let samples = vec![6000i16; 2 * (RATE * 60) as usize];
    let file = write_wav(&h.dir, name, &samples);
    let id = h.app.browser.add_files(&[file])[0];
    let update = fades_library::AnalysisUpdate {
        bpm: Some(bpm),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    h.app
        .browser
        .library()
        .unwrap()
        .save_analysis(id, &update)
        .unwrap();
    h.app.load_from_library(deck, id);
    h.until("the deck loads", |app| {
        app.decks[deck].track_id() == Some(id) && !app.decks[deck].is_busy()
    });
    h.until_grid(deck, "the grid is set", |_| true);
}

/// Deck A a DVS deck reading Traktor side A on IN 1-2, relative mode.
fn dvs_deck(name: &str) -> (Harness, rtrb::Producer<f32>) {
    let mut h = Harness::new(name);
    let (producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 2 * 16);
    h.renderer
        .set_input(Some(InputFeed::new(consumer, 2, 4096)));
    let mut picked = [None; fades_engine::DECKS];
    picked[0] = Some(DeckType::Timecode);
    h.app.apply_deck_types(picked);
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.app.settings.timecode.decks[0].record = "traktor_a".into();
    (h, producer)
}

/// The record at `pitch` for `seconds` of input, a frame at a time.
fn play_record(
    h: &mut Harness,
    producer: &mut rtrb::Producer<f32>,
    at: &mut f64,
    pitch: f64,
    seconds: f64,
) {
    let def = Format::TraktorA.definition();
    let generator = Generator::new(Format::TraktorA, 0, def.length - 1);
    let step = pitch * f64::from(def.resolution) / 44_100.0;
    let frames = (seconds * 44_100.0 / FRAMES as f64) as usize;
    for _ in 0..frames {
        for _ in 0..FRAMES {
            let (l, r) = generator.frame(*at);
            *at += step;
            let _ = producer.push(l);
            let _ = producer.push(r);
        }
        h.frame();
    }
}

fn fader_follows(name: &str, beside: bool) {
    let (mut h, mut producer) = dvs_deck(name);
    load_track(&mut h, 0, "dvs", 120.0);
    if beside {
        load_track(&mut h, 1, "other", 120.0);
        h.app.outbox.push(Command::Deck(1, DeckCommand::Play));
        h.app
            .outbox
            .push(Command::Sync(SyncCommand::SetMaster(Some(1))));
    }
    let mut at = 100_000.0;
    let start = Instant::now();
    while !h.app.engine_state().timecode[0].is_some_and(|t| t.signal == Signal::Ok) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: the record read"
        );
        play_record(&mut h, &mut producer, &mut at, 1.0, 0.05);
    }
    for pitch in [1.04, 0.97] {
        play_record(&mut h, &mut producer, &mut at, pitch, 3.0);
        let state = h.app.engine_state();
        let tempo = state.decks[0].tempo;
        let range = 0.08; // the fader's default range, ±8 %
        let fader = f64::from(h.app.decks[0].tempo_fader_position()) * range;
        assert!(
            (fader - (tempo - 1.0)).abs() < 0.002,
            "beside {beside}, record at {pitch}: the fader shows {:+.2} %, the deck plays {:+.2} % \
             (synced {} master {:?})",
            fader * 100.0,
            (tempo - 1.0) * 100.0,
            state.sync.synced[0],
            state.sync.master,
        );
        assert!(
            (tempo - pitch).abs() < 0.01 || beside,
            "alone the deck plays at the record's speed: {tempo} vs {pitch}"
        );
    }
}

#[test]
fn a_dvs_deck_alone_shows_the_record_s_speed_on_its_fader() {
    fader_follows("dvs fader alone", false);
}

#[test]
fn a_dvs_deck_beside_a_playing_deck_shows_its_tempo_on_its_fader() {
    fader_follows("dvs fader beside", true);
}
