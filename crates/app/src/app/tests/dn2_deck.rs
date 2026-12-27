//! An Overbridge deck: offered only while a box is plugged in, one deck at a time;
//! its play starts and stops the DN2 instead of a track; the DN2's main
//! plays through the deck's channel; a live input or a track deck takes
//! the DN2 away. No test touches a real DN2 (`dn2::Runtime::detached`).

use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::{Command, DeckCommand};

use super::Harness;
use crate::dn2::Runtime;
use crate::status::DeckType;

/// A DN2 whose main plays a tone and whose tracks are silent.
struct Tone {
    pos: u64,
}

impl FrameSource for Tone {
    fn available(&self) -> u64 {
        // always above the fill target, never more than the ring holds
        8_000
    }
    fn position(&self) -> u64 {
        self.pos
    }
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let n = max.min(out.len() / CHANNELS);
        for frame in out[..n * CHANNELS].as_chunks_mut::<CHANNELS>().0 {
            let x = (self.pos as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin() * 0.25;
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

fn plugged(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    h
}

#[test]
fn the_dn2_deck_type_is_offered_only_while_a_dn2_is_plugged_in() {
    let mut h = Harness::new("dn2-offer");
    h.frame();
    assert!(!h.app.decks[0].dn2.offered);
    h.app.dn2 = Runtime::detached(true);
    h.frame();
    assert!(h.app.decks[0].dn2.offered);
}

#[test]
fn a_dn2_deck_plays_and_stops_the_dn2_and_one_deck_at_a_time_is_one() {
    let mut h = plugged("dn2-deck");
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(h.app.deck_type(1), DeckType::Overbridge);
    assert_eq!(h.app.decks[1].deck_type(), DeckType::Overbridge);
    h.app.outbox.push(Command::Deck(1, DeckCommand::TogglePlay));
    h.frame();
    assert!(h.app.dn2.playing[1], "the deck's play starts the DN2");
    assert!(h.app.decks[1].dn2.look.as_ref().is_some_and(|l| l.playing));
    h.app.outbox.push(Command::Deck(1, DeckCommand::TogglePlay));
    h.frame();
    assert!(!h.app.dn2.playing[1], "and stops it");

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(h.app.deck_type(0), DeckType::Overbridge);
    assert_ne!(
        h.app.deck_type(1),
        DeckType::Overbridge,
        "one DN2 deck at a time"
    );

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::LiveInput, &state);
    h.frame();
    assert_eq!(h.app.deck_type(0), DeckType::LiveInput);
    assert!(h.app.decks[0].dn2.look.is_none());
}

#[test]
fn the_dn2_s_main_plays_through_the_deck_s_channel() {
    let mut h = plugged("dn2-sound");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    let deck = Dn2Deck::new(Box::new(Tone { pos: 0 }), None, 44_100.0, 512, 4096, 1);
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    let mut loudest = 0.0f32;
    let mut out = vec![0.0; 2 * 512];
    for _ in 0..40 {
        h.renderer.render(&mut out, 2, None);
        h.ui_frame();
        loudest = out.iter().fold(loudest, |m, x| m.max(x.abs()));
    }
    assert!(
        loudest > 0.05,
        "the DN2's tone reaches the main out: {loudest}"
    );
    let view = h.app.decks[0].live_view.as_ref().expect("the box's viewer");
    assert!(view.from_box, "a viewer without input controls");
    let recording = view.recording().expect("the box's sound is recorded");
    let end = recording.end_s();
    let level = recording.peaks().amplitude(end - 0.1, end);
    assert!(level > 0.2, "the recorded waveform shows the tone: {level}");

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Track, &state);
    h.frame();
    // The block the change lands in still carries the DN2's end.
    h.renderer.render(&mut out, 2, None);
    h.ui_frame();
    let mut loudest = 0.0f32;
    for _ in 0..8 {
        h.renderer.render(&mut out, 2, None);
        h.ui_frame();
        loudest = out.iter().fold(loudest, |m, x| m.max(x.abs()));
    }
    assert!(loudest < 1e-4, "a track deck again is silent: {loudest}");
}

#[test]
fn with_two_boxes_each_deck_plays_one_and_the_panel_moves_a_box() {
    let mut h = Harness::new("overbridge-boxes");
    h.app.dn2 = Runtime::detached_with(&["Digitone II", "Syntakt"]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.frame();
    let chosen = |h: &Harness, d: usize| {
        h.app.decks[d]
            .dn2
            .look
            .as_ref()
            .and_then(|l| l.chosen.as_ref().map(|c| c.name.clone()))
    };
    assert_eq!(chosen(&h, 0).as_deref(), Some("Digitone II"));
    assert_eq!(chosen(&h, 1).as_deref(), Some("Syntakt"), "the free box");
    assert_eq!(
        h.app.decks[1].dn2.look.as_ref().unwrap().boxes.len(),
        2,
        "the picker lists both"
    );

    // What the panel's picker sends.
    h.app
        .handle_deck_events(vec![crate::deck_view::DeckEvent::OverbridgeBox {
            deck: 1,
            id: Some(fades_dn2::usb::BoxId::digitone_ii()),
        }]);
    h.frame();
    assert_eq!(chosen(&h, 1).as_deref(), Some("Digitone II"));
    assert_ne!(h.app.deck_type(0), DeckType::Overbridge, "one deck per box");
}

/// What the deck's panels send.
fn send_settings(h: &mut Harness, deck: usize, settings: crate::dn2::box_settings::BoxSettings) {
    h.app
        .handle_deck_events(vec![crate::deck_view::DeckEvent::OverbridgeSettings {
            deck,
            settings,
        }]);
    h.frame();
}

#[test]
fn a_box_s_settings_are_kept_for_it_and_reach_the_engine_s_deck() {
    use crate::dn2::box_settings::{self, BoxSettings, Latency};
    let mut h = plugged("overbridge-settings");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    let first = h.app.dn2.tuning(0).expect("the deck's settings were sent");
    assert_eq!(
        first,
        fades_engine::dn2_deck::Tuning {
            groups: true,
            ..fades_engine::dn2_deck::Tuning::default()
        },
        "a Digitone II's groups are its stems"
    );
    let low = BoxSettings {
        safety_ms: 8.0,
        ..BoxSettings::default().with_latency(Latency::Normal)
    };
    send_settings(&mut h, 0, low);
    let key = box_settings::key(&fades_dn2::usb::BoxId::digitone_ii());
    assert_eq!(h.app.settings.overbridge.get(&key), Some(&low));
    let tuning = h.app.dn2.tuning(0).unwrap();
    assert_eq!((tuning.safety_ms, tuning.tight_starts), (8.0, true));
    assert_eq!(
        h.app.decks[0].dn2.look.as_ref().map(|l| l.settings),
        Some(low),
        "the panels show them"
    );

    // Saved with the settings, and read back; a file from before has none.
    let text = h.app.settings.to_json().unwrap();
    let back: crate::prefs::Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(back.overbridge.get(&key), Some(&low));
    let before: crate::prefs::Settings = serde_json::from_str("{}").unwrap();
    assert!(before.overbridge.is_empty());
}

#[test]
fn routes_go_to_the_engine_and_on_wishes_the_input_stays_in_the_headphones() {
    use crate::dn2::box_settings::BoxSettings;
    use fades_dn2::route::{self, Route};
    let mut h = plugged("overbridge-routes");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    let mut routes = route::default_routes();
    routes[0] = Route::Headphones;
    routes[route::IN] = Route::Stem2;
    send_settings(
        &mut h,
        0,
        BoxSettings {
            routes,
            ..BoxSettings::default()
        },
    );
    let stock = h.app.dn2.tuning(0).unwrap();
    assert_eq!(stock.routes[0], Route::Headphones);
    assert_eq!(stock.routes[route::IN], Route::Stem2, "a stock box's input");
    assert!(!stock.in_locked);
    h.app.dn2.set_wishes(0, true);
    h.frame();
    let wishes = h.app.dn2.tuning(0).unwrap();
    assert_eq!(wishes.routes[route::IN], Route::Headphones, "the cue mix");
    assert!(wishes.in_locked);
    assert_eq!(wishes.routes[0], Route::Headphones);
}

#[test]
fn the_deck_s_one_panel_opens_and_stays_until_done() {
    let mut h = plugged("overbridge-panels");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.app.decks[0].dn2_popup = crate::deck_view::Dn2Popup::Settings;
    h.ui_frame();
    h.ui_frame();
    assert_eq!(
        h.app.decks[0].dn2_popup,
        crate::deck_view::Dn2Popup::Settings,
        "open until Done"
    );
    assert!(
        h.app.decks[0]
            .dn2
            .look
            .as_ref()
            .is_some_and(crate::dn2::Look::groups),
        "a Digitone II: the routes are in the same panel"
    );
}

#[test]
fn the_settings_show_the_deck_s_latency_and_the_switch_moves_it_by_the_lead() {
    use crate::dn2::box_settings::{BoxSettings, Latency};
    let mut h = plugged("overbridge-latency");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    let latency = |h: &Harness| h.app.decks[0].dn2.look.as_ref().unwrap().latency;
    assert_eq!(latency(&h), None, "no engine deck yet: nothing to show");
    // built for the harness's block (`Harness::frame` renders 512)
    let deck = Dn2Deck::new(Box::new(Tone { pos: 0 }), None, 48_000.0, 512, 4096, 1);
    let want = deck.latency_frames() / 48.0;
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    let mut out = vec![0.0; 2 * 256];
    h.renderer.render(&mut out, 2, None);
    h.frame();
    let low = latency(&h).expect("the running deck's latency");
    assert!((low.ring - want).abs() < 1e-3, "{} vs {want}", low.ring);
    assert_eq!(low.lead, 0.0, "Low latency: no early start");

    send_settings(
        &mut h,
        0,
        BoxSettings::default().with_latency(Latency::Normal),
    );
    h.renderer.render(&mut out, 2, None);
    h.frame();
    let normal = latency(&h).unwrap();
    assert!(
        (normal.total_ms() - low.total_ms() - 36.0).abs() < 1e-3,
        "{} then {}",
        low.total_ms(),
        normal.total_ms()
    );
    assert!((normal.ring - low.ring).abs() < 1e-3);
}

#[test]
fn the_usb_transfer_size_reaches_the_session_and_the_engine_s_deck() {
    use crate::dn2::box_settings::BoxSettings;
    let mut h = plugged("overbridge-transfer");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(h.app.dn2.transfer(0), Some(24), "the session waits for it");
    // built for the harness's block (`Harness::frame` renders 512)
    let deck = Dn2Deck::new(Box::new(Tone { pos: 0 }), None, 48_000.0, 512, 4096, 1);
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    let mut out = vec![0.0; 2 * 256];
    h.renderer.render(&mut out, 2, None);
    h.frame();
    let latency = |h: &Harness| h.app.decks[0].dn2.look.as_ref().unwrap().latency;
    let before = latency(&h).expect("the running deck's latency");

    let small = BoxSettings {
        transfer_blocks: 10,
        ..BoxSettings::default()
    };
    send_settings(&mut h, 0, small);
    assert_eq!(h.app.dn2.tuning(0).map(|t| t.transfer_blocks), Some(10));
    assert_eq!(h.app.dn2.transfer(0), Some(10), "the stream opens again");
    h.renderer.render(&mut out, 2, None);
    h.frame();
    let after = latency(&h).unwrap();
    // one transfer of 168 frames becomes one of 70
    let less = before.ring - after.ring;
    assert!((less - 98.0 / 48.0).abs() < 1e-3, "{less} ms");
    assert_eq!(
        h.app.decks[0]
            .dn2
            .look
            .as_ref()
            .map(|l| l.settings.transfer_blocks),
        Some(10),
        "the panel shows it"
    );
}

#[test]
fn the_box_s_view_can_show_its_waveform_alone_and_keeps_that_choice() {
    let mut h = plugged("dn2-wave-alone");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.ui_frame();
    let view = h.app.decks[0].live_view.as_ref().expect("the box's viewer");
    let drawn = view.drawn.expect("drawn");
    assert!(drawn.spectrum.is_some(), "the analysers show at first");

    h.app.settings.live_input.boxes[0] = crate::live_input::DeckInput {
        stereo: false,
        show: crate::live_input::Show::Neither,
        ..crate::live_input::DeckInput::default()
    };
    h.ui_frame();
    h.ui_frame();
    let view = h.app.decks[0].live_view.as_ref().expect("the box's viewer");
    assert!(view.settings.only_waveform(), "the saved choice reaches it");
    let drawn = view.drawn.expect("drawn");
    assert_eq!(
        (drawn.spread, drawn.spectrum, drawn.scope),
        (None, None, None)
    );
    assert!(
        drawn.switches.is_some(),
        "the switches stay, to bring them back"
    );
    assert_eq!(
        h.app.settings.live_input.decks[0],
        crate::live_input::DeckInput::default(),
        "a live input's own choice is untouched"
    );
}

#[test]
fn the_box_s_recorded_waveform_takes_the_deck_s_strip_above_the_decks() {
    // Micro too (the User, 2026-12-21): its big waveform outside the deck.
    use crate::deck_view::DeckSize;
    for size in [DeckSize::Full, DeckSize::Micro] {
        let mut h = plugged("dn2-strip");
        let state = h.app.engine_state();
        h.app.set_deck_type(0, DeckType::Overbridge, &state);
        super::layout::set_row_at(&mut h, 0, crate::deck_view::BigWave::Above);
        let parts = h.app.decks[0].parts();
        h.app.decks[0].set_layout(size, parts);
        let deck = Dn2Deck::new(Box::new(Tone { pos: 0 }), None, 44_100.0, 512, 4096, 1);
        h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
        h.frame();
        let mut out = vec![0.0; 2 * 512];
        for _ in 0..40 {
            h.renderer.render(&mut out, 2, None);
            h.ui_frame();
        }
        assert!(
            h.app.decks[0].parallel_strip().is_some(),
            "{size:?}: the Overbridge deck has its strip as a track deck has"
        );
        assert!(h.app.decks[0].strip_rect().is_some(), "{size:?}: drawn");
        let view = h.app.decks[0].live_view.as_ref().expect("the box's viewer");
        let recording = view.recording().expect("recorded");
        assert!(recording.end_s() > 0.2, "{size:?}: {}", recording.end_s());
    }
}

/// The box's sound comes in audio blocks the frames find one, two or
/// three at a time: the strip's playhead moves on evenly all the same.
#[test]
fn the_box_s_strip_scrolls_evenly_while_its_sound_comes_in_uneven_blocks() {
    use std::time::{Duration, Instant};
    let mut h = plugged("dn2-strip-even");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    super::layout::set_row_at(&mut h, 0, crate::deck_view::BigWave::Above);
    let deck = Dn2Deck::new(Box::new(Tone { pos: 0 }), None, 44_100.0, 512, 4096, 1);
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    h.app.feed_live_views();
    let hz = 60.0;
    // Well after the frame above, which ran in real time: the box's clock
    // starts over from its sound, as the track's does.
    let start = Instant::now() + Duration::from_secs(1);
    let mut out = vec![0.0; 2 * 320];
    let mut rendered = 0usize;
    let (mut newest, mut drawn, mut track) = (Vec::new(), Vec::new(), Vec::new());
    let mut last: Option<(f64, f64, f64)> = None;
    // A track deck whose reports come in the same blocks.
    let mut track_clock = crate::scroll_clock::ScrollClock::default();
    for frame in 0..150usize {
        let t = frame as f64 / hz;
        // Blocks of 320 frames due by now, late by up to two blocks.
        let due = ((t * 44_100.0) / 320.0) as usize;
        let late = [0, 2, 1, 0, 2, 0, 1][frame % 7];
        while rendered + late < due {
            h.renderer.render(&mut out, 2, None);
            rendered += 1;
        }
        // As the app does: the report, the frame's instant, then the sound.
        let state = h.app.engine_state();
        let now = start + Duration::from_secs_f64(t);
        h.app.decks[0].follow_playhead(&state.decks[0], now);
        h.app.feed_live_views();
        let view = &h.app.decks[0];
        let recording = view.live_view.as_deref().and_then(|v| v.recording());
        let end = recording.expect("recorded").received_s();
        let at = view.scrolled(&state.decks[0]).position_s;
        assert!(at <= end + 0.05, "frame {frame}: drawn {at} past {end}");
        let report = fades_engine::DeckState {
            loaded: true,
            playing: true,
            tempo: 1.0,
            position_s: (rendered * 320) as f64 / 44_100.0,
            duration_s: 300.0,
            ..fades_engine::DeckState::default()
        };
        track_clock.follow(&report, now);
        let played = track_clock.position(&report);
        if let Some((e, a, p)) = last
            && t > 0.5
        {
            newest.push((end - e) * hz);
            drawn.push((at - a) * hz);
            track.push((played - p) * hz);
        }
        last = Some((end, at, played));
    }
    let worst = |m: &[f64]| m.iter().map(|x| (x - 1.0).abs()).fold(0.0, f64::max);
    eprintln!(
        "strip move off even, worst: newest {:.0} %, drawn {:.1} %, track {:.1} %",
        100.0 * worst(&newest),
        100.0 * worst(&drawn),
        100.0 * worst(&track)
    );
    assert!(worst(&newest) > 0.3, "the blocks are uneven: {newest:?}");
    // As even as a track deck's playhead under the same blocks (the same
    // clock, so the two stay in phase), and well under a block's step.
    for (d, p) in drawn.iter().zip(&track) {
        assert!(
            (d - p).abs() < 1e-6,
            "the recording moves as the track: {d} vs {p}"
        );
    }
    assert!(worst(&drawn) < 0.1, "{drawn:?}");
    h.ui_frame();
    assert!(h.app.decks[0].strip_rect().is_some(), "drawn");
}

/// A DN2 whose first track plays a tone, the others silent: as routed,
/// the first group carries it.
struct FirstTrack {
    pos: u64,
}

impl FrameSource for FirstTrack {
    fn available(&self) -> u64 {
        // always above the fill target, never more than the ring holds
        8_000
    }
    fn position(&self) -> u64 {
        self.pos
    }
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let n = max.min(out.len() / CHANNELS);
        for frame in out[..n * CHANNELS].as_chunks_mut::<CHANNELS>().0 {
            let x = (self.pos as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin() * 0.25;
            frame.fill(0.0);
            let first = fades_dn2::audio::TRACK_LEFT;
            frame[first] = x;
            frame[first + 1] = x;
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

#[test]
fn a_digitone_ii_deck_s_stem_lanes_draw_its_four_recorded_groups() {
    use crate::deck_view::{BigView, BigWave};
    let mut h = plugged("dn2-stem-lanes");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    super::layout::set_row_at(&mut h, 0, BigWave::Above);
    h.frame();
    let mut deck = Dn2Deck::new(
        Box::new(FirstTrack { pos: 0 }),
        None,
        44_100.0,
        512,
        4096,
        1,
    );
    let tuning = h.app.dn2.tuning(0).expect("the deck's settings");
    assert!(tuning.groups, "a Digitone II's groups go to the stem taps");
    deck.set_tuning(tuning);
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    let mut out = vec![0.0; 2 * 512];
    for _ in 0..40 {
        h.renderer.render(&mut out, 2, None);
        h.ui_frame();
    }
    let d = &h.app.decks[0];
    assert_eq!(d.shape().big_above(), BigView::StemLanes);
    assert!(d.lanes_ready(), "the lanes show the box's stems");
    assert_eq!(
        d.strip_lanes_drawn(&h.ctx),
        fades_engine::STEMS,
        "four lanes, each its waveform"
    );
    let recording = d.live_view.as_ref().unwrap().recording().unwrap();
    let stems = recording.stems().expect("the stems recorded");
    let end = recording.end_s();
    let loud = |k: usize| stems[k].amplitude(end - 0.2, end);
    assert!(loud(0) > 0.1, "the first group plays: {}", loud(0));
    assert!((1..4).all(|k| loud(k) == 0.0), "the others are silent");
    // Interleaved with the other deck of the row: its whole waveform.
    super::layout::set_row_at(&mut h, 0, BigWave::Interleaved);
    h.ui_frame();
    assert!(h.app.decks[0].interleaves(), "interleaved");
    assert_eq!(h.app.decks[0].shape().big_above(), BigView::Waveform);
}

#[test]
fn a_digitone_ii_deck_plays_through_the_daemon_and_another_box_through_fades_own_usb() {
    use crate::dn2::Path;
    let mut h = Harness::new("overbridge-paths");
    h.app.dn2 = Runtime::detached_with(&["Digitone II", "Syntakt"]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(h.app.dn2.path(0), Some(Path::Dn2d), "the Digitone II");
    assert_eq!(h.app.dn2.path(1), Some(Path::Usb), "the Syntakt");
    assert_eq!(h.app.dn2.path(2), None, "a track deck");
}

#[test]
fn the_deck_names_the_program_that_holds_its_dn2() {
    let mut h = plugged("overbridge-held");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.app.dn2.told_link(0, crate::dn2::held_by("Wishes"));
    h.frame();
    let look = h.app.decks[0].dn2.look.clone().expect("a DN2 deck");
    assert_eq!(look.text(), "Wishes holds the DN2: quit it to play it here");
    assert!(
        !h.app.dn2.sounding(),
        "nothing plays while another program holds it"
    );
    h.app.dn2.told_link(0, crate::dn2::Link::Playing);
    h.frame();
    assert_eq!(
        h.app.decks[0].dn2.look.clone().expect("a DN2 deck").text(),
        ""
    );
}

/// A Micro (small header) Overbridge deck: its play, SYNC and MASTER on the
/// title's line, beside the cover, so the waveform gets the room of a row
/// (the User, 2026-12-22).
#[test]
fn a_micro_box_deck_has_its_buttons_on_the_title_s_line() {
    use crate::deck_view::DeckSize;
    let mut h = plugged("dn2-micro-buttons");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    let parts = h.app.decks[0].parts();
    h.app.decks[0].set_layout(DeckSize::Micro, parts);
    let deck = Dn2Deck::new(Box::new(Tone { pos: 0 }), None, 44_100.0, 512, 4096, 1);
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    let texts = super::layout::frame_with_texts(&mut h);
    let at = |name: &str| {
        texts
            .iter()
            .filter(|(t, _)| t == name)
            .map(|(_, r)| *r)
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .unwrap_or_else(|| panic!("{name} drawn"))
    };
    let (sync, master) = (at("SYNC"), at("MASTER"));
    let on_line = texts.iter().any(|(t, r)| {
        t == "A" && r.left() > master.right() && (r.center().y - sync.center().y).abs() < 14.0
    });
    assert!(
        on_line,
        "SYNC {sync:?} on the header's line, by the deck's letter"
    );
    assert!((master.center().y - sync.center().y).abs() < 1.0);
}

/// An Overbridge deck's mixer channel: STEM works (the box's four groups
/// are its stems), and there is no KEY (a box's sound is not shifted;
/// the User, 2026-12-22).
#[test]
fn a_box_deck_s_mixer_channel_has_stems_and_no_key() {
    let mut h = plugged("dn2-mixer-stems");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    let state = h.app.engine_state();
    h.app.prepare_mixer(&state);
    assert!(h.app.mixer.stems[0].is_some(), "the box's groups as stems");
    assert!(h.app.mixer.stems_usable[0], "STEM works");
    assert!(h.app.mixer.no_key[0], "no KEY on its channel");
    assert!(!h.app.mixer.no_key[1] && !h.app.mixer.stems_usable[1]);
}

/// The scope's BEAT (the User, 2026-12-22: "a better scope"): a click
/// locks its trace to the master clock's beats, kept with the box's view.
#[test]
fn the_box_s_scope_locks_to_the_beat_from_its_switch() {
    let mut h = plugged("dn2-scope-beat");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.ui_frame();
    assert!(!h.app.settings.live_input.boxes[0].scope_beat);
    super::fades_sync::click_text(&mut h, "BEAT");
    h.ui_frame();
    h.frame();
    assert!(
        h.app.settings.live_input.boxes[0].scope_beat,
        "locked and kept"
    );
}

/// In the deck, a Digitone II's stem lanes are four waveforms in its
/// panel, with their controls on them; interleaved above, its panel has the
/// one waveform over the controls' row.
#[test]
fn a_digitone_ii_deck_s_panel_shows_its_four_lanes_with_their_controls() {
    use crate::deck_view::BigWave;
    let mut h = plugged("dn2-panel-lanes");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    super::layout::set_row_at(&mut h, 0, BigWave::InDeck);
    h.frame();
    let mut deck = Dn2Deck::new(
        Box::new(FirstTrack { pos: 0 }),
        None,
        44_100.0,
        512,
        4096,
        1,
    );
    deck.set_tuning(h.app.dn2.tuning(0).expect("the deck's settings"));
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    let mut out = vec![0.0; 2 * 512];
    for _ in 0..40 {
        h.renderer.render(&mut out, 2, None);
        h.ui_frame();
    }
    let card = h.app.decks[0].card_rect().expect("drawn");
    let lanes: Vec<_> = h.app.decks[0].lanes_drawn.iter().map(|(r, _)| *r).collect();
    assert_eq!(lanes.len(), fades_engine::STEMS, "four lanes in the panel");
    assert!(
        lanes.iter().all(|r| card.contains_rect(*r)),
        "{lanes:?} in {card:?}"
    );
    assert!(
        lanes[0].left() > card.left() + 20.0,
        "their controls at their left"
    );
    // The waveform alone: its switches at the right, beside LOOP, clear of
    // the lanes' controls; LOOP keeps the four lanes.
    h.app.settings.live_input.boxes[0] = crate::live_input::DeckInput {
        stereo: false,
        show: crate::live_input::Show::Neither,
        looped: true,
        ..crate::live_input::DeckInput::default()
    };
    h.ui_frame();
    h.ui_frame();
    let view = h.app.decks[0].live_view.as_ref().expect("the box's viewer");
    let switches = view.drawn.and_then(|d| d.switches).expect("the switches");
    assert!(
        switches.iter().all(|r| r.left() > card.center().x),
        "{switches:?}"
    );
    assert_eq!(
        h.app.decks[0].lanes_drawn.len(),
        fades_engine::STEMS,
        "looped"
    );
    // Interleaved: one waveform, the controls' row under it.
    super::layout::set_row_at(&mut h, 0, BigWave::Interleaved);
    h.ui_frame();
    h.ui_frame();
    assert!(h.app.decks[0].lanes_drawn.is_empty(), "not split by stem");
    let squares = h.app.decks[0].stem_squares(&h.ctx);
    assert_eq!(squares.len(), fades_engine::STEMS);
    let card = h.app.decks[0].card_rect().expect("drawn");
    assert!(
        squares.iter().all(|r| card.contains_rect(*r)),
        "in the deck"
    );
}

/// An Overbridge deck's switches stay in one place, over its waveform's
/// top right, whether the analysers show or not (the User, 2026-12-23).
#[test]
fn the_box_s_switches_stay_in_place_with_or_without_the_analysers() {
    let mut h = plugged("dn2-switches-stay");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.ui_frame();
    let at = |h: &super::Harness| {
        let view = h.app.decks[0].live_view.as_ref().expect("the box's viewer");
        view.drawn.and_then(|d| d.switches).expect("the switches")
    };
    let with = at(&h);
    h.app.settings.live_input.boxes[0] = crate::live_input::DeckInput {
        stereo: false,
        show: crate::live_input::Show::Neither,
        ..crate::live_input::DeckInput::default()
    };
    h.ui_frame();
    h.ui_frame();
    let card = h.app.decks[0].card_rect().expect("drawn");
    assert_eq!(at(&h)[0].left(), with[0].left(), "the same place");
    assert!(with[0].left() > card.center().x, "at the right: {with:?}");
}

/// The box unplugged: nothing moves in its waveforms, its deck says so,
/// and its controls are greyed until it is back.
#[test]
fn a_deck_whose_box_is_unplugged_stands_still_and_is_greyed() {
    use crate::deck_view::{BigWave, DeckSize};
    use eframe::egui::{self, Color32, Shape};
    use std::time::Duration;
    let orange = |shapes: &[egui::epaint::ClippedShape], cue: Color32, strip: egui::Rect| {
        shapes
            .iter()
            .filter(|s| match &s.shape {
                Shape::LineSegment { points, stroke } => {
                    stroke.color == cue && strip.contains(points[0].lerp(points[1], 0.5))
                }
                _ => false,
            })
            .count()
    };
    for size in [DeckSize::Full, DeckSize::Essential, DeckSize::Micro] {
        let mut h = plugged("dn2-unplugged");
        let state = h.app.engine_state();
        h.app.set_deck_type(0, DeckType::Overbridge, &state);
        super::layout::set_row_at(&mut h, 0, BigWave::Above);
        let parts = h.app.decks[0].parts();
        h.app.decks[0].set_layout(size, parts);
        h.frame();
        assert!(h.app.decks[0].stems_usable(), "{size:?}: plugged in");
        h.app.outbox.push(Command::Deck(0, DeckCommand::TogglePlay));
        h.frame();
        let view = h.app.decks[0].live_view.as_ref().expect("a viewer");
        assert!(view.box_playing);

        h.app.dn2.unplug();
        h.frame();
        let head = |h: &mut Harness| {
            let state = h.app.engine_state();
            h.app.decks[0].scrolled(&state.decks[0])
        };
        let before = head(&mut h).position_s;
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(10));
            h.frame();
        }
        assert!((head(&mut h).position_s - before).abs() < 1e-9, "{size:?}");
        let view = h.app.decks[0].live_view.as_ref().expect("a viewer");
        assert!(!view.box_playing, "{size:?}: no loop playhead");
        assert!(!h.app.decks[0].stems_usable(), "{size:?}: greyed");

        let shapes = super::cues::frame_with(&mut h, Vec::new());
        let strip = h.app.decks[0].strip_rect().expect("a strip");
        let cue = crate::theme::get(&h.ctx).cue;
        assert_eq!(orange(&shapes, cue, strip), 0, "{size:?}: a box has no cue");
        if size == DeckSize::Full {
            let said = super::section_lanes::painted(&mut h, "Not connected");
            assert_eq!(said.len(), 1, "{size:?}: the panel says so");
        }
    }
}

/// An FM-1 as a box deck: its four channels are the deck's stems by their
/// own names, at the box's own level; it follows the clock, and its routes
/// go to its session as set.
#[test]
fn an_fm1_deck_shows_its_channels_as_stems_at_its_own_level() {
    use crate::snapshots::rules::DropDeck;
    use fades_dn2::usb::{BoxId, fm1};
    let mut h = Harness::new("fm1-deck");
    h.app.dn2 = Runtime::detached_with_ids(vec![BoxId {
        usb_pid: fm1::PID,
        serial: "S9".into(),
        name: fm1::NAME.into(),
    }]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(h.app.dn2.path(0), Some(crate::dn2::Path::Input));
    let tuning = h.app.dn2.tuning(0).expect("the deck's settings are sent");
    assert!(tuning.groups && tuning.boost_db.abs() < f32::EPSILON);
    let deck = &h.app.decks[0];
    let look = deck.dn2.look.clone().expect("a box deck");
    assert_eq!(look.title(), "FM-1");
    assert!(look.follows());
    // Its snapshots are there once its firmware says so.
    h.app.dn2.links[0] = crate::dn2::Link::Playing;
    h.frame();
    let playing = h.app.decks[0].dn2.look.clone().unwrap();
    assert!(!playing.can_save() && playing.lacks_snapshots());
    assert_eq!(playing.drop_deck(), DropDeck::NoSnapshots);
    h.app
        .dn2
        .set_facts(0, Some(crate::snapshots::Facts::default()));
    h.frame();
    let playing = h.app.decks[0].dn2.look.clone().unwrap();
    assert!(playing.can_save() && !playing.lacks_snapshots());
    assert!(matches!(playing.drop_deck(), DropDeck::Box(b) if b.device_type == "FM-1"));
    let deck = &h.app.decks[0];
    let drums = deck.stem_overlay(3).expect("a fourth stem");
    assert_eq!(drums.name, "Drums");
    h.ui_frame();
    assert!(h.app.decks[0].lanes_ready() || h.app.decks[0].stems_usable());
    let usual = crate::dn2::fm1_matrix::Matrix::default();
    assert_eq!(h.app.dn2.matrix(0), Some(usual));
    let settings = crate::dn2::box_settings::BoxSettings {
        matrix: usual.with(3, Some(0)),
        ..look.settings
    };
    h.app.set_overbridge_settings(0, settings);
    h.frame();
    assert_eq!(h.app.dn2.matrix(0), Some(settings.matrix));
}
