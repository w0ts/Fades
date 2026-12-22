//! An Overbridge deck's recorded waveform in phase with a track deck's
//! (the User, 2026-12-22: "fix the phase for dn2!!!"): what the engine
//! mixes now is at the playhead on every deck, so a click the box plays on
//! a beat shows under the track's beat at that moment, on the strip, the
//! interleaved strip and the deck's own view, at any frame rate.

use std::time::{Duration, Instant};

use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::{Command, DeckCommand};

use super::{Harness, RATE};
use crate::deck_view::ZoomKind;
use crate::dn2::Runtime;
use crate::status::DeckType;

/// The box's own rate, and a click every half second of it (120 BPM).
const BOX_RATE: u64 = 48_000;
const BEAT: u64 = BOX_RATE / 2;

/// A DN2 whose main plays a short click on each beat, silent between.
struct Clicks {
    pos: u64,
}

impl FrameSource for Clicks {
    fn available(&self) -> u64 {
        10_000_000
    }
    fn position(&self) -> u64 {
        self.pos
    }
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let n = max.min(out.len() / CHANNELS);
        for frame in out[..n * CHANNELS].as_chunks_mut::<CHANNELS>().0 {
            let x = if self.pos % BEAT < 16 { 0.9 } else { 0.0 };
            frame.fill(0.0);
            frame[0] = x;
            frame[1] = x;
            self.pos += 1;
        }
        n
    }
    fn skip(&mut self, frames: u64) -> u64 {
        self.pos += frames;
        frames
    }
}

/// The audio blocks (320 frames) are late by none to two blocks, as a
/// frame finds them.
const BLOCK: usize = 320;
const LATE: [usize; 7] = [0, 2, 1, 0, 2, 0, 1];

/// Where the main out's clicks start (frames counted from `from`).
fn onsets(out: &[f32], from: u64, quiet: &mut u64, found: &mut Vec<u64>) {
    for (k, frame) in out.as_chunks::<2>().0.iter().enumerate() {
        if frame[0].abs() > 0.2 {
            if *quiet > 1_000 {
                found.push(from + k as u64);
            }
            *quiet = 0;
        } else {
            *quiet += 1;
        }
    }
}

/// The worst gap, over every frame and every click on screen, between a
/// click as deck B's recording draws it and the moment of deck A's track
/// that played with it as deck A draws it: in pixels across `width`, and in
/// milliseconds.
#[derive(Debug, Default)]
struct Worst {
    px: f32,
    ms: f64,
    seen: usize,
}

fn measure(hz: f64, kind: ZoomKind, tempo: f64) -> Worst {
    let mut h = Harness::new("dn2-phase");
    h.app.dn2 = Runtime::detached(true);
    let silence = vec![0i16; 2 * RATE as usize * 30];
    let path = super::write_wav(&h.dir, "beats", &silence);
    let id = h.app.browser.add_files(&[path])[0];
    h.app.load_from_library(0, id);
    h.until_engine("deck A loads", |s| s.decks[0].loaded);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    let deck = Dn2Deck::new(Box::new(Clicks { pos: 0 }), None, 44_100.0, 512, 4096, 1);
    h.app.outbox.push(Command::Dn2(1, Some(Box::new(deck))));
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::SetTempo(tempo)));
    h.app.outbox.push(Command::Deck(0, DeckCommand::TogglePlay));
    h.frame();
    h.until_engine("deck A plays", |s| s.decks[0].playing);
    h.app.feed_live_views();

    let width = 1500.0f32;
    let rect = eframe::egui::Rect::from_min_size(
        eframe::egui::Pos2::ZERO,
        eframe::egui::vec2(width, 100.0),
    );
    let start = Instant::now();
    let mut out = vec![0.0; 2 * BLOCK];
    // Frames mixed since the loop started, deck A's report after each
    // block, the clicks heard and where the recording stood.
    let mut mixed = 0u64;
    let mut reports: Vec<(u64, f64)> = Vec::new();
    let (mut quiet, mut clicks) = (0u64, Vec::new());
    let mut offset: Option<i64> = None;
    let mut worst = Worst::default();
    for frame in 0..(4.0 * hz) as usize {
        let t = frame as f64 / hz;
        let due = (t * f64::from(RATE) / BLOCK as f64) as usize;
        while (mixed as usize / BLOCK) + LATE[frame % LATE.len()] < due {
            h.renderer.render(&mut out, 2, None);
            onsets(&out, mixed, &mut quiet, &mut clicks);
            mixed += BLOCK as u64;
            reports.push((mixed, h.app.engine_state().decks[0].position_s));
        }
        // As the app does each frame: the report, the playheads at the
        // frame's instant, then the box's sound read.
        let state = h.app.engine_state();
        let now = start + Duration::from_secs_f64(t);
        let master = state
            .sync
            .master
            .and_then(|m| state.decks.get(m))
            .map(|d| d.tempo);
        for d in 0..2 {
            h.app.decks[d].follow_playhead(&state.decks[d], now);
            h.app.decks[d].follow_master(&state.decks[d], master, now);
        }
        h.app.feed_live_views();
        let recording = h.app.decks[1]
            .live_view
            .as_deref()
            .and_then(crate::live_input::LiveView::recording)
            .expect("the box's sound recorded");
        // The recording holds every frame mixed since it started.
        let received = (recording.received_s() * f64::from(RATE)).round() as i64;
        let gap = mixed as i64 - received;
        assert_eq!(*offset.get_or_insert(gap), gap, "a frame lost");
        if t < 1.5 {
            continue;
        }
        let (a, b) = (&h.app.decks[0], &h.app.decks[1]);
        let window_a = a.zoom_window(&a.scrolled(&state.decks[0]), kind);
        let window_b = b.zoom_window(&b.scrolled(&state.decks[1]), kind);
        let real_span = window_b.1 - window_b.0;
        let (first_mixed, first_at) = reports[0];
        for &click in &clicks {
            // Where deck A's track was when the click was mixed, and where
            // in the recording the click is.
            let track_s = first_at + (click as f64 - first_mixed as f64) * tempo / f64::from(RATE);
            let recorded_s = (click as i64 - gap) as f64 / f64::from(RATE);
            if !(window_b.0..window_b.1).contains(&recorded_s) {
                continue;
            }
            let share_a = (track_s - window_a.0) / (window_a.1 - window_a.0);
            let share_b = (recorded_s - window_b.0) / real_span;
            let px = (crate::waveform::x_of(rect, window_a, track_s)
                - crate::waveform::x_of(rect, window_b, recorded_s))
            .abs();
            let ms = ((share_a - share_b) * real_span * 1000.0).abs();
            worst.px = worst.px.max(px);
            worst.ms = worst.ms.max(ms);
            worst.seen += 1;
        }
    }
    // Deck A plays evenly: its reports are its track at its tempo.
    for &(at, position) in &reports[1..] {
        let (m0, p0) = reports[0];
        let want = p0 + (at - m0) as f64 * tempo / f64::from(RATE);
        assert!((position - want).abs() < 1e-6, "{at}: {position} vs {want}");
    }
    worst
}

#[test]
fn the_box_s_clicks_draw_on_the_track_s_beats_at_60_and_100_hz() {
    for kind in [ZoomKind::Strip, ZoomKind::Deck] {
        for hz in [60.0, 100.0] {
            let worst = measure(hz, kind, 1.0);
            eprintln!(
                "{kind:?} at {hz} Hz: worst {:.3} px, {:.3} ms over {} clicks drawn",
                worst.px, worst.ms, worst.seen
            );
            assert!(worst.seen > 20, "clicks on screen: {worst:?}");
            assert!(
                worst.px <= 1.0 && worst.ms <= 2.0,
                "{kind:?} at {hz} Hz: {worst:?}"
            );
        }
    }
}
