//! Two fingers on a big waveform, through the whole app as the windowing
//! layer sends them: spread they zoom, slid sideways they bend the playing
//! deck's speed, and the first finger neither holds nor searches the track.

use eframe::egui::{self, Event, Pos2, TouchPhase, pos2, vec2};
use fades_control::{Action, Trigger};

use super::layout::themed;
use super::{Harness, RATE, write_wav};
use crate::deck_view::{BigView, DeckSize, WaveAbove};

/// A frame with `events`, through the app's input hook as eframe runs it.
fn frame(h: &mut Harness, events: Vec<Event>) {
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    eframe::App::raw_input_hook(&mut *h.app, &h.ctx, &mut input);
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

/// What the windowing layer sends for a finger: the first one is the
/// pointer too.
fn finger(id: u64, phase: TouchPhase, pos: Pos2) -> Vec<Event> {
    let mut events = vec![Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(id),
        phase,
        pos,
        force: None,
    }];
    if id == 1 {
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        match phase {
            TouchPhase::Start => events.extend([Event::PointerMoved(pos), button(true)]),
            TouchPhase::Move => events.push(Event::PointerMoved(pos)),
            _ => events.extend([button(false), Event::PointerGone]),
        }
    }
    events
}

fn both(phase: TouchPhase, at: [Pos2; 2]) -> Vec<Event> {
    [finger(1, phase, at[0]), finger(2, phase, at[1])].concat()
}

/// Deck A playing, its big view `view` at `wave`, and the view's middle.
fn playing(name: &str, wave: WaveAbove, view: BigView) -> (Harness, Pos2) {
    let mut h = themed(name);
    // Longer than the fingers move: the track's end would stop the deck.
    let silence = vec![0i16; 2 * 10 * RATE as usize];
    let wav = write_wav(&h.dir, "a", &silence);
    let id = h.app.browser.add_files(&[wav])[0];
    h.app.load_from_library(0, id);
    h.until("A loaded", |app| {
        app.decks[0].track_id().is_some() && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has A", |s| s.decks[0].loaded);
    let a = &mut h.app.decks[0];
    let parts = a.parts().with_big_view(view).with_position(wave);
    a.set_layout(DeckSize::Full, parts);
    let state = h.app.engine_state();
    h.app
        .execute(Action::PlayPause { deck: 0 }, Trigger::Press, &state);
    h.app.flush();
    h.until_engine("A plays", |s| s.decks[0].playing);
    frame(&mut h, Vec::new());
    frame(&mut h, Vec::new());
    let a = &h.app.decks[0];
    let area = match wave {
        WaveAbove::Off => a.wave_drawn,
        _ => a.strip_rect(),
    };
    let middle = area.expect("a big view").center();
    (h, middle)
}

/// How far deck A moved beyond its play over `frames`, in seconds.
fn gained(h: &mut Harness, frames: Vec<Vec<Event>>) -> f64 {
    let before = h.app.engine_state().decks[0].position_s;
    let played = frames.len() as f64 * 512.0 / f64::from(RATE);
    for events in frames {
        frame(h, events);
        // The fingers' real time: the nudge's speed is held by it.
        std::thread::sleep(std::time::Duration::from_millis(12));
        assert!(!h.app.engine_state().decks[0].scratching, "not held");
    }
    h.app.engine_state().decks[0].position_s - before - played
}

#[test]
fn two_fingers_zoom_every_big_waveform_without_moving_the_track() {
    for (wave, view) in [
        (WaveAbove::Off, BigView::Waveform),
        (WaveAbove::Off, BigView::StemLanes),
        (WaveAbove::Big, BigView::Waveform),
    ] {
        let (mut h, at) = playing("two-fingers-zoom", wave, view);
        let zoom = |h: &Harness| match wave {
            WaveAbove::Off => h.app.settings.wave_zoom_s,
            _ => h.app.settings.strip_zoom_s,
        };
        let pair = |by: f32| [at - vec2(by, 0.0), at + vec2(by, 0.0)];
        let before = zoom(&h);
        // The first finger lands and moves as if to scrub, then the second.
        let mut frames = vec![
            finger(1, TouchPhase::Start, pair(40.0)[0]),
            finger(2, TouchPhase::Start, pair(40.0)[1]),
        ];
        frames.extend((1..12u8).map(|i| both(TouchPhase::Move, pair(40.0 + 4.0 * f32::from(i)))));
        frames.push(both(TouchPhase::End, pair(84.0)));
        frames.extend([Vec::new(), Vec::new()]);
        let gained = gained(&mut h, frames);
        let closer = zoom(&h);
        assert!(closer < before * 0.75, "{wave:?}, {view:?}: {closer}");
        assert!(gained.abs() < 0.02, "{wave:?}, {view:?}: moved {gained} s");
        assert!(h.app.engine_state().decks[0].playing);
    }
}

#[test]
fn two_fingers_slid_sideways_bend_the_playing_deck() {
    let (mut h, at) = playing("two-fingers-slide", WaveAbove::Off, BigView::Waveform);
    let zoom = h.app.settings.wave_zoom_s;
    let pair = |x: f32| [at + vec2(x - 40.0, 0.0), at + vec2(x + 40.0, 0.0)];
    let slide = |h: &mut Harness, way: f32| {
        let mut frames = vec![both(TouchPhase::Start, pair(0.0))];
        frames.extend((1..30u8).map(|i| both(TouchPhase::Move, pair(way * 3.0 * f32::from(i)))));
        frames.push(both(TouchPhase::End, pair(way * 87.0)));
        frames.extend(vec![Vec::new(); 12]);
        gained(h, frames)
    };
    let ahead = slide(&mut h, 1.0);
    assert!((0.01..0.05).contains(&ahead), "right, faster: {ahead} s");
    let behind = slide(&mut h, -1.0);
    assert!((-0.05..-0.01).contains(&behind), "left, slower: {behind} s");
    assert_eq!(h.app.settings.wave_zoom_s, zoom, "a slide never zooms");
}

#[test]
fn one_finger_still_holds_the_track() {
    let (mut h, at) = playing("two-fingers-one", WaveAbove::Off, BigView::Waveform);
    frame(&mut h, finger(1, TouchPhase::Start, at));
    for i in 1..6u8 {
        let to = pos2(at.x + 8.0 * f32::from(i), at.y);
        frame(&mut h, finger(1, TouchPhase::Move, to));
    }
    assert!(h.app.engine_state().decks[0].scratching, "held");
    // The second one takes it over: the track plays on.
    frame(&mut h, finger(2, TouchPhase::Start, at + vec2(120.0, 0.0)));
    h.until_engine("let go", |s| !s.decks[0].scratching && s.decks[0].playing);
}
