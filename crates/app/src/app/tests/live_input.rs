//! A live input deck shows its input in place of a track deck's controls:
//! the input picker, the gain knob, the level meters before and after the
//! gain, the stereo spread, the spectrum and the scope; the knob reaches
//! the engine's gain; STEREO, SPEC and SCOPE show and hide the spread and
//! the analysers.

use eframe::egui;
use fades_control::{Action, MappingSet};
use fades_engine::input::InputFeed;

use super::Harness;
use super::layout::themed;
use crate::live_input::{Drawn, Show};

/// Frames the harness renders per frame (`Harness::frame`).
const FRAMES: usize = 512;

/// Deck A live on input 1/2 of a two-channel input that plays a tone.
fn live_a(name: &str) -> (Harness, rtrb::Producer<f32>) {
    let mut h = themed(name);
    let (producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 2 * 16);
    h.renderer
        .set_input(Some(InputFeed::new(consumer, 2, 4096)));
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    let state = h.app.engine_state();
    h.app.set_live(0, true, &state);
    (h, producer)
}

/// One frame with a block of the tone (amplitude 0.25) at the input.
fn frame(h: &mut Harness, input: &mut rtrb::Producer<f32>, at: &mut usize) {
    for _ in 0..FRAMES {
        let x = (*at as f32 * 2.0 * std::f32::consts::PI * 440.0 / 44_100.0).sin() * 0.25;
        *at += 1;
        let _ = input.push(x);
        let _ = input.push(x);
    }
    h.frame();
}

fn drawn(h: &Harness) -> Drawn {
    h.app.decks[0]
        .live_view
        .as_ref()
        .and_then(|v| v.drawn)
        .expect("deck A draws its live input")
}

fn peak(h: &Harness) -> f32 {
    let view = h.app.decks[0].live_view.as_ref().expect("a live view");
    view.shown().peak[0]
}

#[test]
fn a_live_input_deck_shows_its_meters_knob_spectrum_and_scope() {
    let (mut h, mut input) = live_a("live-view");
    let mut at = 0;
    for _ in 0..12 {
        frame(&mut h, &mut input, &mut at);
    }
    let parts = drawn(&h);
    let wave = h.app.decks[0].bands.clone();
    assert!(
        parts.knob.width() > 20.0 && parts.meter.height() > 30.0,
        "{parts:?}"
    );
    let spectrum = parts.spectrum.expect("the spectrum shows");
    let scope = parts.scope.expect("the scope shows beside it");
    assert!(
        spectrum.width() > 100.0 && scope.width() > 50.0,
        "{parts:?}"
    );
    assert!(
        wave.iter()
            .any(|band| band.contains_rect(spectrum.shrink(0.5))),
        "in the deck, where its waveform would be"
    );
    assert!(
        (peak(&h) - 0.25).abs() < 0.02,
        "the meter reads the input: {}",
        peak(&h)
    );
    let view = h.app.decks[0].live_view.as_ref().unwrap();
    let band = (0..crate::live_input::analyser::BANDS)
        .max_by(|&a, &b| view.spectrum().bars[a].total_cmp(&view.spectrum().bars[b]))
        .unwrap();
    let low = crate::live_input::analyser::band_edge_hz(band);
    let high = crate::live_input::analyser::band_edge_hz(band + 1);
    assert!(low < 470.0 && high > 410.0, "440 Hz in {low}–{high} Hz");

    // The switches: the scope off leaves the spectrum the whole width,
    // and the choice is kept in the settings.
    let switch = egui::pos2(scope.right() - 6.0, scope.top() + 8.0);
    click(&mut h, switch);
    frame(&mut h, &mut input, &mut at);
    assert_eq!(h.app.settings.live_input.decks[0].show, Show::Spectrum);
    assert!(drawn(&h).scope.is_none());
}

#[test]
fn the_stereo_switch_hides_the_spread_and_gives_its_room_to_the_analysers() {
    let (mut h, mut input) = live_a("live-stereo-switch");
    let mut at = 0;
    for _ in 0..4 {
        frame(&mut h, &mut input, &mut at);
    }
    let before = drawn(&h);
    let [stereo, spec, scope] = before.switches.expect("the three switches");
    assert!(
        stereo.right() <= spec.left() && spec.right() <= scope.left(),
        "STEREO, SPEC, SCOPE left to right: {before:?}"
    );
    let spread = before.spread.expect("the spread shows at first");
    let spectrum = before.spectrum.expect("with the spectrum");

    click(&mut h, stereo.center());
    frame(&mut h, &mut input, &mut at);
    assert!(!h.app.settings.live_input.decks[0].stereo, "kept off");
    let after = drawn(&h);
    assert_eq!(after.spread, None, "no spread");
    let wider = after.spectrum.expect("the spectrum stays");
    assert!(
        (wider.left() - spread.left()).abs() < 0.5 && wider.width() > spectrum.width(),
        "the analysers take the spread's place: {wider:?} after {spectrum:?}"
    );
    assert_eq!(
        h.app.settings.live_input.decks[0].show,
        Show::Both,
        "spectrum and scope untouched"
    );

    let [stereo, ..] = after.switches.expect("the switches stay");
    click(&mut h, stereo.center());
    frame(&mut h, &mut input, &mut at);
    assert!(h.app.settings.live_input.decks[0].stereo);
    assert_eq!(drawn(&h).spread, Some(spread), "back as it was");
}

#[test]
fn the_stereo_switch_is_saved_and_an_older_file_shows_the_spread() {
    let mut settings = crate::prefs::Settings::default();
    settings.live_input.decks[1].stereo = false;
    let saved = settings.to_json().expect("the settings save");
    let (back, rejected) = crate::prefs::Settings::from_json(&saved);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert!(back.live_input.decks[0].stereo && !back.live_input.decks[1].stereo);

    let older = r#"{"live_input":{"decks":[{"trim_db":2.0,"show":"Scope"},{},{},{}]}}"#;
    let (read, rejected) = crate::prefs::Settings::from_json(older);
    assert!(rejected.is_empty(), "{rejected:?}");
    let deck = read.live_input.decks[0];
    assert!(deck.stereo, "no switch saved: the spread shows");
    assert_eq!((deck.trim_db, deck.show), (2.0, Show::Scope));
}

#[test]
fn turning_the_gain_knob_reaches_the_engine_and_the_settings() {
    let (mut h, mut input) = live_a("live-trim");
    let mut at = 0;
    for _ in 0..8 {
        frame(&mut h, &mut input, &mut at);
    }
    assert!((peak(&h) - 0.25).abs() < 0.02, "{}", peak(&h));
    let knob = drawn(&h).knob.center();
    drag_up(&mut h, knob, 60.0);
    let trim = h.app.settings.live_input.decks[0].trim_db;
    assert!(trim > 3.0, "the knob turned up: {trim} dB");
    for _ in 0..8 {
        frame(&mut h, &mut input, &mut at);
    }
    let expected = 0.25 * crate::live_input::analyser::gain_of_db(trim);
    let louder = peak(&h);
    assert!(
        (louder - expected).abs() < 0.03,
        "the engine trims the input: {louder}, {expected} expected"
    );
}

/// The controls on screen learn mode names, with the keyboard's mappings.
fn learned(h: &mut Harness) -> Vec<Action> {
    h.app.controls = Some(crate::controls::Controls::detached_with(MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    }));
    h.frame();
    h.app
        .controls
        .as_mut()
        .expect("the app's controls")
        .set_learning(true);
    h.frame();
    h.frame();
    h.app.learn_view.targets.iter().map(|t| t.action).collect()
}

/// A track deck's own controls on deck `d`: transport, loops, pads, sync,
/// tempo, and its strip's key.
fn track_controls(actions: &[Action], d: usize) -> Vec<Action> {
    actions
        .iter()
        .copied()
        .filter(|a| match *a {
            Action::PlayPause { deck }
            | Action::Cue { deck }
            | Action::Cup { deck }
            | Action::Reverse { deck }
            | Action::LoopIn { deck }
            | Action::LoopOut { deck }
            | Action::LoopActive { deck }
            | Action::LoopSize { deck, .. }
            | Action::Hotcue { deck, .. }
            | Action::Sync { deck }
            | Action::Master { deck }
            | Action::Tempo { deck }
            | Action::KeyAdjust { deck } => deck == d,
            _ => false,
        })
        .collect()
}

#[test]
fn a_live_input_deck_shows_its_panel_and_no_track_deck_controls() {
    let (mut h, mut input) = live_a("live-panel");
    let mut at = 0;
    for _ in 0..8 {
        frame(&mut h, &mut input, &mut at);
    }
    let actions = learned(&mut h);
    assert_eq!(
        track_controls(&actions, 0),
        vec![],
        "nothing of a track deck on the live deck or its strip"
    );
    let b = track_controls(&actions, 1);
    for wanted in [
        Action::PlayPause { deck: 1 },
        Action::Cue { deck: 1 },
        Action::Hotcue { deck: 1, slot: 0 },
        Action::Sync { deck: 1 },
        Action::KeyAdjust { deck: 1 },
    ] {
        assert!(b.contains(&wanted), "a track deck keeps {wanted:?}");
    }
    let parts = drawn(&h);
    let card = h.app.decks[0].card_rect().expect("deck A drew");
    let spread = parts.spread.expect("the stereo spread shows");
    for (name, rect) in [
        ("input picker", parts.picker),
        ("gain knob", parts.knob),
        ("raw meter", parts.raw),
        ("after-gain meter", parts.meter),
        ("stereo spread", spread),
    ] {
        assert!(card.contains_rect(rect), "{name} {rect:?} in {card:?}");
    }
    let mixer = h.app.drawn_rows[0].mixer.expect("the mixer drew").card;
    assert!(
        !mixer.intersects(parts.picker),
        "the input picker is in the deck, not in the mixer"
    );
    assert!(
        spread.height() > 100.0,
        "the panel uses the deck: {spread:?}"
    );
    assert!(
        parts.raw.right() <= parts.meter.left() && parts.meter.height() > 100.0,
        "two meters side by side: {parts:?}"
    );
}

#[test]
fn a_mono_input_stands_up_as_a_line_in_the_stereo_spread() {
    let (mut h, mut input) = live_a("live-spread");
    let mut at = 0;
    for _ in 0..4 {
        frame(&mut h, &mut input, &mut at);
    }
    let view = h.app.decks[0].live_view.as_ref().expect("a live view");
    let frames = view.spread_frames();
    assert!(!frames.is_empty(), "the spread gets the input");
    assert!(
        frames
            .iter()
            .map(|&f| crate::live_input::spread::point(f))
            .all(|[side, _]| side.abs() < 1e-6),
        "the same tone on both sides: no side"
    );
    assert!(
        frames.iter().any(|&[l, _]| l.abs() > 0.2),
        "the tone after the gain"
    );
}

fn pointer(h: &mut Harness, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click(h: &mut Harness, pos: egui::Pos2) {
    pointer(h, vec![egui::Event::PointerMoved(pos)]);
    pointer(h, vec![button(pos, true)]);
    pointer(h, vec![button(pos, false)]);
}

fn drag_up(h: &mut Harness, from: egui::Pos2, by: f32) {
    pointer(h, vec![egui::Event::PointerMoved(from)]);
    pointer(h, vec![button(from, true)]);
    for step in 1..=10 {
        let at = from - egui::vec2(0.0, by * step as f32 / 10.0);
        pointer(h, vec![egui::Event::PointerMoved(at)]);
    }
    let to = from - egui::vec2(0.0, by);
    pointer(h, vec![button(to, false)]);
    // The view's change reaches the settings the frame after.
    pointer(h, vec![]);
}

#[test]
fn a_live_c_shows_its_input_in_the_place_it_leaves() {
    let mut h = themed("live-folded");
    h.app.settings.deck_count = 4;
    let state = h.app.engine_state();
    h.app.set_live(2, true, &state);
    h.frame();
    h.frame();
    let place = h.app.drawn_rows[1]
        .folded
        .iter()
        .find(|&&(d, _)| d == 2)
        .map(|&(_, rect)| rect)
        .expect("C leaves a place");
    let parts = h.app.decks[2]
        .live_view
        .as_ref()
        .and_then(|v| v.drawn)
        .expect("C draws its live input there");
    let spectrum = parts.spectrum.expect("with its spectrum");
    assert!(place.contains_rect(spectrum) && place.contains_rect(parts.knob));
    assert!(spectrum.height() > 100.0, "{spectrum:?} in {place:?}");
}

#[test]
fn a_live_input_records_what_comes_in_into_the_deck_s_strip_above_the_decks() {
    // As an Overbridge deck's box (the User, 2026-12-21): the same history.
    let (mut h, mut input) = live_a("live-strip");
    super::layout::set_row_at(&mut h, 0, crate::deck_view::BigWave::Above);
    let parts = h.app.decks[0].parts();
    h.app.decks[0].set_layout(crate::deck_view::DeckSize::Full, parts);
    let mut at = 0;
    for _ in 0..40 {
        frame(&mut h, &mut input, &mut at);
    }
    assert!(h.app.decks[0].live, "still a live input");
    assert!(
        h.app.decks[0].parallel_strip().is_some(),
        "the live input has its strip as a track deck has"
    );
    assert!(h.app.decks[0].strip_rect().is_some(), "drawn");
    let view = h.app.decks[0].live_view.as_ref().expect("a live view");
    let recording = view.recording().expect("recorded");
    assert!(recording.end_s() > 0.2, "{}", recording.end_s());
    let end = recording.end_s();
    assert!(
        recording.peaks().amplitude(end - 0.2, end) > 0.1,
        "the tone is in it"
    );
}
