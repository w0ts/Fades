//! Scrubbing a deck with ready stems with the mouse, on its waveform strip
//! above the decks, through the engine (its channels on the workers): held
//! still the deck is silent, and let go it plays on at its tempo and pitch.

use eframe::egui::{self, Pos2, Rect};
use fades_control::{Action, Trigger};

use super::layout::{set_row_at, themed};
use super::{Harness, RATE, write_wav};

/// Frames of one audio callback, and callbacks per UI frame (about 60 Hz).
const CALLBACK: usize = 256;
const CALLBACKS: usize = 3;
const TEMPO: f64 = 1.04;
/// The stems' tones; the third is heard at `TEMPO` times its frequency
/// without keylock.
const TONES: [f32; 4] = [220.0, 330.0, 440.0, 550.0];

/// The Performance page's keylock choice for the fine or the light engine.
fn keylock_choice(fine: bool) -> fades_capability::Choice<fades_capability::KeylockQuality> {
    use fades_capability::{Choice, KeylockQuality};
    Choice::Manual(if fine {
        KeylockQuality::Fine
    } else {
        KeylockQuality::Light
    })
}

fn tone(hz: f32, seconds: usize) -> Vec<f32> {
    (0..RATE as usize * seconds)
        .flat_map(|i| {
            let v = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * 0.25;
            [v, v]
        })
        .collect()
}

/// Deck A with a ten-second track of tones whose four stems are separated,
/// loaded as stems, playing at `TEMPO` with its waveform on a strip above
/// the decks; deck B loaded, so that the channels render on the workers.
fn playing_stems(h: &mut Harness) {
    load_stems(h, None);
    let other = h.tracks(&["other"])[0];
    h.app.load_from_library(1, other);
    h.until_engine("deck B loads", |s| s.decks[1].loaded);
    set_row_at(h, 0, crate::deck_view::WaveAbove::Big);
    let deck = &mut h.app.decks[0];
    deck.set_parts(
        deck.parts()
            .with_big_view(crate::deck_view::BigView::Waveform),
    );
    h.until("a strip above", |app| app.decks[0].strip_rect().is_some());
    play(h, 0);
    set_tempo(h);
}

/// Starts deck `d` playing.
fn play(h: &mut Harness, d: usize) {
    let state = h.app.engine_state();
    h.app
        .execute(Action::PlayPause { deck: d }, Trigger::Press, &state);
    h.app.flush();
    h.until_engine("the deck plays", |s| s.decks[d].playing);
    h.frame();
}

/// Deck A's fader at +4 % on the default ±8 % range: after a start, which
/// goes back to the track's own tempo.
fn set_tempo(h: &mut Harness) {
    let mut out = Vec::new();
    h.app.decks[0].apply_tempo(Trigger::Set(0.75), false, &mut out);
    h.app.outbox.extend(out);
    h.app.flush();
    h.until_engine("deck A plays at its tempo", |s| {
        (s.decks[0].tempo - TEMPO).abs() < 1e-6
    });
}

/// Deck A loaded as stems with the tones' separated stems, and `grid` as
/// its beat grid.
fn load_stems(h: &mut Harness, grid: Option<&fades_formats::tempo::TempoMap>) {
    h.frame();
    let stems = TONES.map(|hz| tone(hz, 10));
    let mix: Vec<i16> = (0..stems[0].len())
        .map(|i| (stems.iter().map(|s| s[i]).sum::<f32>() * 0.25 * 32_767.0) as i16)
        .collect();
    let wav = write_wav(&h.dir, "tones", &mix);
    let id = h.app.browser.add_files(std::slice::from_ref(&wav))[0];
    let hash = fades_library::storage::track_hash(None, &wav).unwrap();
    let library = h.app.browser.library().unwrap();
    library.set_stem_hash(id, Some(hash)).unwrap();
    h.app.browser.refresh_track(id);
    let place = fades_library::storage::own_stem_file(&h.dir.join("Stems"), hash);
    let file = fades_encode::encode(
        RATE,
        std::array::from_fn(|s| stems[s].as_slice()),
        &fades_separate::separation(),
        &mut |_| {},
    )
    .unwrap();
    std::fs::create_dir_all(place.parent().unwrap()).unwrap();
    std::fs::write(&place, file.to_bytes().unwrap()).unwrap();
    if let Some(map) = grid {
        let library = h.app.browser.library().unwrap();
        assert!(library.save_grid_map(id, map).unwrap());
        h.app.browser.refresh_track(id);
    }
    h.frame();
    assert_eq!(h.app.browser.generated_stems(id), Some(place));
    h.app
        .load_from_library_as(0, id, crate::stems::LoadAs::Stems);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    h.until_engine("deck A has its stems", |s| {
        s.decks[0].stems && s.decks[0].loaded && (grid.is_none() || s.decks[0].grid.is_some())
    });
}

/// One UI frame with `events`, after `CALLBACKS` audio callbacks: their
/// master output (left).
fn frame(h: &mut Harness, events: Vec<egui::Event>) -> Vec<f32> {
    let mut heard = Vec::new();
    let mut out = vec![0.0; 2 * CALLBACK];
    for _ in 0..CALLBACKS {
        h.renderer.render(&mut out, 2, None);
        heard.extend(out.chunks(2).map(|f| f[0]));
    }
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    heard
}

fn frames(h: &mut Harness, n: usize) -> Vec<f32> {
    (0..n).flat_map(|_| frame(h, Vec::new())).collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// The level of `hz` in `x` (Goertzel).
fn level_at(x: &[f32], hz: f64) -> f64 {
    let w = std::f64::consts::TAU * hz / f64::from(RATE);
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &v in x {
        let s0 = f64::from(v) + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2).sqrt() / x.len() as f64
}

fn button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

struct Heard {
    before: Vec<f32>,
    /// Held still, after 300 ms.
    held: Vec<f32>,
    /// From half a second after the let go.
    after: Vec<f32>,
    /// Track seconds a second, from half a second after the let go.
    speed: f64,
}

/// Plays, then drags half a second back and forth in small moves, holds
/// still for a second and lets go.
fn scrub(h: &mut Harness) -> Heard {
    let at = h.app.decks[0].strip_rect().expect("a strip above").center();
    scrub_at(h, at)
}

/// [`scrub`], grabbing the deck at `at`.
fn scrub_at(h: &mut Harness, mut at: Pos2) -> Heard {
    let before = frames(h, 30);
    frame(h, vec![egui::Event::PointerMoved(at)]);
    frame(h, vec![button(at, true)]);
    for i in 0..30 {
        at.x += if (i / 5) % 2 == 0 { 3.0 } else { -2.0 };
        frame(h, vec![egui::Event::PointerMoved(at)]);
    }
    assert!(
        h.app.engine_state().decks[0].scratching,
        "the drag scratches"
    );
    let held = frames(h, 60).split_off(RATE as usize * 3 / 10);
    frame(h, vec![button(at, false)]);
    frames(h, 30);
    let from = h.app.engine_state().decks[0].position_s;
    let after = frames(h, 30);
    let to = h.app.engine_state().decks[0].position_s;
    assert!(!h.app.engine_state().decks[0].scratching, "let go");
    let seconds = after.len() as f64 / f64::from(RATE);
    Heard {
        before,
        held,
        after,
        speed: (to - from) / seconds,
    }
}

#[test]
fn a_mouse_scrub_on_a_stem_deck_is_silent_held_still_and_plays_on_at_its_tempo() {
    for (keylock, fine) in [(false, false), (true, false), (true, true)] {
        let case = format!("keylock {keylock}, Fine {fine}");
        let mut h = themed(&format!("scrub-{keylock}-{fine}"));
        h.app.settings.limits.keylock = keylock_choice(fine);
        h.app.send_deck_settings();
        playing_stems(&mut h);
        if !keylock {
            let state = h.app.engine_state();
            h.app
                .execute(Action::Keylock { deck: 0 }, Trigger::Press, &state);
            h.app.flush();
            h.until_engine("keylock off", |s| !s.decks[0].keylock);
        }
        let heard = scrub(&mut h);
        let (before, held, after) = (rms(&heard.before), rms(&heard.held), rms(&heard.after));
        // The stems at their own level, no gain from their loudness on top.
        assert!(before > 0.1, "{case}: plays ({before})");
        assert!(held < 1e-4, "{case}: silent held still ({held})");
        assert!(after > 0.9 * before, "{case}: plays on ({after})");
        assert!(
            (heard.speed - TEMPO).abs() < 1e-3,
            "{case}: {}",
            heard.speed
        );
        let state = h.app.engine_state().decks[0];
        assert!(
            (state.tempo - TEMPO).abs() < 1e-6,
            "{case}: {}",
            state.tempo
        );
        let fader = h.app.decks[0].tempo_fader_position();
        assert!((fader - 0.5).abs() < 1e-4, "{case}: fader at {fader}");
        // The third stem's tone: at its own pitch with keylock, else at
        // the tempo's.
        let own = f64::from(TONES[2]);
        let heard_hz = if keylock { own } else { own * TEMPO };
        let other_hz = if keylock { own * TEMPO } else { own };
        let (right, wrong) = (
            level_at(&heard.after, heard_hz),
            level_at(&heard.after, other_hz),
        );
        assert!(
            right > 5.0 * wrong,
            "{case}: pitch ({right} against {wrong})"
        );
    }
}

// Dragging on a deck's overview (the mini waveform) while it plays in sync:
// held still, the deck plays on from where it was put; a synced deck keeps
// the multiple of the clock's tempo it played to.

/// Who leads when A's overview is dragged; both play.
#[derive(Clone, Copy)]
enum Leading {
    /// A leads, B follows.
    AMaster,
    /// B leads, A follows.
    BMaster,
}

/// Deck A after a UI frame of the drag.
#[derive(Clone, Copy)]
struct Seen {
    seeks: u64,
    tempo: f64,
    position_s: f64,
    other_tempo: f64,
}

fn seen(h: &mut Harness) -> Seen {
    let state = h.app.engine_state();
    Seen {
        seeks: state.decks[0].seeks,
        tempo: state.decks[0].tempo,
        position_s: state.decks[0].position_s,
        other_tempo: state.decks[1].tempo,
    }
}

/// A 120 BPM grid for four seconds, then 128.57 BPM (12 beats in 5.6 s).
fn variable_map() -> fades_formats::tempo::TempoMap {
    use fades_formats::tempo::{Anchor, TempoMap};
    let pin = |time_s, beat| Anchor { time_s, beat };
    TempoMap::new(vec![pin(0.0, 0), pin(4.0, 8), pin(9.6, 20)], 120.0).unwrap()
}

/// Deck B: thirty silent seconds with a `bpm` grid.
fn load_other(h: &mut Harness, bpm: f64) {
    let wav = write_wav(&h.dir, "other", &vec![0; 2 * RATE as usize * 30]);
    let id = h.app.browser.add_files(std::slice::from_ref(&wav))[0];
    let library = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(bpm),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    library.save_analysis(id, &grid).unwrap();
    h.app.browser.refresh_track(id);
    h.app.load_from_library(1, id);
    h.until_engine("deck B loads with its grid", |s| {
        s.decks[1].loaded && s.decks[1].grid.is_some()
    });
}

/// Deck A (stems, `grid`) and B (`other_bpm`) loaded, synced (as every
/// deck starts) and playing, led as `leading` says; A's keylock off
/// (`None`), Light or Fine (`Some(fine)`).
fn synced_decks(
    h: &mut Harness,
    grid: &fades_formats::tempo::TempoMap,
    other_bpm: f64,
    leading: Leading,
    keylock: Option<bool>,
) {
    h.app.settings.limits.keylock = keylock_choice(keylock == Some(true));
    h.app.send_deck_settings();
    load_stems(h, Some(grid));
    load_other(h, other_bpm);
    if keylock.is_none() {
        h.press(Action::Keylock { deck: 0 });
        h.until_engine("keylock off", |s| !s.decks[0].keylock);
    }
    match leading {
        Leading::AMaster => {
            play(h, 0);
            set_tempo(h);
            play(h, 1);
        }
        Leading::BMaster => {
            play(h, 1);
            frames(h, 10);
            play(h, 0);
        }
    }
    frames(h, 30);
}

/// Deck A's overview strip as last drawn: the band above its transport
/// row, less the back-to-start button and the key control.
fn overview_strip(h: &Harness) -> Rect {
    let deck = &h.app.decks[0];
    let transport = deck.rows_drawn.0.expect("a transport row");
    let at = deck
        .bands
        .iter()
        .position(|b| *b == transport)
        .expect("the transport's band");
    let band = deck.bands[at - 1];
    Rect::from_min_max(
        Pos2::new(band.left() + 30.0, band.top()),
        Pos2::new(band.right() - 76.0, band.bottom()),
    )
}

struct Dragged {
    moving: Vec<Seen>,
    held: Vec<Seen>,
    /// Deck A's level held still, after 300 ms.
    held_rms: f32,
}

/// Presses on A's overview at `from` (0 … 1), drags in small moves, holds
/// still a second, lets go.
fn drag_overview(h: &mut Harness, from: f32) -> Dragged {
    let strip = overview_strip(h);
    let mut at = Pos2::new(strip.left() + from * strip.width(), strip.center().y);
    frame(h, vec![egui::Event::PointerMoved(at)]);
    frame(h, vec![button(at, true)]);
    let mut moving = vec![seen(h)];
    for i in 0..30 {
        at.x += if (i / 5) % 2 == 0 { 3.0 } else { -2.0 };
        frame(h, vec![egui::Event::PointerMoved(at)]);
        moving.push(seen(h));
    }
    let (mut heard, mut held) = (Vec::new(), Vec::new());
    for _ in 0..60 {
        heard.extend(frame(h, Vec::new()));
        held.push(seen(h));
    }
    frame(h, vec![button(at, false)]);
    Dragged {
        moving,
        held,
        held_rms: rms(&heard.split_off(RATE as usize * 3 / 10)),
    }
}

/// Deck A's playhead held still on its overview: the seeks the engine
/// took, how far it went and its largest step from frame to frame.
fn held_still(d: &Dragged) -> (u64, f64, f64) {
    let seeks = d.held.last().unwrap().seeks - d.held.first().unwrap().seeks;
    let went = d.held.last().unwrap().position_s - d.held.first().unwrap().position_s;
    let step = d
        .held
        .windows(2)
        .map(|w| (w[1].position_s - w[0].position_s).abs())
        .fold(0.0, f64::max);
    (seeks, went, step)
}

#[test]
fn a_drag_held_still_on_the_overview_plays_on_from_there() {
    let grid = fades_formats::tempo::TempoMap::constant(120.0, 0.0).unwrap();
    for (k, keylock) in [None, Some(false), Some(true)].into_iter().enumerate() {
        let case = format!("keylock {keylock:?}");
        let mut h = themed(&format!("overview-held-{k}"));
        // A leads (every seek of the master takes the clock along), B
        // follows.
        synced_decks(&mut h, &grid, 126.0, Leading::AMaster, keylock);
        let d = drag_overview(&mut h, 0.3);
        let moved = d.moving.last().unwrap().seeks - d.moving.first().unwrap().seeks;
        assert!(moved > 0, "{case}: the drag seeks");
        let (seeks, went, step) = held_still(&d);
        assert_eq!(seeks, 0, "{case}: no seek held still");
        // 59 frames of 768 frames at 44.1 kHz, at tempo 1.04.
        let expected = 59.0 * 768.0 / f64::from(RATE) * TEMPO;
        assert!((went - expected).abs() < 0.05, "{case}: went {went} s");
        assert!(step < 0.05, "{case}: jumped {step} s");
        assert!(d.held_rms > 0.1, "{case}: plays ({})", d.held_rms);
        let tempo = d.held.iter().map(|s| s.tempo);
        assert!(tempo.clone().all(|t| (t - TEMPO).abs() < 1e-6), "{case}");
        let other = d.held.iter().map(|s| s.other_tempo);
        assert!(other.clone().fold(0.0, f64::max) - other.fold(9.0, f64::min) < 0.01);
    }
}

#[test]
fn a_synced_deck_dragged_on_its_overview_keeps_its_tempo_held_still() {
    // A follows B at 88 BPM on a grid of 120 then 128.57 BPM: grabbed in
    // the faster part, it keeps the multiple it played to.
    let mut h = themed("overview-follower");
    synced_decks(&mut h, &variable_map(), 88.0, Leading::BMaster, Some(true));
    let d = drag_overview(&mut h, 0.55);
    let (seeks, went, step) = held_still(&d);
    assert_eq!(seeks, 0, "no seek held still");
    assert!(went > 0.5, "plays on: went {went} s");
    assert!(step < 0.05, "jumped {step} s");
    let tempo = |s: &[Seen]| {
        s.iter()
            .map(|s| s.tempo)
            .fold((9.0, 0.0), |(lo, hi), t| (f64::min(lo, t), f64::max(hi, t)))
    };
    let (low, high) = tempo(&d.held);
    assert!(high - low < 0.01, "tempo held still {low} … {high}");
    let (low, high) = tempo(&d.moving);
    assert!(high < 1.0 && low > 0.6, "tempo dragged {low} … {high}");
}

// Grabbing the big waveform in the deck (no strip above) or the stem lanes
// scrubs too; a click without a drag still seeks.

/// Deck A with its stems and its big view `view` in the deck, deck B
/// loaded; `playing` or paused.
fn in_deck(h: &mut Harness, view: crate::deck_view::BigView, playing: bool) {
    use crate::deck_view::{BigView, WaveAbove};
    load_stems(h, None);
    let other = h.tracks(&["other"])[0];
    h.app.load_from_library(1, other);
    h.until_engine("deck B loads", |s| s.decks[1].loaded);
    set_row_at(h, 0, WaveAbove::Off);
    let deck = &mut h.app.decks[0];
    deck.set_parts(deck.parts().with_big_view(view));
    h.until("the big view in the deck", |app| {
        let deck = &app.decks[0];
        deck.strip_rect().is_none()
            && match view {
                BigView::StemLanes => !deck.lanes_drawn.is_empty(),
                _ => deck.wave_drawn.is_some(),
            }
    });
    if playing {
        play(h, 0);
    }
}

/// Deck A's speed after a [`scrub_at`] is its tempo, and it was silent
/// held still.
fn plays_on(h: &mut Harness, heard: &Heard, case: &str) {
    let tempo = h.app.engine_state().decks[0].tempo;
    let (before, held, after) = (rms(&heard.before), rms(&heard.held), rms(&heard.after));
    // The stems at their own level, no gain from their loudness on top.
    assert!(before > 0.1, "{case}: plays ({before})");
    assert!(held < 1e-4, "{case}: silent held still ({held})");
    assert!(after > 0.9 * before, "{case}: plays on ({after})");
    assert!(
        (heard.speed - tempo).abs() < 1e-3,
        "{case}: {}",
        heard.speed
    );
}

#[test]
fn a_drag_on_the_waveform_in_the_deck_scrubs_and_lets_go_playing() {
    let mut h = themed("scrub-in-deck");
    in_deck(&mut h, crate::deck_view::BigView::Waveform, true);
    let at = h.app.decks[0].wave_drawn.expect("the close-up").center();
    let heard = scrub_at(&mut h, at);
    plays_on(&mut h, &heard, "close-up");
}

#[test]
fn a_drag_on_the_stem_lanes_scrubs_and_lets_go_playing() {
    let mut h = themed("scrub-lanes");
    in_deck(&mut h, crate::deck_view::BigView::StemLanes, true);
    let at = h.app.decks[0].lanes_drawn[1].0.center();
    let heard = scrub_at(&mut h, at);
    plays_on(&mut h, &heard, "lanes");
}

#[test]
fn a_click_on_the_waveform_in_the_deck_still_seeks_without_a_scrub() {
    let mut h = themed("click-in-deck");
    in_deck(&mut h, crate::deck_view::BigView::Waveform, true);
    let rect = h.app.decks[0].wave_drawn.expect("the close-up");
    let at = Pos2::new(rect.left() + 0.8 * rect.width(), rect.center().y);
    let before = seen(&mut h);
    frame(&mut h, vec![egui::Event::PointerMoved(at)]);
    frame(&mut h, vec![button(at, true)]);
    frame(&mut h, vec![button(at, false)]);
    frames(&mut h, 3);
    let after = seen(&mut h);
    let state = h.app.engine_state().decks[0];
    assert_eq!(after.seeks - before.seeks, 1, "one seek");
    assert!(!state.scratching, "no scrub");
    assert!(state.playing);
    assert!(
        after.position_s > before.position_s + 0.3,
        "ahead of the playhead: {} -> {}",
        before.position_s,
        after.position_s
    );
}

#[test]
fn a_paused_deck_dragged_stays_paused_where_it_was_put() {
    let mut h = themed("scrub-paused");
    in_deck(&mut h, crate::deck_view::BigView::Waveform, false);
    let mut at = h.app.decks[0].wave_drawn.expect("the close-up").center();
    let from = seen(&mut h).position_s;
    frame(&mut h, vec![egui::Event::PointerMoved(at)]);
    frame(&mut h, vec![button(at, true)]);
    // Leftwards: the track moves on.
    for _ in 0..20 {
        at.x -= 4.0;
        frame(&mut h, vec![egui::Event::PointerMoved(at)]);
    }
    assert!(
        h.app.engine_state().decks[0].scratching,
        "the drag holds it"
    );
    frame(&mut h, vec![button(at, false)]);
    frames(&mut h, 10);
    let put = seen(&mut h).position_s;
    frames(&mut h, 30);
    let state = h.app.engine_state().decks[0];
    assert!(!state.scratching && !state.playing, "let go, still paused");
    assert!(put > from + 0.05, "moved on: {from} -> {put}");
    assert!(
        (state.position_s - put).abs() < 1e-9,
        "stays where it was put"
    );
}
