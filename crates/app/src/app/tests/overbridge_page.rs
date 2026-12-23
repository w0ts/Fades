//! The picture of the website's Overbridge page (`docs/images/overbridge-deck.png`):
//! one Overbridge deck drawn without a window, playing an invented pattern
//! from a pretend Digitone II. No real box is touched.
//!
//! ```sh
//! FADES_SECTION_SHOTS=/tmp/shots \
//!   cargo test --release -p fades-app --lib overbridge_page -- --ignored
//! ```

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;
use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_dn2::route::pair_left;
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::{Command, DeckCommand, SyncCommand};

use super::layout::themed;
use super::section_lanes::{cut, picture};
use super::{Harness, RATE};
use crate::deck_view::{BigView, StemPlace, WaveAbove};
use crate::dn2::Runtime;
use crate::live_input::{DeckInput, LiveView};
use crate::status::DeckType;

const BOX_RATE: f64 = 48_000.0;
/// Frames drawn until the clock and the deck's sound have settled, and
/// after the pattern is put on the clock's beat (more than two loops).
const SETTLE_FRAMES: usize = 200;
const PLAY_FRAMES: usize = 900;
/// Where in its two bars the loop's playhead stands in the picture.
const PLAYHEAD: f64 = 0.62;
/// How far the right side of the wide parts runs ahead of the left.
const WIDTH_BEATS: f64 = 0.002;
const PPP: f32 = 2.0;
const MAX_TEXTURE: usize = 8192;

/// Where the pattern stands on the clock: the tempo, and the beat the
/// box's frame 0 falls on.
#[derive(Debug, Clone, Copy)]
struct Place {
    bpm: f64,
    first_beat: f64,
}

/// The pretend box: a kick on track 1, clap and hats on 5 and 6, a bass on
/// 9 and chords on 13, each on its own channels, and their sum as the main.
struct Pattern {
    /// The frames the box has sent, and those the engine has read.
    sent: Arc<AtomicU64>,
    pos: Arc<AtomicU64>,
    place: Arc<Mutex<Place>>,
}

/// A repeatable noise sample for frame `n`, -1 to 1.
fn noise(n: u64) -> f64 {
    let x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    ((x ^ (x >> 32)) & 0xFFFF) as f64 / 32_767.5 - 1.0
}

fn sine(hz: f64, t: f64) -> f64 {
    (std::f64::consts::TAU * hz * t).sin()
}

/// Each playing track (its number from 0) and its sample at `beat`, frame `n`.
fn tracks(beat: f64, bpm: f64, n: u64) -> [(usize, f64); 5] {
    const BASS: [f64; 8] = [55.0, 0.0, 55.0, 65.4, 0.0, 55.0, 82.4, 73.4];
    const CHORD: [f64; 3] = [220.0, 261.6, 329.6];
    let beat = beat.rem_euclid(8.0);
    let beat_s = 60.0 / bpm;
    // The seconds since the last hit of a part that plays every `every`
    // beats, `late` beats after the bar line.
    let since = |every: f64, late: f64| (beat - late).rem_euclid(every) * beat_s;
    let (since_kick, since_clap, since_hat) = (since(1.0, 0.0), since(2.0, 1.0), since(0.5, 0.25));
    let kick = sine(46.0, since_kick + 0.09 * (1.0 - (-28.0 * since_kick).exp()))
        * (-7.0 * since_kick).exp();
    let clap = noise(n) * (-22.0 * since_clap).exp();
    let hat = noise(n + 7) * (-55.0 * since_hat).exp();
    let since_bass = since(0.5, 0.0);
    let hz = BASS[((beat * 2.0) as usize) % BASS.len()];
    let bass =
        (sine(hz, since_bass) + 0.5 * sine(2.0 * hz, since_bass)) * (-5.0 * since_bass).exp();
    let since_chord = since(3.0, 0.5);
    let chord: f64 = CHORD
        .iter()
        .map(|f| sine(*f, since_chord) + 0.4 * sine(f * 4.0, since_chord))
        .sum();
    [
        (0, 0.62 * kick),
        (4, 0.26 * clap),
        (5, 0.16 * hat),
        (8, 0.3 * bass),
        (12, 0.11 * chord * (-2.6 * since_chord).exp()),
    ]
}

impl FrameSource for Pattern {
    fn available(&self) -> u64 {
        self.sent
            .load(Ordering::Relaxed)
            .saturating_sub(self.position())
    }
    fn position(&self) -> u64 {
        self.pos.load(Ordering::Relaxed)
    }
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let ready = usize::try_from(self.available()).unwrap_or(usize::MAX);
        let n = max.min(out.len() / CHANNELS).min(ready);
        let place = *self.place.lock().unwrap();
        let from = self.position();
        let frames = out[..n * CHANNELS].as_chunks_mut::<CHANNELS>().0;
        for (at, frame) in (from..).zip(frames) {
            frame.fill(0.0);
            let beat = place.first_beat + at as f64 / BOX_RATE * place.bpm / 60.0;
            let left = tracks(beat, place.bpm, at);
            let right = tracks(beat + WIDTH_BEATS, place.bpm, at + 3);
            for ((track, l), (_, r)) in left.into_iter().zip(right) {
                // The kick and the bass stay in the middle.
                let r = if matches!(track, 0 | 8) { l } else { r };
                let ch = pair_left(track);
                frame[ch] = l as f32;
                frame[ch + 1] = r as f32;
                frame[0] += l as f32;
                frame[1] += r as f32;
            }
        }
        self.pos.fetch_add(n as u64, Ordering::Relaxed);
        n
    }
    fn skip(&mut self, frames: u64) -> u64 {
        let frames = frames.min(self.available());
        self.pos.fetch_add(frames, Ordering::Relaxed);
        frames
    }
}

/// Deck A as the pretend box's deck, playing and leading the clock.
fn playing_box(h: &mut Harness) {
    h.ctx.set_pixels_per_point(PPP);
    h.textures = Some(crate::test_pictures::Textures::default());
    // A lane at two pixels per point is wider than egui's own limit without
    // a graphics card; the context keeps the size once told.
    let limits = egui::RawInput {
        max_texture_side: Some(MAX_TEXTURE),
        ..egui::RawInput::default()
    };
    let output = h.ctx.run_ui(limits, |_| {});
    h.keep_textures(output.textures_delta);
    h.app.settings.deck_count = 2;
    h.app.settings.show_fx = false;
    h.app.settings.deck_tint = true;
    h.app.settings.live_input.boxes[0] = DeckInput {
        looped: true,
        ..DeckInput::default()
    };
    h.app.dn2 = Runtime::detached(true);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    let parts = h.app.decks[0]
        .parts()
        .with_position(WaveAbove::Off)
        .with_big_view(BigView::Waveform)
        .with_stem_place(StemPlace::InDeck);
    h.app.decks[0].set_parts(parts);
    h.frame();
    h.app.dn2.set_wishes(0, true);
    h.app.dn2.told_device_name(0, "Digitone II");

    let pos = Arc::new(AtomicU64::new(0));
    let sent = Arc::new(AtomicU64::new(0));
    let place = Arc::new(Mutex::new(Place {
        bpm: 120.0,
        first_beat: 0.0,
    }));
    let source = Pattern {
        sent: Arc::clone(&sent),
        pos: Arc::clone(&pos),
        place: Arc::clone(&place),
    };
    let deck = Dn2Deck::new(Box::new(source), None, f64::from(RATE), 512, 4096, 1);
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.app.outbox.push(Command::Deck(0, DeckCommand::TogglePlay));
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(0))));
    // The box sends what one block of the output takes, as a real one does.
    let mut blocks = 0u32;
    let mut frame = |h: &mut Harness| {
        blocks += 1;
        let sent_s = f64::from(blocks) * 512.0 / f64::from(RATE);
        sent.store((sent_s * BOX_RATE) as u64, Ordering::Relaxed);
        h.frame();
    };
    for _ in 0..SETTLE_FRAMES {
        frame(h);
    }
    // The pattern onto the clock's beat, then more than two loops of it.
    let sync = h.app.engine_state().sync;
    let played = pos.load(Ordering::Relaxed) as f64 / BOX_RATE * sync.clock_bpm / 60.0;
    *place.lock().unwrap() = Place {
        bpm: sync.clock_bpm,
        first_beat: sync.clock_beat - played,
    };
    for _ in 0..PLAY_FRAMES {
        frame(h);
    }
    for _ in 0..PLAY_FRAMES {
        let looped = h.app.decks[0]
            .live_view
            .as_deref()
            .and_then(LiveView::looped);
        if looped.is_some_and(|l| (l.playhead - PLAYHEAD).abs() < 0.01) {
            return;
        }
        frame(h);
    }
    panic!("the loop's playhead never came to {PLAYHEAD}");
}

#[test]
#[ignore = "writes the website's picture; set FADES_SECTION_SHOTS"]
fn the_overbridge_page_picture() {
    let out = std::path::PathBuf::from(
        fades_formats::env::var_os("FADES_SECTION_SHOTS").expect("FADES_SECTION_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&out).unwrap();
    let mut h = themed("overbridge-page");
    h.screen = egui::vec2(1500.0, 900.0);
    playing_box(&mut h);
    let whole = picture(&mut h);
    let deck = h.app.drawn_rows[0]
        .decks
        .iter()
        .find_map(|&(d, rect, _)| rect.filter(|_| d == 0))
        .expect("deck A drawn");
    cut(&whole, deck, PPP)
        .save(out.join("overbridge-deck.png"))
        .unwrap();
}
